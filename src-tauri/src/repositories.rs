use crate::{
    auth::GitHub,
    config::{
        AppConfig, BranchesMode, ConfigStore, Priority, RepoConfig, RepoMode, RepoNotify,
        UpdateMode,
    },
    git::{self, Remote},
    i18n::Message,
    repo_paths::{self, PathCheck},
};
use serde::{Deserialize, Deserializer, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, Weak},
};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_dialog::DialogExt;
use tokio::sync::{oneshot, watch};
use uuid::Uuid;

const BUSY: &str = "error.repo_busy";
const NOT_FOUND: &str = "error.repo_missing";
const UNSAFE: &str = "error.repo_path_unsafe";

type CheckoutLock = tokio::sync::Mutex<()>;

#[derive(Default)]
pub struct RepoOperations {
    // True after an exit request has committed.
    gate: tokio::sync::RwLock<bool>,
    active: Mutex<Option<(Uuid, watch::Sender<bool>)>>,
    syncing: Mutex<Vec<(PathBuf, Weak<CheckoutLock>)>>,
}

struct Active<'a>(&'a RepoOperations);
impl Drop for Active<'_> {
    fn drop(&mut self) {
        self.0.active.lock().unwrap().take();
    }
}

impl RepoOperations {
    pub fn begin_sync(&self) -> Result<tokio::sync::RwLockReadGuard<'_, bool>, Message> {
        let guard = self.gate.try_read().map_err(|_| BUSY)?;
        if *guard {
            return Err(BUSY.into());
        }
        Ok(guard)
    }

    pub async fn lock_checkout(
        &self,
        common_dir: &Path,
    ) -> Result<tokio::sync::OwnedMutexGuard<()>, Message> {
        let path = dunce::canonicalize(common_dir).map_err(|_| "error.repo_path_access")?;
        let lock = {
            let mut active = self.syncing.lock().unwrap();
            active.retain(|(_, lock)| lock.strong_count() > 0);
            // Linked worktrees can share refs even when their checkout paths differ.
            active
                .iter()
                .find(|(other, _)| repo_paths::same_path(other, &path))
                .and_then(|(_, lock)| lock.upgrade())
                .unwrap_or_else(|| {
                    let lock = Arc::new(CheckoutLock::default());
                    active.push((path, Arc::downgrade(&lock)));
                    lock
                })
        };
        Ok(lock.lock_owned().await)
    }

    pub fn request_exit(
        &self,
        app: &AppHandle,
        prepare: impl FnOnce() -> Result<(), Message>,
    ) -> Result<(), Message> {
        let mut guard = self.gate.try_write().map_err(|_| "error.repo_exit_busy")?;
        prepare()?;
        *guard = true;
        app.exit(0);
        Ok(())
    }

    pub fn begin_change(&self) -> Result<tokio::sync::RwLockWriteGuard<'_, bool>, Message> {
        let guard = self.gate.try_write().map_err(|_| BUSY)?;
        if *guard {
            return Err(BUSY.into());
        }
        Ok(guard)
    }

    fn start(&self, id: Uuid) -> (Active<'_>, watch::Receiver<bool>) {
        let (send, receive) = watch::channel(false);
        *self.active.lock().unwrap() = Some((id, send));
        (Active(self), receive)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewRepoInput {
    id: Uuid,
    #[serde(flatten)]
    fields: RepoPatch,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RepoPatch {
    url: Option<String>,
    mode: Option<RepoMode>,
    #[serde(default, deserialize_with = "optional_path")]
    local_path: Option<Option<PathBuf>>,
    partial_clone: Option<bool>,
    branches_mode: Option<BranchesMode>,
    selected_branches: Option<Vec<String>>,
    update_mode: Option<UpdateMode>,
    priority: Option<Priority>,
    track_pull_requests: Option<bool>,
    notify: Option<RepoNotify>,
    muted: Option<bool>,
    enabled: Option<bool>,
}

fn optional_path<'de, D: Deserializer<'de>>(value: D) -> Result<Option<Option<PathBuf>>, D::Error> {
    Option::deserialize(value).map(Some)
}

impl RepoPatch {
    fn apply(self, repo: &mut RepoConfig) -> Result<(), Message> {
        let edits_branches = self.branches_mode.is_some() || self.selected_branches.is_some();
        if let Some(url) = self.url {
            let remote = Remote::parse(&url)?;
            repo.url = remote.url();
            repo.owner = remote.owner.to_owned();
            repo.repo = remote.repo.to_owned();
        }
        macro_rules! apply {
            ($($field:ident),+) => { $(if let Some(value) = self.$field { repo.$field = value; })+ };
        }
        apply!(
            mode,
            local_path,
            partial_clone,
            branches_mode,
            selected_branches,
            update_mode,
            priority,
            track_pull_requests,
            notify,
            muted,
            enabled
        );
        if repo.mode == RepoMode::Watch {
            repo.local_path = None;
            repo.managed_by_app = false;
            repo.partial_clone = false;
        }
        if edits_branches {
            if repo.branches_mode == BranchesMode::All {
                repo.selected_branches.clear();
            }
            repo.validate_branches()?;
        }
        Ok(())
    }
}

fn new_repo(id: Uuid, config: &AppConfig) -> RepoConfig {
    RepoConfig {
        id: id.to_string(),
        owner: String::new(),
        repo: String::new(),
        url: String::new(),
        mode: RepoMode::default(),
        local_path: None,
        partial_clone: false,
        managed_by_app: false,
        branches_mode: BranchesMode::default(),
        selected_branches: Vec::new(),
        update_mode: config.default_update_mode,
        priority: Priority::default(),
        track_pull_requests: true,
        notify: RepoNotify::default(),
        muted: false,
        enabled: true,
    }
}

pub fn protected_path(app: &AppHandle, path: &Path) -> Result<(), Message> {
    let home = app.path().home_dir().map_err(|_| UNSAFE)?;
    let config = app.path().app_config_dir().map_err(|_| UNSAFE)?;
    let canonical = |p: &Path| dunce::canonicalize(p).unwrap_or_else(|_| p.to_owned());
    if repo_paths::within(&home, path)
        || repo_paths::within(&canonical(&home), path)
        || repo_paths::overlaps(&config, path)
        || repo_paths::overlaps(&canonical(&config), path)
    {
        return Err(UNSAFE.into());
    }
    Ok(())
}

fn validate_unique(config: &AppConfig, repo: &RepoConfig, path: &Path) -> Result<(), Message> {
    let other_paths = config
        .repositories
        .iter()
        .filter(|other| other.id != repo.id)
        .filter_map(|other| other.local_path.as_deref());
    for other in other_paths {
        let canonical = dunce::canonicalize(other).unwrap_or_else(|_| other.to_owned());
        if repo_paths::overlaps(path, &canonical) || repo_paths::overlaps(path, other) {
            return Err("error.repo_path_duplicate".into());
        }
    }
    Ok(())
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct RepoEvent<'a> {
    repo_id: &'a str,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Progress<'a> {
    repo_id: &'a str,
    level: &'static str,
    #[serde(flatten)]
    message: Message,
}

fn progress(app: &AppHandle, repo_id: &str, code: &'static str) {
    let _ = app.emit(
        "app://log-entry",
        Progress {
            repo_id,
            level: "info",
            message: code.into(),
        },
    );
}

pub fn changed(app: &AppHandle, repo_id: &str) {
    let _ = app.emit("app://repo-state-changed", RepoEvent { repo_id });
}

#[tauri::command]
pub async fn fetch_remote_branches(
    repo_url: String,
    api: State<'_, GitHub>,
) -> Result<Vec<String>, Message> {
    let remote = Remote::parse(&repo_url)?;
    match git::heads(&remote, None).await {
        Ok(heads) => Ok(heads),
        Err(error) => Err(api.explain_git_error(&remote, error).await),
    }
}

#[tauri::command]
pub async fn validate_local_path(path: PathBuf, url: String) -> Result<PathCheck, Message> {
    let remote = Remote::parse(&url)?;
    repo_paths::inspect(&repo_paths::normalize(&path)?, &remote, None).await
}

#[tauri::command]
pub fn suggest_clone_path(
    store: State<'_, ConfigStore>,
    repo_url: String,
) -> Result<Option<PathBuf>, Message> {
    let (Some(parent), Ok(remote)) = (store.default_clone_dir(), Remote::parse(&repo_url)) else {
        return Ok(None);
    };
    repo_paths::clone_destination(&parent, &remote).map(Some)
}

#[tauri::command]
pub async fn pick_repository_folder(
    app: AppHandle,
    store: State<'_, ConfigStore>,
    repo_url: Option<String>,
) -> Result<Option<PathBuf>, Message> {
    let remote = repo_url.as_deref().map(Remote::parse).transpose()?;
    let (send, receive) = oneshot::channel();
    let locale = crate::i18n::effective(&store.language());
    let title_key = if remote.is_some() {
        "repos.folder_pick_parent"
    } else {
        "repos.folder_pick"
    };
    let title = crate::i18n::render(locale, &title_key.into());
    let mut dialog = app.dialog().file().set_title(title);
    if let Some(window) = app.get_webview_window(crate::MAIN) {
        dialog = dialog.set_parent(&window);
    }
    dialog.pick_folder(move |path| {
        let _ = send.send(path);
    });
    let Some(path) = receive.await.map_err(|_| "error.repo_picker")? else {
        return Ok(None);
    };
    let path = path.into_path().map_err(|_| "error.repo_picker")?;
    match remote {
        Some(remote) => Ok(Some(repo_paths::normalize(
            &repo_paths::clone_destination(&path, &remote)?,
        )?)),
        None => Ok(Some(path)),
    }
}

#[tauri::command]
pub fn cancel_clone(state: State<'_, RepoOperations>, repo_id: Uuid) -> Result<(), Message> {
    let active = state.active.lock().unwrap();
    match &*active {
        Some((id, cancel)) if *id == repo_id => cancel
            .send(true)
            .map_err(|_| "error.repo_not_cloning".into()),
        _ => Err("error.repo_not_cloning".into()),
    }
}

#[tauri::command]
pub async fn add_repository(
    app: AppHandle,
    store: State<'_, ConfigStore>,
    operations: State<'_, RepoOperations>,
    input: NewRepoInput,
) -> Result<RepoConfig, Message> {
    let _lock = operations.begin_change()?;
    store.ensure_writable()?;
    if !crate::config::valid_repo_id(&input.id.to_string()) {
        return Err("error.repo_id".into());
    }
    let config = store.get();
    let mut repo = new_repo(input.id, &config);
    if config.repositories.iter().any(|other| other.id == repo.id) {
        return Err("error.repo_id".into());
    }
    input.fields.apply(&mut repo)?;
    repo.validate_branches()?;
    configure(&app, &store, &operations, &config, repo, None).await
}

#[tauri::command]
pub async fn update_repository(
    app: AppHandle,
    store: State<'_, ConfigStore>,
    operations: State<'_, RepoOperations>,
    repo_id: Uuid,
    patch: RepoPatch,
) -> Result<RepoConfig, Message> {
    let _lock = operations.begin_change()?;
    store.ensure_writable()?;
    let config = store.get();
    let id = repo_id.to_string();
    let old = config
        .repositories
        .iter()
        .find(|repo| repo.id == id)
        .ok_or(NOT_FOUND)?;
    let mut repo = old.clone();
    patch.apply(&mut repo)?;
    configure(&app, &store, &operations, &config, repo, Some(old)).await
}

async fn configure(
    app: &AppHandle,
    store: &ConfigStore,
    operations: &RepoOperations,
    config: &AppConfig,
    mut repo: RepoConfig,
    old: Option<&RepoConfig>,
) -> Result<RepoConfig, Message> {
    let id = Uuid::parse_str(&repo.id).map_err(|_| "error.repo_id")?;
    let (active, mut cancel) = operations.start(id);
    let staged = match prepare(app, config, &mut repo, old, &mut cancel).await {
        Ok(staged) => staged,
        Err(error) if error.code == git::MOVE_CANDIDATE => {
            let remote = Remote::parse(&repo.url)?;
            let api = app.state::<GitHub>();
            let explain = api.explain_git_error(&remote, error);
            return tokio::select! {
                biased;
                () = git::cancelled(Some(&mut cancel)) => Err(git::CANCELLED.into()),
                error = explain => Err(error),
            };
        }
        Err(error) => return Err(error),
    };
    // Stop accepting cancel requests before publishing the worktree or writing config.
    drop(active);
    if *cancel.borrow() {
        return Err(git::CANCELLED.into());
    }
    if let (Some(staged), Some(path)) = (&staged, &repo.local_path) {
        repo_paths::publish(&staged.path().join("clone"), path, &repo.id)?;
    }
    save_repo(app, store, repo, staged.is_some())
}

async fn prepare(
    app: &AppHandle,
    config: &AppConfig,
    repo: &mut RepoConfig,
    old: Option<&RepoConfig>,
    cancel: &mut watch::Receiver<bool>,
) -> Result<Option<tempfile::TempDir>, Message> {
    let remote = Remote::parse(&repo.url)?;
    let same_remote = old.is_some_and(|old| old.url.eq_ignore_ascii_case(&repo.url));
    let same_target = old.is_some_and(|old| {
        old.mode == repo.mode
            && match (&old.local_path, &repo.local_path) {
                (Some(old), Some(new)) => repo_paths::same_path(old, new),
                (None, None) => true,
                _ => false,
            }
    });
    if repo.branches_mode == BranchesMode::Selected
        && !(same_remote
            && same_target
            && old.is_some_and(|old| {
                old.branches_mode == repo.branches_mode
                    && old.selected_branches == repo.selected_branches
            }))
    {
        repo.validate_branches()?;
        let heads = git::heads(&remote, Some(cancel)).await?;
        if let Some(branch) = repo
            .selected_branches
            .iter()
            .find(|name| heads.binary_search(name).is_err())
        {
            return Err(Message::with(
                "error.repo_branch_missing",
                "branch",
                branch.clone(),
            ));
        }
    }
    match repo.mode {
        RepoMode::Watch => Ok(None),
        // Changing how a configured repo is tracked must not move or rewrite files.
        RepoMode::Clone if same_remote && same_target => Ok(None),
        RepoMode::Clone => {
            let original = repo
                .local_path
                .as_deref()
                .ok_or("error.repo_path_required")?;
            let path = repo_paths::normalize(original)?;
            protected_path(app, &path)?;
            validate_unique(config, repo, &path)?;
            // A retry after an unsuccessful config save can recover this exact clone.
            let still_managed = repo_paths::verify_marker(&path, &path, &repo.id).is_ok();
            let cloned = match repo_paths::inspect(&path, &remote, Some(cancel)).await? {
                PathCheck::Missing | PathCheck::Empty => {
                    if *cancel.borrow() {
                        return Err(git::CANCELLED.into());
                    }
                    let staging = repo_paths::staging_dir(&path)?;
                    let work = staging.path().join("clone");
                    progress(app, &repo.id, "git.clone_started");
                    let branch = (repo.branches_mode == BranchesMode::Selected)
                        .then(|| repo.selected_branches[0].as_str());
                    git::clone_into(&remote, &work, branch, repo.partial_clone, cancel).await?;
                    Some(staging)
                }
                PathCheck::MatchingRepo => None,
                PathCheck::OtherRepo => return Err("error.repo_path_other_git".into()),
                PathCheck::NonEmptyNoGit => return Err("error.repo_path_occupied".into()),
            };
            repo.local_path = Some(path);
            repo.managed_by_app = cloned.is_some() || still_managed;
            Ok(cloned)
        }
    }
}

fn save_repo(
    app: &AppHandle,
    store: &ConfigStore,
    repo: RepoConfig,
    cloned: bool,
) -> Result<RepoConfig, Message> {
    let saved = store.update(|config| {
        if let Some(existing) = config
            .repositories
            .iter_mut()
            .find(|existing| existing.id == repo.id)
        {
            *existing = repo.clone();
        } else {
            config.repositories.push(repo.clone());
        }
    });
    if let Err(error) = saved {
        if let (true, Some(path)) = (cloned, &repo.local_path) {
            return Err(Message::with(
                "error.repo_cloned_unsaved",
                "path",
                path.display().to_string(),
            ));
        }
        return Err(error);
    }
    if cloned {
        progress(app, &repo.id, "git.clone_finished");
    }
    changed(app, &repo.id);
    Ok(repo)
}

#[tauri::command]
pub async fn remove_repository(
    app: AppHandle,
    store: State<'_, ConfigStore>,
    operations: State<'_, RepoOperations>,
    repo_id: Uuid,
    delete_files: bool,
) -> Result<(), Message> {
    let _lock = operations.begin_change()?;
    store.ensure_writable()?;
    let config = store.get();
    let id = repo_id.to_string();
    let repo = config
        .repositories
        .iter()
        .find(|repo| repo.id == id)
        .ok_or(NOT_FOUND)?;
    let persist = || store.update(|config| config.repositories.retain(|repo| repo.id != id));
    if !delete_files {
        persist()?;
        changed(&app, &id);
        return Ok(());
    }
    if !repo.managed_by_app || repo.mode != RepoMode::Clone {
        return Err(UNSAFE.into());
    }
    let original = repo.local_path.as_deref().ok_or(UNSAFE)?;
    let path = repo_paths::normalize(original)?;
    protected_path(&app, &path)?;
    validate_unique(&config, repo, &path)?;
    repo_paths::verify_marker(&path, &path, &id)?;
    if repo_paths::inspect(&path, &Remote::parse(&repo.url)?, None).await?
        != PathCheck::MatchingRepo
    {
        return Err(UNSAFE.into());
    }
    let checked = repo_paths::normalize(original)?;
    if !repo_paths::same_path(&path, &checked) {
        return Err(UNSAFE.into());
    }
    repo_paths::verify_marker(&path, &path, &id)?;
    let staging = repo_paths::staging_dir(&path)?;
    let detached = staging.path().join("repo");
    repo_paths::move_dir(&path, &detached).map_err(|_| "error.repo_path_access")?;
    // With user files inside, only the checked deletion path may remove the staging tree.
    let staging = staging.keep();
    if let Err(error) = repo_paths::verify_marker(&detached, &path, &id).and_then(|()| persist()) {
        if repo_paths::move_dir(&detached, &path).is_err() {
            return Err(Message::with(
                "error.repo_delete_restore",
                "path",
                detached.display().to_string(),
            ));
        }
        let _ = fs::remove_dir(&staging);
        return Err(error);
    }
    changed(&app, &id);
    // Persist first, then erase the detached checkout. A failed save must not erase user data.
    let remaining = detached.display().to_string();
    let erased = tauri::async_runtime::spawn_blocking(move || {
        repo_paths::erase_detached(&detached, &path, &id)?;
        let _ = fs::remove_dir(staging);
        Ok::<_, std::io::Error>(())
    })
    .await;
    if matches!(erased, Ok(Ok(()))) {
        Ok(())
    } else {
        Err(Message::with(
            "error.repo_delete_incomplete",
            "path",
            remaining,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_patches_editing_branch_selection_require_a_valid_selection() {
        let mut repo = new_repo(Uuid::new_v4(), &AppConfig::default());
        repo.branches_mode = BranchesMode::Selected;
        repo.selected_branches = vec!["feature:old".into()];
        RepoPatch {
            muted: Some(true),
            ..RepoPatch::default()
        }
        .apply(&mut repo)
        .unwrap();
        assert!(repo.muted);
        assert_eq!(repo.selected_branches, ["feature:old"]);

        let invalid = RepoPatch {
            selected_branches: Some(vec!["topic.lock".into()]),
            ..RepoPatch::default()
        };
        assert_eq!(
            invalid.apply(&mut repo.clone()).unwrap_err().code,
            "error.repo_branches"
        );
        RepoPatch {
            selected_branches: Some(vec!["feature/topic".into()]),
            ..RepoPatch::default()
        }
        .apply(&mut repo)
        .unwrap();
        assert!(repo.validate_branches().is_ok());
    }
}

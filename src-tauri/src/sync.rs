use crate::{
    config::{BranchesMode, ConfigStore, Priority, RepoConfig, RepoMode, UpdateMode},
    git::{
        sync::{Checkout, CommitPreview, Heads, Movement},
        Remote,
    },
    i18n::Message,
    repo_paths,
    repositories::{self, RepoOperations},
    sync_state::{Activity, RepoState, SyncState},
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use tauri::{AppHandle, Emitter, Manager, State};
use uuid::Uuid;

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    CommitsPushed,
    ForcePushed,
    BranchCreated,
    BranchDeleted,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct RepoEvent {
    id: String,
    repo_id: String,
    repo_name: String,
    kind: Kind,
    branch: Option<String>,
    pr_number: Option<u64>,
    title: Option<String>,
    count: Option<u64>,
    old_sha: Option<String>,
    new_sha: Option<String>,
    commits_preview: Vec<CommitPreview>,
    url: Option<String>,
    at: DateTime<Utc>,
}

impl RepoEvent {
    fn new(
        repo: &RepoConfig,
        kind: Kind,
        branch: Option<&str>,
        old: Option<&String>,
        new: Option<&String>,
        at: DateTime<Utc>,
    ) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            repo_id: repo.id.clone(),
            repo_name: name(repo),
            kind,
            branch: branch.map(str::to_owned),
            pr_number: None,
            title: None,
            count: None,
            old_sha: old.cloned(),
            new_sha: new.cloned(),
            commits_preview: Vec::new(),
            url: old.zip(new).map(|(old, new)| {
                format!("https://github.com/{}/compare/{old}...{new}", name(repo))
            }),
            at,
        }
    }

    fn message(&self) -> Message {
        let branch = |code| Message::with(code, "branch", self.branch.clone().unwrap_or_default());
        match (self.kind, self.count) {
            (Kind::CommitsPushed, Some(count)) => {
                let mut message = branch("sync.commits_pushed");
                message.params.insert("count", count.into());
                message
            }
            (Kind::CommitsPushed, None) => branch("sync.commits_unknown"),
            (Kind::ForcePushed, _) => branch("sync.force_pushed"),
            (Kind::BranchCreated, Some(count)) => {
                Message::with("sync.branches_created", "count", count)
            }
            (Kind::BranchCreated, None) => branch("sync.branch_created"),
            (Kind::BranchDeleted, _) => branch("sync.branch_deleted"),
        }
    }
}

fn name(repo: &RepoConfig) -> String {
    format!("{}/{}", repo.owner, repo.repo)
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Log<'a> {
    repo_id: &'a str,
    repo_name: String,
    at: DateTime<Utc>,
    level: &'static str,
    #[serde(flatten)]
    message: Message,
    #[serde(skip_serializing_if = "Option::is_none")]
    event: Option<RepoEvent>,
}

fn log(
    app: &AppHandle,
    repo: &RepoConfig,
    level: &'static str,
    message: Message,
    event: Option<RepoEvent>,
) {
    let at = event
        .as_ref()
        .map(|event| event.at)
        .unwrap_or_else(Utc::now);
    let _ = app.emit(
        "app://log-entry",
        Log {
            repo_id: &repo.id,
            repo_name: name(repo),
            at,
            level,
            message,
            event,
        },
    );
}

async fn detect(
    checkout: &Checkout,
    repo: &RepoConfig,
    state: &RepoState,
    heads: &Heads,
    at: DateTime<Utc>,
) -> Result<Vec<RepoEvent>, Message> {
    if !state.baseline_done {
        return Ok(Vec::new());
    }
    let previous = &state.remote_heads;
    let created = heads
        .keys()
        .filter(|branch| !previous.contains_key(*branch))
        .count();
    let mut events = Vec::new();
    if created > 20 {
        let mut event = RepoEvent::new(repo, Kind::BranchCreated, None, None, None, at);
        event.count = Some(created as u64);
        events.push(event);
    }
    for (branch, new) in heads {
        let Some(old) = previous.get(branch) else {
            if created <= 20 {
                events.push(RepoEvent::new(
                    repo,
                    Kind::BranchCreated,
                    Some(branch),
                    None,
                    Some(new),
                    at,
                ));
            }
            continue;
        };
        if old == new {
            continue;
        }
        let mut event = RepoEvent::new(
            repo,
            Kind::CommitsPushed,
            Some(branch),
            Some(old),
            Some(new),
            at,
        );
        match checkout.movement(old, new).await? {
            Movement::Forward { count, preview } => {
                event.count = Some(count);
                event.commits_preview = preview;
            }
            Movement::Force => event.kind = Kind::ForcePushed,
            Movement::Unknown => {}
        }
        events.push(event);
    }
    for (branch, old) in previous
        .iter()
        .filter(|(branch, _)| !heads.contains_key(*branch))
    {
        events.push(RepoEvent::new(
            repo,
            Kind::BranchDeleted,
            Some(branch),
            Some(old),
            None,
            at,
        ));
    }
    Ok(events)
}

async fn cycle(
    app: &AppHandle,
    repo: &RepoConfig,
    state: &RepoState,
) -> Result<(Heads, Vec<RepoEvent>, Vec<Message>), Message> {
    let path = repo.local_path.as_deref().ok_or("error.sync_checkout")?;
    let path = repo_paths::normalize(path)?;
    repositories::protected_path(app, &path)?;
    let checkout = Checkout::open(&path, &Remote::parse(&repo.url)?).await?;
    let all = repo.branches_mode == BranchesMode::All;
    let mut advertised = checkout.advertised().await?;
    if !all {
        if repo.selected_branches.is_empty() {
            return Err("error.repo_branches".into());
        }
        let selected: BTreeSet<_> = repo.selected_branches.iter().collect();
        advertised.retain(|name, _| selected.contains(name));
    }
    let heads = checkout.fetch(all, &advertised).await?;
    let events = detect(&checkout, repo, state, &heads, Utc::now()).await?;
    let mut outcomes = Vec::new();
    if matches!(repo.update_mode, UpdateMode::FfSafe) {
        if let Err(error) = checkout
            .fast_forward(&heads, |message| outcomes.push(message))
            .await
        {
            outcomes.push(error);
        }
    }
    Ok((heads, events, outcomes))
}

#[tauri::command]
pub fn get_sync_activity(
    store: State<'_, ConfigStore>,
    sync: State<'_, SyncState>,
) -> BTreeMap<String, Activity> {
    sync.activity(&store.get().repositories)
}

#[tauri::command]
pub async fn sync_now(app: AppHandle, repo_id: Option<String>) -> Result<(), Message> {
    run_now(&app, repo_id.as_deref()).await
}

pub async fn run_now(app: &AppHandle, repo_id: Option<&str>) -> Result<(), Message> {
    let operations = app.state::<RepoOperations>();
    let _gate = operations.begin_change()?;
    let config = app.state::<ConfigStore>();
    config.ensure_writable()?;
    let store = app.state::<SyncState>();
    store.ensure_writable()?;
    let configured = config.get().repositories;
    let eligible = |repo: &&RepoConfig| repo.enabled && repo.mode == RepoMode::Clone;
    let mut queue: Vec<_> = if let Some(id) = repo_id {
        let repo = configured
            .iter()
            .find(|repo| repo.id == id)
            .ok_or("error.repo_missing")?;
        if !eligible(&repo) {
            return Err("error.sync_ineligible".into());
        }
        vec![repo]
    } else {
        configured.iter().filter(eligible).collect()
    };
    if queue.is_empty() {
        return Err("error.sync_no_repos".into());
    }
    queue.sort_by_key(|repo| match repo.priority {
        Priority::High => 0,
        Priority::Normal => 1,
        Priority::Low => 2,
    });
    let _ = app.emit("app://sync-status", "syncing");
    let result = run_queue(app, &store, &configured, queue).await;
    let _ = app.emit(
        "app://sync-status",
        if result.is_ok() { "idle" } else { "error" },
    );
    result
}

async fn run_queue(
    app: &AppHandle,
    store: &SyncState,
    configured: &[RepoConfig],
    queue: Vec<&RepoConfig>,
) -> Result<(), Message> {
    let single = queue.len() == 1;
    let mut last_error = None;
    for repo in queue {
        log(app, repo, "info", "sync.started".into(), None);
        let mut state = store.get(repo);
        let baseline = !state.baseline_done;
        let result = cycle(app, repo, &state).await;
        let at = Utc::now();
        match result {
            Ok((heads, events, outcomes)) => {
                state.success(at, heads, !events.is_empty());
                if let Err(error) = store.save(&repo.id, state, configured) {
                    log(app, repo, "error", error.clone(), None);
                    return Err(error);
                }
                for event in events {
                    log(app, repo, "info", event.message(), Some(event));
                }
                for outcome in outcomes {
                    log(
                        app,
                        repo,
                        if outcome.code == "sync.updated" {
                            "info"
                        } else {
                            "warning"
                        },
                        outcome,
                        None,
                    );
                }
                log(
                    app,
                    repo,
                    "info",
                    if baseline {
                        "sync.baseline"
                    } else {
                        "sync.finished"
                    }
                    .into(),
                    None,
                );
            }
            Err(error) => {
                log(app, repo, "error", error.clone(), None);
                state.failure(at, &error);
                if let Err(save_error) = store.save(&repo.id, state, configured) {
                    log(app, repo, "error", save_error.clone(), None);
                    return Err(save_error);
                }
                last_error = Some(error);
            }
        }
        repositories::changed(app, &repo.id);
    }
    match last_error {
        Some(error) if single => Err(error),
        Some(_) => Err("error.sync_failed".into()),
        None => Ok(()),
    }
}

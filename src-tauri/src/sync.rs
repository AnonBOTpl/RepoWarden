use crate::{
    auth::{self, GitHub},
    config::{AuthMode, BranchesMode, ConfigStore, RepoConfig, RepoMode, UpdateMode},
    events::{EventBatcher, EventHistory},
    git::{
        self,
        sync::{Checkout, CommitPreview, Heads, Movement},
        Remote,
    },
    i18n::Message,
    pulls::{self, PullChange, PullKind},
    repo_paths,
    repositories::{self, RepoOperations},
    scheduler,
    sync_state::{Activity, RepoState, SyncState},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use tauri::{AppHandle, Emitter, Manager, State};
use uuid::Uuid;

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Kind {
    CommitsPushed,
    ForcePushed,
    BranchCreated,
    BranchDeleted,
    PrOpened,
    PrReady,
    PrMerged,
    PrClosed,
    PrReopened,
    PrPushed,
    RepoUnavailable,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RepoEvent {
    pub(crate) id: String,
    pub(crate) repo_id: String,
    pub(crate) repo_name: String,
    pub(crate) kind: Kind,
    branch: Option<String>,
    pr_number: Option<u64>,
    title: Option<String>,
    count: Option<u64>,
    old_sha: Option<String>,
    new_sha: Option<String>,
    pub(crate) commits_preview: Vec<CommitPreview>,
    url: Option<String>,
    pub(crate) at: DateTime<Utc>,
}

impl RepoEvent {
    pub(crate) fn new(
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

    fn for_pull(repo: &RepoConfig, change: PullChange, at: DateTime<Utc>) -> Self {
        let kind = match change.kind {
            PullKind::Opened => Kind::PrOpened,
            PullKind::Ready => Kind::PrReady,
            PullKind::Merged => Kind::PrMerged,
            PullKind::Closed => Kind::PrClosed,
            PullKind::Reopened => Kind::PrReopened,
            PullKind::Pushed => Kind::PrPushed,
        };
        let mut event = Self::new(repo, kind, None, None, None, at);
        event.pr_number = Some(change.number);
        event.title = Some(change.title);
        event.url = Some(format!(
            "https://github.com/{}/pull/{}",
            name(repo),
            change.number
        ));
        event
    }

    pub(crate) fn message(&self, watch: bool) -> Message {
        let branch = |code| Message::with(code, "branch", self.branch.clone().unwrap_or_default());
        let pull = |code| {
            let mut message = Message::with(code, "number", self.pr_number.unwrap_or_default());
            message
                .params
                .insert("title", self.title.clone().unwrap_or_default().into());
            message
        };
        match (self.kind, self.count) {
            (Kind::CommitsPushed, Some(count)) => {
                let mut message = branch("sync.commits_pushed");
                message.params.insert("count", count.into());
                message
            }
            (Kind::CommitsPushed, None)
                if watch && self.old_sha.is_some() && self.new_sha.is_some() =>
            {
                let mut message = branch("sync.watch_sha_changed");
                for (key, sha) in [("old", &self.old_sha), ("new", &self.new_sha)] {
                    if let Some(sha) = sha {
                        message
                            .params
                            .insert(key, sha.chars().take(12).collect::<String>().into());
                    }
                }
                message
            }
            (Kind::CommitsPushed, None) => branch("sync.commits_unknown"),
            (Kind::ForcePushed, _) => branch("sync.force_pushed"),
            (Kind::BranchCreated, Some(count)) => {
                Message::with("sync.branches_created", "count", count)
            }
            (Kind::BranchCreated, None) => branch("sync.branch_created"),
            (Kind::BranchDeleted, _) => branch("sync.branch_deleted"),
            (Kind::PrOpened, _) => pull("sync.pr_opened"),
            (Kind::PrReady, _) => pull("sync.pr_ready"),
            (Kind::PrMerged, _) => pull("sync.pr_merged"),
            (Kind::PrClosed, _) => pull("sync.pr_closed"),
            (Kind::PrReopened, _) => pull("sync.pr_reopened"),
            (Kind::PrPushed, _) => pull("sync.pr_pushed"),
            (Kind::RepoUnavailable, _) => "sync.repo_unavailable".into(),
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

fn detect(
    repo: &RepoConfig,
    state: &RepoState,
    heads: &Heads,
    at: DateTime<Utc>,
) -> Vec<RepoEvent> {
    if !state.baseline_done {
        return Vec::new();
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
        events.push(RepoEvent::new(
            repo,
            Kind::CommitsPushed,
            Some(branch),
            Some(old),
            Some(new),
            at,
        ));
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
    events
}

pub(crate) fn selected_heads(repo: &RepoConfig, mut heads: Heads) -> Result<Heads, Message> {
    if repo.branches_mode == BranchesMode::Selected {
        repo.validate_branches()?;
        let selected: BTreeSet<_> = repo.selected_branches.iter().collect();
        heads.retain(|name, _| selected.contains(name));
    }
    Ok(heads)
}

async fn clone_cycle(
    app: &AppHandle,
    repo: &RepoConfig,
    state: &RepoState,
    remote: &Remote<'_>,
) -> Result<(Heads, Vec<RepoEvent>, Vec<Message>, Option<CommitPreview>), Message> {
    let path = repo.local_path.as_deref().ok_or("error.sync_checkout")?;
    let path = repo_paths::normalize(path)?;
    repositories::protected_path(app, &path)?;
    let checkout = Checkout::open(&path, remote).await?;
    let operations = app.state::<RepoOperations>();
    let _checkout = operations
        .lock_checkout(&checkout.common_dir().await?)
        .await?;
    let advertised = selected_heads(repo, checkout.advertised().await?)?;
    let heads = checkout
        .fetch(repo.branches_mode == BranchesMode::All, &advertised)
        .await?;
    let mut events = detect(repo, state, &heads, Utc::now());
    for event in &mut events {
        if let (Some(old), Some(new)) = (&event.old_sha, &event.new_sha) {
            match checkout.movement(old, new).await? {
                Movement::Forward { count, preview } => {
                    event.count = Some(count);
                    event.commits_preview = preview;
                }
                Movement::Force => event.kind = Kind::ForcePushed,
                Movement::Unknown => {}
            }
        }
    }
    let mut outcomes = Vec::new();
    if matches!(repo.update_mode, UpdateMode::FfSafe) {
        if let Err(error) = checkout
            .fast_forward(&heads, |message| outcomes.push(message))
            .await
        {
            outcomes.push(error);
        }
        if let Some(redirect) = outcomes
            .iter()
            .find(|outcome| matches!(outcome.code, git::REDIRECT | git::MOVE_CANDIDATE))
        {
            return Err(redirect.clone());
        }
    }
    // Read the newest tracked commit once per baseline or change, not on every list refresh.
    let last_commit = if !state.baseline_done || !events.is_empty() || !state.has_last_commit() {
        checkout
            .recent_commits(&heads)
            .await
            .ok()
            .and_then(|previews| previews.into_iter().max_by_key(|commit| commit.at))
    } else {
        None
    };
    Ok((heads, events, outcomes, last_commit))
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum CompareStatus {
    Ahead,
    Diverged,
    Behind,
    Identical,
}

#[derive(Deserialize)]
struct Comparison {
    status: CompareStatus,
    ahead_by: u64,
    commits: Vec<CompareCommit>,
}

#[derive(Deserialize)]
struct CompareCommit {
    sha: String,
    commit: CompareDetails,
}

#[derive(Deserialize)]
struct CompareDetails {
    message: String,
    author: Option<CompareAuthor>,
    committer: Option<CompareCommitter>,
}

#[derive(Deserialize)]
struct CompareAuthor {
    name: String,
}

#[derive(Deserialize)]
struct CompareCommitter {
    date: String,
}

impl Comparison {
    fn enrich(self, event: &mut RepoEvent) {
        match self.status {
            CompareStatus::Ahead => {
                event.count = Some(self.ahead_by);
                event.commits_preview = self
                    .commits
                    .into_iter()
                    .take(5)
                    .map(|entry| {
                        let CompareDetails {
                            message,
                            author,
                            committer,
                        } = entry.commit;
                        CommitPreview {
                            sha: entry.sha,
                            subject: message.lines().next().unwrap_or_default().to_owned(),
                            author: author.map(|author| author.name).unwrap_or_default(),
                            at: committer
                                .and_then(|committer| {
                                    DateTime::parse_from_rfc3339(&committer.date).ok()
                                })
                                .map(|at| at.with_timezone(&Utc)),
                        }
                    })
                    .collect();
            }
            CompareStatus::Diverged | CompareStatus::Behind => event.kind = Kind::ForcePushed,
            CompareStatus::Identical => {}
        }
    }
}

async fn compare_events(
    api: &GitHub,
    remote: &Remote<'_>,
    token: &str,
    events: &mut [RepoEvent],
    outcomes: &mut Vec<Message>,
) {
    for event in events {
        let (Some(old), Some(new)) = (&event.old_sha, &event.new_sha) else {
            continue;
        };
        if ![old, new].into_iter().all(|sha| {
            matches!(sha.len(), 40 | 64) && sha.bytes().all(|byte| byte.is_ascii_hexdigit())
        }) {
            continue;
        }
        let endpoint = format!(
            "/repos/{}/{}/compare/{old}...{new}",
            remote.owner, remote.repo
        );
        let response = api
            .get(&endpoint, &[("per_page", "5")], Some(token), None)
            .await;
        let response = match response {
            Ok(response) => response,
            Err(error) => {
                let error = Message::from(error);
                let stop = matches!(
                    error.code,
                    "error.rate_limit"
                        | "error.invalid_token"
                        | "error.network"
                        | "error.api_redirect"
                        | "error.api_redirect_named"
                        | "error.api_redirect_temporary"
                        | "error.api_forbidden"
                );
                if error.code != "error.rate_limit" {
                    // A missing comparison may mean GitHub no longer has the old SHA.
                    outcomes.push(if stop {
                        error
                    } else {
                        "sync.compare_unavailable".into()
                    });
                }
                if stop {
                    break;
                }
                continue;
            }
        };
        match response.json::<Comparison>().await {
            Ok(mut comparison) => {
                for entry in &mut comparison.commits {
                    auth::scrub_secret(&mut entry.sha, token);
                    auth::scrub_secret(&mut entry.commit.message, token);
                    if let Some(author) = &mut entry.commit.author {
                        auth::scrub_secret(&mut author.name, token);
                    }
                }
                comparison.enrich(event);
            }
            Err(_) => outcomes.push("sync.compare_unavailable".into()),
        }
    }
}

async fn api_cycle(
    api: &GitHub,
    repo: &RepoConfig,
    remote: &Remote<'_>,
    auth_mode: AuthMode,
    state: &mut RepoState,
    events: &mut Vec<RepoEvent>,
    outcomes: &mut Vec<Message>,
) -> Result<(), Message> {
    if !repo.track_pull_requests {
        state.pulls_baseline_done = false;
        state.pulls_without_token = false;
        state.pulls_paused = false;
        state.known_prs.clear();
        state.pulls_cursor = None;
        state.etags.pulls = None;
        return Ok(());
    }
    let compare = repo.mode == RepoMode::Watch
        && events
            .iter()
            .any(|event| matches!(event.kind, Kind::CommitsPushed));
    if api.reset_at().is_some() || (state.pulls_paused && !compare) {
        return Ok(());
    }
    let Some(token) = auth::api_token(auth_mode).await? else {
        if !state.pulls_without_token {
            outcomes.push("sync.pulls_without_token".into());
        }
        state.pulls_without_token = true;
        return Ok(());
    };
    state.pulls_without_token = false;
    let pulls = if state.pulls_paused {
        Ok(None)
    } else {
        pulls::check(api, repo, &token, state).await.map(Some)
    };
    if compare
        && api.reset_at().is_none()
        && !pulls.as_ref().is_err_and(|error| {
            matches!(
                error.code,
                "error.invalid_token"
                    | "error.api_redirect"
                    | "error.api_redirect_named"
                    | "error.api_redirect_temporary"
            )
        })
    {
        compare_events(api, remote, &token, events, outcomes).await;
    }
    match pulls {
        Ok(Some(pulls)) => {
            if pulls.truncated {
                outcomes.push("sync.pulls_truncated".into());
            }
            let at = Utc::now();
            events.extend(
                pulls
                    .changes
                    .into_iter()
                    .map(|change| RepoEvent::for_pull(repo, change, at)),
            );
        }
        Ok(None) => {}
        Err(error) => handle_pull_failure(state, outcomes, error)?,
    }
    Ok(())
}

fn handle_pull_failure(
    state: &mut RepoState,
    outcomes: &mut Vec<Message>,
    error: Message,
) -> Result<(), Message> {
    if !matches!(
        error.code,
        "error.invalid_token"
            | "error.api_forbidden"
            | "error.api_not_found"
            | "error.api_redirect_named"
    ) {
        return Err(error);
    }
    state.pulls_paused = true;
    outcomes.push(error);
    outcomes.push("sync.pulls_paused".into());
    Ok(())
}

#[tauri::command]
pub fn get_sync_activity(
    store: State<'_, ConfigStore>,
    sync: State<'_, SyncState>,
) -> BTreeMap<String, Activity> {
    sync.activity(&store.get())
}

#[tauri::command]
pub async fn sync_now(app: AppHandle, repo_id: Option<String>) -> Result<(), Message> {
    scheduler::run_now(&app, repo_id.as_deref()).await
}

pub async fn run_repo(app: &AppHandle, repo: &RepoConfig, manual: bool) -> Result<(), Message> {
    let operations = app.state::<RepoOperations>();
    let gate = operations.begin_sync()?;
    let config = app.state::<ConfigStore>();
    let store = app.state::<SyncState>();
    store.ensure_writable()?;
    if !repo.enabled || !config.get().repositories.contains(repo) {
        return Err("error.repo_busy".into());
    }
    let remote = Remote::parse(&repo.url)?;
    let api = app.state::<GitHub>();
    let mut state = store.get(repo);
    if manual {
        state.pulls_paused = false;
    }
    let baseline = !state.baseline_done;
    let watch = repo.mode == RepoMode::Watch;
    let mut events = Vec::new();
    let mut outcomes = Vec::new();
    let git_result = if let Err(error) = repo.validate_branches() {
        drop(gate);
        Err(error)
    } else if watch {
        drop(gate);
        async {
            let heads = selected_heads(repo, git::remote_heads(&remote, None).await?)?;
            let events = detect(repo, &state, &heads, Utc::now());
            Ok((heads, events, Vec::new(), None))
        }
        .await
    } else {
        let result = clone_cycle(app, repo, &state, &remote).await;
        drop(gate);
        result
    };
    let mut result = match git_result {
        Ok((heads, branch_events, git_outcomes, last_commit)) => {
            events = branch_events;
            outcomes = git_outcomes;
            let api_result = api_cycle(
                &api,
                repo,
                &remote,
                config.auth_mode(),
                &mut state,
                &mut events,
                &mut outcomes,
            )
            .await;
            let preview = last_commit.or_else(|| {
                events
                    .iter()
                    .flat_map(|event| event.commits_preview.iter())
                    .max_by_key(|commit| commit.at)
                    .cloned()
            });
            if let Some(preview) = preview {
                state.set_last_commit(preview);
            }
            state.update_heads(Utc::now(), heads, !events.is_empty());
            api_result
        }
        Err(error) => Err(api.explain_git_error(&remote, error).await),
    };
    let at = Utc::now();
    if result
        .as_ref()
        .is_err_and(|error| error.code == "error.rate_limit")
    {
        result = Ok(());
    }
    if let Err(error) = &result {
        if error.code == "error.repo_busy" {
            return result;
        }
        if error.code == "error.git_not_found" && state.report_unavailable(at) {
            events.push(RepoEvent::new(
                repo,
                Kind::RepoUnavailable,
                None,
                None,
                None,
                at,
            ));
        }
        state.failure(at, error);
    } else {
        state.mark_ok();
    }
    let limited = if repo.track_pull_requests && result.is_ok() {
        api.reset_at()
    } else {
        None
    };
    // Git and REST finished; do not publish data for a repository edited during the cycle.
    let _gate = operations.begin_sync()?;
    let configured = config.get();
    if !configured.repositories.contains(repo) {
        return Err("error.repo_busy".into());
    }
    state.schedule(at, configured.interval_seconds(repo.priority), limited);
    // Never advance a baseline past events that failed to reach durable history.
    if let Err(error) = app.state::<EventHistory>().record(&events) {
        log(app, repo, "error", error.clone(), None);
        let mut previous = store.get(repo);
        previous.failure(at, &error);
        previous.schedule(at, configured.interval_seconds(repo.priority), None);
        if let Err(save_error) = store.save(&repo.id, previous, &configured.repositories) {
            log(app, repo, "error", save_error, None);
        }
        repositories::changed(app, &repo.id);
        return Err(error);
    }
    if let Err(error) = store.save(&repo.id, state, &configured.repositories) {
        log(app, repo, "error", error.clone(), None);
        return Err(error);
    }
    app.state::<EventBatcher>()
        .submit(repo, configured.batch_window_seconds(), &events);
    for event in events {
        log(app, repo, "info", event.message(watch), Some(event));
    }
    for outcome in outcomes {
        let level = if outcome.code == "sync.updated" {
            "info"
        } else {
            "warning"
        };
        log(app, repo, level, outcome, None);
    }
    match &result {
        Ok(()) if baseline => log(app, repo, "info", "sync.baseline".into(), None),
        Err(error) => {
            let level = if matches!(
                error.code,
                git::REDIRECT
                    | git::REDIRECT_NAMED
                    | "error.api_redirect"
                    | "error.api_redirect_temporary"
            ) {
                "warning"
            } else {
                "error"
            };
            log(app, repo, level, error.clone(), None);
        }
        _ => {}
    }
    repositories::changed(app, &repo.id);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_temporary_pull_redirect_does_not_pause_pull_tracking() {
        let mut state = RepoState::default();
        let mut warnings = Vec::new();
        let error = handle_pull_failure(
            &mut state,
            &mut warnings,
            "error.api_redirect_temporary".into(),
        )
        .unwrap_err();
        assert_eq!(error.code, "error.api_redirect_temporary");
        assert!(!state.pulls_paused);
        assert!(warnings.is_empty());
    }

    #[test]
    fn watch_reports_sha_changes_without_details_and_enriches_only_changed_heads() {
        let config: crate::config::AppConfig =
            serde_json::from_str(include_str!("../../repos.example.json")).unwrap();
        let repo = &config.repositories[0];
        let at = Utc::now();
        let heads = Heads::from([
            ("main".into(), "b".repeat(40)),
            ("new".into(), "b".repeat(40)),
        ]);
        let mut state = RepoState::default();
        assert!(detect(repo, &state, &heads, at).is_empty());
        state.update_heads(at, Heads::from([("main".into(), "a".repeat(40))]), false);
        let mut events = detect(repo, &state, &heads, at);
        assert_eq!(events.len(), 2);
        let changed = &mut events[0];
        let fallback = changed.message(true);
        assert_eq!(fallback.code, "sync.watch_sha_changed");
        assert_eq!(fallback.params["old"], "aaaaaaaaaaaa");
        assert_eq!(fallback.params["new"], "bbbbbbbbbbbb");

        let comparison: Comparison = serde_json::from_value(serde_json::json!({
            "status": "ahead", "ahead_by": 7,
            "commits": [{"sha": "bcc", "commit": {"message":"Subject\n\nBody", "author": {"name":"Author"}}}]
        })).unwrap();
        comparison.enrich(changed);
        assert_eq!(changed.message(true).code, "sync.commits_pushed");
        assert_eq!(changed.count, Some(7));
        assert_eq!(changed.commits_preview[0].subject, "Subject");
        assert_eq!(changed.commits_preview[0].author, "Author");
        assert!(matches!(events[1].kind, Kind::BranchCreated));

        for status in [CompareStatus::Diverged, CompareStatus::Behind] {
            let mut changed = detect(repo, &state, &heads, at).remove(0);
            Comparison {
                status,
                ahead_by: 7,
                commits: Vec::new(),
            }
            .enrich(&mut changed);
            assert_eq!(changed.message(true).code, "sync.force_pushed");
        }
    }
}

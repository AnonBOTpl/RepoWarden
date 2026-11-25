use crate::{
    config::{ConfigStore, RepoConfig, RepoMode},
    events::EventHistory,
    git::{
        sync::{Checkout, CommitPreview},
        Remote,
    },
    i18n::Message,
    pulls::KnownPr,
    repo_paths,
    repositories::{self, RepoOperations},
    sync::{selected_heads, RepoEvent},
    sync_state::{RepoState, SyncState},
};
use serde::Serialize;
use std::collections::HashSet;
use tauri::{AppHandle, Manager};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepoDetails {
    repo_name: String,
    mode: RepoMode,
    commits: Vec<CommitPreview>,
    commits_warning: Option<Message>,
    pulls: Vec<Pull>,
    track_pull_requests: bool,
    pulls_baseline_done: bool,
    pulls_without_token: bool,
    pulls_paused: bool,
    events: Vec<RepoEvent>,
}

#[derive(Serialize)]
struct Pull {
    number: u64,
    #[serde(flatten)]
    data: KnownPr,
}

#[tauri::command]
pub async fn get_repo_details(app: AppHandle, repo_id: String) -> Result<RepoDetails, Message> {
    let operations = app.state::<RepoOperations>();
    let _gate = operations.begin_sync()?;
    let config = app.state::<ConfigStore>();
    let repo = config
        .get()
        .repositories
        .into_iter()
        .find(|repo| repo.id == repo_id)
        .ok_or("error.repo_missing")?;
    let state = app.state::<SyncState>().get(&repo);
    let repo_name = format!("{}/{}", repo.owner, repo.repo);
    let mut events = app.state::<EventHistory>().get(usize::MAX, Some(&repo.id));
    events.retain(|event| event.repo_name.eq_ignore_ascii_case(&repo_name));
    let (commits, commits_warning) = match repo.validate_branches() {
        Err(error) => (Vec::new(), Some(error)),
        Ok(()) => match repo.mode {
            RepoMode::Watch => (watch_previews(&events), None),
            RepoMode::Clone => match checkout_previews(&app, &repo, &state).await {
                Ok(commits) => (commits, None),
                Err(error) => (Vec::new(), Some(error)),
            },
        },
    };
    let mut pulls = Vec::new();
    if repo.track_pull_requests {
        pulls.extend(
            state
                .known_prs
                .into_iter()
                .map(|(number, data)| Pull { number, data }),
        );
        pulls.sort_by_key(|pull| std::cmp::Reverse((pull.data.updated_at, pull.number)));
    }
    Ok(RepoDetails {
        repo_name,
        mode: repo.mode,
        commits,
        commits_warning,
        pulls,
        track_pull_requests: repo.track_pull_requests,
        pulls_baseline_done: state.pulls_baseline_done,
        pulls_without_token: state.pulls_without_token,
        pulls_paused: state.pulls_paused,
        events,
    })
}

async fn checkout_previews(
    app: &AppHandle,
    repo: &RepoConfig,
    state: &RepoState,
) -> Result<Vec<CommitPreview>, Message> {
    if state.baseline_done && state.remote_heads.is_empty() {
        return Ok(Vec::new());
    }
    let remote = Remote::parse(&repo.url)?;
    let path = repo_paths::normalize(repo.local_path.as_deref().ok_or("error.sync_checkout")?)?;
    repositories::protected_path(app, &path)?;
    let checkout = Checkout::open(&path, &remote).await?;
    if state.baseline_done {
        checkout.recent_commits(&state.remote_heads).await
    } else {
        let heads = selected_heads(repo, checkout.tracking().await?)?;
        checkout.recent_commits(&heads).await
    }
}

fn watch_previews(events: &[RepoEvent]) -> Vec<CommitPreview> {
    let mut seen = HashSet::new();
    events
        .iter()
        .flat_map(|event| &event.commits_preview)
        .filter(|commit| seen.insert(&commit.sha))
        .take(5)
        .cloned()
        .collect()
}

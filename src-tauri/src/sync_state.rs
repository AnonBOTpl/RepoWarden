use crate::{
    config::{self, BranchesMode, RepoConfig},
    git::sync::{CommitPreview, Heads},
    i18n::Message,
    pulls::KnownPr,
};
use chrono::{DateTime, TimeDelta, Utc};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{self, BufReader},
    path::{Path, PathBuf},
    sync::Mutex,
};

const VERSION: u64 = 1;

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RepoState {
    pub baseline_done: bool,
    pub last_checked_at: Option<DateTime<Utc>>,
    next_check_at: Option<DateTime<Utc>>,
    scheduled_interval: Option<u32>,
    last_sync_status: Option<SyncStatus>,
    last_error: Option<StoredError>,
    consecutive_errors: u32,
    unchanged_streak: u32,
    pub remote_heads: Heads,
    pub pulls_baseline_done: bool,
    pub etags: Etags,
    pub pulls_cursor: Option<DateTime<Utc>>,
    pub known_prs: BTreeMap<u64, KnownPr>,
    pub pulls_without_token: bool,
    pub pulls_paused: bool,
    unavailable_reported: bool,
    #[serde(skip_serializing_if = "is_false")]
    git_move_confirmed: bool,
    last_activity_at: Option<DateTime<Utc>>,
    last_commit: Option<CommitPreview>,
    // A changed URL, checkout, or branch selection starts a fresh baseline.
    source: Option<Source>,
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Clone, Default, Deserialize, Serialize)]
pub struct Etags {
    pub pulls: Option<String>,
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct Source {
    url: String,
    local_path: Option<PathBuf>,
    branches_mode: BranchesMode,
    selected_branches: BTreeSet<String>,
}

impl From<&RepoConfig> for Source {
    fn from(repo: &RepoConfig) -> Self {
        Self {
            url: repo.url.to_ascii_lowercase(),
            local_path: repo.local_path.clone(),
            branches_mode: repo.branches_mode,
            selected_branches: if repo.branches_mode == BranchesMode::Selected {
                repo.selected_branches.iter().cloned().collect()
            } else {
                BTreeSet::new()
            },
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SyncStatus {
    Ok,
    Error,
    AuthRequired,
    NotFound,
    RateLimited,
    Paused,
}

impl SyncStatus {
    pub fn is_paused(self) -> bool {
        matches!(self, Self::AuthRequired | Self::NotFound | Self::Paused)
    }
}

#[derive(Clone, Deserialize, Serialize)]
pub struct StoredError {
    code: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    params: BTreeMap<String, serde_json::Value>,
}

impl RepoState {
    fn for_repo(repo: &RepoConfig) -> Self {
        Self {
            source: Some(repo.into()),
            ..Self::default()
        }
    }

    pub fn update_heads(&mut self, at: DateTime<Utc>, heads: Heads, activity: bool) {
        self.unchanged_streak = if self.baseline_done && !activity {
            self.unchanged_streak.saturating_add(1)
        } else {
            0
        };
        self.baseline_done = true;
        self.unavailable_reported = false;
        self.last_checked_at = Some(at);
        self.remote_heads = heads;
        if activity {
            self.record_activity(at);
        }
    }

    fn record_activity(&mut self, at: DateTime<Utc>) {
        self.last_activity_at = Some(at);
    }

    pub fn set_last_commit(&mut self, commit: CommitPreview) {
        self.last_commit = Some(commit);
    }

    pub fn has_last_commit(&self) -> bool {
        self.last_commit.is_some()
    }

    pub fn mark_ok(&mut self) {
        self.last_sync_status = Some(SyncStatus::Ok);
        self.last_error = None;
        self.consecutive_errors = 0;
        self.unavailable_reported = false;
        self.git_move_confirmed = false;
    }

    pub fn report_unavailable(&mut self, at: DateTime<Utc>) -> bool {
        if self.unavailable_reported || self.last_sync_status == Some(SyncStatus::NotFound) {
            return false;
        }
        self.unavailable_reported = true;
        self.record_activity(at);
        true
    }

    pub fn schedule(&mut self, at: DateTime<Utc>, interval_seconds: u32, reset_at: Option<u64>) {
        self.scheduled_interval = Some(interval_seconds);
        self.next_check_at = match self.last_sync_status {
            Some(status) if status.is_paused() => None,
            _ if self.consecutive_errors > 0 => {
                let minutes = (1_i64 << self.consecutive_errors.saturating_sub(1).min(6)).min(60);
                Some(at + TimeDelta::minutes(minutes))
            }
            _ => {
                let delay = adaptive_delay(interval_seconds, self.unchanged_streak, jitter());
                let next = at + delay;
                let reset = reset_at
                    .and_then(|seconds| DateTime::from_timestamp(seconds.try_into().ok()?, 0));
                if let Some(reset) = reset.filter(|reset| *reset > at) {
                    self.last_sync_status = Some(SyncStatus::RateLimited);
                    let stagger = TimeDelta::milliseconds(i64::from(jitter().unsigned_abs()) * 15);
                    Some(next.min(reset.checked_add_signed(stagger).unwrap_or(reset)))
                } else {
                    Some(next)
                }
            }
        };
    }

    fn scheduling(
        &self,
        repo: &RepoConfig,
        interval_seconds: u32,
    ) -> (Option<DateTime<Utc>>, Option<SyncStatus>, u32) {
        if self.last_sync_status == Some(SyncStatus::Paused)
            && self.last_error.as_ref().is_some_and(|error| {
                (matches!(
                    error.code.as_str(),
                    crate::git::REDIRECT | crate::git::REDIRECT_NAMED
                ) && !self.git_move_confirmed)
                    || (error.code == "error.repo_branches" && repo.validate_branches().is_ok())
            })
        {
            // Removing duplicate selections can repair a repo without changing its source set.
            return (None, None, 0);
        }
        let due =
            if self.consecutive_errors == 0 && self.scheduled_interval != Some(interval_seconds) {
                None
            } else {
                self.next_check_at
            };
        (due, self.last_sync_status, self.consecutive_errors)
    }

    pub fn failure(&mut self, at: DateTime<Utc>, error: &Message) {
        self.last_checked_at = Some(at);
        self.consecutive_errors = self.consecutive_errors.saturating_add(1);
        self.git_move_confirmed = error.code == crate::git::REDIRECT_NAMED;
        self.last_sync_status = match error.code {
            "error.git_auth" => Some(SyncStatus::AuthRequired),
            "error.git_not_found" => Some(SyncStatus::NotFound),
            crate::git::REDIRECT_NAMED | "error.repo_branches" => Some(SyncStatus::Paused),
            _ if self.consecutive_errors >= 3 => Some(SyncStatus::Error),
            _ => self.baseline_done.then_some(SyncStatus::Ok),
        };
        self.last_error = Some(StoredError {
            code: error.code.into(),
            params: error
                .params
                .iter()
                .map(|(key, value)| ((*key).into(), value.clone()))
                .collect(),
        });
        self.unchanged_streak = 0;
    }
}

fn jitter() -> i32 {
    (uuid::Uuid::new_v4().as_u128() % 2001) as i32 - 1000
}

fn adaptive_delay(seconds: u32, streak: u32, jitter: i32) -> TimeDelta {
    let (numerator, denominator) = match streak / 5 {
        0 => (1, 1),
        1 => (3, 2),
        2 => (9, 4),
        3 => (27, 8),
        _ => (4, 1),
    };
    let milliseconds =
        i64::from(seconds) * numerator * i64::from(10_000 + jitter) / denominator / 10;
    TimeDelta::milliseconds(milliseconds)
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StateFile {
    schema_version: u64,
    repos: BTreeMap<String, RepoState>,
}

impl Default for StateFile {
    fn default() -> Self {
        Self {
            schema_version: VERSION,
            repos: BTreeMap::new(),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Activity {
    last_activity_at: Option<DateTime<Utc>>,
    last_checked_at: Option<DateTime<Utc>>,
    next_check_at: Option<DateTime<Utc>>,
    pause_reason: Option<SyncStatus>,
    last_attempt_failed: bool,
    last_error: Option<StoredError>,
    last_commit: Option<CommitPreview>,
    pulls_without_token: bool,
    pulls_paused: bool,
}

pub struct SyncState {
    path: PathBuf,
    state: Mutex<StateFile>,
    warning: Option<Message>,
    writable: bool,
}

impl SyncState {
    pub fn open(directory: &Path) -> Self {
        let path = directory.join("state.json");
        let (state, warning, writable) = load(&path);
        Self {
            path,
            state: Mutex::new(state),
            warning,
            writable,
        }
    }

    pub fn warning(&self) -> Option<&Message> {
        self.warning.as_ref()
    }

    pub fn ensure_writable(&self) -> Result<(), Message> {
        if self.writable {
            Ok(())
        } else {
            Err(self
                .warning
                .clone()
                .unwrap_or_else(|| "error.state_save".into()))
        }
    }

    pub fn get(&self, repo: &RepoConfig) -> RepoState {
        self.state
            .lock()
            .unwrap()
            .repos
            .get(&repo.id)
            .filter(|state| state.source.as_ref() == Some(&repo.into()))
            .cloned()
            .unwrap_or_else(|| RepoState::for_repo(repo))
    }

    pub fn scheduling(
        &self,
        repo: &RepoConfig,
        interval_seconds: u32,
    ) -> (Option<DateTime<Utc>>, Option<SyncStatus>, u32) {
        self.state
            .lock()
            .unwrap()
            .repos
            .get(&repo.id)
            .filter(|state| state.source.as_ref() == Some(&repo.into()))
            .map(|state| state.scheduling(repo, interval_seconds))
            .unwrap_or_default()
    }

    pub fn save(
        &self,
        id: &str,
        state: RepoState,
        configured: &[RepoConfig],
    ) -> Result<(), Message> {
        self.ensure_writable()?;
        let mut current = self.state.lock().unwrap();
        let mut next = current.clone();
        next.repos
            .retain(|id, _| configured.iter().any(|repo| &repo.id == id));
        next.repos.insert(id.into(), state);
        config::persist(&self.path, &next).map_err(|_| "error.state_save")?;
        *current = next;
        Ok(())
    }

    pub fn activity(&self, config: &config::AppConfig) -> BTreeMap<String, Activity> {
        let current = self.state.lock().unwrap();
        config
            .repositories
            .iter()
            .filter_map(|repo| {
                let state = current.repos.get(&repo.id)?;
                (state.source.as_ref() == Some(&repo.into())).then(|| {
                    let (due, status, _) =
                        state.scheduling(repo, config.interval_seconds(repo.priority));
                    let pause_reason = status.filter(|status| repo.enabled && status.is_paused());
                    (
                        repo.id.clone(),
                        Activity {
                            last_activity_at: state.last_activity_at,
                            last_checked_at: state.last_checked_at,
                            next_check_at: if repo.enabled && pause_reason.is_none() {
                                due
                            } else {
                                None
                            },
                            pause_reason,
                            last_attempt_failed: state.last_error.is_some(),
                            last_error: state.last_error.clone(),
                            last_commit: state.last_commit.clone(),
                            pulls_without_token: repo.enabled
                                && repo.track_pull_requests
                                && state.pulls_without_token,
                            pulls_paused: repo.enabled
                                && repo.track_pull_requests
                                && state.pulls_paused,
                        },
                    )
                })
            })
            .collect()
    }
}

fn load(path: &Path) -> (StateFile, Option<Message>, bool) {
    let blocked = |code: &'static str| (StateFile::default(), Some(code.into()), false);
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return (StateFile::default(), None, true)
        }
        Err(_) => return blocked("error.state_unreadable"),
    };
    match serde_json::from_reader::<_, serde_json::Value>(BufReader::new(file)) {
        Ok(document) => {
            if document["schemaVersion"]
                .as_u64()
                .is_some_and(|version| version != VERSION)
            {
                return blocked("error.state_unsupported");
            }
            if let Ok(state) = serde_json::from_value::<StateFile>(document) {
                return (state, None, true);
            }
        }
        Err(error) if error.is_io() => return blocked("error.state_unreadable"),
        Err(_) => {}
    }
    match config::backup_corrupt(path, "state.json") {
        Ok(backup) => (
            StateFile::default(),
            Some(Message::with("error.state_recovered", "backup", backup)),
            true,
        ),
        Err(_) => blocked("error.state_backup"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn baseline_persists_failures_preserve_heads_and_scope_changes_reset_baseline() {
        let root = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
        let config: config::AppConfig =
            serde_json::from_slice(include_bytes!("../../repos.example.json")).unwrap();
        let mut repo = config.repositories[0].clone();
        let heads = Heads::from([("main".into(), "a".repeat(40))]);
        let store = SyncState::open(root.path());
        let mut state = store.get(&repo);
        assert!(!state.baseline_done);
        state.update_heads(Utc::now(), heads.clone(), false);
        state.failure(Utc::now(), &"error.git_auth".into());
        store.save(&repo.id, state, &config.repositories).unwrap();
        let state = SyncState::open(root.path()).get(&repo);
        assert!(state.baseline_done);
        assert_eq!(state.remote_heads, heads);
        assert!(matches!(
            state.last_sync_status,
            Some(SyncStatus::AuthRequired)
        ));
        assert_eq!(state.last_error.unwrap().code, "error.git_auth");
        repo.local_path = Some(root.path().join("different"));
        assert!(!store.get(&repo).baseline_done);
    }

    #[test]
    fn schedules_adaptive_intervals_and_jitter_with_a_fourfold_cap() {
        assert_eq!(adaptive_delay(60, 0, -1000), TimeDelta::seconds(54));
        assert_eq!(adaptive_delay(60, 4, 1000), TimeDelta::seconds(66));
        assert_eq!(adaptive_delay(60, 5, 0), TimeDelta::seconds(90));
        assert_eq!(adaptive_delay(60, 10, 0), TimeDelta::seconds(135));
        assert_eq!(adaptive_delay(60, 25, 1000), TimeDelta::seconds(264));
    }

    #[test]
    fn transient_errors_back_off_and_unavailable_episodes_are_reported_once() {
        let mut state = RepoState::default();
        let now = Utc::now();
        for (index, minutes) in [1, 2, 4, 8, 16, 32, 60, 60].into_iter().enumerate() {
            state.failure(now, &"error.git_network".into());
            state.schedule(now, 60, None);
            assert_eq!(
                state.last_sync_status,
                (index >= 2).then_some(SyncStatus::Error)
            );
            assert_eq!(state.next_check_at, Some(now + TimeDelta::minutes(minutes)));
        }
        let missing = "error.git_not_found".into();
        assert!(state.report_unavailable(now));
        state.failure(now, &missing);
        state.schedule(now, 60, None);
        assert_eq!(state.next_check_at, None);
        assert!(!state.report_unavailable(now));
        state.mark_ok();
        assert_eq!(state.consecutive_errors, 0);
        assert!(state.report_unavailable(now));
        state.failure(now, &missing);
        state.update_heads(now, Heads::new(), false);
        state.failure(now, &"error.api".into());
        assert!(state.report_unavailable(now));
    }

    #[test]
    fn only_confirmed_git_moves_pause_and_transient_redirects_back_off() {
        let now = Utc::now();
        for code in [
            crate::git::REDIRECT,
            "error.api_redirect_temporary",
            "error.api_redirect",
        ] {
            let mut state = RepoState::default();
            for minutes in [1, 2, 4] {
                state.failure(now, &code.into());
                state.schedule(now, 60, None);
                assert_eq!(state.next_check_at, Some(now + TimeDelta::minutes(minutes)));
                assert_ne!(state.last_sync_status, Some(SyncStatus::Paused));
            }
        }
        for code in [crate::git::REDIRECT_NAMED, "error.repo_branches"] {
            let mut state = RepoState::default();
            state.failure(now, &code.into());
            state.schedule(now, 60, None);
            assert_eq!(state.last_sync_status, Some(SyncStatus::Paused));
            assert_eq!(state.next_check_at, None);
        }
    }

    #[test]
    fn scheduler_retries_an_old_unconfirmed_move_and_a_repaired_legacy_selection() {
        let directory = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
        let mut config: config::AppConfig =
            serde_json::from_str(include_str!("../../repos.example.json")).unwrap();
        let repo = &mut config.repositories[0];
        repo.branches_mode = BranchesMode::Selected;
        repo.selected_branches = vec!["main".into(), "main".into()];
        let store = SyncState::open(directory.path());
        let at = Utc::now();
        let mut state = store.get(repo);
        state.failure(at, &"error.repo_branches".into());
        store
            .save(&repo.id, state, std::slice::from_ref(repo))
            .unwrap();
        assert_eq!(store.scheduling(repo, 60).1, Some(SyncStatus::Paused));
        repo.selected_branches.pop();
        assert_eq!(store.scheduling(repo, 60), (None, None, 0));

        let mut state = store.get(repo);
        state.failure(at, &crate::git::REDIRECT_NAMED.into());
        store
            .save(&repo.id, state.clone(), std::slice::from_ref(repo))
            .unwrap();
        assert_eq!(store.scheduling(repo, 60).1, Some(SyncStatus::Paused));
        state.git_move_confirmed = false;
        store
            .save(&repo.id, state, std::slice::from_ref(repo))
            .unwrap();
        assert_eq!(store.scheduling(repo, 60), (None, None, 0));
    }

    #[test]
    fn changed_interval_is_due_without_cancelling_error_backoff() {
        let root = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
        let config: config::AppConfig =
            serde_json::from_str(include_str!("../../repos.example.json")).unwrap();
        let repo = &config.repositories[0];
        let store = SyncState::open(root.path());
        let now = Utc::now();
        let mut state = store.get(repo);
        state.mark_ok();
        state.schedule(now, 300, None);
        store
            .save(&repo.id, state.clone(), &config.repositories)
            .unwrap();
        assert!(store.scheduling(repo, 300).0.is_some());
        assert!(store.scheduling(repo, 60).0.is_none());
        state.failure(now, &"error.git_network".into());
        state.schedule(now, 300, None);
        store.save(&repo.id, state, &config.repositories).unwrap();
        assert_eq!(
            store.scheduling(repo, 60).0,
            Some(now + TimeDelta::minutes(1))
        );
    }

    #[test]
    fn activity_reports_effective_schedule_backoff_pause_and_disabled_state() {
        let root = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
        let mut config: config::AppConfig =
            serde_json::from_str(include_str!("../../repos.example.json")).unwrap();
        let id = config.repositories[0].id.clone();
        let store = SyncState::open(root.path());
        let now = Utc::now();
        let mut state = store.get(&config.repositories[0]);
        state.update_heads(now, Heads::new(), false);
        state.mark_ok();
        let interval = config.interval_seconds(config.repositories[0].priority);
        state.schedule(now, interval, None);
        store
            .save(&id, state.clone(), &config.repositories)
            .unwrap();
        let activity = store.activity(&config);
        assert_eq!(activity[&id].last_checked_at, Some(now));
        assert_eq!(activity[&id].next_check_at, state.next_check_at);
        assert!(activity[&id].pause_reason.is_none());

        state.schedule(now, interval + 60, None);
        store
            .save(&id, state.clone(), &config.repositories)
            .unwrap();
        assert!(store.activity(&config)[&id].next_check_at.is_none());

        state.failure(now, &"error.git_network".into());
        state.schedule(now, interval + 60, None);
        store
            .save(&id, state.clone(), &config.repositories)
            .unwrap();
        let activity = store.activity(&config);
        assert!(activity[&id].last_attempt_failed);
        assert_eq!(
            activity[&id].next_check_at,
            Some(now + TimeDelta::minutes(1))
        );

        state.failure(now, &"error.git_auth".into());
        state.schedule(now, interval, None);
        store.save(&id, state, &config.repositories).unwrap();
        assert_eq!(
            store.activity(&config)[&id].pause_reason,
            Some(SyncStatus::AuthRequired)
        );
        config.repositories[0].enabled = false;
        let activity = store.activity(&config);
        assert!(activity[&id].pause_reason.is_none());
        assert!(activity[&id].next_check_at.is_none());
        assert_eq!(activity[&id].last_checked_at, Some(now));
    }

    #[test]
    fn damaged_state_is_preserved_and_newer_schema_blocks_writes() {
        let root = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
        let path = root.path().join("state.json");
        std::fs::write(&path, b"broken").unwrap();
        let store = SyncState::open(root.path());
        let warning = store.warning().unwrap();
        assert_eq!(warning.code, "error.state_recovered");
        let backup = warning.params["backup"].as_str().unwrap();
        assert_eq!(std::fs::read(root.path().join(backup)).unwrap(), b"broken");
        assert!(store.ensure_writable().is_ok());
        std::fs::write(&path, br#"{"schemaVersion":2}"#).unwrap();
        let store = SyncState::open(root.path());
        assert_eq!(
            store.ensure_writable().unwrap_err().code,
            "error.state_unsupported"
        );
        assert_eq!(std::fs::read(&path).unwrap(), br#"{"schemaVersion":2}"#);
    }
}

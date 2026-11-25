use crate::{
    config::{self, BranchesMode, RepoConfig},
    git::sync::Heads,
    i18n::Message,
};
use chrono::{DateTime, Utc};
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
    last_sync_status: Option<SyncStatus>,
    last_error: Option<StoredError>,
    consecutive_errors: u32,
    unchanged_streak: u32,
    pub remote_heads: Heads,
    etags: BTreeMap<String, String>,
    pulls_cursor: Option<DateTime<Utc>>,
    known_prs: BTreeMap<String, serde_json::Value>,
    last_activity_at: Option<DateTime<Utc>>,
    // A changed URL, checkout, or branch selection starts a fresh baseline.
    source: Option<Source>,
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

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum SyncStatus {
    Ok,
    Error,
    AuthRequired,
    NotFound,
    RateLimited,
    Paused,
}

#[derive(Clone, Deserialize, Serialize)]
struct StoredError {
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

    pub fn success(&mut self, at: DateTime<Utc>, heads: Heads, activity: bool) {
        self.unchanged_streak = if self.baseline_done && !activity {
            self.unchanged_streak.saturating_add(1)
        } else {
            0
        };
        self.baseline_done = true;
        self.last_checked_at = Some(at);
        self.last_sync_status = Some(SyncStatus::Ok);
        self.last_error = None;
        self.consecutive_errors = 0;
        self.remote_heads = heads;
        if activity {
            self.last_activity_at = Some(at);
        }
    }

    pub fn failure(&mut self, at: DateTime<Utc>, error: &Message) {
        self.last_checked_at = Some(at);
        self.last_sync_status = Some(match error.code {
            "error.git_auth" => SyncStatus::AuthRequired,
            "error.git_not_found" => SyncStatus::NotFound,
            _ => SyncStatus::Error,
        });
        self.last_error = Some(StoredError {
            code: error.code.into(),
            params: error
                .params
                .iter()
                .map(|(key, value)| ((*key).into(), value.clone()))
                .collect(),
        });
        self.consecutive_errors = self.consecutive_errors.saturating_add(1);
        self.unchanged_streak = 0;
    }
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

    pub fn activity(&self, configured: &[RepoConfig]) -> BTreeMap<String, Activity> {
        let current = self.state.lock().unwrap();
        configured
            .iter()
            .filter_map(|repo| {
                let state = current.repos.get(&repo.id)?;
                (state.source.as_ref() == Some(&repo.into())).then(|| {
                    (
                        repo.id.clone(),
                        Activity {
                            last_activity_at: state.last_activity_at,
                            last_checked_at: state.last_checked_at,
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
        state.success(Utc::now(), heads.clone(), false);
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

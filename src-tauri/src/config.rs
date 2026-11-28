use crate::i18n::{Message, AUTO};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{self, BufReader, Write},
    path::{Path, PathBuf},
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};

fn default_language() -> String {
    AUTO.to_owned()
}

const SCHEMA_VERSION: u64 = 1;
const SAVE_ERROR: &str = "error.config_save";

#[derive(Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum CloseBehavior {
    #[default]
    Ask,
    Tray,
    Exit,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CloseAction {
    Tray,
    Exit,
}

impl From<CloseAction> for CloseBehavior {
    fn from(action: CloseAction) -> Self {
        match action {
            CloseAction::Tray => Self::Tray,
            CloseAction::Exit => Self::Exit,
        }
    }
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AuthMode {
    Auto,
    Manual,
}

#[derive(Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum RepoMode {
    #[default]
    Clone,
    Watch,
}

#[derive(Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum UpdateMode {
    #[default]
    FfSafe,
    FetchOnly,
}

#[derive(Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum BranchesMode {
    Selected,
    #[default]
    All,
}

#[derive(Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Priority {
    High,
    #[default]
    Normal,
    Low,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Intervals {
    high: u32,
    normal: u32,
    low: u32,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Notifications {
    batch_window_seconds: u32,
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RepoNotify {
    pub commits: bool,
    pub pull_requests: bool,
    pub force_push: bool,
    pub branches: bool,
    #[serde(default)]
    pub pr_pushed: bool,
}

impl Default for RepoNotify {
    fn default() -> Self {
        Self {
            commits: true,
            pull_requests: true,
            force_push: true,
            branches: false,
            pr_pushed: false,
        }
    }
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RepoConfig {
    pub id: String,
    pub owner: String,
    pub repo: String,
    pub url: String,
    pub mode: RepoMode,
    pub local_path: Option<PathBuf>,
    pub partial_clone: bool,
    pub managed_by_app: bool,
    pub branches_mode: BranchesMode,
    pub selected_branches: Vec<String>,
    pub update_mode: UpdateMode,
    pub priority: Priority,
    pub track_pull_requests: bool,
    pub notify: RepoNotify,
    pub muted: bool,
    pub enabled: bool,
}

impl RepoConfig {
    pub fn validate_branches(&self) -> Result<(), Message> {
        if self.branches_mode == BranchesMode::Selected {
            let mut unique = HashSet::new();
            if self.selected_branches.is_empty()
                || self.selected_branches.iter().any(|branch| {
                    branch.starts_with('-')
                        || !crate::git::sync::valid_ref_tail(branch)
                        || !unique.insert(branch)
                })
            {
                return Err("error.repo_branches".into());
            }
        }
        Ok(())
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AppConfig {
    schema_version: u64,
    #[serde(default = "default_language")]
    pub language: String,
    pub close_behavior: CloseBehavior,
    auth_mode: AuthMode,
    pub autostart: bool,
    pub max_concurrency: u8,
    intervals: Intervals,
    default_mode: RepoMode,
    pub default_update_mode: UpdateMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_clone_dir: Option<PathBuf>,
    notifications: Notifications,
    pub repositories: Vec<RepoConfig>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            language: default_language(),
            close_behavior: CloseBehavior::Ask,
            auth_mode: AuthMode::Auto,
            autostart: false,
            max_concurrency: 3,
            intervals: Intervals {
                high: 300,
                normal: 1800,
                low: 21600,
            },
            default_mode: RepoMode::Clone,
            default_update_mode: UpdateMode::FfSafe,
            default_clone_dir: None,
            notifications: Notifications {
                batch_window_seconds: 20,
            },
            repositories: Vec::new(),
        }
    }
}

impl AppConfig {
    pub fn batch_window_seconds(&self) -> u32 {
        self.notifications.batch_window_seconds
    }

    pub fn interval_seconds(&self, priority: Priority) -> u32 {
        match priority {
            Priority::High => self.intervals.high,
            Priority::Normal => self.intervals.normal,
            Priority::Low => self.intervals.low,
        }
    }

    pub fn validate(&self) -> Result<(), Message> {
        if self.schema_version != SCHEMA_VERSION {
            return Err("error.config_schema".into());
        }
        if !(1..=6).contains(&self.max_concurrency) {
            return Err("error.config_concurrency".into());
        }
        if [
            self.intervals.high,
            self.intervals.normal,
            self.intervals.low,
        ]
        .iter()
        .any(|&seconds| seconds < 60)
        {
            return Err("error.config_intervals".into());
        }
        if self.notifications.batch_window_seconds > 600 {
            return Err("error.config_notifications".into());
        }
        if self
            .default_clone_dir
            .as_ref()
            .is_some_and(|path| !path.is_absolute())
        {
            return Err("error.repo_path_invalid".into());
        }
        let mut ids = HashSet::new();
        for repo in &self.repositories {
            if !valid_repo_id(&repo.id) || !ids.insert(&repo.id) {
                return Err("error.repo_id".into());
            }
            let slug = format!("{}/{}", repo.owner, repo.repo);
            let https = format!("https://github.com/{slug}");
            if !crate::git::Remote::valid_name(&repo.owner)
                || !crate::git::Remote::valid_name(&repo.repo)
                || !(repo.url.eq_ignore_ascii_case(&https)
                    || repo.url.eq_ignore_ascii_case(&format!("{https}.git"))
                    || repo
                        .url
                        .eq_ignore_ascii_case(&format!("git@github.com:{slug}.git")))
            {
                return Err("error.config_repo_url".into());
            }
            // Preserve legacy branch selections so they can be repaired per repository.
            match (repo.mode, &repo.local_path) {
                (RepoMode::Clone, Some(path)) if !path.as_os_str().is_empty() => {}
                (RepoMode::Watch, None) if !repo.managed_by_app => {}
                _ => return Err("error.config_repo_path".into()),
            }
        }
        Ok(())
    }
}

pub fn valid_repo_id(id: &str) -> bool {
    uuid::Uuid::parse_str(id).is_ok_and(|parsed| {
        parsed.get_version_num() == 4
            && parsed.get_variant() == uuid::Variant::RFC4122
            && parsed.to_string() == id
    })
}

pub struct ConfigStore {
    path: PathBuf,
    config: Mutex<AppConfig>,
    warning: Option<Message>,
    writable: bool,
}

impl ConfigStore {
    pub fn open(directory: PathBuf) -> Self {
        let path = directory.join("config.json");
        let (config, warning, writable) = load(&path);
        Self {
            path,
            config: Mutex::new(config),
            warning,
            writable,
        }
    }

    pub fn warning(&self) -> Option<&Message> {
        self.warning.as_ref()
    }

    pub fn get(&self) -> AppConfig {
        self.config.lock().unwrap().clone()
    }

    pub fn language(&self) -> String {
        self.config.lock().unwrap().language.clone()
    }

    pub fn default_clone_dir(&self) -> Option<PathBuf> {
        self.config.lock().unwrap().default_clone_dir.clone()
    }

    pub fn auth_mode(&self) -> AuthMode {
        self.config.lock().unwrap().auth_mode
    }

    pub fn close_behavior(&self) -> CloseBehavior {
        self.config.lock().unwrap().close_behavior
    }

    pub fn ensure_writable(&self) -> Result<(), Message> {
        if self.writable {
            Ok(())
        } else {
            Err("error.config_blocked".into())
        }
    }

    pub fn update(&self, change: impl FnOnce(&mut AppConfig)) -> Result<(), Message> {
        self.ensure_writable()?;
        let mut current = self.config.lock().unwrap();
        let mut next = current.clone();
        change(&mut next);
        next.validate()?;
        persist(&self.path, &next).map_err(|_| SAVE_ERROR)?;
        *current = next;
        Ok(())
    }
}

fn load(path: &Path) -> (AppConfig, Option<Message>, bool) {
    let blocked = |message: &'static str| (AppConfig::default(), Some(message.into()), false);
    let unreadable = "error.config_unreadable";
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return (AppConfig::default(), None, true);
        }
        Err(_) => return blocked(unreadable),
    };
    // Odczyt kończy się przed próbą zmiany nazwy pliku w Windows.
    match serde_json::from_reader::<_, serde_json::Value>(BufReader::new(file)) {
        Ok(document) => {
            if document["schemaVersion"]
                .as_u64()
                .is_some_and(|version| version != SCHEMA_VERSION)
            {
                return blocked("error.config_unsupported");
            }
            if let Ok(config) = serde_json::from_value::<AppConfig>(document) {
                if config.validate().is_ok() {
                    return (config, None, true);
                }
            }
        }
        Err(error) if error.is_io() => return blocked(unreadable),
        Err(_) => {}
    }

    match backup_corrupt(path, "config.json") {
        Ok(backup) => (
            AppConfig::default(),
            Some(Message::with("error.config_recovered", "backup", backup)),
            true,
        ),
        Err(_) => blocked("error.config_backup"),
    }
}

pub fn backup_corrupt(path: &Path, name: &str) -> io::Result<String> {
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let backup = format!("{name}.corrupt-{timestamp}");
    fs::rename(path, path.with_file_name(&backup))?;
    Ok(backup)
}

pub fn persist(path: &Path, data: &impl Serialize) -> io::Result<()> {
    let directory = path.parent().expect("JSON file has a parent directory");
    fs::create_dir_all(directory)?;
    let mut temp = tempfile::Builder::new()
        .prefix(".repowarden-json-")
        .tempfile_in(directory)?;
    serde_json::to_writer_pretty(temp.as_file_mut(), data)?;
    temp.write_all(b"\n")?;
    temp.as_file().sync_all()?;
    temp.persist(path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sandbox() -> tempfile::TempDir {
        tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap()
    }

    #[test]
    fn defaults_and_atomic_replacement_survive_restart() {
        let directory = sandbox();
        let store = ConfigStore::open(directory.path().into());
        assert_eq!(store.close_behavior(), CloseBehavior::Ask);
        assert!(store.warning().is_none());
        for close in [CloseBehavior::Tray, CloseBehavior::Exit] {
            store
                .update(|config| config.close_behavior = close)
                .unwrap();
            assert_eq!(
                ConfigStore::open(directory.path().into()).close_behavior(),
                close
            );
        }
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);
    }

    #[test]
    fn legacy_config_defaults_to_auto_and_saves_language_without_migration() {
        let directory = sandbox();
        let path = directory.path().join("config.json");
        let mut legacy = serde_json::to_value(AppConfig::default()).unwrap();
        legacy.as_object_mut().unwrap().remove("language");
        fs::write(&path, legacy.to_string()).unwrap();
        let store = ConfigStore::open(directory.path().into());
        assert!(store.warning().is_none());
        assert_eq!(store.get().language, AUTO);
        store
            .update(|config| config.language = "pl".into())
            .unwrap();
        let saved = ConfigStore::open(directory.path().into()).get();
        assert_eq!(saved.language, "pl");
        assert_eq!(saved.schema_version, 1);
    }

    #[test]
    fn sample_config_preserves_repo_fields() {
        let directory = sandbox();
        let path = directory.path().join("config.json");
        let sample = include_bytes!("../../repos.example.json");
        fs::write(&path, sample).unwrap();
        let store = ConfigStore::open(directory.path().into());
        assert!(store.warning().is_none());
        store
            .update(|config| config.close_behavior = CloseBehavior::Tray)
            .unwrap();
        let mut expected: serde_json::Value = serde_json::from_slice(sample).unwrap();
        expected["closeBehavior"] = "tray".into();
        let saved: serde_json::Value = serde_json::from_reader(File::open(path).unwrap()).unwrap();
        assert_eq!(saved, expected);
    }

    #[test]
    fn default_clone_dir_roundtrips_without_changing_repo_paths_or_schema() {
        let directory = sandbox();
        let input = include_bytes!("../../repos.example.json");
        let path = directory.path().join("config.json");
        fs::write(&path, input).unwrap();
        let store = ConfigStore::open(directory.path().into());
        assert!(store.default_clone_dir().is_none());
        let base = directory.path().join("clones");
        store
            .update(|config| config.default_clone_dir = Some(base.clone()))
            .unwrap();
        let reopened = ConfigStore::open(directory.path().into());
        assert_eq!(reopened.default_clone_dir(), Some(base.clone()));
        assert!(!base.exists());
        assert!(reopened
            .update(|config| config.default_clone_dir = Some("relative".into()))
            .is_err());
        assert_eq!(reopened.default_clone_dir(), Some(base));
        reopened
            .update(|config| config.default_clone_dir = None)
            .unwrap();
        let saved: serde_json::Value = serde_json::from_reader(File::open(path).unwrap()).unwrap();
        assert_eq!(
            saved,
            serde_json::from_slice::<serde_json::Value>(input).unwrap()
        );
    }

    #[test]
    fn rejects_duplicate_and_noncanonical_repository_ids() {
        let mut config: AppConfig =
            serde_json::from_slice(include_bytes!("../../repos.example.json")).unwrap();
        config.repositories.push(config.repositories[0].clone());
        assert_eq!(config.validate().unwrap_err().code, "error.repo_id");
        config.repositories.pop();
        config.repositories[0].id = "DEADBEEF-1111-4111-8111-111111111111".into();
        assert_eq!(config.validate().unwrap_err().code, "error.repo_id");
    }

    #[test]
    fn legacy_branches_do_not_prevent_opening_or_saving_the_config() {
        let dir = sandbox();
        let path = dir.path().join("config.json");
        let mut config: AppConfig =
            serde_json::from_slice(include_bytes!("../../repos.example.json")).unwrap();
        config.repositories[0].branches_mode = BranchesMode::Selected;
        config.repositories[0].selected_branches = vec!["feature:old".into()];
        fs::write(&path, serde_json::to_vec(&config).unwrap()).unwrap();
        let store = ConfigStore::open(dir.path().into());
        assert!(store.warning().is_none());
        store
            .update(|config| config.close_behavior = CloseBehavior::Tray)
            .unwrap();
        let saved = ConfigStore::open(dir.path().into()).get();
        assert_eq!(saved.close_behavior, CloseBehavior::Tray);
        assert_eq!(saved.repositories.len(), config.repositories.len());
        assert_eq!(saved.repositories[0].selected_branches, ["feature:old"]);
        assert_eq!(
            saved.repositories[0].validate_branches().unwrap_err().code,
            "error.repo_branches"
        );
        assert!(saved.repositories[1].validate_branches().is_ok());
    }

    #[test]
    fn damaged_file_is_preserved_and_reported() {
        for damages in [b"{ not json".as_slice(), b"{\"schemaVersion\":1}"] {
            let directory = sandbox();
            let path = directory.path().join("config.json");
            fs::write(&path, damages).unwrap();
            let store = ConfigStore::open(directory.path().into());
            assert_eq!(store.close_behavior(), CloseBehavior::Ask);
            assert!(store.warning().unwrap().params["backup"]
                .as_str()
                .unwrap()
                .starts_with("config.json.corrupt-"));
            assert!(!path.exists());
            let backup = fs::read_dir(directory.path())
                .unwrap()
                .next()
                .unwrap()
                .unwrap();
            assert_eq!(fs::read(backup.path()).unwrap(), damages);
            store
                .update(|config| config.close_behavior = CloseBehavior::Exit)
                .unwrap();
            assert_eq!(fs::read(backup.path()).unwrap(), damages);
        }
    }

    #[test]
    fn newer_schema_is_not_overwritten() {
        let directory = sandbox();
        let path = directory.path().join("config.json");
        let newer = br#"{"schemaVersion":2}"#;
        fs::write(&path, newer).unwrap();
        let store = ConfigStore::open(directory.path().into());
        assert!(store.warning().is_some());
        assert!(store
            .update(|config| config.close_behavior = CloseBehavior::Tray)
            .is_err());
        assert_eq!(fs::read(path).unwrap(), newer);
    }

    #[test]
    fn failed_save_does_not_change_in_memory_config() {
        let directory = sandbox();
        let path = directory.path().join("config.json");
        let store = ConfigStore::open(directory.path().into());
        fs::create_dir(path).unwrap();
        assert!(store
            .update(|config| config.close_behavior = CloseBehavior::Exit)
            .is_err());
        assert_eq!(store.close_behavior(), CloseBehavior::Ask);
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);
    }
}

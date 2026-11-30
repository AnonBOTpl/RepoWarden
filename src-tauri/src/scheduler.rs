use crate::{
    auth::GitHub,
    config::{AppConfig, ConfigStore, Priority, RepoConfig},
    i18n::Message,
    sync,
    sync_state::{SyncState, SyncStatus},
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::Mutex,
    time::Duration,
};
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::{
    sync::{mpsc, oneshot},
    task::{Id, JoinError, JoinSet},
    time::{self, Instant, MissedTickBehavior},
};

const TICK: Duration = Duration::from_secs(15);
const PROBE_INTERVAL: Duration = Duration::from_secs(30);
const ERROR_THRESHOLD: u32 = 3;
const FAILED: &str = "error.sync_failed";
const BUSY: &str = "error.repo_busy";

type Outcome = Result<(), Message>;
type Reply = oneshot::Sender<Outcome>;

#[derive(Clone, Copy, Serialize)]
struct SyncProgress {
    done: usize,
    total: usize,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum GlobalSyncStatus {
    #[default]
    Idle,
    Syncing,
    Error,
    Offline,
    RateLimited {
        #[serde(rename = "resetAt")]
        reset_at: u64,
    },
}

pub struct Scheduler {
    requests: mpsc::UnboundedSender<Vec<Job>>,
    inbox: Mutex<Option<mpsc::UnboundedReceiver<Vec<Job>>>>,
    status: Mutex<GlobalSyncStatus>,
    syncing: Mutex<Vec<String>>,
}

impl Default for Scheduler {
    fn default() -> Self {
        let (requests, inbox) = mpsc::unbounded_channel();
        Self {
            requests,
            inbox: Mutex::new(Some(inbox)),
            status: Mutex::default(),
            syncing: Mutex::default(),
        }
    }
}

#[tauri::command]
pub fn get_sync_status(scheduler: State<'_, Scheduler>) -> GlobalSyncStatus {
    *scheduler.status.lock().unwrap()
}

#[tauri::command]
pub fn get_syncing_repos(scheduler: State<'_, Scheduler>) -> Vec<String> {
    scheduler.syncing.lock().unwrap().clone()
}

pub fn start(app: AppHandle) {
    let inbox = app.state::<Scheduler>().inbox.lock().unwrap().take();
    if let Some(inbox) = inbox {
        tauri::async_runtime::spawn(drive(app, inbox));
    }
}

pub async fn run_now(app: &AppHandle, id: Option<&str>) -> Result<(), Message> {
    let config = app.state::<ConfigStore>();
    config.ensure_writable()?;
    app.state::<SyncState>().ensure_writable()?;
    let mut repos = config.get().repositories;
    if let Some(id) = id {
        let repo = find_enabled(&repos, id)?;
        repos = vec![repo.clone()];
    } else {
        repos.retain(|repo| repo.enabled);
        repos.sort_by_key(|repo| priority(repo.priority));
    }
    if repos.is_empty() {
        return Err("error.sync_no_repos".into());
    }

    let (jobs, replies): (Vec<_>, Vec<_>) = repos
        .into_iter()
        .map(|repo| {
            let (send, recv) = oneshot::channel();
            (
                Job {
                    id: repo.id,
                    waiters: vec![send],
                },
                recv,
            )
        })
        .unzip();
    let total = jobs.len();
    let _ = app.emit("app://sync-progress", SyncProgress { done: 0, total });
    app.state::<Scheduler>()
        .requests
        .send(jobs)
        .map_err(|_| FAILED)?;

    let single = replies.len() == 1;
    let mut outcome = Ok(());
    for (index, reply) in replies.into_iter().enumerate() {
        if let Err(error) = reply.await.unwrap_or_else(|_| Err(FAILED.into())) {
            outcome = Err(if single { error } else { FAILED.into() });
        }
        let _ = app.emit(
            "app://sync-progress",
            SyncProgress {
                done: index + 1,
                total,
            },
        );
    }
    outcome
}

fn find_enabled<'a>(repos: &'a [RepoConfig], id: &str) -> Result<&'a RepoConfig, Message> {
    let repo = repos
        .iter()
        .find(|repo| repo.id == id)
        .ok_or("error.repo_missing")?;
    if !repo.enabled {
        return Err("error.sync_ineligible".into());
    }
    Ok(repo)
}

fn priority(priority: Priority) -> u8 {
    match priority {
        Priority::High => 0,
        Priority::Normal => 1,
        Priority::Low => 2,
    }
}

fn due_order(
    repo: &RepoConfig,
    next_check_at: Option<DateTime<Utc>>,
    last_sync_status: Option<SyncStatus>,
    now: DateTime<Utc>,
) -> Option<(u8, Option<DateTime<Utc>>)> {
    if !repo.enabled
        || last_sync_status.is_some_and(SyncStatus::is_paused)
        || next_check_at.is_some_and(|at| at > now)
    {
        return None;
    }
    // No timestamp means that this source has never been checked.
    Some((priority(repo.priority), next_check_at))
}

#[derive(Default)]
struct Network {
    failures: u32,
    probe_at: Option<Instant>,
}

impl Network {
    fn observe(&mut self, outcome: &Outcome, now: Instant) {
        if self.probe_at.is_some() {
            return;
        }
        match outcome {
            Err(error) if error.code == BUSY => return,
            Err(error) if matches!(error.code, "error.git_network" | "error.network") => {
                self.failures += 1;
            }
            _ => self.failures = 0,
        }
        if self.failures >= ERROR_THRESHOLD {
            self.probe_at = Some(now + PROBE_INTERVAL);
        }
    }

    fn probed(&mut self, connected: bool, now: Instant) {
        if connected {
            *self = Self::default();
        } else {
            self.probe_at = Some(now + PROBE_INTERVAL);
        }
    }
}

struct Job {
    id: String,
    waiters: Vec<Reply>,
}

impl Job {
    fn finish(self, outcome: Outcome) {
        for waiter in self.waiters {
            let _ = waiter.send(outcome.clone());
        }
    }
}

#[derive(Default)]
struct Queue {
    manual: VecDeque<Job>,
    running: HashMap<Id, Job>,
    tasks: JoinSet<Outcome>,
    // Do not retry automatic work within a tick if it could not persist a new due date.
    attempted: HashSet<String>,
    network: Network,
}

impl Queue {
    fn enqueue(&mut self, jobs: Vec<Job>) {
        for mut job in jobs {
            if let Some(existing) = self
                .running
                .values_mut()
                .chain(&mut self.manual)
                .find(|existing| existing.id == job.id)
            {
                existing.waiters.append(&mut job.waiters);
            } else {
                self.manual.push_back(job);
            }
        }
    }

    fn launch(&mut self, app: &AppHandle, repo: RepoConfig, job: Job) {
        let app = app.clone();
        let manual = !job.waiters.is_empty();
        let task = self
            .tasks
            .spawn(async move { sync::run_repo(&app, &repo, manual).await });
        self.running.insert(task.id(), job);
    }

    fn fill(&mut self, app: &AppHandle, config: &AppConfig, state: &SyncState) {
        if self.network.probe_at.is_some() {
            return;
        }
        let limit = usize::from(config.max_concurrency);

        // Manual jobs bypass the due date and a repository pause, but use the same slots.
        while self.running.len() < limit {
            let Some(job) = self.manual.pop_front() else {
                break;
            };
            match find_enabled(&config.repositories, &job.id) {
                Ok(repo) => self.launch(app, repo.clone(), job),
                Err(error) => job.finish(Err(error)),
            }
        }

        let slots = limit.saturating_sub(self.running.len());
        if slots == 0 {
            return;
        }
        let now = Utc::now();
        let mut due: Vec<_> = config
            .repositories
            .iter()
            .filter(|repo| {
                repo.enabled
                    && !self.attempted.contains(&repo.id)
                    && !self.running.values().any(|job| job.id == repo.id)
            })
            .filter_map(|repo| {
                let (due_at, status, _) =
                    state.scheduling(repo, config.interval_seconds(repo.priority));
                due_order(repo, due_at, status, now).map(|order| (order, repo))
            })
            .collect();
        due.sort_by_key(|(order, _)| *order);
        for (_, repo) in due.into_iter().take(slots) {
            // run_repo keeps the Git phase available and the API wrapper enforces the limit.
            self.launch(
                app,
                repo.clone(),
                Job {
                    id: repo.id.clone(),
                    waiters: Vec::new(),
                },
            );
        }
    }

    fn drain_completed(&mut self) {
        while let Some(result) = self.tasks.try_join_next_with_id() {
            self.completed(result);
        }
    }

    fn completed(&mut self, result: Result<(Id, Outcome), JoinError>) {
        let (id, outcome) = match result {
            Ok(result) => result,
            Err(error) => (error.id(), Err(FAILED.into())),
        };
        let job = self.running.remove(&id).expect("missing scheduler job");
        self.attempted.insert(job.id.clone());
        self.network.observe(&outcome, Instant::now());
        job.finish(outcome);
    }
}

fn global_status(
    offline: bool,
    reset_at: Option<u64>,
    syncing: bool,
    has_error: impl FnOnce() -> bool,
) -> GlobalSyncStatus {
    if offline {
        GlobalSyncStatus::Offline
    } else if let Some(reset_at) = reset_at {
        GlobalSyncStatus::RateLimited { reset_at }
    } else if syncing {
        GlobalSyncStatus::Syncing
    } else if has_error() {
        GlobalSyncStatus::Error
    } else {
        GlobalSyncStatus::Idle
    }
}

async fn drive(app: AppHandle, mut inbox: mpsc::UnboundedReceiver<Vec<Job>>) {
    let scheduler = app.state::<Scheduler>();
    let config = app.state::<ConfigStore>();
    let state = app.state::<SyncState>();
    let github = app.state::<GitHub>();
    let mut ticks = time::interval(TICK);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Skip);
    // Consume the immediate first tick: the first pass already schedules due repositories.
    ticks.tick().await;
    let mut queue = Queue::default();

    loop {
        // Process all ready outcomes before granting slots to new jobs.
        queue.drain_completed();
        let configured = config.get();
        let writable = config.ensure_writable().is_ok() && state.ensure_writable().is_ok();
        if writable {
            queue.fill(&app, &configured, &state);
        }
        let probe_at = queue.network.probe_at;
        let status = global_status(
            probe_at.is_some(),
            github.reset_at(),
            !queue.running.is_empty(),
            || {
                !writable
                    || configured.repositories.iter().any(|repo| {
                        repo.enabled
                            && state
                                .scheduling(repo, configured.interval_seconds(repo.priority))
                                .2
                                >= ERROR_THRESHOLD
                    })
            },
        );
        let changed = {
            let mut previous = scheduler.status.lock().unwrap();
            let changed = *previous != status;
            *previous = status;
            changed
        };
        if changed {
            let _ = app.emit("app://sync-status", status);
        }
        let syncing = {
            let mut ids: Vec<String> = queue.running.values().map(|job| job.id.clone()).collect();
            ids.sort_unstable();
            ids.dedup();
            ids
        };
        {
            let mut current = scheduler.syncing.lock().unwrap();
            if *current != syncing {
                *current = syncing;
                let _ = app.emit("app://syncing-repos", current.clone());
            }
        }

        tokio::select! {
            _ = ticks.tick() => queue.attempted.clear(),
            request = inbox.recv() => match request {
                Some(jobs) => {
                    queue.drain_completed();
                    queue.enqueue(jobs);
                }
                None => break,
            },
            Some(result) = queue.tasks.join_next_with_id() => queue.completed(result),
            _ = time::sleep_until(probe_at.unwrap_or_else(Instant::now)), if probe_at.is_some() => {
                let started = Instant::now();
                let connected = github.probe().await;
                // Completions from before the probe must not build a new offline streak.
                queue.drain_completed();
                queue.network.probed(connected, started);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn due_selection_orders_by_priority_then_oldest_and_ignores_paused_sources() {
        let config: AppConfig =
            serde_json::from_str(include_str!("../../repos.example.json")).unwrap();
        let mut repo = config.repositories[0].clone();
        repo.enabled = true;
        let now = Utc::now();
        let past = now - chrono::Duration::seconds(60);
        let future = now + chrono::Duration::seconds(1);
        repo.priority = Priority::High;
        let high = due_order(&repo, Some(now), None, now).unwrap();
        repo.priority = Priority::Normal;
        let newer = due_order(&repo, Some(now), None, now).unwrap();
        let older = due_order(&repo, Some(past), None, now).unwrap();
        assert!(high < older && older < newer);

        for status in [
            SyncStatus::AuthRequired,
            SyncStatus::NotFound,
            SyncStatus::Paused,
        ] {
            assert!(due_order(&repo, None, Some(status), now).is_none());
        }
        assert!(due_order(&repo, Some(past), Some(SyncStatus::RateLimited), now).is_some());
        assert!(due_order(&repo, Some(future), None, now).is_none());
        assert!(due_order(&repo, None, None, now).unwrap() < older);
        repo.enabled = false;
        assert!(due_order(&repo, None, None, now).is_none());
    }

    #[test]
    fn new_source_is_due_even_if_the_previous_source_was_paused() {
        let config: AppConfig =
            serde_json::from_str(include_str!("../../repos.example.json")).unwrap();
        let mut repo = config.repositories[0].clone();
        repo.enabled = true;
        let dir = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
        let store = SyncState::open(dir.path());
        let now = Utc::now();
        let mut state = store.get(&repo);
        state.failure(now, &"error.git_auth".into());
        store.save(&repo.id, state, &config.repositories).unwrap();
        let (due, status, errors) = store.scheduling(&repo, config.interval_seconds(repo.priority));
        assert!(due_order(&repo, due, status, now).is_none());
        assert_eq!(errors, 1);

        repo.local_path = Some(dir.path().join("different-source"));
        let (due, status, errors) = store.scheduling(&repo, config.interval_seconds(repo.priority));
        assert!(due_order(&repo, due, status, now).is_some());
        assert_eq!(errors, 0);
    }

    #[test]
    fn offline_requires_three_consecutive_network_outcomes_and_a_successful_probe() {
        let mut network = Network::default();
        let now = Instant::now();
        let next_probe = now + PROBE_INTERVAL;
        let git_network = Err("error.git_network".into());
        let api_network = Err("error.network".into());
        network.observe(&git_network, now);
        network.observe(&Err("error.rate_limit".into()), now);
        network.observe(&api_network, now);
        network.observe(&Err(BUSY.into()), now);
        network.observe(&git_network, now);
        assert_eq!(network.probe_at, None);
        network.observe(&api_network, now);
        assert_eq!(network.probe_at, Some(next_probe));
        network.observe(&Ok(()), now);
        assert_eq!(network.probe_at, Some(next_probe));
        network.probed(false, next_probe);
        assert_eq!(network.probe_at, Some(next_probe + PROBE_INTERVAL));
        network.probed(true, next_probe + PROBE_INTERVAL);
        assert_eq!(network.probe_at, None);
        assert_eq!(network.failures, 0);
    }

    #[test]
    fn status_payload_uses_precedence_and_includes_reset_only_when_limited() {
        let status = |offline, reset, running, error| {
            serde_json::to_value(global_status(offline, reset, running, || error)).unwrap()
        };
        use serde_json::json;
        assert_eq!(
            status(true, Some(42), true, true),
            json!({"status": "offline"})
        );
        assert_eq!(
            status(false, Some(42), true, true),
            json!({"status": "rate_limited", "resetAt": 42})
        );
        assert_eq!(
            status(false, None, true, true),
            json!({"status": "syncing"})
        );
        assert_eq!(status(false, None, false, true), json!({"status": "error"}));
        assert_eq!(status(false, None, false, false), json!({"status": "idle"}));
    }

    #[tokio::test]
    async fn manual_requests_share_the_pending_or_active_job_and_its_result() {
        let mut queue = Queue::default();
        let mut replies = Vec::new();
        let mut request = || {
            let (send, recv) = oneshot::channel();
            replies.push(recv);
            vec![Job {
                id: "same".into(),
                waiters: vec![send],
            }]
        };
        queue.enqueue(request());
        queue.enqueue(request());
        assert_eq!(queue.manual.len(), 1);
        let job = queue.manual.pop_front().unwrap();
        let task = queue.tasks.spawn(async { Err(BUSY.into()) });
        queue.running.insert(task.id(), job);
        queue.enqueue(request());
        assert!(queue.manual.is_empty());
        let outcome = queue.tasks.join_next_with_id().await.unwrap();
        queue.completed(outcome);
        for reply in replies {
            assert_eq!(reply.await.unwrap().unwrap_err().code, BUSY);
        }
    }
}

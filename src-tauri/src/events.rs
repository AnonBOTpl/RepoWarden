use crate::{
    config::{self, ConfigStore, RepoConfig},
    i18n::{self, Message},
    sync::{Kind, RepoEvent},
};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs::File,
    io::{self, BufReader},
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};
use tauri::{AppHandle, Emitter, EventTarget, Manager, State};
use tauri_plugin_notification::NotificationExt;
use tokio::{sync::Notify, time::Instant};

const HISTORY_LIMIT: usize = 1000;
const MAX_BATCH_AGE: Duration = Duration::from_secs(60);
const ACTIVITY: &str = "app://repo-activity";

#[cfg(test)]
#[path = "event_tests.rs"]
mod tests;

pub struct EventHistory {
    path: PathBuf,
    entries: Mutex<Vec<RepoEvent>>,
    warning: Option<Message>,
    writable: bool,
}

impl EventHistory {
    pub fn open(directory: &Path) -> Self {
        let path = directory.join("events.json");
        let (mut entries, warning, writable) = match read(&path) {
            Ok(entries) => (entries, None, true),
            Err(error) if error.is_io() => (vec![], Some("error.events_unreadable".into()), false),
            Err(_) => match config::backup_corrupt(&path, "events.json") {
                Ok(backup) => (
                    vec![],
                    Some(Message::with("error.events_recovered", "backup", backup)),
                    true,
                ),
                Err(_) => (vec![], Some("error.events_backup".into()), false),
            },
        };
        retain_newest(&mut entries);
        Self {
            path,
            entries: Mutex::new(entries),
            warning,
            writable,
        }
    }

    pub fn record(&self, events: &[RepoEvent]) -> Result<(), Message> {
        if events.is_empty() {
            return Ok(());
        }
        if !self.writable {
            return Err("error.events_save".into());
        }
        let mut current = self.entries.lock().unwrap();
        let mut next = current.clone();
        next.extend_from_slice(events);
        retain_newest(&mut next);
        config::persist(&self.path, &next).map_err(|_| "error.events_save")?;
        *current = next;
        Ok(())
    }

    pub fn get(&self, limit: usize, repo_id: Option<&str>) -> Vec<RepoEvent> {
        self.entries
            .lock()
            .unwrap()
            .iter()
            .filter(|event| repo_id.is_none_or(|id| id == event.repo_id))
            .take(limit)
            .cloned()
            .collect()
    }
}

fn read(path: &Path) -> serde_json::Result<Vec<RepoEvent>> {
    match File::open(path) {
        Ok(file) => serde_json::from_reader(BufReader::new(file)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(serde_json::Error::io(error)),
    }
}

fn retain_newest(entries: &mut Vec<RepoEvent>) {
    entries.sort_by_key(|event| std::cmp::Reverse(event.at));
    entries.truncate(HISTORY_LIMIT);
}

#[tauri::command]
pub fn get_events(
    history: State<'_, EventHistory>,
    limit: u32,
    repo_id: Option<String>,
) -> Vec<RepoEvent> {
    history.get(limit as usize, repo_id.as_deref())
}

#[tauri::command]
pub fn get_events_warning(history: State<'_, EventHistory>) -> Option<Message> {
    history.warning.clone()
}

fn notifies(repo: &RepoConfig, kind: Kind) -> bool {
    repo.enabled
        && !repo.muted
        && match kind {
            Kind::CommitsPushed => repo.notify.commits,
            Kind::ForcePushed => repo.notify.force_push,
            Kind::BranchCreated | Kind::BranchDeleted => repo.notify.branches,
            Kind::PrOpened | Kind::PrReady | Kind::PrMerged | Kind::PrClosed | Kind::PrReopened => {
                repo.track_pull_requests && repo.notify.pull_requests
            }
            Kind::PrPushed => repo.track_pull_requests && repo.notify.pr_pushed,
            Kind::RepoUnavailable => true,
        }
}

#[derive(Default)]
pub struct EventBatcher {
    buffer: Mutex<Buffer>,
    changed: Notify,
}

#[derive(Default)]
struct Buffer {
    pending: Option<Batch>,
    ready: VecDeque<Vec<RepoEvent>>,
}

struct Batch {
    first: Instant,
    deadline: Instant,
    events: Vec<RepoEvent>,
}

impl Buffer {
    fn seal_due(&mut self, now: Instant) {
        if self
            .pending
            .as_ref()
            .is_some_and(|batch| batch.deadline <= now)
        {
            self.ready.push_back(self.pending.take().unwrap().events);
        }
    }

    fn add(&mut self, now: Instant, window: Duration, events: Vec<RepoEvent>) {
        self.seal_due(now);
        let batch = self.pending.get_or_insert_with(|| Batch {
            first: now,
            deadline: now,
            events: Vec::new(),
        });
        batch.deadline = (now + window).min(batch.first + MAX_BATCH_AGE);
        batch.events.extend(events);
    }
}

impl EventBatcher {
    pub fn submit(&self, repo: &RepoConfig, seconds: u32, events: &[RepoEvent]) {
        let events: Vec<_> = events
            .iter()
            .filter(|event| notifies(repo, event.kind))
            .cloned()
            .collect();
        if !events.is_empty() {
            self.buffer.lock().unwrap().add(
                Instant::now(),
                Duration::from_secs(seconds.into()),
                events,
            );
            self.changed.notify_one();
        }
    }

    async fn next(&self) -> Vec<RepoEvent> {
        loop {
            let deadline = {
                let mut buffer = self.buffer.lock().unwrap();
                buffer.seal_due(Instant::now());
                if let Some(events) = buffer.ready.pop_front() {
                    return events;
                }
                buffer.pending.as_ref().map(|batch| batch.deadline)
            };
            if let Some(deadline) = deadline {
                tokio::select! {
                    _ = tokio::time::sleep_until(deadline) => {},
                    _ = self.changed.notified() => {},
                }
            } else {
                self.changed.notified().await;
            }
        }
    }
}

pub fn start(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let batcher = app.state::<EventBatcher>();
        let config = app.state::<ConfigStore>();
        loop {
            let mut events = batcher.next().await;
            let settings = config.get();
            let repos: HashMap<_, _> = settings
                .repositories
                .iter()
                .map(|repo| (repo.id.as_str(), repo))
                .collect();
            // Respect mute, removal and filter changes made while the batch was waiting.
            events.retain(|event| {
                repos.get(event.repo_id.as_str()).is_some_and(|repo| {
                    event.repo_name == format!("{}/{}", repo.owner, repo.repo)
                        && notifies(repo, event.kind)
                })
            });
            if !events.is_empty() {
                deliver(&app, i18n::effective(&settings.language), &events);
            }
        }
    });
}

fn deliver(app: &AppHandle, locale: &str, events: &[RepoEvent]) {
    let visible = app.get_webview_window(crate::MAIN).is_some_and(|window| {
        matches!(window.is_visible(), Ok(true)) && matches!(window.is_minimized(), Ok(false))
    });
    let target = if visible {
        EventTarget::webview_window(crate::MAIN)
    } else {
        EventTarget::app()
    };
    let emitted = app.emit_to(target, ACTIVITY, events);
    if visible {
        if emitted.is_err() {
            crate::warn(app, &"error.notification_delivery".into());
        }
        return;
    }
    let (title, body) = notification_text(locale, events);
    if app
        .notification()
        .builder()
        .title(title)
        .body(body)
        .show()
        .is_err()
    {
        crate::warn(app, &"error.notification_delivery".into());
    }
}

fn notification_text(locale: &str, events: &[RepoEvent]) -> (String, String) {
    if let [event] = events {
        let title = i18n::render(
            locale,
            &Message::with("notification.repo_title", "repo", event.repo_name.as_str()),
        );
        return (title, i18n::render(locale, &event.message(true)));
    }
    let repos = events
        .iter()
        .map(|event| &event.repo_id)
        .collect::<HashSet<_>>()
        .len();
    let repository_count = i18n::render(
        locale,
        &Message::with("notification.repo_count", "count", repos),
    );
    let mut title = Message::with("notification.batch_title", "count", events.len());
    title.params.insert("repositories", repository_count.into());
    let mut lines: Vec<_> = events
        .iter()
        .take(3)
        .map(|event| {
            let mut line =
                Message::with("notification.batch_line", "repo", event.repo_name.as_str());
            line.params
                .insert("change", i18n::render(locale, &event.message(true)).into());
            i18n::render(locale, &line)
        })
        .collect();
    if events.len() > 3 {
        lines.push(i18n::render(
            locale,
            &Message::with("notification.more", "count", events.len() - 3),
        ));
    }
    (i18n::render(locale, &title), lines.join("\n"))
}

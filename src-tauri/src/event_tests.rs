use super::*;
use crate::config::AppConfig;
use chrono::{TimeDelta, Utc};

fn repositories() -> Vec<RepoConfig> {
    serde_json::from_str::<AppConfig>(include_str!("../../repos.example.json"))
        .unwrap()
        .repositories
}

fn event(repo: &RepoConfig, kind: Kind, offset: i64) -> RepoEvent {
    RepoEvent::new(
        repo,
        kind,
        Some("main"),
        None,
        None,
        Utc::now() + TimeDelta::seconds(offset),
    )
}

#[test]
fn a_cycle_of_twenty_changes_yields_one_localized_batch() {
    let repos = repositories();
    let batcher = EventBatcher::default();
    let changes: Vec<_> = (0..20)
        .map(|n| event(&repos[0], Kind::CommitsPushed, n))
        .collect();
    batcher.submit(&repos[0], 20, &changes);
    let mut buffer = batcher.buffer.lock().unwrap();
    let deadline = buffer.pending.as_ref().unwrap().deadline;
    buffer.seal_due(deadline - Duration::from_millis(1));
    assert!(buffer.ready.is_empty());
    buffer.seal_due(deadline);
    assert_eq!(buffer.ready.len(), 1);
    let batch = buffer.ready.pop_front().unwrap();
    assert_eq!(batch.len(), 20);
    for (locale, title, more) in [
        (
            "pl",
            "RepoWarden: 20 zmian w 1 repozytorium",
            "I jeszcze 17",
        ),
        (
            "en",
            "RepoWarden: 20 changes in 1 repository",
            "And 17 more",
        ),
    ] {
        let (actual, body) = notification_text(locale, &batch);
        assert_eq!(actual, title);
        assert_eq!(body.lines().count(), 4);
        assert_eq!(body.lines().last(), Some(more));
    }
    let (title, body) = notification_text("en", &batch[..1]);
    assert_eq!(
        title,
        format!("RepoWarden: {}/{}", repos[0].owner, repos[0].repo)
    );
    assert!(body.contains("main"));
}

#[test]
fn silences_reset_deadline_but_never_extend_it_past_sixty_seconds() {
    let repo = &repositories()[0];
    let mut buffer = Buffer::default();
    let start = Instant::now();
    let window = Duration::from_secs(20);
    for seconds in [0, 15, 30, 45, 59] {
        buffer.add(
            start + Duration::from_secs(seconds),
            window,
            vec![event(repo, Kind::ForcePushed, seconds as i64)],
        );
        assert!(buffer.ready.is_empty());
    }
    let cap = start + Duration::from_secs(60);
    assert_eq!(buffer.pending.as_ref().unwrap().deadline, cap);
    buffer.add(cap, window, vec![event(repo, Kind::ForcePushed, 60)]);
    assert_eq!(buffer.ready.pop_front().unwrap().len(), 5);
    assert_eq!(buffer.pending.as_ref().unwrap().events.len(), 1);
    buffer.seal_due(cap + window);
    assert_eq!(buffer.ready.pop_front().unwrap().len(), 1);
}

#[test]
fn mute_and_filters_never_remove_entries_from_history() {
    let mut repos = repositories();
    let repo = &mut repos[0];
    assert!(!repo.notify.pr_pushed);
    assert!(!notifies(repo, Kind::PrPushed));
    assert!(!notifies(repo, Kind::BranchCreated));
    assert!(notifies(repo, Kind::PrOpened));
    repo.notify.pull_requests = false;
    repo.notify.pr_pushed = true;
    assert!(!notifies(repo, Kind::PrOpened));
    assert!(notifies(repo, Kind::PrPushed));
    repo.muted = true;
    let changes = [
        event(repo, Kind::ForcePushed, 0),
        event(repo, Kind::PrPushed, 1),
    ];
    let batcher = EventBatcher::default();
    let dir = tempfile::tempdir().unwrap();
    EventHistory::open(dir.path()).record(&changes).unwrap();
    batcher.submit(repo, 0, &changes);
    assert!(batcher.buffer.lock().unwrap().pending.is_none());
    let reloaded = EventHistory::open(dir.path()).get(10, Some(&repo.id));
    assert_eq!(reloaded.len(), 2);
    assert_eq!(reloaded[0].id, changes[1].id);
    assert_eq!(reloaded[1].id, changes[0].id);
}

#[test]
fn durable_history_retains_only_newest_thousand_and_preserves_corruption() {
    let repos = repositories();
    let dir = tempfile::tempdir().unwrap();
    let history = EventHistory::open(dir.path());
    let changes: Vec<_> = (0..1002)
        .rev()
        .map(|n| event(&repos[n % 2], Kind::ForcePushed, n as i64))
        .collect();
    history.record(&changes[500..]).unwrap();
    history.record(&changes[..500]).unwrap();
    let reloaded = EventHistory::open(dir.path());
    let entries = reloaded.get(2000, None);
    assert_eq!(entries.len(), 1000);
    assert_eq!(entries[0].id, changes[0].id);
    assert_eq!(entries[999].id, changes[999].id);
    assert_eq!(reloaded.get(2, Some(&repos[0].id))[0].id, changes[1].id);

    std::fs::write(dir.path().join("events.json"), "{broken").unwrap();
    let recovered = EventHistory::open(dir.path());
    let warning = recovered.warning.as_ref().unwrap();
    assert_eq!(warning.code, "error.events_recovered");
    let backup = warning.params["backup"].as_str().unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.path().join(backup)).unwrap(),
        "{broken"
    );
    assert!(recovered.get(10, None).is_empty());
    recovered.record(&changes[..1]).unwrap();
}

#[test]
fn failed_write_does_not_publish_history_in_memory() {
    let dir = tempfile::tempdir().unwrap();
    let history = EventHistory::open(dir.path());
    std::fs::create_dir(dir.path().join("events.json")).unwrap();
    let changes = [event(&repositories()[0], Kind::ForcePushed, 0)];
    assert_eq!(
        history.record(&changes).unwrap_err().code,
        "error.events_save"
    );
    assert!(history.get(10, None).is_empty());
}

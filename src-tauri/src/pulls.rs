use crate::{
    auth::{self, GitHub},
    config::RepoConfig,
    git::Remote,
    i18n::Message,
    sync_state::RepoState,
};
use chrono::{DateTime, Utc};
use reqwest::{header, StatusCode};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const MAX_PAGES: u8 = 5;
const MAX_KNOWN: usize = 200;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PullStatus {
    Draft,
    Open,
    Merged,
    Closed,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct KnownPr {
    pub(crate) status: PullStatus,
    pub(crate) head_sha: String,
    pub(crate) updated_at: DateTime<Utc>,
    pub(crate) title: String,
}

#[derive(Debug, Default)]
pub struct PullOutcome {
    pub changes: Vec<PullChange>,
    pub truncated: bool,
}

#[derive(Debug)]
pub struct PullChange {
    pub kind: PullKind,
    pub number: u64,
    pub title: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PullKind {
    Opened,
    Ready,
    Merged,
    Closed,
    Reopened,
    Pushed,
}

#[derive(Deserialize)]
struct RemotePr {
    number: u64,
    title: String,
    updated_at: DateTime<Utc>,
    created_at: Option<DateTime<Utc>>,
    closed_at: Option<DateTime<Utc>>,
    state: RemoteState,
    #[serde(default)]
    draft: bool,
    merged_at: Option<DateTime<Utc>>,
    head: Head,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum RemoteState {
    Open,
    Closed,
}

#[derive(Deserialize)]
struct Head {
    sha: String,
}

impl From<RemotePr> for KnownPr {
    fn from(pr: RemotePr) -> Self {
        let status = if pr.draft {
            PullStatus::Draft
        } else if pr.merged_at.is_some() {
            PullStatus::Merged
        } else if matches!(pr.state, RemoteState::Open) {
            PullStatus::Open
        } else {
            PullStatus::Closed
        };
        Self {
            status,
            head_sha: pr.head.sha,
            updated_at: pr.updated_at,
            title: pr.title,
        }
    }
}

pub async fn check(
    api: &GitHub,
    repo: &RepoConfig,
    token: &str,
    state: &mut RepoState,
) -> Result<PullOutcome, Message> {
    if !repo.track_pull_requests {
        return Ok(PullOutcome::default());
    }

    let remote = Remote::parse(&repo.url)?;
    if !remote.owner.eq_ignore_ascii_case(&repo.owner)
        || !remote.repo.eq_ignore_ascii_case(&repo.repo)
    {
        return Err("error.repo_url".into());
    }
    let endpoint = format!("/repos/{}/{}/pulls", remote.owner, remote.repo);
    let baseline = !state.pulls_baseline_done;
    let mut etag = None;
    let mut prs = Vec::new();
    let mut truncated = false;
    for page in 1..=MAX_PAGES {
        let number = page.to_string();
        let validator = if page == 1 && !baseline {
            state.etags.pulls.as_deref()
        } else {
            None
        };
        let response = api
            .get(
                &endpoint,
                &[
                    ("state", "all"),
                    ("sort", "updated"),
                    ("direction", "desc"),
                    ("per_page", "30"),
                    ("page", &number),
                ],
                Some(token),
                validator,
            )
            .await?;
        match response.status() {
            StatusCode::NOT_MODIFIED if page == 1 => return Ok(PullOutcome::default()),
            StatusCode::OK => {}
            _ => return Err("error.api".into()),
        }
        if page == 1 {
            etag = response
                .headers()
                .get(header::ETAG)
                .and_then(|value| value.to_str().ok())
                .filter(|value| value.len() <= 1024 && !value.contains(token))
                .map(str::to_owned);
        }
        let has_next = has_next_link(response.headers());
        let mut entries = response.json::<Vec<RemotePr>>().await.map_err(|error| {
            if error.is_timeout() || error.is_body() {
                "error.network"
            } else {
                "error.api"
            }
        })?;
        for pr in &mut entries {
            auth::scrub_secret(&mut pr.title, token);
            auth::scrub_secret(&mut pr.head.sha, token);
        }
        let continue_paging = !baseline
            && has_next
            && entries.last().is_some_and(|pr| {
                state
                    .pulls_cursor
                    .is_none_or(|cursor| pr.updated_at > cursor)
            });
        prs.extend(entries);
        if !continue_paging {
            break;
        }
        if page == MAX_PAGES {
            truncated = true;
        }
    }

    let changes = apply(state, prs, repo.notify.pr_pushed);
    state.etags.pulls = etag;
    Ok(PullOutcome { changes, truncated })
}

fn has_next_link(headers: &header::HeaderMap) -> bool {
    headers
        .get_all(header::LINK)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .any(|value| {
            let mut target = false;
            let mut quoted = false;
            let mut escaped = false;
            // A comma or semicolon inside a target or quoted parameter is not a delimiter.
            value
                .split(|ch| {
                    if quoted {
                        if escaped {
                            escaped = false;
                        } else if ch == '\\' {
                            escaped = true;
                        } else if ch == '"' {
                            quoted = false;
                        }
                    } else if target {
                        target = ch != '>';
                    } else {
                        match ch {
                            '<' => target = true,
                            '"' => quoted = true,
                            ',' | ';' => return true,
                            _ => {}
                        }
                    }
                    false
                })
                .filter_map(|part| part.trim().split_once('='))
                .any(|(name, value)| {
                    name.trim().eq_ignore_ascii_case("rel")
                        && value
                            .trim()
                            .trim_matches('"')
                            .split_ascii_whitespace()
                            .any(|rel| rel.eq_ignore_ascii_case("next"))
                })
        })
}

fn apply(state: &mut RepoState, prs: Vec<RemotePr>, track_pushes: bool) -> Vec<PullChange> {
    let baseline = !state.pulls_baseline_done;
    let cursor = if baseline { None } else { state.pulls_cursor };
    let mut newest = cursor;
    let mut seen = BTreeSet::new();
    let mut changes = Vec::new();
    if baseline {
        state.known_prs.clear();
    }
    for pr in prs {
        let number = pr.number;
        let created_at = pr.created_at;
        let closed_at = pr.closed_at;
        let merged_at = pr.merged_at;
        let pr = KnownPr::from(pr);
        newest = newest.max(Some(pr.updated_at));
        if !seen.insert(number) {
            continue;
        }
        let previous = state.known_prs.get(&number);
        if previous.is_some_and(|old| old.updated_at > pr.updated_at) {
            continue;
        }
        // On an unknown PR, updated_at may only reflect a comment or label change.
        let status_at = match pr.status {
            PullStatus::Open | PullStatus::Draft => created_at,
            PullStatus::Closed => closed_at,
            PullStatus::Merged => merged_at,
        };
        if !baseline
            && (previous.is_some()
                || status_at.is_some_and(|status_at| cursor.is_none_or(|at| status_at > at)))
        {
            let kind = transition(previous.map(|pr| pr.status), pr.status).or_else(|| {
                (track_pushes
                    && pr.status == PullStatus::Open
                    && previous.is_some_and(|old| {
                        old.status == PullStatus::Open && old.head_sha != pr.head_sha
                    }))
                .then_some(PullKind::Pushed)
            });
            if let Some(kind) = kind {
                changes.push(PullChange {
                    kind,
                    number,
                    title: pr.title.clone(),
                });
            }
        }
        state.known_prs.insert(number, pr);
    }
    prune(&mut state.known_prs);
    state.pulls_cursor = newest;
    state.pulls_baseline_done = true;
    changes
}

fn transition(previous: Option<PullStatus>, current: PullStatus) -> Option<PullKind> {
    use PullStatus::{Closed, Draft, Merged, Open};
    match (previous, current) {
        (None, Open | Draft) => Some(PullKind::Opened),
        (Some(Draft), Open) => Some(PullKind::Ready),
        (None | Some(Open), Merged) => Some(PullKind::Merged),
        (None | Some(Open), Closed) => Some(PullKind::Closed),
        (Some(Closed), Open) => Some(PullKind::Reopened),
        _ => None,
    }
}

fn prune(prs: &mut BTreeMap<u64, KnownPr>) {
    let excess = prs.len().saturating_sub(MAX_KNOWN);
    if excess == 0 {
        return;
    }
    let mut order: Vec<_> = prs
        .iter()
        .map(|(&number, pr)| {
            let active = matches!(pr.status, PullStatus::Open | PullStatus::Draft);
            (active, pr.updated_at, number)
        })
        .collect();
    order.sort_unstable();
    for (_, _, number) in order.into_iter().take(excess) {
        prs.remove(&number);
    }
}

#[cfg(test)]
mod tests {
    use super::{apply as apply_with_pushes, *};

    fn apply(state: &mut RepoState, prs: Vec<RemotePr>) -> Vec<PullChange> {
        apply_with_pushes(state, prs, false)
    }

    fn pr(number: u64, seconds: i64, status: PullStatus) -> RemotePr {
        let updated_at = DateTime::from_timestamp(seconds, 0).unwrap();
        RemotePr {
            number,
            title: format!("PR {number}"),
            updated_at,
            created_at: Some(updated_at),
            closed_at: matches!(status, PullStatus::Closed | PullStatus::Merged)
                .then_some(updated_at),
            state: match status {
                PullStatus::Closed | PullStatus::Merged => RemoteState::Closed,
                _ => RemoteState::Open,
            },
            draft: status == PullStatus::Draft,
            merged_at: (status == PullStatus::Merged).then_some(updated_at),
            head: Head { sha: "abc".into() },
        }
    }

    #[test]
    fn applies_baseline_then_emits_only_status_changes() {
        use PullStatus::*;
        let mut state = RepoState::default();
        assert!(apply(
            &mut state,
            vec![
                pr(1, 3, Draft),
                pr(2, 2, Open),
                pr(3, 1, Closed),
                pr(4, 0, Open)
            ],
        )
        .is_empty());
        assert!(state.pulls_baseline_done);
        assert_eq!(state.pulls_cursor.unwrap().timestamp(), 3);

        let mut updated = pr(4, 11, Open);
        updated.head.sha = "def".into();
        updated.title = "Nowszy tytuł".into();
        let changes = apply(
            &mut state,
            vec![
                updated,
                pr(1, 10, Open),
                pr(2, 9, Merged),
                pr(3, 8, Open),
                pr(5, 7, Open),
                pr(6, 6, Closed),
                pr(7, 5, Merged),
                pr(5, 4, Closed), // A duplicate can occur when pages shift.
                pr(8, 3, Open),   // Historical PR outside the initial baseline.
            ],
        );
        assert_eq!(
            changes
                .into_iter()
                .map(|pr| (pr.number, pr.kind))
                .collect::<Vec<_>>(),
            [
                (1, PullKind::Ready),
                (2, PullKind::Merged),
                (3, PullKind::Reopened),
                (5, PullKind::Opened),
                (6, PullKind::Closed),
                (7, PullKind::Merged),
            ],
        );
        assert_eq!(state.known_prs[&4].head_sha, "def");
        assert_eq!(state.known_prs[&4].title, "Nowszy tytuł");
        assert_eq!(state.known_prs[&5].status, Open);
        assert_eq!(state.pulls_cursor.unwrap().timestamp(), 11);
    }

    #[test]
    fn does_not_roll_back_state_when_older_rows_reappear() {
        use PullStatus::*;
        let mut state = RepoState::default();
        apply(&mut state, vec![pr(1, 10, Closed)]);
        assert!(apply(&mut state, vec![pr(1, 9, Open)]).is_empty());
        assert_eq!(state.known_prs[&1].status, Closed);
        assert_eq!(state.pulls_cursor.unwrap().timestamp(), 10);
        let changes = apply(&mut state, vec![pr(1, 10, Open)]);
        assert_eq!(changes[0].kind, PullKind::Reopened);
        let changes = apply(&mut state, vec![pr(1, 11, Closed)]);
        assert_eq!(changes[0].kind, PullKind::Closed);
    }

    #[test]
    fn prunes_terminal_then_oldest_active_entries() {
        use PullStatus::*;
        let mut state = RepoState::default();
        let mut prs: Vec<_> = (1..=201)
            .map(|number| pr(number, number as i64, Open))
            .collect();
        prs.extend([pr(202, 202, Closed), pr(203, 203, Merged)]);
        apply(&mut state, prs);
        assert_eq!(state.known_prs.len(), MAX_KNOWN);
        for number in [1, 202, 203] {
            assert!(!state.known_prs.contains_key(&number));
        }
    }

    #[test]
    fn pushes_require_opt_in_and_an_unchanged_open_status() {
        use PullStatus::*;
        let mut state = RepoState::default();
        assert!(apply_with_pushes(&mut state, vec![pr(1, 1, Open)], true).is_empty());
        let update = |at, status, sha: &str| {
            let mut entry = pr(1, at, status);
            entry.head.sha = sha.into();
            entry
        };
        assert!(apply(&mut state, vec![update(2, Open, "def")]).is_empty());
        assert!(apply_with_pushes(&mut state, vec![update(3, Open, "def")], true).is_empty());
        let events = apply_with_pushes(&mut state, vec![update(4, Open, "ghi")], true);
        assert_eq!(events[0].kind, PullKind::Pushed);
        let events = apply_with_pushes(&mut state, vec![update(5, Merged, "jkl")], true);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].kind, PullKind::Merged);
    }

    #[test]
    fn comment_on_an_unknown_old_pr_does_not_emit_a_status_event() {
        let mut state = RepoState::default();
        apply(&mut state, vec![pr(1, 100, PullStatus::Open)]);
        for (number, status) in [
            (2, PullStatus::Open),
            (3, PullStatus::Closed),
            (4, PullStatus::Merged),
        ] {
            let mut old = pr(number, 10, status);
            old.updated_at = DateTime::from_timestamp(110, 0).unwrap();
            assert!(apply(&mut state, vec![old]).is_empty());
            assert!(state.known_prs.contains_key(&number));
        }
    }

    #[test]
    fn parses_next_relation_without_interpreting_targets() {
        let mut headers = header::HeaderMap::new();
        headers.append(
            header::LINK,
            header::HeaderValue::from_static(
                r#"<https://invalid.example/?q=rel=next>; title="ignore; rel=next"; rel="last""#,
            ),
        );
        assert!(!has_next_link(&headers));
        headers.append(
            header::LINK,
            header::HeaderValue::from_static(r#"</?q=a,b>; rel="prev next", </?page=5>; rel=last"#),
        );
        assert!(has_next_link(&headers));
    }
}

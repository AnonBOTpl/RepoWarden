use super::*;
use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    thread::{self, JoinHandle},
};

struct Reply {
    request: String,
    status: &'static str,
    headers: String,
    body: &'static str,
    authenticated: bool,
    etag: bool,
}

fn reply(request: impl Into<String>, status: &'static str) -> Reply {
    Reply {
        request: request.into(),
        status,
        headers: String::new(),
        body: "",
        authenticated: true,
        etag: false,
    }
}

fn serve(replies: Vec<Reply>) -> (GitHub, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
    let server = thread::spawn(move || {
        for reply in replies {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut reader = BufReader::new(&mut stream);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert_eq!(line.trim_end(), format!("{} HTTP/1.1", reply.request));
            let mut authorized = false;
            let mut conditional = false;
            loop {
                line.clear();
                if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                    break;
                }
                if let Some((name, value)) = line.trim_end().split_once(':') {
                    if name.eq_ignore_ascii_case("authorization") {
                        assert_eq!(value.trim(), "Bearer fixture");
                        authorized = true;
                    }
                }
                conditional |= line.trim_end() == "if-none-match: W/\"cached\"";
            }
            assert_eq!(authorized, reply.authenticated);
            assert_eq!(conditional, reply.etag);
            write!(
                stream,
                "HTTP/1.1 {}\r\n{}Content-Length: {}\r\nConnection: close\r\n\r\n{}",
                reply.status,
                reply.headers,
                reply.body.len(),
                reply.body,
            )
            .unwrap();
        }
    });
    (GitHub::with_base(base).unwrap(), server)
}

fn limits(remaining: u64, limit: u64, reset: u64) -> String {
    format!("x-ratelimit-remaining: {remaining}\r\nx-ratelimit-limit: {limit}\r\nx-ratelimit-reset: {reset}\r\n")
}

#[test]
fn one_hundred_repositories_baseline_and_revalidate_within_budget() {
    use crate::{config::AppConfig, pulls, sync_state::RepoState};
    let reset = now() + 300;
    let (api, server) = serve((0..2).flat_map(|pass| {
        (0..100).map(move |index| {
            let cached = pass != 0;
            let mut response = reply(
                format!("GET /repos/test/repo{index}/pulls?state=all&sort=updated&direction=desc&per_page=30&page=1"),
                if cached { "304 Not Modified" } else { "200 OK" },
            );
            response.headers = limits(if cached { 4900 } else { 4999 - index }, 5000, reset);
            if !cached {
                response.headers.push_str("ETag: W/\"cached\"\r\n");
                response.body = r#"[{"number":1,"title":"Fixture","state":"open","updated_at":"2026-11-24T21:55:00Z","head":{"sha":"abc"}}]"#;
            }
            response.etag = cached;
            response
        })
    }).collect());
    let config: AppConfig =
        serde_json::from_str(include_str!("../../../../repos.example.json")).unwrap();
    let mut repos: Vec<_> = (0..100)
        .map(|index| {
            let mut repo = config.repositories[0].clone();
            repo.id = uuid::Uuid::new_v4().to_string();
            repo.owner = "test".into();
            repo.repo = format!("repo{index}");
            repo.url = format!("https://github.com/test/repo{index}.git");
            repo.track_pull_requests = true;
            (repo, RepoState::default())
        })
        .collect();
    tauri::async_runtime::block_on(async {
        for _ in 0..2 {
            for (repo, state) in &mut repos {
                let outcome = pulls::check(&api, repo, "fixture", state).await.unwrap();
                assert!(outcome.changes.is_empty());
                assert!(!outcome.truncated);
                assert!(state.pulls_baseline_done);
                assert_eq!(state.known_prs.len(), 1);
                assert_eq!(state.etags.pulls.as_deref(), Some("W/\"cached\""));
            }
            assert_eq!(api.reset_at(), None);
        }
    });
    server.join().unwrap();
}

#[test]
fn pagination_commits_etag_and_events_only_after_a_complete_read() {
    use crate::{
        config::AppConfig,
        pulls::{self, PullKind},
        sync_state::RepoState,
    };
    let config: AppConfig =
        serde_json::from_str(include_str!("../../../../repos.example.json")).unwrap();
    let mut repo = config.repositories[0].clone();
    repo.track_pull_requests = true;
    let path = |page| {
        format!(
            "GET /repos/{}/{}/pulls?state=all&sort=updated&direction=desc&per_page=30&page={page}",
            repo.owner, repo.repo
        )
    };
    let baseline = Reply {
        body: r#"[{"number":1,"title":"Original","state":"open","updated_at":"2026-11-24T21:00:00Z","head":{"sha":"abc"}}]"#,
        headers: "ETag: W/\"cached\"\r\n".into(),
        ..reply(path(1), "200 OK")
    };
    let first = || Reply {
        etag: true,
        body: r#"[{"number":2,"title":"New","state":"open","created_at":"2026-11-24T22:00:00Z","updated_at":"2026-11-24T22:00:00Z","head":{"sha":"def"}}]"#,
        headers: "ETag: W/\"next\"\r\nLink: <https://elsewhere.invalid/ignored>; rel=\"next\"\r\n"
            .into(),
        ..reply(path(1), "200 OK")
    };
    let (api, server) = serve(vec![
        baseline,
        first(),
        reply(path(2), "500 Internal Server Error"),
        first(),
        Reply {
            body: r#"[{"number":1,"title":"Original","state":"closed","merged_at":"2026-11-24T21:30:00Z","updated_at":"2026-11-24T21:30:00Z","head":{"sha":"abc"}}]"#,
            ..reply(path(2), "200 OK")
        },
    ]);
    tauri::async_runtime::block_on(async {
        let mut state = RepoState::default();
        assert!(pulls::check(&api, &repo, "fixture", &mut state)
            .await
            .unwrap()
            .changes
            .is_empty());
        let before = serde_json::to_value(&state).unwrap();
        assert_eq!(
            pulls::check(&api, &repo, "fixture", &mut state)
                .await
                .unwrap_err()
                .code,
            "error.api"
        );
        assert_eq!(serde_json::to_value(&state).unwrap(), before);
        let outcome = pulls::check(&api, &repo, "fixture", &mut state)
            .await
            .unwrap();
        assert_eq!(
            outcome
                .changes
                .iter()
                .map(|change| (change.number, change.kind))
                .collect::<Vec<_>>(),
            [(2, PullKind::Opened), (1, PullKind::Merged)]
        );
        assert_eq!(state.etags.pulls.as_deref(), Some("W/\"next\""));
    });
    server.join().unwrap();
}

#[test]
fn exhausted_anonymous_budget_does_not_block_an_authenticated_request() {
    let reset = now() + 300;
    let (api, server) = serve(vec![
        Reply {
            headers: limits(20, 60, reset),
            authenticated: false,
            ..reply("GET /rate_limit", "200 OK")
        },
        reply("GET /user", "200 OK"),
    ]);
    tauri::async_runtime::block_on(async {
        api.get("/rate_limit", &[], None, None).await.unwrap();
        assert_eq!(
            api.get("/rate_limit", &[], None, None)
                .await
                .unwrap_err()
                .code,
            RATE_LIMIT
        );
        assert_eq!(api.reset_at(), None);
        api.get("/user", &[], Some("fixture"), None).await.unwrap();
    });
    server.join().unwrap();
}

#[test]
fn budget_blocks_concurrent_requests_but_not_the_head_probe() {
    let reset = now() + 300;
    let (api, server) = serve(vec![
        Reply {
            headers: limits(249, 5000, reset),
            ..reply("GET /first", "200 OK")
        },
        Reply {
            headers: "Retry-After: 900\r\n".to_owned(),
            authenticated: false,
            ..reply("HEAD /", "429 Too Many Requests")
        },
    ]);
    tauri::async_runtime::block_on(async {
        let (first, waiting) = tokio::join!(
            api.get("/first", &[], Some("fixture"), None),
            api.get("/waiting", &[], Some("fixture"), None),
        );
        assert_eq!(first.unwrap().status(), StatusCode::OK);
        assert_eq!(waiting.unwrap_err().code, RATE_LIMIT);
        assert_eq!(api.reset_at(), Some(reset));
        assert!(api.probe_at(api.base.as_str()).await);
        assert_eq!(api.reset_at(), Some(reset));
        api.blocked_until.store(now(), Ordering::Relaxed);
        assert_eq!(api.reset_at(), None);
    });
    server.join().unwrap();
}

#[test]
fn distinguishes_primary_and_secondary_throttling_from_forbidden() {
    let reset = now() + 300;
    let (api, server) = serve(vec![
        Reply {
            body: r#"{"message":"You have exceeded a secondary rate limit."}"#,
            ..reply("GET /secondary", "403 Forbidden")
        },
        reply("GET /again", "429 Too Many Requests"),
        Reply {
            headers: "Retry-After: 900\r\n".to_owned(),
            ..reply("GET /retry", "403 Forbidden")
        },
        Reply {
            headers: limits(0, 5000, reset),
            ..reply("GET /primary", "403 Forbidden")
        },
        reply("GET /forbidden", "403 Forbidden"),
        reply("GET /unauthorized", "401 Unauthorized"),
        reply("GET /missing", "404 Not Found"),
    ]);
    tauri::async_runtime::block_on(async {
        for (path, delay) in [("/secondary", 60), ("/again", 120), ("/retry", 900)] {
            let before = now();
            let error = api.get(path, &[], Some("fixture"), None).await.unwrap_err();
            assert_eq!(error.code, RATE_LIMIT);
            assert!((before + delay..=now() + delay).contains(&api.reset_at().unwrap()));
            api.secondary_until.store(0, Ordering::Relaxed);
        }
        let error = api
            .get("/primary", &[], Some("fixture"), None)
            .await
            .unwrap_err();
        assert_eq!(error.code, RATE_LIMIT);
        assert_eq!(api.reset_at(), Some(reset));
        api.blocked_until.store(0, Ordering::Relaxed);
        for (path, code) in [
            ("/forbidden", "error.api_forbidden"),
            ("/unauthorized", "error.invalid_token"),
            ("/missing", "error.api_not_found"),
        ] {
            let error = api.get(path, &[], Some("fixture"), None).await.unwrap_err();
            assert_eq!(error.code, code);
            assert_eq!(api.reset_at(), None);
        }
    });
    server.join().unwrap();
}

#[test]
fn verification_reports_the_anonymous_reset_without_blocking_authenticated_requests() {
    let reset = now() + 300;
    let (api, server) = serve(vec![
        Reply {
            headers: limits(0, 60, reset),
            authenticated: false,
            ..reply("GET /rate_limit", "403 Forbidden")
        },
        reply("GET /user", "200 OK"),
    ]);
    tauri::async_runtime::block_on(async {
        let result = api.verify(super::super::Source::None, None, None).await;
        let json = serde_json::to_value(&result).unwrap();
        assert_eq!(json["rateLimitReset"], reset);
        assert_eq!(json["error"][0]["code"], RATE_LIMIT);
        assert_eq!(api.reset_at(), None);
        assert!(api.get("/user", &[], Some("fixture"), None).await.is_ok());
    });
    server.join().unwrap();
}

#[test]
fn retry_after_accepts_an_http_date_and_checks_the_absolute_reserve() {
    let mut headers = header::HeaderMap::new();
    headers.insert(
        header::RETRY_AFTER,
        header::HeaderValue::from_static("Wed, 21 Oct 2015 07:28:00 GMT"),
    );
    assert_eq!(retry_after(&headers, 1), Some(1_445_412_480));
    assert_eq!(retry_after(&headers, 1_445_412_480), None);
    assert!(RateHeaders {
        remaining: Some(49),
        limit: Some(60),
        ..RateHeaders::default()
    }
    .below_reserve());
}

#[test]
fn git_move_checks_the_public_site_without_credentials_or_budget_changes() {
    let (api, server) = serve(vec![
        Reply {
            headers: format!(
                "Location: /new-owner/new-name\r\n{}",
                limits(0, 60, now() + 300)
            ),
            authenticated: false,
            ..reply("HEAD /old-owner/old-name", "301 Moved Permanently")
        },
        Reply {
            headers: "Location: https://elsewhere.example/new-owner/new-name\r\n".into(),
            authenticated: false,
            ..reply("HEAD /old-owner/old-name", "301 Moved Permanently")
        },
        Reply {
            headers: "Location: /new-owner/new-name\r\n".into(),
            authenticated: false,
            ..reply("HEAD /old-owner/old-name", "307 Temporary Redirect")
        },
    ]);
    let remote = git::Remote::parse("old-owner/old-name").unwrap();
    let request = api.base.join("/old-owner/old-name").unwrap();
    tauri::async_runtime::block_on(async {
        let warning = api
            .repository_move_at(request.clone(), &remote)
            .await
            .unwrap();
        assert_eq!(warning.code, git::REDIRECT_NAMED);
        assert_eq!(warning.params["name"], "new-owner/new-name");
        for _ in 0..2 {
            assert!(api
                .repository_move_at(request.clone(), &remote)
                .await
                .is_none());
        }
        assert_eq!(api.reset_for(false), None);
        assert_eq!(api.reset_at(), None);
    });
    server.join().unwrap();
}

#[test]
fn pulls_do_not_follow_temporary_redirects_or_present_them_as_migrations() {
    let config: crate::config::AppConfig =
        serde_json::from_str(include_str!("../../../../repos.example.json")).unwrap();
    let mut repo = config.repositories[0].clone();
    repo.track_pull_requests = true;
    let request = format!(
        "GET /repos/{}/{}/pulls?state=all&sort=updated&direction=desc&per_page=30&page=1",
        repo.owner, repo.repo
    );
    let (api, server) = serve(
        ["302 Found", "307 Temporary Redirect", "200 OK"]
            .into_iter()
            .map(|status| Reply {
                headers: if status == "200 OK" {
                    String::new()
                } else {
                    "Location: /repos/test/moved/pulls\r\n".into()
                },
                body: if status == "200 OK" { "[]" } else { "" },
                ..reply(request.clone(), status)
            })
            .collect(),
    );
    let mut state = crate::sync_state::RepoState::default();
    tauri::async_runtime::block_on(async {
        for _ in 0..2 {
            let error = crate::pulls::check(&api, &repo, "fixture", &mut state)
                .await
                .unwrap_err();
            assert_eq!(error.code, "error.api_redirect_temporary");
            assert!(error.params.is_empty());
            assert!(!state.pulls_baseline_done);
        }
        crate::pulls::check(&api, &repo, "fixture", &mut state)
            .await
            .unwrap();
        assert!(state.pulls_baseline_done);
    });
    server.join().unwrap();
}

#[test]
fn returned_pull_data_does_not_persist_the_token() {
    let (api, server) = serve(vec![Reply {
        body: r#"[{"number":1,"title":"contains fixture","state":"open","updated_at":"2026-11-24T21:55:00Z","head":{"sha":"fixture"}}]"#,
        headers: "ETag: W/\"fixture\"\r\n".into(),
        ..reply(
            "GET /repos/test/repo/pulls?state=all&sort=updated&direction=desc&per_page=30&page=1",
            "200 OK",
        )
    }]);
    let config: crate::config::AppConfig =
        serde_json::from_str(include_str!("../../../../repos.example.json")).unwrap();
    let mut repo = config.repositories[0].clone();
    repo.owner = "test".into();
    repo.repo = "repo".into();
    repo.url = "https://github.com/test/repo.git".into();
    repo.track_pull_requests = true;
    let mut state = crate::sync_state::RepoState::default();
    tauri::async_runtime::block_on(crate::pulls::check(&api, &repo, "fixture", &mut state))
        .unwrap();
    assert!(state.pulls_baseline_done);
    assert!(!serde_json::to_string(&state).unwrap().contains("fixture"));
    assert!(state.etags.pulls.is_none());
    server.join().unwrap();
}

#[test]
fn does_not_follow_redirects_and_only_exposes_valid_repo_names() {
    let locations = [
        (
            "/renamed",
            "https://api.github.com/repos/new-owner/new-name/pulls?state=all",
            Some("new-owner/new-name"),
        ),
        ("/numeric", "https://api.github.com/repositories/123", None),
        (
            "/untrusted",
            "https://api.github.com@elsewhere.example/repos/test/repo",
            None,
        ),
        ("/secret", "https://api.github.com/repos/test/fixture", None),
        ("/relative", "/repos/test/repo", Some("test/repo")),
    ];
    let (api, server) = serve(
        locations
            .iter()
            .map(|(path, location, _)| Reply {
                headers: format!("Location: {location}\r\n"),
                ..reply(format!("GET {path}"), "301 Moved Permanently")
            })
            .collect(),
    );
    tauri::async_runtime::block_on(async {
        for (path, _, expected) in locations {
            let error = api.get(path, &[], Some("fixture"), None).await.unwrap_err();
            let message = Message::from(error);
            assert_eq!(
                message.code,
                if expected.is_some() {
                    "error.api_redirect_named"
                } else {
                    REDIRECT
                }
            );
            assert_eq!(
                message
                    .params
                    .get("name")
                    .and_then(serde_json::Value::as_str),
                expected
            );
        }
    });
    server.join().unwrap();
}

use super::*;
use std::{fs, process::Command};

const FILE: &str = "tracked.txt";
const BASE: &str = "initial\n";
const AUTHOR: &str = "Fixture Author";

fn git(path: &Path, args: &[&str]) -> String {
    let mut command = Command::new(crate::auth::executable("git").expect("Git is required"));
    for (name, _) in std::env::vars_os() {
        if name
            .to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("GIT_")
        {
            command.env_remove(name);
        }
    }
    command
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env(
            "GIT_CONFIG_GLOBAL",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
        )
        .env("GIT_AUTHOR_DATE", "2026-01-01T00:00:00Z")
        .env("GIT_COMMITTER_DATE", "2026-01-01T00:00:00Z")
        .env("LC_ALL", "C")
        .arg("-C")
        .arg(path)
        .args([
            "-c",
            "protocol.file.allow=always",
            "-c",
            "core.autocrlf=false",
        ])
        .args(args);
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "git {args:?} in {path:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout)
        .unwrap()
        .trim_end_matches(['\r', '\n'])
        .into()
}

struct Fixture {
    root: tempfile::TempDir,
    source: PathBuf,
    bare: PathBuf,
    checkout: Checkout,
    base: String,
}

impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
        let source = root.path().join("source");
        let bare = root.path().join("origin.git");
        let path = root.path().join("checkout");
        for dir in [&source, &bare, &path] {
            fs::create_dir(dir).unwrap();
        }
        git(
            &source,
            &[
                "init",
                "--template=",
                "--initial-branch=main",
                "--object-format=sha1",
            ],
        );
        git(
            &bare,
            &[
                "init",
                "--bare",
                "--template=",
                "--initial-branch=main",
                "--object-format=sha1",
            ],
        );
        for (key, value) in [
            ("user.name", AUTHOR),
            ("user.email", "fixture@example.invalid"),
            ("commit.gpgSign", "false"),
        ] {
            git(&source, &["config", "--local", key, value]);
        }
        // Only this fixture bypasses validation of the configured GitHub origin.
        let mut fixture = Self {
            root,
            source,
            bare,
            checkout: Checkout {
                path,
                overrides: vec!["protocol.file.allow=always".into()],
            },
            base: String::new(),
        };
        fixture.base = fixture.commit("initial", BASE);
        fixture.publish("main", "main");
        fixture.local(&[
            "clone",
            "--template=",
            "--no-tags",
            "--no-recurse-submodules",
            "--",
            "../origin.git",
            ".",
        ]);
        for (key, value) in [
            ("core.autocrlf", "false"),
            ("core.abbrev", "12"),
            ("branch.main.remote", "origin"),
            ("branch.main.merge", "refs/heads/main"),
        ] {
            fixture.local(&["config", "--local", key, value]);
        }
        fixture
    }

    fn local(&self, args: &[&str]) -> String {
        git(&self.checkout.path, args)
    }

    fn commit(&self, subject: &str, content: &str) -> String {
        fs::write(self.source.join(FILE), content).unwrap();
        git(&self.source, &["add", "--", FILE]);
        git(&self.source, &["commit", "-m", subject]);
        git(&self.source, &["rev-parse", "HEAD"])
    }

    fn publish(&self, source: &str, dest: &str) {
        git(
            &self.bare,
            &[
                "fetch",
                "--no-tags",
                "--no-recurse-submodules",
                "--",
                "../source",
                &format!("+refs/heads/{source}:refs/heads/{dest}"),
            ],
        );
    }

    fn head(&self, name: &str) -> String {
        self.local(&["rev-parse", "--verify", name])
    }

    fn current_branch(&self) -> String {
        self.local(&["symbolic-ref", "--short", "HEAD"])
    }

    fn refs(&self, namespace: &str) -> String {
        self.local(&["for-each-ref", "--format=%(refname)", namespace])
    }

    fn file(&self) -> Vec<u8> {
        fs::read(self.checkout.path.join(FILE)).unwrap()
    }

    async fn fetch_all(&self) -> Heads {
        let advertised = self.checkout.advertised().await.unwrap();
        let fetched = self.checkout.fetch(true, &advertised).await.unwrap();
        assert_eq!(fetched, advertised);
        fetched
    }

    async fn forward(&self, heads: &Heads) -> Vec<Message> {
        let mut messages = Vec::new();
        self.checkout
            .fast_forward(heads, |message| messages.push(message))
            .await
            .unwrap();
        messages
    }
}

fn assert_messages(messages: &[Message], expected: &[(&str, Option<&str>)]) {
    let actual: Vec<_> = messages
        .iter()
        .map(|message| {
            (
                message.code,
                message
                    .params
                    .get("branch")
                    .and_then(serde_json::Value::as_str),
            )
        })
        .collect();
    assert_eq!(actual.as_slice(), expected);
}

#[tokio::test]
async fn fetch_all_prunes_tracking_refs_without_creating_local_branches() {
    let fixture = Fixture::new();
    fixture.publish("main", "obsolete");
    assert_eq!(fixture.fetch_all().await["obsolete"], fixture.base);
    git(&fixture.bare, &["update-ref", "-d", "refs/heads/obsolete"]);

    let updated = fixture.commit("main advances", "main\n");
    fixture.publish("main", "main");
    fixture.publish("main", "feature/nested");
    git(&fixture.bare, &["tag", "unwanted-tag"]);
    // An explicit refmap must ignore even a valid configured destination into refs/heads.
    fixture.local(&[
        "config",
        "--local",
        "remote.origin.fetch",
        "+refs/heads/*:refs/heads/mapped/*",
    ]);

    assert_eq!(
        fixture.fetch_all().await,
        Heads::from([
            ("feature/nested".into(), updated.clone()),
            ("main".into(), updated.clone()),
        ])
    );
    assert_eq!(fixture.head("refs/remotes/origin/main"), updated);
    assert_eq!(fixture.head("refs/remotes/origin/feature/nested"), updated);
    assert_eq!(fixture.refs("refs/remotes/origin/obsolete"), "");
    assert_eq!(fixture.refs("refs/heads/"), "refs/heads/main");
    assert_eq!(fixture.refs("refs/tags/"), "");
    assert_eq!(fixture.head("HEAD"), fixture.base);
    assert_eq!(fixture.file(), BASE.as_bytes());
}

#[tokio::test]
async fn fetch_selected_updates_multiple_refs_without_fetching_others_or_pruning() {
    let fixture = Fixture::new();
    fixture.publish("main", "other");
    fixture.publish("main", "obsolete");
    fixture.fetch_all().await;
    git(&fixture.bare, &["update-ref", "-d", "refs/heads/obsolete"]);

    let main = fixture.commit("main advances", "main\n");
    fixture.publish("main", "main");
    fixture.publish("main", "other");
    git(
        &fixture.source,
        &["switch", "-c", "feature/nested", &fixture.base],
    );
    let feature = fixture.commit("nested branch", "feature\n");
    fixture.publish("feature/nested", "feature/nested");
    fixture.publish("feature/nested", "never-tracked");
    fixture.local(&[
        "config",
        "--local",
        "remote.origin.fetch",
        "+refs/heads/*:refs/heads/mapped/*",
    ]);
    fixture.local(&["config", "--local", "fetch.prune", "true"]);

    let mut selected = fixture.checkout.advertised().await.unwrap();
    assert_eq!(selected["other"], main);
    selected.retain(|name, _| matches!(name.as_str(), "main" | "feature/nested"));
    let fetched = fixture.checkout.fetch(false, &selected).await.unwrap();
    assert_eq!(
        fetched,
        Heads::from([
            ("main".into(), main.clone()),
            ("feature/nested".into(), feature.clone())
        ])
    );
    assert_eq!(fixture.head("refs/remotes/origin/main"), main);
    assert_eq!(fixture.head("refs/remotes/origin/feature/nested"), feature);
    assert_eq!(fixture.head("refs/remotes/origin/other"), fixture.base);
    assert_eq!(fixture.head("refs/remotes/origin/obsolete"), fixture.base);
    assert_eq!(fixture.refs("refs/remotes/origin/never-tracked"), "");
    assert_eq!(fixture.refs("refs/heads/"), "refs/heads/main");
    assert_eq!(fixture.head("HEAD"), fixture.base);
    assert_eq!(fixture.file(), BASE.as_bytes());
}

#[tokio::test]
async fn watch_can_read_head_branch_without_overwriting_origin_head() {
    let fixture = Fixture::new();
    let advertised = parse_heads(&format!("{}\trefs/heads/head\n", fixture.base)).unwrap();
    assert_eq!(advertised["head"], fixture.base);
    assert_eq!(
        fixture
            .checkout
            .fetch(true, &advertised)
            .await
            .unwrap_err()
            .code,
        "error.git_tracking_head"
    );
}

#[tokio::test]
async fn fetch_rejects_a_ref_that_moved_after_advertisement() {
    let fixture = Fixture::new();
    fixture.commit("advertised", "advertised\n");
    fixture.publish("main", "main");
    let advertised = fixture.checkout.advertised().await.unwrap();
    fixture.commit("changed before fetch", "changed\n");
    fixture.publish("main", "main");
    let error = fixture.checkout.fetch(true, &advertised).await.unwrap_err();
    assert_eq!(error.code, "error.sync_remote_changed");
    assert_eq!(fixture.head("HEAD"), fixture.base);
}

#[tokio::test]
async fn opening_a_checkout_rejects_its_own_credential_helper() {
    let fixture = Fixture::new();
    let url = "https://github.com/test/fixture.git";
    fixture.local(&["remote", "set-url", "origin", url]);
    fixture.local(&[
        "config",
        "--local",
        "credential.https://github.com.helper",
        "unused-helper",
    ]);
    let result = Checkout::open(&fixture.checkout.path, &Remote::parse(url).unwrap()).await;
    assert_eq!(result.err().unwrap().code, "error.git_local_config");
}

#[tokio::test]
async fn fast_forward_updates_current_worktree_and_other_upstream_branch() {
    let fixture = Fixture::new();
    fixture.publish("main", "topic");
    fixture.fetch_all().await;
    fixture.local(&["branch", "--track", "local-topic", "origin/topic"]);
    fixture.publish("main", "remote-only");

    let main = fixture.commit("main advances", "main update\n");
    fixture.publish("main", "main");
    git(&fixture.source, &["switch", "-c", "topic", &fixture.base]);
    let topic = fixture.commit("topic advances", "topic update\n");
    fixture.publish("topic", "topic");

    let heads = fixture.fetch_all().await;
    assert_eq!(fixture.head("refs/heads/local-topic"), fixture.base);
    assert_messages(
        &fixture.forward(&heads).await,
        &[
            ("sync.updated", Some("local-topic")),
            ("sync.updated", Some("main")),
        ],
    );
    assert_eq!(fixture.head("refs/heads/local-topic"), topic);
    assert_eq!(fixture.head("HEAD"), main);
    assert_eq!(fixture.current_branch(), "main");
    assert_eq!(fixture.file(), b"main update\n");
    assert_eq!(fixture.local(&["status", "--porcelain=v1"]), "");
    assert_eq!(
        fixture.refs("refs/heads/"),
        "refs/heads/local-topic\nrefs/heads/main"
    );
}

#[tokio::test]
async fn movement_reports_total_and_latest_five_commits_then_detects_rewrite() {
    let fixture = Fixture::new();
    let mut commits = Vec::new();
    for number in 1..=6 {
        let subject = format!("change {number}");
        let sha = fixture.commit(&subject, &format!("line {number}\n"));
        commits.push((sha, subject));
    }
    fixture.publish("main", "main");
    let heads = fixture.fetch_all().await;
    let previous = &heads["main"];
    let Movement::Forward { count, preview } = fixture
        .checkout
        .movement(&fixture.base, previous)
        .await
        .unwrap()
    else {
        panic!("expected a fast-forward movement");
    };
    assert_eq!(count, 6);
    assert_eq!(preview.len(), 5);
    for (entry, (sha, subject)) in preview.iter().zip(commits.iter().rev()) {
        assert_eq!(entry.sha, sha[..12]);
        assert_eq!(&entry.subject, subject);
        assert_eq!(entry.author, AUTHOR);
    }
    assert_messages(
        &fixture.forward(&heads).await,
        &[("sync.updated", Some("main"))],
    );

    git(
        &fixture.source,
        &["switch", "-c", "rewritten", &fixture.base],
    );
    let rewritten = fixture.commit("replacement history", "rewritten\n");
    fixture.publish("rewritten", "main");
    let heads = fixture.fetch_all().await;
    assert_eq!(heads["main"], rewritten);
    assert!(matches!(
        fixture
            .checkout
            .movement(previous, &rewritten)
            .await
            .unwrap(),
        Movement::Force
    ));
    assert_messages(
        &fixture.forward(&heads).await,
        &[("sync.skipped_diverged", Some("main"))],
    );
    assert_eq!(&fixture.head("HEAD"), previous);
    assert_eq!(fixture.file(), b"line 6\n");
    let recent = fixture.checkout.recent_commits(&heads).await.unwrap();
    assert_eq!(recent[0].sha, rewritten[..12]);
    assert_eq!(recent[0].subject, "replacement history");
    assert!(recent.iter().all(|commit| commit.subject != "change 6"));
}

#[tokio::test]
async fn fast_forward_preserves_unstaged_and_staged_changes() {
    for (staged, expected_status) in [(false, " M tracked.txt"), (true, "M  tracked.txt")] {
        let fixture = Fixture::new();
        fixture.commit("upstream change", "remote\n");
        fixture.publish("main", "main");
        let heads = fixture.fetch_all().await;
        fs::write(fixture.checkout.path.join(FILE), b"local work\n").unwrap();
        if staged {
            fixture.local(&["add", "--", FILE]);
        }
        assert_eq!(
            fixture.local(&["status", "--porcelain=v1"]),
            expected_status
        );
        let index_blob = fixture.head(":tracked.txt");

        assert_messages(
            &fixture.forward(&heads).await,
            &[("sync.skipped_dirty", None)],
        );
        assert_eq!(fixture.head("HEAD"), fixture.base);
        assert_eq!(fixture.head(":tracked.txt"), index_blob);
        assert_eq!(fixture.file(), b"local work\n");
        assert_eq!(
            fixture.local(&["status", "--porcelain=v1"]),
            expected_status
        );
    }
}

#[tokio::test]
async fn fast_forward_preserves_in_progress_merge_and_rebase_markers() {
    for marker in [
        "MERGE_HEAD",
        "rebase-merge/head-name",
        "rebase-apply/head-name",
    ] {
        let fixture = Fixture::new();
        let updated = fixture.commit("upstream change", "remote\n");
        fixture.publish("main", "main");
        let heads = fixture.fetch_all().await;
        // Model operation metadata with a clean index so dirty detection cannot mask the guard.
        let path = fixture.checkout.path.join(".git").join(marker);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let metadata = if marker == "MERGE_HEAD" {
            format!("{updated}\n")
        } else {
            "refs/heads/main\n".into()
        };
        fs::write(&path, &metadata).unwrap();

        assert_messages(
            &fixture.forward(&heads).await,
            &[("sync.skipped_operation", None)],
        );
        assert_eq!(fixture.head("HEAD"), fixture.base);
        assert_eq!(fixture.file(), BASE.as_bytes());
        assert_eq!(fs::read_to_string(path).unwrap(), metadata);
    }
}

#[tokio::test]
async fn fast_forward_does_not_overwrite_an_ignored_file() {
    let fixture = Fixture::new();
    let collision = "ignored.txt";
    fs::create_dir_all(fixture.checkout.path.join(".git/info")).unwrap();
    fs::write(
        fixture.checkout.path.join(".git/info/exclude"),
        format!("{collision}\n"),
    )
    .unwrap();
    fs::write(
        fixture.checkout.path.join(collision),
        b"keep ignored file\n",
    )
    .unwrap();
    fs::write(fixture.source.join(collision), b"upstream file\n").unwrap();
    git(&fixture.source, &["add", "--", collision]);
    git(
        &fixture.source,
        &["commit", "-m", "track formerly ignored file"],
    );
    fixture.publish("main", "main");
    let heads = fixture.fetch_all().await;
    assert_eq!(fixture.local(&["status", "--porcelain"]), "");
    assert!(!fixture
        .forward(&heads)
        .await
        .iter()
        .any(|entry| entry.code == "sync.updated"));
    assert_eq!(fixture.head("HEAD"), fixture.base);
    assert_eq!(
        fs::read(fixture.checkout.path.join(collision)).unwrap(),
        b"keep ignored file\n"
    );
}

#[tokio::test]
async fn fast_forward_skips_branch_checked_out_in_linked_worktree() {
    let fixture = Fixture::new();
    fixture.publish("main", "topic");
    fixture.fetch_all().await;
    fixture.local(&[
        "worktree",
        "add",
        "--track",
        "-b",
        "local-topic",
        "../linked",
        "origin/topic",
    ]);
    let linked = fixture.root.path().join("linked");
    assert_eq!(
        git(&linked, &["symbolic-ref", "--short", "HEAD"]),
        "local-topic"
    );

    let main = fixture.commit("upstream change", "remote\n");
    fixture.publish("main", "main");
    fixture.publish("main", "topic");
    let heads = fixture.fetch_all().await;
    assert_messages(
        &fixture.forward(&heads).await,
        &[
            ("sync.skipped_worktree", Some("local-topic")),
            ("sync.updated", Some("main")),
        ],
    );
    assert_eq!(fixture.head("HEAD"), main);
    assert_eq!(fixture.head("refs/heads/local-topic"), fixture.base);
    assert_eq!(git(&linked, &["rev-parse", "HEAD"]), fixture.base);
    assert_eq!(fs::read(linked.join(FILE)).unwrap(), BASE.as_bytes());
    assert_eq!(git(&linked, &["status", "--porcelain=v1"]), "");

    git(&linked, &["switch", "--detach"]);
    let git_dir = PathBuf::from(git(&linked, &["rev-parse", "--absolute-git-dir"]));
    let rebase = git_dir.join("rebase-merge");
    fs::create_dir(&rebase).unwrap();
    fs::write(rebase.join("head-name"), b"refs/heads/local-topic\n").unwrap();
    let messages = fixture.forward(&heads).await;
    assert!(messages.iter().any(|entry| matches!(
        entry.code,
        "sync.skipped_operation" | "sync.skipped_worktree"
    )));
    assert_eq!(fixture.head("refs/heads/local-topic"), fixture.base);
}

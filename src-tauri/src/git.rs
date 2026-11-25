use crate::{auth::executable, i18n::Message};

#[path = "git_sync.rs"]
pub mod sync;
use std::{env, ffi::OsStr, future::pending, io, path::Path, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    process::Command,
    sync::watch,
    time::timeout,
};

pub const CANCELLED: &str = "error.git_cancelled";
pub const REDIRECT: &str = "error.git_redirect";
pub const REDIRECT_NAMED: &str = "error.git_redirect_named";
pub(crate) const MOVE_CANDIDATE: &str = "git.move_candidate";
const FAILED: &str = "error.git_failed";
const HEADS_TIMEOUT: Duration = Duration::from_secs(60);
const CLONE_TIMEOUT: Duration = Duration::from_secs(30 * 60);

#[derive(Debug, PartialEq, Eq)]
pub struct Remote<'a> {
    pub owner: &'a str,
    pub repo: &'a str,
    ssh: bool,
}

impl<'a> Remote<'a> {
    pub fn parse(input: &'a str) -> Result<Self, Message> {
        let input = input.trim();
        let https = "https://github.com/";
        let ssh = "git@github.com:";
        let (slug, prefix, ssh) = if input
            .get(..https.len())
            .is_some_and(|p| p.eq_ignore_ascii_case(https))
        {
            (&input[https.len()..], true, false)
        } else if input
            .get(..ssh.len())
            .is_some_and(|p| p.eq_ignore_ascii_case(ssh))
        {
            (&input[ssh.len()..], true, true)
        } else {
            (input, false, false)
        };
        let (owner, repo) = slug.split_once('/').ok_or("error.repo_url")?;
        let repo = if prefix
            && repo
                .get(repo.len().saturating_sub(4)..)
                .is_some_and(|s| s.eq_ignore_ascii_case(".git"))
        {
            &repo[..repo.len() - 4]
        } else {
            if ssh {
                return Err("error.repo_url".into());
            }
            repo
        };
        if !Self::valid_name(owner) || !Self::valid_name(repo) {
            return Err("error.repo_url".into());
        }
        Ok(Self { owner, repo, ssh })
    }

    pub(crate) fn valid_name(value: &str) -> bool {
        !value.is_empty()
            && value.len() <= 100
            && !value.starts_with('-')
            && value != "."
            && value != ".."
            && value
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
    }

    pub fn url(&self) -> String {
        if self.ssh {
            format!("git@github.com:{}/{}.git", self.owner, self.repo)
        } else {
            format!("https://github.com/{}/{}.git", self.owner, self.repo)
        }
    }

    pub fn matches(&self, other: &Self) -> bool {
        self.owner.eq_ignore_ascii_case(other.owner) && self.repo.eq_ignore_ascii_case(other.repo)
    }
}

pub async fn cancelled(cancel: Option<&mut watch::Receiver<bool>>) {
    if let Some(cancel) = cancel {
        let _ = cancel.wait_for(|value| *value).await;
    } else {
        pending::<()>().await;
    }
}

async fn bounded(mut input: impl AsyncRead + Unpin, limit: usize) -> io::Result<(Vec<u8>, bool)> {
    let mut output = Vec::new();
    let mut buf = [0; 8192];
    let mut truncated = false;
    loop {
        let count = input.read(&mut buf).await?;
        if count == 0 {
            return Ok((output, truncated));
        }
        let take = count.min(limit - output.len());
        output.extend_from_slice(&buf[..take]);
        truncated |= take < count;
    }
}

async fn run<I, A>(
    args: I,
    wait: Duration,
    cancel: Option<&mut watch::Receiver<bool>>,
) -> Result<String, Message>
where
    I: IntoIterator<Item = A>,
    A: AsRef<OsStr>,
{
    match run_process(args, wait, cancel, None, true).await? {
        (0, stdout) => Ok(stdout),
        _ => Err(FAILED.into()),
    }
}

async fn run_process<I, A>(
    args: I,
    wait: Duration,
    cancel: Option<&mut watch::Receiver<bool>>,
    input: Option<&str>,
    allow_lazy: bool,
) -> Result<(i32, String), Message>
where
    I: IntoIterator<Item = A>,
    A: AsRef<OsStr>,
{
    let exe = executable("git").ok_or("error.git_missing")?;
    let mut command = Command::new(&exe);
    command
        .current_dir(exe.parent().ok_or(FAILED)?)
        .args([
            "-c",
            "protocol.allow=never",
            "-c",
            "protocol.https.allow=always",
            "-c",
            "protocol.ssh.allow=always",
            "-c",
            "http.followRedirects=false",
            "-c",
            "core.hooksPath=NUL",
            "-c",
            "core.fsmonitor=false",
        ])
        .args(args)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    for (name, _) in env::vars_os().filter(|(name, _)| {
        name.to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("GIT_")
    }) {
        command.env_remove(name);
    }
    command
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GCM_INTERACTIVE", "never")
        .env(
            "GIT_SSH_COMMAND",
            "ssh -oBatchMode=yes -oStrictHostKeyChecking=yes",
        )
        .env("GIT_LFS_SKIP_SMUDGE", "1")
        .env("GIT_TRACE2", "0")
        .env("GIT_TRACE2_EVENT", "0")
        .env("GIT_TRACE2_PERF", "0")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_NO_LAZY_FETCH", if allow_lazy { "0" } else { "1" })
        .env("LC_ALL", "C");
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Threading::{CREATE_NO_WINDOW, CREATE_SUSPENDED};
        command.creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED);
    }
    let mut child = command.spawn().map_err(|err| {
        if err.kind() == io::ErrorKind::NotFound {
            "error.git_missing"
        } else {
            FAILED
        }
    })?;
    #[cfg(windows)]
    let job = child_job(&child).map_err(|_| FAILED)?;
    let stdout = child.stdout.take().ok_or(FAILED)?;
    let stderr = child.stderr.take().ok_or(FAILED)?;
    let stdin = child.stdin.take();
    let write_input = async {
        if let (Some(mut stdin), Some(input)) = (stdin, input) {
            if let Err(error) = stdin.write_all(input.as_bytes()).await {
                if error.kind() != io::ErrorKind::BrokenPipe {
                    return Err(error);
                }
            }
        }
        Ok(())
    };
    let output = tokio::select! {
        biased;
        () = cancelled(cancel) => Err(CANCELLED),
        completed = timeout(wait, async {
            tokio::try_join!(child.wait(), bounded(stdout, 8 * 1024 * 1024), bounded(stderr, 64 * 1024), write_input)
        }) => match completed { Ok(result) => result.map_err(|_| FAILED), Err(_) => Err("error.git_timeout") },
    };
    #[cfg(windows)]
    drop(job);
    if output.is_err() {
        let _ = child.kill().await;
    }
    let (status, (stdout, truncated), (stderr, _), ()) = output?;
    // Only callers of documented Git predicates may interpret a quiet exit 1
    // as false. All other commands must still check for exit 0.
    let code = match status.code() {
        Some(0) => 0,
        Some(1) if stderr.is_empty() => 1,
        _ => return Err(error_code(&String::from_utf8_lossy(&stderr)).into()),
    };
    if truncated {
        return Err(FAILED.into());
    }
    Ok((code, String::from_utf8(stdout).map_err(|_| FAILED)?))
}

#[cfg(windows)]
fn child_job(child: &tokio::process::Child) -> io::Result<std::os::windows::io::OwnedHandle> {
    use std::{
        mem::size_of,
        os::windows::io::{FromRawHandle, OwnedHandle},
        ptr::null,
    };
    use windows_sys::Win32::System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, Thread32First, Thread32Next, TH32CS_SNAPTHREAD, THREADENTRY32,
        },
        JobObjects::*,
        Threading::{OpenThread, ResumeThread, THREAD_SUSPEND_RESUME},
    };
    let process = child
        .raw_handle()
        .ok_or_else(|| io::Error::other("Missing child handle"))?;
    let pid = child
        .id()
        .ok_or_else(|| io::Error::other("Missing child PID"))?;
    // Closing the job also terminates Git's transport and credential helper processes.
    unsafe {
        let handle = CreateJobObjectW(null(), null());
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        let job = OwnedHandle::from_raw_handle(handle);
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if SetInformationJobObject(
            handle,
            JobObjectExtendedLimitInformation,
            (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        ) == 0
            || AssignProcessToJobObject(handle, process) == 0
        {
            return Err(io::Error::last_os_error());
        }
        // Attach before the first Git instruction so no helper can escape the job.
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if snapshot == windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let _snapshot = OwnedHandle::from_raw_handle(snapshot);
        let mut entry = THREADENTRY32 {
            dwSize: size_of::<THREADENTRY32>() as u32,
            ..Default::default()
        };
        let mut found = Thread32First(snapshot, &mut entry);
        while found != 0 {
            if entry.th32OwnerProcessID == pid {
                let thread = OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID);
                if thread.is_null() {
                    return Err(io::Error::last_os_error());
                }
                let _thread = OwnedHandle::from_raw_handle(thread);
                if ResumeThread(thread) == u32::MAX {
                    return Err(io::Error::last_os_error());
                }
                return Ok(job);
            }
            found = Thread32Next(snapshot, &mut entry);
        }
        Err(io::Error::other("Missing suspended Git thread"))
    }
}

fn error_code(stderr: &str) -> &'static str {
    let error = stderr.to_ascii_lowercase();
    let http_status = error.lines().find_map(|line| {
        let failure = line.strip_prefix("fatal: unable to access '")?;
        let (url, status) = failure.rsplit_once("': the requested url returned error: ")?;
        if !url.starts_with("https://github.com/")
            || Remote::parse(url.trim_end_matches('/')).is_err()
        {
            return None;
        }
        status.parse::<u16>().ok()
    });
    if error.contains("dubious ownership") || error.contains("safe.directory") {
        "error.git_dubious"
    } else if matches!(http_status, Some(301 | 308)) {
        MOVE_CANDIDATE
    } else if matches!(http_status, Some(302 | 303 | 307)) {
        REDIRECT
    } else if [
        "could not resolve host",
        "could not resolve hostname",
        "couldn't connect",
        "failed to connect",
        "connection timed out",
        "connection reset",
        "ssl certificate",
        "network is unreachable",
        "could not resolve proxy",
        "operation timed out",
    ]
    .iter()
    .any(|text| error.contains(text))
    {
        "error.git_network"
    } else if matches!(http_status, Some(401 | 403))
        || [
            "authentication failed",
            "terminal prompts disabled",
            "could not read username",
            "permission denied (publickey)",
            "invalid username or token",
            "host key verification failed",
        ]
        .iter()
        .any(|text| error.contains(text))
    {
        "error.git_auth"
    } else if matches!(http_status, Some(404 | 410))
        || [
            "repository not found",
            "does not appear to be a git repository",
        ]
        .iter()
        .any(|text| error.contains(text))
    {
        "error.git_not_found"
    } else if error.contains("permission denied") || error.contains("access is denied") {
        "error.repo_path_access"
    } else {
        FAILED
    }
}

async fn ensure_remote(
    remote: &Remote<'_>,
    cancel: Option<&mut watch::Receiver<bool>>,
) -> Result<String, Message> {
    let url = remote.url();
    let effective = run(
        ["ls-remote", "--get-url", "--", &url],
        HEADS_TIMEOUT,
        cancel,
    )
    .await?;
    // Git rewrites URLs via insteadOf. Refuse rewrites that change destination or transport.
    let effective = effective.trim();
    if !effective.eq_ignore_ascii_case(&url) {
        return Err("error.git_rewrite".into());
    }
    Ok(url)
}

pub async fn heads(
    remote: &Remote<'_>,
    cancel: Option<&mut watch::Receiver<bool>>,
) -> Result<Vec<String>, Message> {
    Ok(remote_heads(remote, cancel).await?.into_keys().collect())
}

pub async fn remote_heads(
    remote: &Remote<'_>,
    mut cancel: Option<&mut watch::Receiver<bool>>,
) -> Result<sync::Heads, Message> {
    let url = ensure_remote(remote, cancel.as_deref_mut()).await?;
    // Protocol v0 advertises refs in the initial GET without a separate upload-pack request.
    let redirect = redirect_override(remote, &url);
    let mut args = vec!["-c", "protocol.version=0"];
    if let Some(setting) = &redirect {
        args.extend(["-c", setting]);
    }
    args.extend(["ls-remote", "--heads", "--", &url]);
    let output = run(args, HEADS_TIMEOUT, cancel).await?;
    sync::parse_heads(&output)
}

fn redirect_override(remote: &Remote<'_>, url: &str) -> Option<String> {
    (!remote.ssh).then(|| format!("http.{url}.followRedirects=false"))
}

pub async fn clone_into(
    remote: &Remote<'_>,
    dir: &Path,
    branch: Option<&str>,
    partial: bool,
    cancel: &mut watch::Receiver<bool>,
) -> Result<(), Message> {
    let url = ensure_remote(remote, Some(cancel)).await?;
    let mut args = vec![
        OsStr::new("clone"),
        OsStr::new("--no-recurse-submodules"),
        OsStr::new("--template="),
        OsStr::new("--no-checkout"),
        OsStr::new("--origin"),
        OsStr::new("origin"),
    ];
    if let Some(branch) = branch {
        args.extend(["--single-branch", "--branch", branch].map(OsStr::new));
    }
    if partial {
        args.push("--filter=blob:none".as_ref());
    }
    args.extend(["--".as_ref(), url.as_ref(), dir.as_os_str()]);
    let redirect = redirect_override(remote, &url);
    if let Some(setting) = &redirect {
        args.splice(..0, [OsStr::new("-c"), OsStr::new(setting)]);
    }
    // Use one time budget for the transfer and worktree creation, including lazy blob fetches.
    timeout(CLONE_TIMEOUT, async {
        run(args, CLONE_TIMEOUT, Some(cancel)).await?;
        materialize(dir, redirect.as_deref(), cancel).await
    })
    .await
    .map_err(|_| Message::from("error.git_timeout"))?
}

async fn materialize(
    dir: &Path,
    redirect: Option<&str>,
    cancel: &mut watch::Receiver<bool>,
) -> Result<(), Message> {
    let base = [OsStr::new("-C"), dir.as_os_str()];
    let local = |args: &'static [&'static str]| base.into_iter().chain(args.iter().map(OsStr::new));
    let branches = run(
        local(&[
            "for-each-ref",
            "--count=1",
            "--format=%(objectname)",
            "refs/heads/",
        ]),
        HEADS_TIMEOUT,
        Some(cancel),
    )
    .await?;
    if branches.is_empty() {
        return Ok(());
    }
    let keys = run(
        local(&["config", "--null", "--name-only", "--list"]),
        HEADS_TIMEOUT,
        Some(cancel),
    )
    .await?;
    let mut overrides = filter_overrides(&keys)?;
    overrides.extend(redirect.map(str::to_owned));
    let mut args = base.to_vec();
    args.extend(
        overrides
            .iter()
            .flat_map(|setting| [OsStr::new("-c"), OsStr::new(setting)]),
    );
    args.extend(["read-tree", "--no-recurse-submodules", "-m", "-u", "HEAD"].map(OsStr::new));
    run(args, CLONE_TIMEOUT, Some(cancel)).await?;
    Ok(())
}

// A downloaded .gitattributes file must not activate a configured process filter.
fn filter_overrides(keys: &str) -> Result<Vec<String>, Message> {
    let drivers: std::collections::BTreeSet<_> = keys
        .split('\0')
        .filter_map(|key| {
            let (driver, field) = key.rsplit_once('.')?;
            (driver.starts_with("filter.")
                && matches!(field, "smudge" | "process" | "clean" | "required"))
            .then_some(driver)
        })
        .collect();
    // `-c` splits at the first equals sign, so these keys cannot be overridden.
    if drivers.iter().any(|driver| driver.contains('=')) {
        return Err("error.git_filter_config".into());
    }
    Ok(drivers
        .into_iter()
        .flat_map(|driver| {
            [
                format!("{driver}.smudge="),
                format!("{driver}.process="),
                format!("{driver}.clean="),
                format!("{driver}.required=false"),
            ]
        })
        .collect())
}

pub async fn matches_origin(
    path: &Path,
    expected: &Remote<'_>,
    mut cancel: Option<&mut watch::Receiver<bool>>,
) -> Result<bool, Message> {
    let base = [OsStr::new("-C"), path.as_os_str()];
    let run_local =
        |args: &'static [&'static str]| base.into_iter().chain(args.iter().map(OsStr::new));
    let root = run(
        run_local(&["rev-parse", "--show-toplevel"]),
        HEADS_TIMEOUT,
        cancel.as_deref_mut(),
    )
    .await?;
    let root = dunce::canonicalize(root.trim_end()).map_err(|_| "error.repo_path_access")?;
    if !crate::repo_paths::same_path(path, &root) {
        return Ok(false);
    }
    let matches = |url: &str| {
        url.lines().exactly_one().is_some_and(|url| {
            (url.starts_with("https://") || url.starts_with("git@"))
                && Remote::parse(url).is_ok_and(|remote| remote.matches(expected))
        })
    };
    let original = run(
        run_local(&[
            "config",
            "--local",
            "--no-includes",
            "--get-all",
            "remote.origin.url",
        ]),
        HEADS_TIMEOUT,
        cancel.as_deref_mut(),
    )
    .await;
    match original {
        Ok(url) if matches(&url) => {}
        Err(error) if error.code != FAILED => return Err(error),
        _ => return Ok(false),
    }
    let effective = run(
        run_local(&["remote", "get-url", "--all", "origin"]),
        HEADS_TIMEOUT,
        cancel,
    )
    .await?;
    Ok(matches(&effective))
}

trait ExactlyOne: Iterator + Sized {
    fn exactly_one(mut self) -> Option<Self::Item> {
        let first = self.next()?;
        self.next().is_none().then_some(first)
    }
}
impl<I: Iterator> ExactlyOne for I {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_github_urls_without_accepting_credentials_or_options() {
        let a = Remote::parse(" xcl-dev/xcl ").unwrap();
        let b = Remote::parse("git@github.com:XCL-DEV/XCL.git").unwrap();
        assert_eq!(a.url(), "https://github.com/xcl-dev/xcl.git");
        assert!(a.matches(&b));
        for bad in [
            "-opt/repo",
            "owner/-repo",
            "../repo",
            "https://github.com/owner/repo?query",
            "https://user:token@github.com/owner/repo",
            "https://github.com.evil/owner/repo",
            "http://github.com/xcl-dev/xcl",
            "owner/repo/extra",
            "git@github.com:owner/repo",
            "owner/%2e%2e",
        ] {
            assert!(Remote::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn error_classification_distinguishes_redirects_access_and_network() {
        for (status, code) in [
            (301, MOVE_CANDIDATE),
            (308, MOVE_CANDIDATE),
            (302, REDIRECT),
            (307, REDIRECT),
            (404, "error.git_not_found"),
            (410, "error.git_not_found"),
        ] {
            let stderr = format!("fatal: unable to access 'https://github.com/owner/repo.git/': The requested URL returned error: {status}");
            assert_eq!(error_code(&stderr), code);
        }
        for (stderr, code) in [
            ("The requested URL returned error: 301", FAILED),
            (
                "fatal: repository not found\nfatal: could not read Username",
                "error.git_auth",
            ),
            (
                "fatal: cannot create directory: Permission denied",
                "error.repo_path_access",
            ),
            ("fatal: could not resolve proxy", "error.git_network"),
            ("fatal: file 40323 not found", FAILED),
        ] {
            assert_eq!(error_code(stderr), code);
        }
    }

    #[test]
    fn materialization_never_runs_configured_process_filters() {
        let root = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
        let repo = root.path().join("source");
        let clone = root.path().join("clone");
        std::fs::create_dir(&repo).unwrap();
        let git = executable("git").unwrap();
        let run_fixture = |path: &Path, args: &[&str]| {
            let output = std::process::Command::new(&git)
                .arg("-C")
                .arg(path)
                .args(args)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{args:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        };
        run_fixture(&repo, &["init", "--template="]);
        std::fs::write(
            repo.join(".gitattributes"),
            "file.txt filter=repowarden_test -text\n",
        )
        .unwrap();
        std::fs::write(repo.join("file.txt"), "fixture\n").unwrap();
        run_fixture(&repo, &["add", "--", ".gitattributes", "file.txt"]);
        run_fixture(
            &repo,
            &[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "commit.gpgSign=false",
                "commit",
                "-m",
                "Fixture",
            ],
        );
        run_fixture(
            root.path(),
            &[
                "clone",
                "--no-checkout",
                "--template=",
                "--",
                "source",
                "clone",
            ],
        );
        run_fixture(
            &clone,
            &[
                "config",
                "--local",
                "filter.repowarden_test.process",
                "exit 1",
            ],
        );
        run_fixture(
            &clone,
            &[
                "config",
                "--local",
                "filter.repowarden_test.smudge",
                "exit 1",
            ],
        );
        run_fixture(
            &clone,
            &[
                "config",
                "--local",
                "filter.repowarden_test.required",
                "true",
            ],
        );
        let (_sender, mut cancel) = watch::channel(false);
        tauri::async_runtime::block_on(materialize(&clone, None, &mut cancel)).unwrap();
        assert_eq!(std::fs::read(clone.join("file.txt")).unwrap(), b"fixture\n");
    }

    #[test]
    fn cancelled_git_child_is_reaped() {
        tauri::async_runtime::block_on(async {
            let (sender, mut receiver) = watch::channel(true);
            let error = run(["--version"], HEADS_TIMEOUT, Some(&mut receiver))
                .await
                .unwrap_err();
            assert_eq!(error.code, CANCELLED);
            drop(sender);
        });
    }
}

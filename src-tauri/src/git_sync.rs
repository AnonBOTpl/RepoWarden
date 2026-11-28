use super::{filter_overrides, redirect_override, run_process, Remote, FAILED, HEADS_TIMEOUT};
use crate::{i18n::Message, repo_paths};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    ffi::OsStr,
    path::{Path, PathBuf},
    time::Duration,
};

const FETCH_TIMEOUT: Duration = Duration::from_secs(300);
const TRACKING: &str = "refs/remotes/origin/";
pub type Heads = BTreeMap<String, String>;

pub struct Checkout {
    path: PathBuf,
    overrides: Vec<String>,
}

fn oid(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub(crate) fn valid_ref_tail(value: &str) -> bool {
    !value.is_empty()
        && !value.contains("..")
        && !value.contains("@{")
        && !value.ends_with('.')
        && !value
            .bytes()
            .any(|b| b <= b' ' || b == 127 || b"~^:?*[\\".contains(&b))
        && value
            .split('/')
            .all(|part| !part.is_empty() && !part.starts_with('.') && !part.ends_with(".lock"))
}

pub(super) fn parse_heads(output: &str) -> Result<Heads, Message> {
    let mut heads = Heads::new();
    for line in output.lines() {
        let (sha, name) = line.split_once("\trefs/heads/").ok_or(FAILED)?;
        if !oid(sha)
            || !valid_ref_tail(name)
            || heads
                .insert(name.into(), sha.to_ascii_lowercase())
                .is_some()
        {
            return Err(FAILED.into());
        }
    }
    Ok(heads)
}

impl Checkout {
    pub async fn open(path: &Path, expected: &Remote<'_>) -> Result<Self, Message> {
        let path = repo_paths::normalize(path)?;
        repo_paths::check_git_entry(&path)?;
        if !super::matches_origin(&path, expected, None).await? {
            return Err("error.sync_checkout".into());
        }
        let mut checkout = Self {
            path,
            overrides: Vec::new(),
        };
        let effective = checkout
            .read(&["remote", "get-url", "--all", "origin"])
            .await?;
        let effective = effective.trim_end_matches(['\r', '\n']);
        let actual = Remote::parse(effective)?;
        if effective != effective.trim()
            || !actual.matches(expected)
            || !(effective.starts_with("https://") || effective.starts_with("git@"))
        {
            return Err("error.sync_checkout".into());
        }
        let keys = checkout
            .read(&["config", "--null", "--show-scope", "--name-only", "--list"])
            .await?;
        let mut fields = keys.split_terminator('\0');
        while let Some(scope) = fields.next() {
            let key = fields.next().ok_or(FAILED)?;
            if key == "remote.origin.vcs" {
                return Err("error.git_rewrite".into());
            }
            // Attached repositories may use the user's credential helpers, not
            // executable helpers or alternate-ref commands from their own config.
            if matches!(scope, "local" | "worktree")
                && ((key.starts_with("credential.") && key.ends_with(".helper"))
                    || matches!(
                        key,
                        "core.askpass" | "core.alternaterefscommand" | "fetch.bundleuri"
                    ))
            {
                return Err("error.git_local_config".into());
            }
        }
        checkout
            .overrides
            .extend(redirect_override(&actual, effective));
        checkout
            .overrides
            .push("remote.origin.uploadpack=git-upload-pack".into());
        Ok(checkout)
    }

    async fn command(
        &self,
        args: &[&str],
        overrides: &[String],
        wait: Duration,
        input: Option<&str>,
        lazy: bool,
    ) -> Result<(i32, String), Message> {
        let mut command = vec![OsStr::new("-C"), self.path.as_os_str()];
        command.extend(
            self.overrides
                .iter()
                .chain(overrides)
                .flat_map(|setting| [OsStr::new("-c"), OsStr::new(setting)]),
        );
        command.extend(args.iter().map(OsStr::new));
        run_process(command, wait, None, input, lazy).await
    }

    async fn read(&self, args: &[&str]) -> Result<String, Message> {
        match self.command(args, &[], HEADS_TIMEOUT, None, false).await? {
            (0, text) => Ok(text),
            _ => Err(FAILED.into()),
        }
    }

    pub async fn advertised(&self) -> Result<Heads, Message> {
        let output = self
            .read(&[
                "-c",
                "protocol.version=0",
                "ls-remote",
                "--heads",
                "--upload-pack=git-upload-pack",
                "--",
                "origin",
            ])
            .await?;
        parse_heads(&output)
    }

    pub async fn common_dir(&self) -> Result<PathBuf, Message> {
        let output = self
            .read(&["rev-parse", "--path-format=absolute", "--git-common-dir"])
            .await?;
        Ok(PathBuf::from(output.trim_end_matches(['\r', '\n'])))
    }

    pub async fn fetch(&self, all: bool, advertised: &Heads) -> Result<Heads, Message> {
        if advertised
            .keys()
            .any(|name| name.eq_ignore_ascii_case("HEAD"))
        {
            return Err("error.git_tracking_head".into());
        }
        let existing = self.tracking().await?;
        let wanted = existing
            .iter()
            .filter(|(branch, _)| all || advertised.contains_key(*branch));
        if advertised
            .iter()
            .all(|(name, sha)| existing.get(name) == Some(sha))
            && wanted.count() == advertised.len()
        {
            return Ok(advertised.clone());
        }
        if !all && advertised.is_empty() {
            return Ok(Heads::new());
        }
        let refspecs = if all {
            format!("+refs/heads/*:{TRACKING}*\n")
        } else {
            advertised
                .keys()
                .map(|branch| format!("+refs/heads/{branch}:{TRACKING}{branch}\n"))
                .collect()
        };
        let prune = if all { "--prune" } else { "--no-prune" };
        let (code, _) = self
            .command(
                &[
                    "fetch",
                    "--atomic",
                    "--stdin",
                    "--refmap=",
                    "--no-tags",
                    "--no-prune-tags",
                    "--no-recurse-submodules",
                    "--no-auto-maintenance",
                    "--no-write-fetch-head",
                    "--upload-pack=git-upload-pack",
                    prune,
                    "--",
                    "origin",
                ],
                &[],
                FETCH_TIMEOUT,
                Some(&refspecs),
                false,
            )
            .await?;
        if code != 0 {
            return Err(FAILED.into());
        }
        let fetched: Heads = self
            .tracking()
            .await?
            .into_iter()
            .filter(|(name, _)| all || advertised.contains_key(name))
            .collect();
        // Neither a ref changed by another process nor a different remote
        // snapshot may become an unverified fast-forward target.
        if &fetched != advertised {
            return Err("error.sync_remote_changed".into());
        }
        Ok(advertised.clone())
    }

    pub(crate) async fn tracking(&self) -> Result<Heads, Message> {
        let output = self
            .read(&[
                "for-each-ref",
                "--format=%(refname)%00%(objectname)%00%(symref)",
                TRACKING,
            ])
            .await?;
        let mut heads = Heads::new();
        for line in output.lines() {
            let mut fields = line.split('\0');
            let name = fields
                .next()
                .and_then(|name| name.strip_prefix(TRACKING))
                .ok_or(FAILED)?;
            let sha = fields.next().filter(|sha| oid(sha)).ok_or(FAILED)?;
            let target = fields.next().ok_or(FAILED)?;
            if target.is_empty() {
                heads.insert(name.into(), sha.into());
            } else if name != "HEAD" || !target.starts_with(TRACKING) {
                return Err(FAILED.into());
            }
        }
        Ok(heads)
    }

    // None means the shallow history cannot prove that old is not an ancestor.
    async fn ancestor(&self, old: &str, new: &str) -> Result<Option<bool>, Message> {
        if !oid(old) || !oid(new) {
            return Err(FAILED.into());
        }
        let (code, _) = self
            .command(
                &["merge-base", "--is-ancestor", old, new],
                &[],
                HEADS_TIMEOUT,
                None,
                false,
            )
            .await?;
        if code == 1
            && self
                .read(&["rev-parse", "--is-shallow-repository"])
                .await?
                .trim()
                == "true"
        {
            return Ok(None);
        }
        Ok(Some(code == 0))
    }

    pub async fn movement(&self, old: &str, new: &str) -> Result<Movement, Message> {
        if !oid(old) || !oid(new) {
            return Err(FAILED.into());
        }
        let old_object = format!("{old}^{{commit}}\n");
        let (code, presence) = self
            .command(
                &["cat-file", "--batch-check=%(objecttype)"],
                &[],
                HEADS_TIMEOUT,
                Some(&old_object),
                false,
            )
            .await?;
        if code != 0 {
            return Err(FAILED.into());
        }
        if presence.trim_end().ends_with(" missing") {
            return Ok(Movement::Unknown);
        }
        if presence.trim_end() != "commit" {
            return Err(FAILED.into());
        }
        match self.ancestor(old, new).await? {
            Some(true) => {}
            Some(false) => return Ok(Movement::Force),
            None => return Ok(Movement::Unknown),
        }
        let range = format!("{old}..{new}");
        let count = self
            .read(&["rev-list", "--count", &range])
            .await?
            .trim()
            .parse()
            .map_err(|_| FAILED)?;
        let preview = self.commit_preview(&format!("{range}\n")).await?;
        Ok(Movement::Forward { count, preview })
    }

    pub async fn recent_commits(&self, heads: &Heads) -> Result<Vec<CommitPreview>, Message> {
        if heads.is_empty() {
            return Ok(Vec::new());
        }
        let mut input = String::new();
        for sha in heads.values() {
            if !oid(sha) {
                return Err(FAILED.into());
            }
            input.push_str(sha);
            input.push('\n');
        }
        self.commit_preview(&input).await
    }

    async fn commit_preview(&self, revisions: &str) -> Result<Vec<CommitPreview>, Message> {
        let (code, output) = self
            .command(
                &[
                    "log",
                    "--no-show-signature",
                    "--encoding=UTF-8",
                    "-z",
                    "--format=%h%x00%an%x00%s%x00%cI",
                    "-n",
                    "5",
                    "--stdin",
                ],
                &[],
                HEADS_TIMEOUT,
                Some(revisions),
                false,
            )
            .await?;
        if code != 0 {
            return Err(FAILED.into());
        }
        if output.is_empty() {
            return Ok(Vec::new());
        }
        let fields: Vec<_> = output
            .strip_suffix('\0')
            .ok_or(FAILED)?
            .split('\0')
            .collect();
        let (previews, extra) = fields.as_chunks::<4>();
        if !extra.is_empty() {
            return Err(FAILED.into());
        }
        Ok(previews
            .iter()
            .map(|[sha, author, subject, date]| CommitPreview {
                sha: (*sha).into(),
                author: (*author).into(),
                subject: (*subject).into(),
                at: chrono::DateTime::parse_from_rfc3339(date)
                    .ok()
                    .map(|at| at.with_timezone(&chrono::Utc)),
            })
            .collect())
    }

    pub async fn fast_forward(
        &self,
        heads: &Heads,
        mut log: impl FnMut(Message),
    ) -> Result<(), Message> {
        let format = "--format=%(refname)%00%(objectname)%00%(upstream)%00%(upstream:remotename)%00%(upstream:remoteref)%00%(HEAD)%00%(worktreepath)%00%(symref)";
        let output = self.read(&["for-each-ref", format, "refs/heads/"]).await?;
        let mut candidates = Vec::new();
        for line in output.lines() {
            let fields: Vec<_> = line.split('\0').collect();
            let [reference, old, upstream, remote, remote_ref, head, worktree, symref] =
                fields.as_slice()
            else {
                return Err(FAILED.into());
            };
            let Some(branch_name) = upstream.strip_prefix(TRACKING) else {
                continue;
            };
            if *remote != "origin" || remote_ref.strip_prefix("refs/heads/") != Some(branch_name) {
                continue;
            }
            let Some(new) = heads.get(branch_name) else {
                continue;
            };
            let branch = reference.strip_prefix("refs/heads/").ok_or(FAILED)?;
            if *old == new {
                continue;
            }
            let entry = move |code| Message::with(code, "branch", branch);
            if !symref.is_empty() || (*head != "*" && !worktree.is_empty()) {
                log(entry("sync.skipped_worktree"));
                continue;
            }
            match self.ancestor(old, new).await? {
                Some(true) => candidates.push((*reference, *old, new, *head == "*", line, entry)),
                Some(false) => log(entry("sync.skipped_diverged")),
                None => log("error.git_shallow".into()),
            }
        }
        if candidates.is_empty() {
            return Ok(());
        }
        let keys = self
            .read(&["config", "--null", "--name-only", "--list"])
            .await?;
        let mut settings = filter_overrides(&keys)?;
        settings.extend([
            "core.ignorestat=false".into(),
            "core.untrackedCache=false".into(),
            "submodule.recurse=false".into(),
            "rerere.enabled=false".into(),
            "maintenance.auto=false".into(),
            "gc.auto=0".into(),
        ]);
        for (reference, old, new, current, previous, entry) in candidates {
            if let Some(reason) = self.worktree_block(&settings).await? {
                log(reason.into());
                break;
            }
            let snapshot = self.read(&["for-each-ref", format, reference]).await?;
            if !snapshot.lines().any(|line| line == previous) {
                log(entry("sync.skipped_race"));
                continue;
            }
            let result = if current {
                // Allow lazy blob hydration only for the validated origin. Extra
                // promisor remotes must never be contacted implicitly by merge.
                let lazy = !keys.split('\0').any(|key| {
                    key == "extensions.partialclone"
                        || (key.starts_with("remote.")
                            && !key.starts_with("remote.origin.")
                            && key.ends_with(".promisor"))
                });
                let branch = reference.strip_prefix("refs/heads/").ok_or(FAILED)?;
                let merge_options = format!("branch.{branch}.mergeoptions");
                let mut merge_settings = settings.clone();
                if keys.split('\0').any(|key| key == merge_options) {
                    if merge_options.contains('=') {
                        log(entry("sync.skipped_merge_options"));
                        continue;
                    }
                    merge_settings.push(format!("{merge_options}="));
                }
                self.command(
                    &[
                        "merge",
                        "--ff-only",
                        "--no-overwrite-ignore",
                        "--no-autostash",
                        "--no-verify-signatures",
                        "--no-edit",
                        "--no-stat",
                        new,
                    ],
                    &merge_settings,
                    FETCH_TIMEOUT,
                    None,
                    lazy,
                )
                .await
            } else {
                self.command(
                    &["update-ref", "--no-deref", reference, new, old],
                    &[],
                    HEADS_TIMEOUT,
                    None,
                    false,
                )
                .await
            };
            match result {
                Ok((0, _)) => log(entry("sync.updated")),
                Ok(_) => log(entry("sync.skipped_race")),
                Err(error) => log(error),
            }
        }
        Ok(())
    }

    async fn worktree_block(&self, settings: &[String]) -> Result<Option<&'static str>, Message> {
        let common = self.common_dir().await?;
        if operation_in_progress(&common)? {
            return Ok(Some("sync.skipped_operation"));
        }
        // During rebase or bisect a linked worktree may have detached HEAD,
        // so for-each-ref alone cannot identify the branch it still owns.
        match std::fs::read_dir(common.join("worktrees")) {
            Ok(entries) => {
                for entry in entries {
                    let entry = entry.map_err(|_| "error.repo_path_access")?;
                    if operation_in_progress(&entry.path())? {
                        return Ok(Some("sync.skipped_operation"));
                    }
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err("error.repo_path_access".into()),
        }
        let index = self.read(&["ls-files", "-v", "-z"]).await?;
        if index.split('\0').any(|line| {
            line.as_bytes()
                .first()
                .is_some_and(|tag| *tag == b'S' || tag.is_ascii_lowercase())
        }) {
            return Ok(Some("sync.skipped_local_flags"));
        }
        let (code, status) = self
            .command(
                &[
                    "--no-optional-locks",
                    "status",
                    "--porcelain=v1",
                    "-z",
                    "--untracked-files=all",
                    "--ignore-submodules=none",
                ],
                settings,
                HEADS_TIMEOUT,
                None,
                false,
            )
            .await?;
        if code != 0 {
            return Err(FAILED.into());
        }
        Ok((!status.is_empty()).then_some("sync.skipped_dirty"))
    }
}

fn operation_in_progress(git_dir: &Path) -> Result<bool, Message> {
    for marker in [
        "MERGE_HEAD",
        "rebase-merge",
        "rebase-apply",
        "CHERRY_PICK_HEAD",
        "REVERT_HEAD",
        "sequencer",
        "BISECT_START",
        "index.lock",
        "HEAD.lock",
    ] {
        match std::fs::symlink_metadata(git_dir.join(marker)) {
            Ok(_) => return Ok(true),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err("error.repo_path_access".into()),
        }
    }
    Ok(false)
}

#[derive(Clone, Deserialize, Serialize)]
pub struct CommitPreview {
    pub sha: String,
    pub subject: String,
    pub author: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<chrono::DateTime<chrono::Utc>>,
}

#[cfg(test)]
#[path = "git_sync_tests.rs"]
mod tests;

pub enum Movement {
    Forward {
        count: u64,
        preview: Vec<CommitPreview>,
    },
    Force,
    Unknown,
}

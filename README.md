# RepoWarden

A small native Windows app that clones GitHub repositories to disk and keeps the local copies up to date, while telling you about new commits, branch changes and pull request updates.

Polski: [README-pl.md](README-pl.md)

RepoWarden is not a Git client and not a GitHub client. It is a background "warden" for the repositories you watch: it lives in the system tray, refreshes local clones safely and only ever reads from GitHub.

## Features

- **Clone and update** — repositories are cloned to disk (optionally as a partial clone without file contents) and refreshed on a schedule.
- **Safe local updates** — default `ff-safe` mode only moves a local branch when a clean fast-forward is possible. It never runs `reset`, `clean`, `stash` or `pull`, never creates local branches and never switches them.
- **Read-only detection** — branch and commit changes are detected with `git ls-remote` / `git fetch`, so the GitHub REST API is used only for pull requests. No stars, no comments, no pushes.
- **Pull request tracking** — status transitions (opened, ready for review, merged, closed, reopened) with optional commit-change notifications; comments are ignored.
- **Priority-based schedule** — high, normal and low priority repositories get different intervals, with a concurrency limit, jitter and error backoff.
- **Batched Windows notifications** — one system notification per sync cycle; the full history stays in the in-app sync log and the event history.
- **System tray** — closing the window can hide it to the tray, and the app can start with Windows.
- **Repository details** — recent commits, pull requests with status filters and the event history, with direct links to GitHub.
- **Two languages** — Polish and English, switchable live, with automatic system language detection.

## Requirements

- Windows 11 (Windows 10 with WebView2 should work as well).
- [Git for Windows](https://git-scm.com/download/win) available in `PATH` — RepoWarden runs the system `git` executable and does not bundle a Git implementation.
- Optional: [GitHub CLI](https://cli.github.com/) (`gh`) signed in, so the app can read a token automatically.

Building from source additionally needs Node.js and Rust — see [Building from source](#building-from-source).

## Installation

Download the installer from the [latest release](https://github.com/AnonBOTpl/RepoWarden/releases/latest) (`RepoWarden_0.1.0_x64-setup.exe`), or use the file produced by a local build:

```
src-tauri/target/release/bundle/nsis/RepoWarden_0.1.0_x64-setup.exe
```

The installer is not code-signed, so Windows SmartScreen may ask for confirmation the first time. Only the NSIS package is produced for this build — no MSI.

After the first start, add a repository with a GitHub URL or `owner/repo`, choose a local folder and the branches to track. Within the same form you can set the priority, the local update mode and per-repository notification filters.

## First run

1. Start RepoWarden. The window appears once the backend is ready; after that, closing it hides the app in the tray (depending on the close behaviour you choose).
2. Click **Add repository** and paste `https://github.com/owner/repo` or just `owner/repo`.
3. Pick the repository mode at the top of the form: **Clone to disk** (default) or **Watch only** — the second one never stores files.
4. Choose the local folder. With a parent folder, the clone goes into a subfolder named after the repository; with an exact folder, an existing clone is accepted only when its `origin` matches the address.
5. Choose the branches (all, or a selected list) and, optionally, a priority, the local update mode, a partial clone and notification filters.
6. Save. A new clone is created in the background and can be cancelled from the dialog; an existing clone is attached after validation.
7. The first successful sync only records a baseline — no notifications are sent for commits that already exist.

When a repository needs attention, its row shows the last commit, the last and next check time, and the reason of the last failure. The sync log at the bottom keeps the full history.

## How it works

1. Changes are detected from the remote Git refs — one `ls-remote` call covers every branch.
2. In `clone` mode the local clone is fetched and, in `ff-safe` mode, fast-forwarded when that cannot touch your own work.
3. Pull request state is read through the GitHub REST API with ETags and pagination.
4. Events from one cycle are collected into a single notification; details go to the log.
5. The first successful sync of a repository only records a baseline and does not notify.

### Repository modes

| Mode | Meaning |
|---|---|
| `clone` (default) | Local copy on disk, refreshed in the background. |
| `watch` (advanced) | No local copy — only change detection and notifications. |

`watch` is available in the repository form and is never selected by default. Remote branches are tracked as `origin/*`; RepoWarden never creates or switches local branches for you.

## Scheduling

- Each priority (high, normal, low) has its own interval, configured in **Settings** in minutes (minimum one minute).
- At most 1–6 repositories are checked at the same time, depending on the concurrency limit.
- Failures back off automatically, and repeated network errors switch the global status to `offline`; the app probes the connection and resumes on its own.
- When the GitHub API limit is reached, the title bar shows `rate_limited` with the reset time and PR checks resume afterwards.
- Notifications from one cycle are merged into a single system notification; the batching window (0–600 s) controls how long events are collected. The full list always goes to the log and the event history.
- A manual sync ignores the schedule and the repository pause, but obeys the concurrency limit.

## GitHub authentication

RepoWarden tries two token sources, in this order:

1. `gh auth token` when GitHub CLI is installed and signed in.
2. A manual Personal Access Token, stored in **Windows Credential Manager**.

Tokens never go into `config.json`, `state.json`, the logs or notifications. Without a token, cloning and commit/branch tracking still work for public repositories through Git; pull request tracking is paused because the unauthenticated API limit is 60 requests per hour.

Git authentication for private repositories is separate from the API token and uses your system Git credential configuration.

## Local data

Everything RepoWarden stores lives in its app config directory:

```
%APPDATA%\com.repowarden.app\
```

- `config.json` — repositories, schedule and UI settings,
- `state.json` — per-repository sync state (last commit, heads, backoff, baseline),
- `events.json` — event history,
- `config.json.corrupt-*` / `state.json.corrupt-*` — preserved copies when a file is damaged.

The settings and state files are written atomically, and a damaged file is kept aside instead of being overwritten. Local clones are stored wherever you decided to put them.

## Privacy and security

- RepoWarden never writes to GitHub: REST calls are `GET`/`HEAD`, and Git transport is read-only (no `push`).
- Tokens are read from `gh` or stored in **Windows Credential Manager**; they never appear in `config.json`, `state.json`, the logs, error messages or notifications.
- Local clones are updated only with a clean fast-forward (`ff-safe`) or a fetch (`fetch-only`). Dirty worktrees, running operations and diverged histories are skipped instead of being touched.
- Removing a repository deletes files only for clones the app created, and only after confirmation.
- External links are validated in Rust and limited to `https://github.com`.

## Troubleshooting

| Symptom | What to do |
|---|---|
| “Git was not found” | Install Git for Windows, make sure `git` is in `PATH`, restart RepoWarden. |
| “PR tracking paused: no GitHub token” | Sign in with `gh`, or paste a Personal Access Token in Settings. Branch tracking still works without it. |
| “The folder is not empty and does not contain a matching Git repository” | Pick an empty folder, or point to an existing clone whose `origin` matches the repository. |
| “The repository is unavailable or was deleted” | Check the address and your permissions, then run a manual sync to resume checks. |
| Status shows `offline` | The app probes the connection every 30 seconds and resumes automatically. |
| Status shows `rate_limited` | Wait for the reset time shown in the tooltip; PR checks resume afterwards. |
| SmartScreen blocks the installer | The build is unsigned: choose **More info → Run anyway**, or build it yourself. |
| The window disappears when closed | It was hidden in the tray. Use the tray menu to open it or quit the app; you can change this in Settings. |
| Starting the app twice does nothing | Only one instance runs; the existing window is brought to the front. |

## Building from source

Requirements: Node.js `^20.19` or `>=22.12` (required by Vite 7), Rust stable with the MSVC toolchain, and Git for Windows.

Project layout:

```
src/               Vue 3 frontend (components, i18n, theme)
src-tauri/src/     Rust backend: Tauri commands, sync, scheduler, GitHub auth
src-tauri/icons/   app icons shared by the title bar, tray and installer
locales/           pl.json and en.json message catalogs
docs/              additional documentation (adding a language)
```

```bash
npm ci
npm run tauri -- build --bundles nsis
```

The installer appears in `src-tauri/target/release/bundle/nsis/`. Use `npm run tauri -- build` if you also want the MSI package.

Useful commands:

| Command | Purpose |
|---|---|
| `npm run dev` | Vite dev server for the frontend only. |
| `npm run tauri -- dev` | Full app in development mode. |
| `npm run build` | Locale check, `vue-tsc` type check and production frontend build. |
| `npm run typecheck` | TypeScript/Vue type check only. |
| `npm run test:i18n` | Verifies that both locale catalogs have the same keys and parameters. |
| `cd src-tauri && cargo test` | Rust unit tests. |
| `cd src-tauri && cargo clippy --all-targets -- -D warnings` | Rust lints, warnings treated as errors. |

## Project documentation

Internal planning and working documents (`PLAN.md`, `SPEC.md`, `DEVLOG.md`, `AGENTS.md`) are kept in the local working copy only and are not published. [`docs/ADDING_LANGUAGE.md`](docs/ADDING_LANGUAGE.md) explains how to add a locale.

## Limitations

- Windows only; the UI and installer target Windows 11.
- Only `github.com` repositories are supported in this version.
- The app never writes to GitHub: REST calls are `GET`/`HEAD`, and Git transport is read-only.
- Release and tag tracking, GraphQL batching and config import/export are not implemented (optional stage 6 in `PLAN.md`).
- The installer is unsigned, so SmartScreen may warn on first run.

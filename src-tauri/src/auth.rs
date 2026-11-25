use crate::config::{AuthMode, ConfigStore};
use crate::i18n::Message;
use keyring::Entry;
use serde::{Deserialize, Serialize};
use std::{env, io, path::PathBuf, process::Stdio, time::Duration};
use tauri::State;
use tokio::{io::AsyncReadExt, process::Command, time::timeout};
use zeroize::{Zeroize, Zeroizing};

mod github;
pub use github::{ApiError, GitHub};
use github::{RateHeaders, API_ERROR};

const NO_TOKEN: &str = "error.no_token";
const NO_GH: &str = "error.no_gh";
const GH_NOT_AUTHENTICATED: &str = "error.gh_not_authenticated";
const VAULT_ERROR: &str = "error.vault";

pub type Secret = Zeroizing<String>;

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum Source {
    GhCli,
    Manual,
    None,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthStatus {
    connected: bool,
    source: Source,
    username: Option<String>,
    rate_limit_remaining: Option<u64>,
    rate_limit_reset: Option<u64>,
    error: Vec<Message>,
}

impl AuthStatus {
    fn new(source: Source) -> Self {
        Self {
            connected: false,
            source,
            username: None,
            rate_limit_remaining: None,
            rate_limit_reset: None,
            error: Vec::new(),
        }
    }
}

#[derive(Serialize)]
pub struct GitStatus {
    available: bool,
    version: Option<String>,
}

pub fn executable(name: &str) -> Option<PathBuf> {
    let path = env::var_os("PATH")?;
    env::split_paths(&path)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(format!("{name}.exe")))
        .find(|file| file.is_file())
}

async fn command_stdout(path: PathBuf, args: &[&str]) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
    let mut command = Command::new(&path);
    if let Some(dir) = path.parent() {
        command.current_dir(dir);
    }
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .env_remove("GH_DEBUG")
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env("GH_NO_EXTENSION_UPDATE_NOTIFIER", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GCM_INTERACTIVE", "never")
        .env("LC_ALL", "C")
        .kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(0x08000000);
    const MAX_OUTPUT: u64 = 16 * 1024;
    let mut child = command.spawn()?;
    let mut pipe = child
        .stdout
        .take()
        .ok_or_else(|| io::Error::other("Missing child stdout"))?
        .take(MAX_OUTPUT + 1);
    timeout(Duration::from_secs(5), async {
        let mut output = Zeroizing::new(Vec::with_capacity((MAX_OUTPUT + 1) as usize));
        if pipe.read_to_end(&mut output).await? as u64 > MAX_OUTPUT {
            return Ok(None);
        }
        Ok(child.wait().await?.success().then_some(output))
    })
    .await?
}

#[tauri::command]
pub async fn check_git_available() -> GitStatus {
    let version = async {
        let bytes = command_stdout(executable("git")?, &["--version"])
            .await
            .ok()??;
        let version = std::str::from_utf8(&bytes)
            .ok()?
            .trim()
            .strip_prefix("git version ")?;
        (!version.is_empty()
            && version.len() <= 80
            && version
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b".-+_".contains(&byte)))
        .then(|| version.to_owned())
    }
    .await;
    GitStatus {
        available: version.is_some(),
        version,
    }
}

fn valid_secret(value: &str) -> bool {
    !value.is_empty() && value.len() <= 1024 && value.bytes().all(|byte| byte.is_ascii_graphic())
}

pub fn scrub_secret(value: &mut String, token: &str) {
    if !token.is_empty() && value.contains(token) {
        value.zeroize();
    }
}

async fn gh_token() -> Result<Secret, &'static str> {
    let executable = executable("gh").ok_or(NO_GH)?;
    let help = command_stdout(executable.clone(), &["auth", "token", "--help"])
        .await
        .map_err(|_| GH_NOT_AUTHENTICATED)?
        .ok_or(GH_NOT_AUTHENTICATED)?;
    let mut args = vec!["auth", "token", "--hostname", "github.com"];
    // Wersje obsługujące odświeżanie mogą wykonać POST, jeśli nie podamy tej flagi.
    if help
        .split(|byte| byte.is_ascii_whitespace())
        .any(|word| word == b"--no-refresh")
    {
        args.push("--no-refresh");
    }
    let bytes = command_stdout(executable, &args)
        .await
        .map_err(|_| GH_NOT_AUTHENTICATED)?
        .ok_or(GH_NOT_AUTHENTICATED)?;
    let token = std::str::from_utf8(&bytes)
        .map_err(|_| GH_NOT_AUTHENTICATED)?
        .trim();
    valid_secret(token)
        .then(|| Zeroizing::new(token.to_owned()))
        .ok_or(GH_NOT_AUTHENTICATED)
}

fn credential() -> Result<Entry, &'static str> {
    Entry::new("RepoWarden", "github-token").map_err(|_| VAULT_ERROR)
}

async fn vault<T: Send + 'static>(
    action: impl FnOnce() -> Result<T, &'static str> + Send + 'static,
) -> Result<T, &'static str> {
    tauri::async_runtime::spawn_blocking(action)
        .await
        .map_err(|_| VAULT_ERROR)?
}

async fn resolve_token(
    mode: AuthMode,
) -> Result<(Source, Option<Secret>, Option<&'static str>), &'static str> {
    let hint = match mode {
        AuthMode::Manual => "error.manual_token_required",
        AuthMode::Auto => match gh_token().await {
            Ok(token) => return Ok((Source::GhCli, Some(token), None)),
            Err(hint) => hint,
        },
    };
    vault(move || match credential()?.get_password() {
        Ok(token) => Ok((Source::Manual, Some(Zeroizing::new(token)), None)),
        Err(keyring::Error::NoEntry) => Ok((Source::None, None, Some(hint))),
        Err(_) => Err(VAULT_ERROR),
    })
    .await
}

pub async fn api_token(mode: AuthMode) -> Result<Option<Secret>, Message> {
    Ok(resolve_token(mode).await?.1)
}

#[derive(Deserialize)]
struct Account {
    login: String,
}

#[derive(Deserialize)]
struct RateLimit {
    remaining: u64,
    reset: u64,
}

#[derive(Deserialize)]
struct Limits {
    rate: RateLimit,
}

impl GitHub {
    async fn account(&self, token: &str) -> Result<(String, RateHeaders), ApiError> {
        let response = self.get("/user", &[], Some(token), None).await?;
        let rate = RateHeaders::read(response.headers());
        let account: Account = response
            .json()
            .await
            .map_err(|_| ApiError::general(API_ERROR))?;
        if account.login.is_empty()
            || account.login.len() > 100
            || account.login.contains(token)
            || !account
                .login
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"-[]".contains(&byte))
        {
            return Err(ApiError::general(API_ERROR));
        }
        Ok((account.login, rate))
    }

    async fn verify(
        &self,
        source: Source,
        token: Option<&str>,
        hint: Option<&'static str>,
    ) -> AuthStatus {
        let mut result = AuthStatus::new(source);
        result.error.extend(hint.map(Message::from));
        let outcome = async {
            if let Some(token) = token {
                let (name, rate) = self.account(token).await?;
                result.username = Some(name);
                result.connected = true;
                result.rate_limit_remaining = rate.remaining;
                result.rate_limit_reset = rate.reset;
            }
            let limits: Limits = self
                .get("/rate_limit", &[], token, None)
                .await?
                .json()
                .await
                .map_err(|_| ApiError::general(API_ERROR))?;
            result.rate_limit_remaining = Some(limits.rate.remaining);
            result.rate_limit_reset = Some(limits.rate.reset);
            Ok::<_, ApiError>(())
        }
        .await;
        if let Err(error) = outcome {
            if error.code == github::RATE_LIMIT {
                result.rate_limit_reset =
                    self.reset_for(token.is_some()).or(result.rate_limit_reset);
            }
            result.error.push(error.into());
        }
        result
    }
}

#[tauri::command]
pub async fn verify_github_connection(
    api: State<'_, GitHub>,
    store: State<'_, ConfigStore>,
) -> Result<AuthStatus, Message> {
    let mode = store.auth_mode();
    Ok(match resolve_token(mode).await {
        Ok((source, token, hint)) => {
            api.verify(source, token.as_ref().map(|value| value.as_str()), hint)
                .await
        }
        Err(error) => AuthStatus {
            error: vec![error.into()],
            ..AuthStatus::new(Source::None)
        },
    })
}

#[tauri::command]
pub async fn set_manual_token(api: State<'_, GitHub>, token: String) -> Result<(), Message> {
    let token = Zeroizing::new(token);
    if token.trim().is_empty() {
        return Err(NO_TOKEN.into());
    }
    api.account(token.trim()).await?;
    vault(move || {
        credential()?
            .set_password(token.trim())
            .map_err(|_| VAULT_ERROR)
    })
    .await?;
    Ok(())
}

#[tauri::command]
pub async fn clear_manual_token() -> Result<(), Message> {
    vault(|| match credential()?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(_) => Err(VAULT_ERROR),
    })
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::{Method, Url};
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        thread,
    };

    #[test]
    fn verifies_account_and_limit_and_rejects_writes() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let reset = chrono::Utc::now().timestamp() as u64 + 300;
        let server = thread::spawn(move || {
            let limit_body =
                format!(r#"{{"rate":{{"limit":5000,"remaining":200,"reset":{reset}}}}}"#);
            for (path, body) in [
                ("/user", r#"{"login":"sample-account"}"#),
                ("/rate_limit", limit_body.as_str()),
            ] {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut reader = BufReader::new(&mut stream);
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                assert_eq!(line.trim_end(), format!("GET {path} HTTP/1.1"));
                let mut authorized = false;
                loop {
                    line.clear();
                    if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                        break;
                    }
                    authorized |= line.trim_end() == "authorization: Bearer fixture";
                }
                assert!(authorized);
                let rate_headers = if path == "/rate_limit" {
                    format!("x-ratelimit-limit: 5000\r\nx-ratelimit-remaining: 200\r\nx-ratelimit-reset: {reset}\r\n")
                } else {
                    String::new()
                };
                write!(stream, "HTTP/1.1 200 OK\r\n{rate_headers}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            }
        });
        tauri::async_runtime::block_on(async {
            let api = GitHub::with_base(base).unwrap();
            assert!(api
                .request(Method::POST, "/user", &[], None, None)
                .await
                .is_err());
            let result = api.verify(Source::Manual, Some("fixture"), None).await;
            assert_eq!(api.reset_at(), Some(reset));
            assert!(result.connected);
            assert_eq!(result.username.as_deref(), Some("sample-account"));
            assert_eq!(result.rate_limit_remaining, Some(200));
            assert_eq!(result.rate_limit_reset, Some(reset));
            assert!(!serde_json::to_string(&result).unwrap().contains("fixture"));
        });
        server.join().unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn windows_credential_roundtrip() {
        let target = format!("RepoWarden-test-{}", std::process::id());
        let entry = Entry::new_with_target(&target, "RepoWarden", "github-token").unwrap();
        let value = "synthetic-test-value";
        entry.set_password(value).unwrap();
        let result = Entry::new_with_target(&target, "RepoWarden", "github-token")
            .and_then(|entry| entry.get_password());
        entry.delete_credential().unwrap();
        assert!(result.is_ok_and(|value_read| value_read == value));
        assert!(matches!(entry.get_password(), Err(keyring::Error::NoEntry)));
    }
}

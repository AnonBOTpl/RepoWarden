use crate::config::{AuthMode, ConfigStore};
use crate::i18n::Message;
use keyring::Entry;
use reqwest::{header, Client, Method, Response, StatusCode, Url};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::{env, io, path::PathBuf, process::Stdio, time::Duration};
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::{process::Command, time::timeout};
use zeroize::Zeroizing;

const NO_TOKEN: &str = "error.no_token";
const NO_GH: &str = "error.no_gh";
const GH_NOT_AUTHENTICATED: &str = "error.gh_not_authenticated";
const VAULT_ERROR: &str = "error.vault";
const INVALID_TOKEN: &str = "error.invalid_token";
const API_ERROR: &str = "error.api";
const NETWORK_ERROR: &str = "error.network";
const RATE_LIMIT: &str = "error.rate_limit";

type Secret = Zeroizing<String>;

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum Source {
    GhCli,
    Manual,
    None,
}

#[derive(Clone, Copy, Serialize, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
enum GlobalStatus {
    Idle,
    Error,
    Offline,
    RateLimited,
}

#[derive(Debug)]
struct ApiError {
    code: &'static str,
    status: GlobalStatus,
}

impl ApiError {
    fn general(code: &'static str) -> Self {
        Self {
            code,
            status: GlobalStatus::Error,
        }
    }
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
    let output = timeout(Duration::from_secs(5), command.output()).await??;
    let stdout = Zeroizing::new(output.stdout);
    Ok(output.status.success().then_some(stdout))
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

struct GitHub {
    client: Client,
    base: Url,
}

#[derive(Deserialize)]
struct Account {
    login: String,
}

#[derive(Deserialize)]
struct RateLimit {
    limit: u64,
    remaining: u64,
    reset: u64,
}

#[derive(Deserialize)]
struct Limits {
    rate: RateLimit,
}

impl GitHub {
    fn new() -> Result<Self, ApiError> {
        build_client().map(|client| Self {
            client,
            base: Url::parse("https://api.github.com/").expect("Stały adres API GitHub"),
        })
    }

    async fn request(
        &self,
        method: Method,
        endpoint: &str,
        token: Option<&str>,
    ) -> Result<Response, ApiError> {
        if method != Method::GET && method != Method::HEAD {
            return Err(ApiError::general(API_ERROR));
        }
        let mut url = self.base.clone();
        url.set_path(endpoint);
        let mut request = self.client.request(method, url);
        if let Some(token) = token {
            if !valid_secret(token) {
                return Err(ApiError::general(INVALID_TOKEN));
            }
            let bearer = Zeroizing::new(format!("Bearer {token}"));
            let mut authorization = header::HeaderValue::from_str(&bearer)
                .map_err(|_| ApiError::general(INVALID_TOKEN))?;
            authorization.set_sensitive(true);
            request = request.header(header::AUTHORIZATION, authorization);
        }
        let response = request.send().await.map_err(|_| ApiError {
            code: NETWORK_ERROR,
            status: GlobalStatus::Offline,
        })?;
        match response.status() {
            StatusCode::UNAUTHORIZED if token.is_some() => {
                return Err(ApiError::general(INVALID_TOKEN))
            }
            status if rate_limited(status, response.headers()) => {
                return Err(ApiError {
                    code: RATE_LIMIT,
                    status: GlobalStatus::RateLimited,
                });
            }
            status if !status.is_success() => return Err(ApiError::general(API_ERROR)),
            _ => {}
        }
        Ok(response)
    }

    async fn get_json<T: DeserializeOwned>(
        &self,
        endpoint: &str,
        token: Option<&str>,
    ) -> Result<T, ApiError> {
        self.request(Method::GET, endpoint, token)
            .await?
            .json()
            .await
            .map_err(|_| ApiError::general(API_ERROR))
    }

    async fn account(&self, token: &str) -> Result<String, ApiError> {
        let account: Account = self.get_json("/user", Some(token)).await?;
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
        Ok(account.login)
    }

    async fn verify(
        &self,
        source: Source,
        token: Option<&str>,
        hint: Option<&'static str>,
    ) -> (AuthStatus, GlobalStatus) {
        let mut result = AuthStatus::new(source);
        result.error.extend(hint.map(Message::from));
        let outcome = async {
            if let Some(token) = token {
                result.username = Some(self.account(token).await?);
                result.connected = true;
            }
            let limits: Limits = self.get_json("/rate_limit", token).await?;
            let rate = limits.rate;
            result.rate_limit_remaining = Some(rate.remaining);
            result.rate_limit_reset = Some(rate.reset);
            Ok::<_, ApiError>(
                if token.is_some()
                    && (rate.remaining < 50 || rate.remaining.saturating_mul(20) < rate.limit)
                {
                    GlobalStatus::RateLimited
                } else {
                    GlobalStatus::Idle
                },
            )
        }
        .await;
        match outcome {
            Ok(status) => (result, status),
            Err(error) => {
                result.error.push(error.code.into());
                (result, error.status)
            }
        }
    }
}

fn build_client() -> Result<Client, ApiError> {
    Client::builder()
        .user_agent("RepoWarden")
        .default_headers(header::HeaderMap::from_iter([
            (
                header::ACCEPT,
                header::HeaderValue::from_static("application/vnd.github+json"),
            ),
            (
                header::HeaderName::from_static("x-github-api-version"),
                header::HeaderValue::from_static("2022-11-28"),
            ),
        ]))
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|_| ApiError::general(API_ERROR))
}

fn rate_limited(status: StatusCode, headers: &header::HeaderMap) -> bool {
    status == StatusCode::TOO_MANY_REQUESTS
        || status == StatusCode::FORBIDDEN
            && (headers.contains_key(header::RETRY_AFTER)
                || headers
                    .get("x-ratelimit-remaining")
                    .is_some_and(|value| value == "0"))
}

#[tauri::command]
pub async fn verify_github_connection(
    app: AppHandle,
    store: State<'_, ConfigStore>,
) -> Result<AuthStatus, Message> {
    let mode = store.auth_mode();
    let (result, status) = match resolve_token(mode).await {
        Ok((source, token, hint)) => match GitHub::new() {
            Ok(api) => {
                api.verify(source, token.as_ref().map(|value| value.as_str()), hint)
                    .await
            }
            Err(error) => (
                AuthStatus {
                    error: hint
                        .into_iter()
                        .chain([error.code])
                        .map(Message::from)
                        .collect(),
                    ..AuthStatus::new(source)
                },
                error.status,
            ),
        },
        Err(error) => (
            AuthStatus {
                error: vec![error.into()],
                ..AuthStatus::new(Source::None)
            },
            GlobalStatus::Error,
        ),
    };
    let operations = app.state::<crate::repositories::RepoOperations>();
    if let Ok(_idle) = operations.begin_change() {
        let _ = app.emit("app://sync-status", status);
    }
    Ok(result)
}

#[tauri::command]
pub async fn set_manual_token(token: String) -> Result<(), Message> {
    let token = Zeroizing::new(token);
    if token.trim().is_empty() {
        return Err(NO_TOKEN.into());
    }
    let api = GitHub::new().map_err(|error| error.code)?;
    api.account(token.trim())
        .await
        .map_err(|error| error.code)?;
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
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        thread,
    };

    #[test]
    fn verifies_account_and_limit_and_rejects_writes() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let server = thread::spawn(move || {
            for (path, body) in [
                ("/user", r#"{"login":"sample-account"}"#),
                (
                    "/rate_limit",
                    r#"{"rate":{"limit":5000,"remaining":200,"reset":1800000000}}"#,
                ),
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
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            }
        });
        tauri::async_runtime::block_on(async {
            let api = GitHub {
                client: build_client().unwrap(),
                base,
            };
            assert!(api.request(Method::POST, "/user", None).await.is_err());
            let (result, status) = api.verify(Source::Manual, Some("fixture"), None).await;
            assert_eq!(status, GlobalStatus::RateLimited);
            assert!(result.connected);
            assert_eq!(result.username.as_deref(), Some("sample-account"));
            assert_eq!(result.rate_limit_remaining, Some(200));
            assert_eq!(result.rate_limit_reset, Some(1800000000));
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

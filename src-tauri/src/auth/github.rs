use super::valid_secret;
use crate::{git, i18n::Message};
use reqwest::{header, Client, Method, Response, StatusCode, Url};
use std::{
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};
use tokio::sync::Mutex;
use zeroize::Zeroizing;

#[cfg(test)]
mod tests;

const API_BASE: &str = "https://api.github.com/";
const SITE_URL: &str = "https://github.com/";
const MIN_BACKOFF: u64 = 60;
const MAX_BACKOFF: u64 = 3600;
const MAX_ERROR_BODY: usize = 16 * 1024;

pub(super) const API_ERROR: &str = "error.api";
const NETWORK_ERROR: &str = "error.network";
pub(super) const RATE_LIMIT: &str = "error.rate_limit";
const INVALID_TOKEN: &str = "error.invalid_token";
const REDIRECT: &str = "error.api_redirect";

#[derive(Debug)]
pub struct ApiError {
    pub code: &'static str,
    repo_name: Option<String>,
}

impl ApiError {
    pub(super) fn general(code: &'static str) -> Self {
        Self {
            code,
            repo_name: None,
        }
    }
}

impl From<ApiError> for Message {
    fn from(error: ApiError) -> Self {
        match error.repo_name {
            Some(name) => Self::with("error.api_redirect_named", "name", name),
            None => error.code.into(),
        }
    }
}

pub struct GitHub {
    client: Client,
    base: Url,
    rate: Mutex<RateState>,
    blocked_until: AtomicU64,
    anonymous_blocked_until: AtomicU64,
    secondary_until: AtomicU64,
}

#[derive(Default)]
struct RateState {
    last: RateHeaders,
    secondary_backoff: u64,
}

#[derive(Default)]
pub(super) struct RateHeaders {
    pub remaining: Option<u64>,
    pub reset: Option<u64>,
    limit: Option<u64>,
}

impl RateHeaders {
    pub(super) fn read(headers: &header::HeaderMap) -> Self {
        Self {
            remaining: number(headers, "x-ratelimit-remaining"),
            reset: number(headers, "x-ratelimit-reset"),
            limit: number(headers, "x-ratelimit-limit"),
        }
    }

    fn below_reserve(&self) -> bool {
        self.remaining.is_some_and(|remaining| {
            remaining < 50
                || self
                    .limit
                    .is_some_and(|limit| u128::from(remaining) * 20 < u128::from(limit))
        })
    }
}

impl GitHub {
    pub fn new() -> Result<Self, ApiError> {
        Self::with_base(Url::parse(API_BASE).expect("Stały adres API GitHub"))
    }

    pub(super) fn with_base(base: Url) -> Result<Self, ApiError> {
        let client = Client::builder()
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
            .retry(reqwest::retry::never())
            .timeout(Duration::from_secs(10))
            .build()
            .map_err(|_| ApiError::general(API_ERROR))?;
        Ok(Self {
            client,
            base,
            rate: Mutex::default(),
            blocked_until: AtomicU64::new(0),
            anonymous_blocked_until: AtomicU64::new(0),
            secondary_until: AtomicU64::new(0),
        })
    }

    pub fn reset_at(&self) -> Option<u64> {
        self.reset_for(true)
    }

    fn primary_deadline(&self, authenticated: bool) -> &AtomicU64 {
        if authenticated {
            &self.blocked_until
        } else {
            &self.anonymous_blocked_until
        }
    }

    pub(super) fn reset_for(&self, authenticated: bool) -> Option<u64> {
        let deadline = self
            .primary_deadline(authenticated)
            .load(Ordering::Relaxed)
            .max(self.secondary_until.load(Ordering::Relaxed));
        (deadline > now()).then_some(deadline)
    }

    pub async fn probe(&self) -> bool {
        self.probe_at(SITE_URL).await
    }

    pub(super) async fn probe_at(&self, url: &str) -> bool {
        self.client.head(url).send().await.is_ok()
    }

    pub async fn explain_git_error(&self, remote: &git::Remote<'_>, error: Message) -> Message {
        if error.code != git::MOVE_CANDIDATE {
            return error;
        }
        let mut site = Url::parse(SITE_URL).expect("Stały adres GitHub");
        site.set_path(&format!("/{}/{}", remote.owner, remote.repo));
        self.repository_move_at(site, remote)
            .await
            .unwrap_or_else(|| git::REDIRECT.into())
    }

    async fn repository_move_at(&self, request: Url, remote: &git::Remote<'_>) -> Option<Message> {
        // The public site can name a move even with REST disabled. Never follow it or send a token.
        let response = self.client.head(request.clone()).send().await.ok()?;
        if !permanent_redirect(response.status()) {
            return None;
        }
        let url = redirect_url(response.headers(), &request)?;
        let mut segments = url.path_segments()?;
        let (owner, repo) = (segments.next()?, segments.next()?);
        if segments.next().is_some()
            || !git::Remote::valid_name(owner)
            || !git::Remote::valid_name(repo)
            || owner.eq_ignore_ascii_case(remote.owner) && repo.eq_ignore_ascii_case(remote.repo)
        {
            return None;
        }
        Some(Message::with(
            git::REDIRECT_NAMED,
            "name",
            format!("{owner}/{repo}"),
        ))
    }

    pub async fn get(
        &self,
        endpoint: &str,
        query: &[(&str, &str)],
        token: Option<&str>,
        etag: Option<&str>,
    ) -> Result<Response, ApiError> {
        self.request(Method::GET, endpoint, query, token, etag)
            .await
    }

    pub(super) async fn request(
        &self,
        method: Method,
        endpoint: &str,
        query: &[(&str, &str)],
        token: Option<&str>,
        etag: Option<&str>,
    ) -> Result<Response, ApiError> {
        if method != Method::GET && method != Method::HEAD {
            return Err(ApiError::general(API_ERROR));
        }
        // Kontrola i reakcja na odpowiedź muszą być atomowe względem pozostałych żądań REST.
        let mut shared = self.rate.lock().await;
        let authenticated = token.is_some();
        if self.reset_for(authenticated).is_some() {
            return Err(ApiError::general(RATE_LIMIT));
        }
        let mut url = self.base.clone();
        url.set_path(endpoint);
        let mut request = self.client.request(method, url).query(query);
        if let Some(etag) = etag {
            let etag =
                header::HeaderValue::from_str(etag).map_err(|_| ApiError::general(API_ERROR))?;
            request = request.header(header::IF_NONE_MATCH, etag);
        }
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

        let mut response = request
            .send()
            .await
            .map_err(|_| ApiError::general(NETWORK_ERROR))?;
        let status = response.status();
        shared.last = RateHeaders::read(response.headers());
        let rate = &shared.last;
        let now = now();
        let is_throttle_status = matches!(
            status,
            StatusCode::FORBIDDEN | StatusCode::TOO_MANY_REQUESTS
        );
        let primary = is_throttle_status && rate.remaining == Some(0);
        let has_retry = response.headers().contains_key(header::RETRY_AFTER);
        let retry = retry_after(response.headers(), now);
        if rate.below_reserve() {
            let deadline = rate.reset.filter(|reset| *reset > now).or(retry);
            self.primary_deadline(authenticated).fetch_max(
                deadline.unwrap_or_else(|| now.saturating_add(MIN_BACKOFF)),
                Ordering::Relaxed,
            );
        }
        let secondary = !primary
            && (status == StatusCode::TOO_MANY_REQUESTS
                || status == StatusCode::FORBIDDEN
                    && (has_retry || mentions_secondary_limit(&mut response).await));
        if secondary {
            shared.secondary_backoff = shared
                .secondary_backoff
                .saturating_mul(2)
                .clamp(MIN_BACKOFF, MAX_BACKOFF);
            self.secondary_until.fetch_max(
                now.saturating_add(shared.secondary_backoff),
                Ordering::Relaxed,
            );
        }
        if primary || secondary {
            if let Some(retry) = retry {
                let deadline = if secondary {
                    &self.secondary_until
                } else {
                    self.primary_deadline(authenticated)
                };
                deadline.fetch_max(retry, Ordering::Relaxed);
            }
            return Err(ApiError::general(RATE_LIMIT));
        }
        if status.is_success() || status == StatusCode::NOT_MODIFIED {
            shared.secondary_backoff = 0;
            return Ok(response);
        }
        Err(match status {
            StatusCode::UNAUTHORIZED => ApiError::general(INVALID_TOKEN),
            StatusCode::FORBIDDEN => ApiError::general("error.api_forbidden"),
            StatusCode::NOT_FOUND => ApiError::general("error.api_not_found"),
            status if permanent_redirect(status) => ApiError {
                code: REDIRECT,
                repo_name: redirect_name(response.headers(), token),
            },
            status if status.is_redirection() => ApiError::general("error.api_redirect_temporary"),
            _ => ApiError::general(API_ERROR),
        })
    }
}

fn now() -> u64 {
    chrono::Utc::now().timestamp().max(0) as u64
}

fn number(headers: &header::HeaderMap, name: &str) -> Option<u64> {
    headers.get(name)?.to_str().ok()?.trim().parse().ok()
}

fn retry_after(headers: &header::HeaderMap, now: u64) -> Option<u64> {
    let value = headers.get(header::RETRY_AFTER)?.to_str().ok()?.trim();
    let deadline = value.parse::<u64>().ok().map_or_else(
        || {
            u64::try_from(
                chrono::DateTime::parse_from_rfc2822(value)
                    .ok()?
                    .timestamp(),
            )
            .ok()
        },
        |seconds| Some(now.saturating_add(seconds)),
    )?;
    (deadline > now).then_some(deadline)
}

async fn mentions_secondary_limit(response: &mut Response) -> bool {
    let mut body = Vec::new();
    while body.len() < MAX_ERROR_BODY {
        let Ok(Some(chunk)) = response.chunk().await else {
            break;
        };
        let take = chunk.len().min(MAX_ERROR_BODY - body.len());
        body.extend_from_slice(&chunk[..take]);
    }
    body.make_ascii_lowercase();
    [b"secondary rate limit".as_slice(), b"abuse detection"]
        .iter()
        .any(|phrase| body.windows(phrase.len()).any(|part| part == *phrase))
}

fn permanent_redirect(status: StatusCode) -> bool {
    matches!(
        status,
        StatusCode::MOVED_PERMANENTLY | StatusCode::PERMANENT_REDIRECT
    )
}

fn redirect_url(headers: &header::HeaderMap, base: &Url) -> Option<Url> {
    let location = headers.get(header::LOCATION)?.to_str().ok()?;
    let url = base.join(location).ok()?;
    (url.origin() == base.origin() && url.username().is_empty() && url.password().is_none())
        .then_some(url)
}

fn redirect_name(headers: &header::HeaderMap, token: Option<&str>) -> Option<String> {
    let url = redirect_url(headers, &Url::parse(API_BASE).ok()?)?;
    let mut segments = url.path_segments()?;
    // GitHub może zwrócić jedynie /repositories/{id}. To nie jest nazwa repozytorium.
    if segments.next()? != "repos" {
        return None;
    }
    let owner = segments.next()?;
    let repo = segments.next()?;
    if !git::Remote::valid_name(owner) || !git::Remote::valid_name(repo) {
        return None;
    }
    let name = format!("{owner}/{repo}");
    (!token.is_some_and(|token| name.contains(token))).then_some(name)
}

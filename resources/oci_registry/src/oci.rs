// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use crate::discovery_cache::{self, Candidate, Freshness, Index, Page, Scan, Store};
use oci_client::Reference;
use reqwest::{
    StatusCode, Url,
    header::{ACCEPT, AGE, CACHE_CONTROL, DATE, ETAG, EXPIRES, IF_NONE_MATCH, LINK, VARY, WWW_AUTHENTICATE},
};
use rust_i18n::t;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, path::Path, sync::Arc, time::{Duration, SystemTime}};
use tokio::time::{Instant, sleep_until, timeout_at};

const INDEX: &str = "application/vnd.oci.image.index.v1+json";
pub(crate) const IMAGE: &str = "application/vnd.oci.image.manifest.v1+json";
pub(crate) const ARTIFACT: &str = "application/vnd.microsoft.dsc.resource.v1+zip";
const LIMIT: usize = 8 * 1024 * 1024;
const HEAD_PROBE_TIMEOUT: Duration = Duration::from_secs(2);
// The Discover and Installer extension manifests both allow 300 seconds.
pub(crate) const EXTENSION_TIMEOUT: Duration = Duration::from_secs(300);
const RESPONSE_HEADROOM: Duration = Duration::from_secs(1);

#[cfg(not(windows))]
static TLS_PROVIDER: std::sync::LazyLock<Result<(), String>> = std::sync::LazyLock::new(|| {
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        rustls::crypto::aws_lc_rs::default_provider()
            .install_default()
            .map_err(|_| t!("oci.crypto").to_string())?;
    }
    Ok(())
});

pub(crate) fn retry_deadline(started: Instant, configured: Duration) -> Instant {
    started + configured.min(EXTENSION_TIMEOUT.saturating_sub(RESPONSE_HEADROOM))
}

pub fn registry_url(location: &str) -> Result<Url, String> {
    let url = Url::parse(&if location.contains("://") {
        location.to_string()
    } else {
        format!("https://{location}")
    })
    .map_err(|_| t!("oci.location").to_string())?;
    let loopback = url.host_str().is_some_and(|host| {
        host == "localhost"
            || host == "[::1]"
            || host
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback())
    });
    if url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.path() != "/"
        || !(url.scheme() == "https" || (url.scheme() == "http" && loopback))
    {
        return Err(t!("oci.location").to_string());
    }
    Ok(url)
}

fn transport_error<T>(_: T) -> String {
    // Registry-controlled response bodies can contain credentials.
    t!("oci.transport").to_string()
}

/// An HTTP client that retries registry requests throttled with HTTP 429.
#[derive(Debug)]
pub(crate) struct Http {
    client: reqwest::Client,
    retries: u32,
    retry_deadline: Instant,
    debug: fn(&str),
}

#[derive(Debug)]
pub(crate) struct Response<'a> {
    inner: reqwest::Response,
    retry: Option<&'a Http>,
    received: SystemTime,
    delay: Duration,
}

impl Response<'_> {
    pub(crate) fn status(&self) -> StatusCode {
        self.inner.status()
    }

    pub(crate) fn headers(&self) -> &reqwest::header::HeaderMap {
        self.inner.headers()
    }

    pub(crate) fn is_retry(&self) -> bool {
        self.retry.is_some()
    }

    pub(crate) async fn read_body<T>(
        self,
        read: impl AsyncFnOnce(reqwest::Response) -> Result<T, String>,
    ) -> Result<T, String> {
        if let Some(http) = self.retry {
            if Instant::now() >= http.retry_deadline {
                return Err(http.retry_deadline_error());
            }
            timeout_at(http.retry_deadline, read(self.inner))
                .await
                .map_err(|_| http.retry_deadline_error())?
        } else {
            read(self.inner).await
        }
    }
}

fn emit_debug(message: &str) {
    eprintln!("{}", json!({"debug": message}));
}

fn initial_retry_delay() -> Duration {
    #[cfg(test)]
    if let Ok(delay) = tests::RETRY_DELAY.try_with(|delay| *delay) {
        return delay;
    }
    use std::hash::{BuildHasher, Hasher};
    // Each RandomState is seeded with fresh random keys, which is sufficient for jitter.
    let random = std::collections::hash_map::RandomState::new().build_hasher().finish();
    Duration::from_millis(500 + random % 501)
}

impl Http {
    fn retry_deadline_error(&self) -> String {
        let error = t!("oci.retryDeadline");
        (self.debug)(&error);
        error.to_string()
    }

    /// Sends a request built by `request`, retrying only HTTP 429 responses with exponential backoff.
    ///
    /// # Errors
    ///
    /// Returns an error when the request fails or the registry is still throttling after all retries.
    /// The shared deadline also bounds retry backoff, headers, and reads of a retried response body.
    pub(crate) async fn send(
        &self,
        request: impl Fn(&reqwest::Client) -> reqwest::RequestBuilder,
    ) -> Result<Response<'_>, String> {
        self.send_with_retry_context(false, request).await
    }

    pub(crate) async fn send_with_retry_context(
        &self,
        continuing_retry: bool,
        request: impl Fn(&reqwest::Client) -> reqwest::RequestBuilder,
    ) -> Result<Response<'_>, String> {
        let mut delay: Option<Duration> = None;
        for remaining in (0..=self.retries).rev() {
            let request = request(&self.client);
            let is_retry = continuing_retry || delay.is_some();
            let sent = Instant::now();
            let response = if is_retry {
                if Instant::now() >= self.retry_deadline {
                    return Err(self.retry_deadline_error());
                }
                timeout_at(self.retry_deadline, request.send())
                    .await
                    .map_err(|_| self.retry_deadline_error())?
            } else {
                request.send().await
            }
            .map_err(transport_error)?;
            if response.status() != StatusCode::TOO_MANY_REQUESTS {
                return Ok(Response {
                    inner: response, retry: is_retry.then_some(self),
                    received: SystemTime::now(), delay: sent.elapsed(),
                });
            }
            if remaining == 0 {
                break;
            }
            let next = delay.map_or_else(initial_retry_delay, |delay| delay.saturating_mul(2));
            let retry_at = Instant::now() + next;
            if retry_at >= self.retry_deadline {
                return Err(self.retry_deadline_error());
            }
            (self.debug)(&t!("oci.retry", delay = next.as_millis(), remaining = remaining - 1));
            sleep_until(retry_at).await;
            delay = Some(next);
        }
        Err(t!("oci.rateLimited", retries = self.retries).to_string())
    }
}

pub(crate) fn http_client(retries: u32, retry_deadline: Instant) -> Result<Http, String> {
    #[cfg(not(windows))]
    TLS_PROVIDER.as_ref().map_err(Clone::clone)?;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(transport_error)?;
    Ok(Http { client, retries, retry_deadline, debug: emit_debug })
}

fn invalid() -> String {
    t!("oci.document").to_string()
}

fn digest_valid(digest: &str) -> bool {
    digest.strip_prefix("sha256:").is_some_and(|hex| {
        hex.len() == 64 && hex.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    })
}

pub(crate) fn descriptor_valid(descriptor: &Value) -> bool {
    descriptor["digest"].as_str().is_some_and(digest_valid)
        && descriptor["size"].as_u64().is_some_and(|size| size > 0)
}

pub(crate) fn identity(document: &Value) -> Result<(&str, &str), String> {
    if document["schemaVersion"] != 2 || document["artifactType"] != ARTIFACT {
        return Err(invalid());
    }
    let name = document["annotations"]["com.microsoft.dsc.resource.id"]
        .as_str()
        .ok_or_else(invalid)?;
    let version = document["annotations"]["com.microsoft.dsc.version"]
        .as_str()
        .ok_or_else(invalid)?;
    let (namespace, resource) = name.split_once('/').ok_or_else(invalid)?;
    if namespace.is_empty()
        || resource.is_empty()
        || resource.contains('/')
        || semver::Version::parse(version).is_err()
    {
        return Err(invalid());
    }
    Ok((name, version))
}

fn host_platform() -> Result<(&'static str, &'static str), String> {
    let os = match std::env::consts::OS {
        "windows" => "windows",
        "linux" => "linux",
        "macos" => "darwin",
        _ => return Err(t!("oci.platform").to_string()),
    };
    let arch = match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        _ => return Err(t!("oci.platform").to_string()),
    };
    Ok((os, arch))
}

fn select_child<'a>(index: &'a Value, platform: (&str, &str)) -> Result<Option<&'a Value>, String> {
    identity(index)?;
    let children = index["manifests"]
        .as_array()
        .filter(|children| !children.is_empty())
        .ok_or_else(invalid)?;
    let mut platforms = BTreeSet::new();
    let mut selected = None;
    for child in children {
        let os = child["platform"]["os"].as_str().ok_or_else(invalid)?;
        let arch = child["platform"]["architecture"]
            .as_str()
            .ok_or_else(invalid)?;
        if child["mediaType"] != IMAGE
            || !descriptor_valid(child)
            || !matches!(os, "windows" | "linux" | "darwin")
            || !matches!(arch, "amd64" | "arm64")
            || !platforms.insert((os, arch))
        {
            return Err(invalid());
        }
        if (os, arch) == platform {
            selected = Some(child);
        }
    }
    Ok(selected)
}

async fn anonymous_token(
    http: &Http,
    base: &Url,
    response: &Response<'_>,
    scope: Option<&str>,
) -> Result<(String, bool), String> {
    let header = match bearer_challenge(response) {
        Some(header) => header,
        None => response
            .headers()
            .get(WWW_AUTHENTICATE)
            .ok_or_else(|| t!("oci.catalog", status = 401).to_string())?
            .to_str()
            .map_err(transport_error)?,
    };
    for challenge in http_auth::parser::ChallengeParser::new(header) {
        let challenge = challenge.map_err(transport_error)?;
        if !challenge.scheme.eq_ignore_ascii_case("Bearer") {
            continue;
        }
        let parameter = |name: &str| {
            challenge
                .params
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case(name))
                .map(|(_, value)| value.to_unescaped())
        };
        let mut realm =
            Url::parse(&parameter("realm").ok_or_else(invalid)?).map_err(transport_error)?;
        if !realm.username().is_empty()
            || realm.password().is_some()
            || (realm.scheme() != "https"
                && !(realm.scheme() == "http" && realm.origin() == base.origin()))
        {
            return Err(t!("oci.token").to_string());
        }
        {
            let mut query = realm.query_pairs_mut();
            if let Some(value) = parameter("service") {
                query.append_pair("service", &value);
            }
            if let Some(value) = scope.map(str::to_string).or_else(|| parameter("scope")) {
                query.append_pair("scope", &value);
            }
        }
        let grant = http.send_with_retry_context(response.is_retry(), |client| client.get(realm.clone())).await?;
        if !grant.status().is_success() {
            return Err(t!("oci.token").to_string());
        }
        let is_retry = grant.is_retry();
        let value = limited_json(grant).await?;
        return value
            .get("token")
            .or_else(|| value.get("access_token"))
            .and_then(Value::as_str)
            .filter(|token| !token.is_empty())
            .map(|token| (token.to_string(), is_retry))
            .ok_or_else(|| t!("oci.token").to_string());
    }
    Err(t!("oci.token").to_string())
}

fn bearer_challenge<'a>(response: &'a Response<'_>) -> Option<&'a str> {
    response.headers().get_all(WWW_AUTHENTICATE).iter()
        .filter_map(|header| header.to_str().ok())
        .find(|header| http_auth::parser::ChallengeParser::new(header)
            .any(|challenge| challenge.is_ok_and(|challenge| challenge.scheme.eq_ignore_ascii_case("Bearer"))))
}

/// Returns the bearer token used to pull from a repository, negotiating an anonymous token when required.
pub(crate) async fn pull_token(
    http: &Http,
    base: &Url,
    reference: &Reference,
    token: Option<&str>,
) -> Result<Option<String>, String> {
    if let Some(token) = token {
        return Ok(Some(token.to_string()));
    }
    let url = base.join("v2/").map_err(transport_error)?;
    let response = http.send(|client| client.get(url.clone())).await?;
    let status = response.status();
    // Registries may advertise a Bearer challenge on a successful probe; honor it like oci-client did.
    if (status.is_success() && bearer_challenge(&response).is_none())
        || (status == StatusCode::UNAUTHORIZED && !response.headers().contains_key(WWW_AUTHENTICATE)) {
        return Ok(None);
    }
    if !status.is_success() && status != StatusCode::UNAUTHORIZED {
        return Err(transport_error(status));
    }
    let scope = format!("repository:{}:pull", reference.repository());
    anonymous_token(http, base, &response, Some(&scope)).await.map(|(token, _)| Some(token))
}

fn bearer(request: reqwest::RequestBuilder, token: Option<&str>) -> reqwest::RequestBuilder {
    match token {
        Some(token) => request.bearer_auth(token),
        None => request,
    }
}

pub(crate) async fn send_repository<'a>(
    http: &'a Http,
    base: &Url,
    reference: &Reference,
    token: &mut Option<Arc<str>>,
    request: impl Fn(&reqwest::Client) -> reqwest::RequestBuilder,
) -> Result<Response<'a>, String> {
    let response = http.send(|client| bearer(request(client), token.as_deref())).await?;
    if token.is_some()
        || response.status() != StatusCode::UNAUTHORIZED
        || bearer_challenge(&response).is_none()
    {
        return Ok(response);
    }
    let scope = format!("repository:{}:pull", reference.repository());
    let (grant, continuing_retry) = anonymous_token(http, base, &response, Some(&scope)).await?;
    *token = Some(grant.into());
    http.send_with_retry_context(continuing_retry, |client| bearer(request(client), token.as_deref())).await
}

pub(crate) fn repository_url(base: &Url, reference: &Reference, path: &[&str]) -> Result<Url, String> {
    let mut url = base.clone();
    url.path_segments_mut()
        .map_err(|()| invalid())?
        .clear()
        .push("v2")
        .extend(reference.repository().split('/'))
        .extend(path);
    Ok(url)
}

async fn list_tags(
    http: &Http,
    base: &Url,
    reference: &Reference,
    token: &mut Option<Arc<str>>,
    last: Option<&str>,
    scan: &mut Option<&mut Scan>,
) -> Result<Vec<String>, String> {
    let mut url = repository_url(base, reference, &["tags", "list"])?;
    {
        let mut query = url.query_pairs_mut();
        query.append_pair("n", "100");
        if let Some(last) = last {
            query.append_pair("last", last);
        }
    }
    let previous = scan.as_ref().and_then(|scan| scan.previous.pages.get(url.as_str()));
    let response = send_repository(http, base, reference, token, |client|
        conditional(client.get(url.clone()), previous.and_then(|page| page.etag.as_deref()))).await?;
    let (page, cacheable) = read_page(response, previous, discovery_cache::TTL).await?;
    let tags = match page.document.get("tags") {
        Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(tags)) => tags
            .iter()
            .map(|tag| tag.as_str().map(str::to_string).ok_or_else(invalid))
            .collect(),
        _ => Err(invalid()),
    }?;
    record_page(scan, &url, page, "tags", cacheable, token.as_deref());
    Ok(tags)
}

async fn catalog(
    http: &Http,
    base: &Url,
    token: Option<&str>,
    scan: &mut Option<&mut Scan>,
    mut warn: impl FnMut(&str) -> Result<(), String>,
) -> Result<(BTreeSet<String>, Option<String>), String> {
    let mut next = Some(base.join("v2/_catalog?n=100").map_err(transport_error)?);
    let mut pages = BTreeSet::new();
    let mut repositories = BTreeSet::new();
    let mut catalog_token = token.map(str::to_string);
    while let Some(url) = next.take() {
        let result = async {
            if url.origin() != base.origin()
                || url.path() != "/v2/_catalog"
                || !pages.insert(url.to_string())
            {
                return Err(t!("oci.pagination").to_string());
            }
            let previous = scan.as_ref().and_then(|scan| scan.previous.pages.get(url.as_str()));
            let (page, cacheable) = if let Some(page) = previous.filter(|_| scan.as_ref().is_some_and(|scan| scan.reuse_catalog)) {
                (page.clone(), true)
            } else {
                fetch_catalog_page(http, base, &url, &mut catalog_token, previous).await?
            };
            let entries = page.document["repositories"].as_array().ok_or_else(invalid)?;
            for entry in entries {
                let Some(repository) = entry.as_str() else {
                    warn(&invalid())?;
                    continue;
                };
                if repository.starts_with("dsc/resource/") {
                    repositories.insert(repository.to_string());
                }
            }
            if let Some(link) = &page.link {
                for part in link.split(',') {
                    if part.contains("rel=\"next\"") || part.contains("rel=next") {
                        let end = part.find('>').ok_or_else(invalid)?;
                        let start = part.find('<').ok_or_else(invalid)? + 1;
                        next = Some(
                            url.join(part.get(start..end).ok_or_else(invalid)?)
                                .map_err(transport_error)?,
                        );
                    }
                }
            }
            record_page(scan, &url, page, "repositories", cacheable, catalog_token.as_deref());
            Ok(())
        }
        .await;
        if let Err(error) = result {
            warn(&error)?;
            break;
        }
    }
    Ok((repositories, catalog_token))
}

async fn fetch_catalog_page(
    http: &Http, base: &Url, url: &Url, token: &mut Option<String>, previous: Option<&Page>,
) -> Result<(Page, bool), String> {
    let request = |client: &reqwest::Client|
        conditional(client.get(url.clone()), previous.and_then(|page| page.etag.as_deref()));
    let mut response = http.send(|client| bearer(request(client), token.as_deref())).await?;
    if response.status() == StatusCode::UNAUTHORIZED && token.is_none() {
        let (grant, continuing_retry) = anonymous_token(http, base, &response, None).await?;
        response = http.send_with_retry_context(continuing_retry, |client| request(client).bearer_auth(&grant)).await?;
        *token = Some(grant);
    }
    if !response.status().is_success() && response.status() != StatusCode::NOT_MODIFIED {
        return Err(t!("oci.catalog", status = response.status().as_u16()).to_string());
    }
    read_page(response, previous, discovery_cache::CATALOG_TTL).await
}

fn conditional(request: reqwest::RequestBuilder, etag: Option<&str>) -> reqwest::RequestBuilder {
    let request = request.header(CACHE_CONTROL, "no-cache");
    match etag {
        Some(etag) => request.header(IF_NONE_MATCH, etag),
        None => request,
    }
}

fn freshness(response: &Response<'_>, previous: Option<&Freshness>, ttl: Duration) -> (Freshness, bool) {
    let headers = response.headers();
    let mut policy = previous.cloned().unwrap_or_default();
    if headers.contains_key(CACHE_CONTROL) {
        policy.control = Some(headers.get_all(CACHE_CONTROL).iter()
            .map(|value| value.to_str().unwrap_or("no-store")).collect::<Vec<_>>().join(","));
    }
    if let Some(expires) = headers.get(EXPIRES) {
        policy.expires = Some(expires.to_str().unwrap_or_default().to_owned());
    }
    if let Some(date) = headers.get(DATE) {
        policy.date = Some(date.to_str().unwrap_or_default().to_owned());
    }
    let date = policy.date.as_deref().and_then(|date| httpdate::parse_http_date(date).ok());
    let apparent_age = date.and_then(|date| response.received.duration_since(date).ok()).unwrap_or_default();
    let age = headers.get(AGE).map_or(0, |value|
        value.to_str().ok().and_then(|value| value.parse::<u64>().ok()).unwrap_or(u64::MAX)
    );
    let age = apparent_age.max(Duration::from_secs(age).saturating_add(response.delay));
    let varies = headers.get_all(VARY).iter().any(|value|
        value.to_str().map_or(true, |value| value.split(',').any(|field| field.trim() == "*")));
    let mut has_max_age = false;
    let blocked = policy.control.as_deref().unwrap_or_default().split(',').any(|value| {
        let (directive, argument) = value.split_once('=').unwrap_or((value, ""));
        match directive.trim().to_ascii_lowercase().as_str() {
            "no-store" | "no-cache" => true,
            "max-age" => {
                has_max_age = true;
                argument.trim().trim_matches('"').parse::<u64>()
                    .map_or(true, |max_age| Duration::from_secs(max_age).saturating_sub(age) < ttl)
            },
            _ => false,
        }
    });
    let cacheable = !varies && !blocked && (has_max_age || policy.expires.as_ref().is_none_or(|expires|
        httpdate::parse_http_date(expires).ok()
            .and_then(|expires| expires.duration_since(date.unwrap_or(response.received)).ok())
            .is_some_and(|lifetime| lifetime.saturating_sub(age) >= ttl)));
    (policy, cacheable)
}

async fn read_page(response: Response<'_>, previous: Option<&Page>, ttl: Duration) -> Result<(Page, bool), String> {
    let etag = response.headers().get(ETAG).and_then(|header| header.to_str().ok()).map(str::to_owned);
    let link = response.headers().get(LINK).map(|header| header.to_str().map(str::to_owned))
        .transpose().map_err(transport_error)?;
    if response.status() == StatusCode::NOT_MODIFIED {
        let mut page = previous.filter(|page| page.etag.is_some()).ok_or_else(invalid)?.clone();
        page.etag = etag.or(page.etag);
        page.link = link.or(page.link);
        let (policy, cacheable) = freshness(&response, Some(&page.freshness), ttl);
        page.freshness = policy;
        return Ok((page, cacheable));
    }
    if !response.status().is_success() {
        return Err(transport_error(response.status()));
    }
    let (freshness, cacheable) = freshness(&response, None, ttl);
    Ok((Page { document: limited_json(response).await?, etag, link, freshness }, cacheable))
}

fn record_page(scan: &mut Option<&mut Scan>, url: &Url, mut page: Page, field: &str, cacheable: bool, token: Option<&str>) {
    if let Some(scan) = scan {
        page.document = json!({(field): page.document[field].take()});
        let key = url.as_str().to_string();
        if !cacheable || token.filter(|token| !token.is_empty()).is_some_and(|token|
            key.contains(token) || contains_credential(&page.document, token)
                || page.etag.as_ref().is_some_and(|etag| etag.contains(token))
                || page.link.as_ref().is_some_and(|link| link.contains(token))) {
            scan.incomplete = true;
        } else if scan.entry_size(&key, &page) {
            scan.next.pages.insert(key, page);
        }
    }
}

async fn limited_bytes(response: Response<'_>) -> Result<Vec<u8>, String> {
    response.read_body(async |mut response| {
        if response.content_length().is_some_and(|size| size > LIMIT as u64) {
            return Err(t!("oci.limit").to_string());
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(transport_error)? {
            if bytes.len() + chunk.len() > LIMIT {
                return Err(t!("oci.limit").to_string());
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    }).await
}

async fn limited_json(response: Response<'_>) -> Result<Value, String> {
    serde_json::from_slice(&limited_bytes(response).await?).map_err(|_| invalid())
}

async fn manifest(
    http: &Http,
    base: &Url,
    reference: &Reference,
    token: &mut Option<Arc<str>>,
) -> Result<Vec<u8>, String> {
    let selector = reference.digest().or_else(|| reference.tag()).ok_or_else(invalid)?;
    let url = repository_url(base, reference, &["manifests", selector])?;
    let response = send_repository(http, base, reference, token, |client|
        client.get(url.clone()).header(ACCEPT, format!("{INDEX}, {IMAGE}"))).await?;
    if !response.status().is_success() {
        return Err(transport_error(response.status()));
    }
    limited_bytes(response).await
}

pub(crate) async fn pinned_artifact(
    http: &Http, base: &Url, token: Option<&str>, context: &str, name: &str, version: &str,
) -> Result<Artifact, String> {
    let (repository, digest) = context.split_once('@').ok_or_else(invalid)?;
    if !digest_valid(digest) { return Err(invalid()); }
    let authority = format!("{}:{}", base.host_str().ok_or_else(invalid)?,
        base.port_or_known_default().ok_or_else(invalid)?);
    let immutable: Reference = format!("{authority}/{repository}@{digest}").parse().map_err(|_| invalid())?;
    if immutable.repository() != repository || immutable.digest() != Some(digest) {
        return Err(invalid());
    }
    let slug = name.split_once('/').ok_or_else(invalid)?.1.to_lowercase();
    let tagged: Reference = format!("{authority}/{repository}:{slug}-{version}").parse().map_err(|_| invalid())?;
    let mut repository_token = pull_token(http, base, &immutable, token).await?.map(Arc::from);
    let bytes = manifest(http, base, &immutable, &mut repository_token).await?;
    if format!("sha256:{}", discovery_cache::hex(&Sha256::digest(&bytes))) != digest {
        return Err(invalid());
    }
    let document = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
    let mut artifact = parse_index(&tagged, host_platform()?, Some((name, version)), &document, digest.to_owned())?
        .ok_or_else(invalid)?;
    artifact.repository_token = repository_token;
    Ok(artifact)
}

async fn discover_tag(
    http: &Http,
    base: &Url,
    reference: &Reference,
    token: &mut Option<Arc<str>>,
    platform: (&str, &str),
    requested: Option<(&str, &str)>,
    scan: &mut Option<&mut Scan>,
) -> Result<Option<Artifact>, String> {
    let tag = reference.tag().ok_or_else(invalid)?;
    let url = repository_url(base, reference, &["manifests", tag])?;
    let key = reference.to_string();
    let previous = scan.as_ref().and_then(|scan| scan.previous.indexes.get(&key));
    let accept = format!("{INDEX}, {IMAGE}");
    let mut head_usable = previous.is_none_or(|index| index.head_usable);
    let budget = scan.as_ref().map_or(Duration::ZERO, |scan| scan.head_budget()).min(HEAD_PROBE_TIMEOUT);
    if !budget.is_zero()
        && let Some(previous) = previous.filter(|index| index.etag.is_none() && index.head_usable) {
        let started = Instant::now();
        let head = tokio::time::timeout(budget, send_repository(http, base, reference, token, |client|
            client.head(url.clone()).header(ACCEPT, &accept).header(CACHE_CONTROL, "no-cache"))).await;
        let response = head.as_ref().ok().and_then(|result| result.as_ref().ok())
            .filter(|response| response.status().is_success());
        let digest = response.and_then(|response| response.headers().get("Docker-Content-Digest"))
            .and_then(|value| value.to_str().ok()).filter(|digest| digest_valid(digest));
        head_usable = digest.is_some();
        let unchanged = response.filter(|_| digest == Some(previous.digest.as_str())).map(|response| {
            let mut index = previous.clone();
            let (policy, cacheable) = freshness(response, Some(&index.freshness), discovery_cache::TTL);
            index.freshness = policy;
            (index, cacheable)
        });
        if let Some(scan) = scan {
            scan.record_head_probe(started.elapsed(), head_usable);
        }
        if let Some((index, cacheable)) = unchanged {
            return record_index(scan, key, index, cacheable, token.as_deref());
        }
    }
    let previous = scan.as_ref().and_then(|scan| scan.previous.indexes.get(&key));
    let validator = previous.and_then(|index| index.etag.as_deref()).filter(|tag| strong_etag(tag));
    let mut response = send_repository(http, base, reference, token, |client|
        conditional(client.get(url.clone()).header(ACCEPT, &accept), validator)).await?;
    if response.status() == StatusCode::NOT_MODIFIED
        && (validator.is_none() || response.headers().get(ETAG)
            .is_some_and(|tag| !tag.to_str().is_ok_and(strong_etag))) {
        response = send_repository(http, base, reference, token, |client|
            conditional(client.get(url.clone()).header(ACCEPT, &accept), None)).await?;
        if response.status() == StatusCode::NOT_MODIFIED { return Err(invalid()); }
    }
    let etag = response.headers().get(ETAG).and_then(|header| header.to_str().ok()).map(str::to_owned);
    if response.status() == StatusCode::NOT_MODIFIED {
        let mut index = previous.filter(|index| index.etag.is_some()).ok_or_else(invalid)?.clone();
        let (policy, cacheable) = freshness(&response, Some(&index.freshness), discovery_cache::TTL);
        index.freshness = policy;
        index.etag = etag.or(index.etag);
        return record_index(scan, key, index, cacheable, token.as_deref());
    }
    if !response.status().is_success() {
        return Err(transport_error(response.status()));
    }
    let (freshness, cacheable) = freshness(&response, None, discovery_cache::TTL);
    let bytes = limited_bytes(response).await?;
    let index: Value = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
    let digest = format!("sha256:{}", discovery_cache::hex(&Sha256::digest(&bytes)));
    let artifact = parse_index(reference, platform, requested, &index, digest.clone())?;
    if scan.is_some() {
        // Don't keep trying HEAD when this registry doesn't supply usable validators.
        let candidate = artifact.as_ref().map(Artifact::candidate);
        return record_index(scan, key, Index { digest, etag, head_usable, candidate, freshness }, cacheable, token.as_deref());
    }
    Ok(artifact)
}

fn strong_etag(tag: &str) -> bool {
    tag.strip_prefix('"').and_then(|tag| tag.strip_suffix('"'))
        .is_some_and(|opaque| opaque.bytes().all(|byte| byte == b'!' || (b'#'..=b'~').contains(&byte)))
}

fn record_index(scan: &mut Option<&mut Scan>, key: String, index: Index, cacheable: bool, token: Option<&str>) -> Result<Option<Artifact>, String> {
    let artifact = index.candidate.as_ref().map(|candidate| Artifact::from_candidate(candidate, &index.digest)).transpose()?;
    if let Some(scan) = scan {
        if !cacheable || token.filter(|token| !token.is_empty()).is_some_and(|token|
            key.contains(token) || index.etag.as_ref().is_some_and(|etag| etag.contains(token))
                || artifact.as_ref().is_some_and(|artifact| artifact.contains_credential(token))) {
            scan.incomplete = true;
        } else if scan.entry_size(&key, &index) {
            scan.next.indexes.insert(key, index);
        }
    }
    Ok(artifact)
}

fn cached_artifacts(snapshot: &discovery_cache::Snapshot) -> Result<Vec<Artifact>, String> {
    snapshot.indexes.values().filter_map(|index| {
        index.candidate.as_ref().map(|candidate| Artifact::from_candidate(candidate, &index.digest))
    }).collect()
}

fn parse_index(reference: &Reference, platform: (&str, &str), requested: Option<(&str, &str)>, index: &Value,
    index_digest: String) -> Result<Option<Artifact>, String> {
    if index["mediaType"] != INDEX || index["artifactType"] != ARTIFACT {
        return Ok(None);
    }
    let (name, version) = identity(index)?;
    if requested.is_some_and(|(requested_name, requested_version)|
        !name.eq_ignore_ascii_case(requested_name) || version != requested_version) {
        return Ok(None);
    }
    let slug = name.split_once('/').ok_or_else(invalid)?.1.to_lowercase();
    if reference.tag() != Some(format!("{slug}-{version}").as_str()) {
        return Err(invalid());
    }
    let Some(child) = select_child(index, platform)? else {
        return Ok(None);
    };
    let annotations = &index["annotations"];
    let kind = annotations["com.microsoft.dsc.kind"].as_str().ok_or_else(invalid)?;
    if !matches!(kind, "resource" | "adapter" | "group" | "exporter" | "importer") {
        return Err(invalid());
    }
    let capabilities: Vec<String> = serde_json::from_str(
        annotations["com.microsoft.dsc.capabilities"].as_str().ok_or_else(invalid)?,
    ).map_err(|_| invalid())?;
    let optional = |key: &str| -> Result<Option<&str>, String> {
        annotations.get(key).map(|value| value.as_str().ok_or_else(invalid)).transpose()
    };
    let descriptor = json!({"mediaType": child["mediaType"], "digest": child["digest"], "size": child["size"]});
    Ok(Some(Artifact { reference: reference.clone(), index_digest, descriptor, repository_token: None, metadata: json!({
        "type": name,
        "version": version,
        "kind": kind,
        "capabilities": capabilities,
        "requireAdapter": optional("com.microsoft.dsc.require-adapter")?.filter(|value| !value.is_empty()),
        "description": optional("org.opencontainers.image.description")?,
        "author": optional("com.microsoft.dsc.publisher")?,
    }) }))
}

pub(crate) struct Artifact {
    pub metadata: Value,
    pub reference: Reference,
    index_digest: String,
    pub descriptor: Value,
    pub repository_token: Option<Arc<str>>,
}

impl Artifact {
    fn candidate(&self) -> Candidate {
        Candidate { reference: self.reference.to_string(), metadata: self.metadata.clone(), descriptor: self.descriptor.clone() }
    }

    pub(crate) fn from_candidate(candidate: &Candidate, digest: &str) -> Result<Self, String> {
        if !digest_valid(digest) || candidate.descriptor["mediaType"] != IMAGE
            || !descriptor_valid(&candidate.descriptor) { return Err(invalid()); }
        Ok(Self { reference: candidate.reference.parse().map_err(|_| invalid())?,
            index_digest: digest.to_owned(),
            metadata: candidate.metadata.clone(), descriptor: candidate.descriptor.clone(), repository_token: None })
    }

    pub(crate) fn install_context(&self) -> String {
        format!("{}@{}", self.reference.repository(), self.index_digest)
    }

    pub(crate) fn contains_credential(&self, token: &str) -> bool {
        self.reference.to_string().contains(token)
            || self.index_digest.contains(token)
            || contains_credential(&self.metadata, token)
            || contains_credential(&self.descriptor, token)
    }
}

#[cfg(test)]
pub async fn discover(
    location: &str,
    token: Option<&str>,
    retries: u32,
    retry_deadline: Instant,
    warn: impl FnMut(&str, &str, &str) -> Result<(), String>,
) -> Result<Vec<Value>, String> {
    let http = http_client(retries, retry_deadline)?;
    Ok(discover_artifacts(&http, location, token, None, warn).await?
        .into_iter().map(|artifact| artifact.metadata).collect())
}

async fn repository_tags(
    http: &Http,
    base: &Url,
    reference: &Reference,
    token: &mut Option<Arc<str>>,
    scan: &mut Option<&mut Scan>,
) -> (BTreeSet<String>, Option<String>) {
    let mut tags = BTreeSet::new();
    let mut last = None;
    loop {
        let page = match list_tags(http, base, reference, token, last.as_deref(), scan).await {
            Ok(page) => page,
            Err(error) => return (tags, Some(error)),
        };
        let Some(cursor) = page.last().cloned() else {
            return (tags, None);
        };
        if last.as_ref() == Some(&cursor) || page.iter().all(|tag| tags.contains(tag)) {
            return (tags, Some(t!("oci.pagination").to_string()));
        }
        tags.extend(page);
        last = Some(cursor);
    }
}

fn redact_label<'a>(label: &'a str, token: Option<&str>) -> &'a str {
    if token.is_some_and(|token| !token.is_empty() && label.contains(token)) {
        "[redacted]"
    } else {
        label
    }
}

fn reject_reflected_artifacts(resources: &mut Vec<Artifact>, credentials: &BTreeSet<Arc<str>>) -> Result<bool, String> {
    if credentials.is_empty() {
        return Ok(false);
    }
    let matcher = discovery_cache::CredentialMatcher::new(credentials.iter().map(AsRef::as_ref))
        .map_err(|_| t!("oci.credentialMetadata").to_string())?;
    let reflected = |text: &str| matcher.is_reflected(text);
    let original_len = resources.len();
    resources.retain(|artifact| !(reflected(&artifact.reference.to_string())
        || reflected(&artifact.index_digest)
        || matches_credential(&artifact.metadata, false, &reflected)
        || matches_credential(&artifact.descriptor, true, &reflected)));
    Ok(resources.len() != original_len)
}

pub(crate) async fn discover_artifacts(
    http: &Http,
    location: &str,
    token: Option<&str>,
    requested: Option<(&str, &str)>,
    warn: impl FnMut(&str, &str, &str) -> Result<(), String>,
) -> Result<Vec<Artifact>, String> {
    scan_artifacts(http, location, token, requested, None, warn).await
}

async fn scan_artifacts(
    http: &Http,
    location: &str,
    token: Option<&str>,
    requested: Option<(&str, &str)>,
    mut scan: Option<&mut Scan>,
    mut warn: impl FnMut(&str, &str, &str) -> Result<(), String>,
) -> Result<Vec<Artifact>, String> {
    let base = registry_url(location)?;
    let authority = &base[url::Position::BeforeHost..url::Position::AfterPort];
    let platform = host_platform()?;
    let mut resources = Vec::new();
    let mut catalog_incomplete = false;
    let (repositories, catalog_token) = catalog(http, &base, token, &mut scan, |error| {
        catalog_incomplete = true;
        warn("_catalog", "", error)
    }).await?;
    let mut credentials: BTreeSet<Arc<str>> = token.into_iter().chain(catalog_token.as_deref())
        .filter(|token| !token.is_empty()).map(Arc::from).collect();
    if let Some(scan) = &mut scan {
        // A future scan cannot check new metadata against a catalog grant we don't retain.
        scan.incomplete |= catalog_incomplete || (token.is_none() && catalog_token.is_some());
    }
    for repository in repositories {
        let reference: Reference = match format!("{authority}/{repository}:latest").parse() {
            Ok(reference) => reference,
            Err(error) => {
                if let Some(scan) = &mut scan { scan.incomplete = true; }
                warn(redact_label(&repository, catalog_token.as_deref()), "", &transport_error(error))?;
                continue;
            }
        };
        let mut repository_token = match pull_token(http, &base, &reference, token).await {
            Ok(token) => token.map(Arc::from),
            Err(error) => {
                if let Some(scan) = &mut scan { scan.incomplete = true; }
                warn(redact_label(&repository, catalog_token.as_deref()), "", &error)?;
                continue;
            }
        };
        let (tags, tag_list_error) = repository_tags(http, &base, &reference, &mut repository_token, &mut scan).await;
        let mut warnings = Vec::new();
        if let Some(error) = tag_list_error {
            warnings.push((String::new(), error));
        }
        let mut candidates = Vec::new();
        for tag in tags {
            if let Some((name, version)) = requested
                && let Some((_, slug)) = name.split_once('/')
                && tag != format!("{}-{version}", slug.to_lowercase()) {
                continue;
            }
            let result = async {
                let reference: Reference = format!("{authority}/{repository}:{tag}")
                    .parse()
                    .map_err(transport_error)?;
                discover_tag(
                    http,
                    &base,
                    &reference,
                    &mut repository_token,
                    platform,
                    requested,
                    &mut scan,
                )
                .await
            }
            .await;
            match result {
                Ok(Some(resource)) => candidates.push((tag, resource)),
                Ok(None) => {}
                Err(error) => warnings.push((tag, error)),
            }
        }
        for (tag, mut resource) in candidates {
            if repository_token.as_deref().is_some_and(|token| !token.is_empty() && resource.contains_credential(token)) {
                warnings.push((tag, t!("oci.credentialMetadata").to_string()));
            } else {
                resource.repository_token.clone_from(&repository_token);
                resources.push(resource);
            }
        }
        if let Some(grant) = &repository_token && !grant.is_empty() {
            credentials.insert(grant.clone());
        }
        let token = repository_token.as_deref();
        if let Some(scan) = &mut scan {
            scan.incomplete |= !warnings.is_empty();
        }
        for (tag, error) in warnings {
            warn(redact_label(redact_label(&repository, token), catalog_token.as_deref()),
                redact_label(redact_label(&tag, token), catalog_token.as_deref()), &error)?;
        }
    }
    if reject_reflected_artifacts(&mut resources, &credentials)? {
        if let Some(scan) = scan.as_mut() { scan.incomplete = true; }
        warn("_metadata", "", &t!("oci.credentialMetadata"))?;
    }
    if let Some(scan) = scan {
        for token in credentials { scan.remember_credential(token); }
    }
    Ok(resources)
}

#[cfg(test)]
pub(crate) async fn discover_cached(
    location: &str, token: Option<&str>, retries: u32, retry_deadline: Instant, root: Option<&Path>, refresh: bool,
    warn: impl FnMut(&str, &str, &str) -> Result<(), String>,
) -> Result<Vec<Value>, String> {
    Ok(discover_with_pins(location, token, retries, retry_deadline, root, refresh, warn).await?.0
        .into_iter().map(|artifact| artifact.metadata).collect())
}

pub(crate) async fn discover_with_pins(
    location: &str,
    token: Option<&str>,
    retries: u32,
    retry_deadline: Instant,
    root: Option<&Path>,
    refresh: bool,
    mut warn: impl FnMut(&str, &str, &str) -> Result<(), String>,
) -> Result<(Vec<Artifact>, bool), String> {
    let base = registry_url(location)?;
    let cache_error = |warn: &mut dyn FnMut(&str, &str, &str) -> Result<(), String>, error: &str|
        warn("_cache", "", error);
    let store = match root.map(|root| Store::open(root, &base, token)).transpose() {
        Ok(store) => store,
        Err(error) if refresh => return Err(error),
        Err(error) => { cache_error(&mut warn, &error)?; None }
    };
    let mut previous = None;
    let mut lock = None;
    if let Some(store) = &store {
        let read = |warn: &mut dyn FnMut(&str, &str, &str) -> Result<(), String>| match store.load() {
            Ok(snapshot) => Ok::<_, String>(snapshot),
            Err(error) => { cache_error(warn, &error)?; Ok(None) }
        };
        previous = read(&mut warn)?;
        if !refresh && let Some(snapshot) = previous.as_ref().filter(|snapshot| snapshot.fresh()) {
            match cached_artifacts(snapshot) {
                Ok(artifacts) => return Ok((artifacts, true)),
                Err(error) => cache_error(&mut warn, &error)?,
            }
        }
        match store.lock(Instant::now() + discovery_cache::LOCK_WAIT).await {
            Ok(guard) => {
                lock = Some(guard);
                previous = read(&mut warn)?;
                if !refresh && let Some(snapshot) = previous.as_ref().filter(|snapshot| snapshot.fresh()) {
                    match cached_artifacts(snapshot) {
                        Ok(artifacts) => return Ok((artifacts, true)),
                        Err(error) => {
                            cache_error(&mut warn, &error)?;
                            previous = None;
                            store.discard()?;
                        }
                    }
                }
                if refresh {
                    // Keep the old validators in memory, but do not leave an installable snapshot
                    // behind if this forced refresh cannot publish a replacement.
                    store.discard()?;
                }
            }
            Err(error) => return Err(error),
        }
    }
    let http = http_client(retries, retry_deadline)?;
    let mut scan = Scan::new(previous.unwrap_or_default(), refresh);
    let mut complete = true;
    let artifacts = scan_artifacts(&http, location, token, None, lock.as_ref().map(|_| &mut scan),
        |repository, tag, error| {
            complete = false;
            warn(repository, tag, error)
        }).await;
    if let (Some(store), Some(_guard)) = (store, lock) {
        if let Some(token) = token { scan.remember_credential(Arc::from(token)); }
        scan.check_credentials();
        let publication = if scan.incomplete || artifacts.is_err() {
            store.discard()
        } else {
            store.save(scan.next)
        };
        if let Err(error) = publication {
            cache_error(&mut warn, &error)?;
        }
    }
    artifacts.map(|artifacts| (artifacts, complete))
}

pub(crate) fn contains_credential(value: &Value, token: &str) -> bool {
    matches_credential(value, false, &|text| text.contains(token))
}

pub(crate) fn matches_credential(value: &Value, scalars: bool, matches: &impl Fn(&str) -> bool) -> bool {
    match value {
        Value::String(text) => matches(text),
        Value::Array(values) => values.iter().any(|value| matches_credential(value, scalars, matches)),
        Value::Object(values) => values.iter().any(|(key, value)| matches(key) || matches_credential(value, scalars, matches)),
        Value::Number(number) => scalars && matches(&number.to_string()),
        Value::Bool(value) => scalars && matches(if *value { "true" } else { "false" }),
        Value::Null => scalars && matches("null"),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;
    use std::{
        collections::BTreeMap,
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        sync::{
            Arc, Mutex,
            atomic::{AtomicBool, Ordering},
        },
        thread,
    };

    pub(crate) const CATALOG_SCOPE: &str = "registry:catalog:*";
    pub(crate) const REPOSITORY_SCOPE: &str = "repository:dsc/resource/test.oci:pull";
    pub(crate) const CATALOG_TOKEN: &str = "catalog-scoped-token";
    pub(crate) const REPOSITORY_TOKEN: &str = "repository-scoped-token";

    type Routes = BTreeMap<String, (String, Vec<u8>)>;

    pub(crate) struct RegistryServer {
        pub(crate) url: String,
        pub(crate) routes: Arc<Mutex<Routes>>,
        pub(crate) requests: Arc<Mutex<Vec<String>>>,
        methods: Arc<Mutex<Vec<String>>>,
        revalidations: Arc<Mutex<Vec<String>>>,
        pub(crate) authorized_requests: Arc<Mutex<Vec<(String, String)>>>,
        /// Number of HTTP 429 responses to return for a path before serving it normally.
        pub(crate) throttled: Arc<Mutex<BTreeMap<String, usize>>>,
        /// Status line to return for a path instead of serving it.
        pub(crate) statuses: Arc<Mutex<BTreeMap<String, &'static str>>>,
        stop: Arc<AtomicBool>,
        worker: Option<thread::JoinHandle<()>>,
    }

    impl RegistryServer {
        pub(crate) fn new(
            routes: BTreeMap<String, (String, Vec<u8>)>,
            token: Option<&str>,
        ) -> Self {
            Self::start(routes, token, &[])
        }

        pub(crate) fn new_scoped(
            routes: BTreeMap<String, (String, Vec<u8>)>,
            required_scopes: &[(&str, &'static str)],
        ) -> Self {
            Self::start(routes, None, required_scopes)
        }

        fn start(
            routes: BTreeMap<String, (String, Vec<u8>)>,
            token: Option<&str>,
            required_scopes: &[(&str, &'static str)],
        ) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let routes = Arc::new(Mutex::new(routes));
            let worker_routes = routes.clone();
            let address = listener.local_addr().unwrap();
            listener.set_nonblocking(true).unwrap();
            let stop = Arc::new(AtomicBool::new(false));
            let requests = Arc::new(Mutex::new(Vec::new()));
            let methods = Arc::new(Mutex::new(Vec::new()));
            let revalidations = Arc::new(Mutex::new(Vec::new()));
            let authorized_requests = Arc::new(Mutex::new(Vec::new()));
            let worker_stop = stop.clone();
            let worker_requests = requests.clone();
            let worker_methods = methods.clone();
            let worker_revalidations = revalidations.clone();
            let worker_authorized_requests = authorized_requests.clone();
            let throttled = Arc::new(Mutex::new(BTreeMap::<String, usize>::new()));
            let worker_throttled = throttled.clone();
            let statuses = Arc::new(Mutex::new(BTreeMap::<String, &'static str>::new()));
            let worker_statuses = statuses.clone();
            let token = token.map(str::to_string);
            let required_scopes: Vec<_> = required_scopes.iter()
                .map(|(prefix, scope)| (prefix.to_string(), *scope)).collect();
            let scoped_token = |scope: &str| match scope {
                CATALOG_SCOPE => Some(CATALOG_TOKEN),
                REPOSITORY_SCOPE => Some(REPOSITORY_TOKEN),
                _ => None,
            };
            let worker = thread::spawn(move || {
                while !worker_stop.load(Ordering::Relaxed) {
                    let Ok((mut socket, _)) = listener.accept() else {
                        thread::sleep(Duration::from_millis(5));
                        continue;
                    };
                    socket.set_nonblocking(false).unwrap();
                    socket
                        .set_read_timeout(Some(Duration::from_secs(5)))
                        .unwrap();
                    socket
                        .set_write_timeout(Some(Duration::from_secs(5)))
                        .unwrap();
                    let mut reader = BufReader::new(socket.try_clone().unwrap());
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    let mut parts = line.split_whitespace();
                    let method = parts.next().unwrap().to_string();
                    let path = parts.next().unwrap().to_string();
                    let mut authorization = None;
                    let mut validator = None;
                    let mut revalidate = false;
                    loop {
                        line.clear();
                        reader.read_line(&mut line).unwrap();
                        if line == "\r\n" || line.is_empty() {
                            break;
                        }
                        if let Some((name, value)) = line.split_once(':')
                        {
                            if name.eq_ignore_ascii_case("authorization") {
                                authorization = Some(value.trim().to_string());
                            } else if name.eq_ignore_ascii_case("if-none-match") {
                                validator = Some(value.trim().to_string());
                            } else if name.eq_ignore_ascii_case("cache-control") && value.trim() == "no-cache" {
                                revalidate = true;
                            }
                        }
                    }
                    worker_requests.lock().unwrap().push(path.clone());
                    worker_methods.lock().unwrap().push(format!("{method} {path}"));
                    if revalidate {
                        worker_revalidations.lock().unwrap().push(format!("{method} {path}"));
                    }
                    if let Some(value) = &authorization {
                        worker_authorized_requests.lock().unwrap().push((path.clone(), value.clone()));
                    }
                    let scope = required_scopes.iter()
                        .find(|(prefix, _)| path.starts_with(prefix.as_str()))
                        .map(|(_, scope)| *scope);
                    let expected_token = scope.and_then(scoped_token).or(token.as_deref());
                    let authorized = expected_token.is_none_or(|token|
                        authorization.as_deref() == Some(format!("Bearer {token}").as_str()));
                    let routes = worker_routes.lock().unwrap();
                    let grant = routes
                        .get("/oauth2/token")
                        .filter(|_| path.starts_with("/oauth2/token?"));
                    let throttle = worker_throttled.lock().unwrap().get_mut(&path)
                        .filter(|remaining| **remaining > 0)
                        .map(|remaining| *remaining -= 1)
                        .is_some();
                    let status = worker_statuses.lock().unwrap().get(&path).copied();
                    let (status, headers, body) = if throttle {
                        ("429 Too Many Requests", String::new(), Vec::new())
                    } else if let Some(status) = status {
                        let headers = routes.get(&path).map_or_else(String::new, |(headers, _)| headers.clone());
                        (status, headers, Vec::new())
                    } else if let Some((headers, body)) = grant {
                        ("200 OK", headers.clone(), body.clone())
                    } else if !required_scopes.is_empty()
                        && let Some(query) = path.strip_prefix("/oauth2/token?") {
                        let grant = url::form_urlencoded::parse(query.as_bytes())
                            .find(|(key, _)| key == "scope")
                            .and_then(|(_, scope)| scoped_token(&scope));
                        match grant {
                            Some(token) => ("200 OK", String::new(), json!({"token":token}).to_string().into_bytes()),
                            None => ("400 Bad Request", String::new(), Vec::new()),
                        }
                    } else if let Some((headers, body)) = routes.get("/v2/").filter(|_| path == "/v2/") {
                        ("200 OK", headers.replace("{address}", &address.to_string()), body.clone())
                    } else if !authorized {
                        let challenge = if scope.is_some() || routes.contains_key("/oauth2/token") {
                            // The endpoint challenge need not advertise the pull scope the client needs.
                            format!(
                                "WWW-Authenticate: Bearer realm=\"http://{address}/oauth2/token\",service=\"test\",scope=\"{CATALOG_SCOPE}\"\r\n"
                            )
                        } else {
                            String::new()
                        };
                        ("401 Unauthorized", challenge, Vec::new())
                    } else if let Some((headers, body)) = routes.get(&path) {
                        if validator.as_deref().is_some_and(|validator| headers.lines().any(|line|
                            line.strip_prefix("ETag: ") == Some(validator))) {
                            ("304 Not Modified", String::new(), Vec::new())
                        } else {
                            ("200 OK", headers.clone(), body.clone())
                        }
                    } else if path == "/v2/" {
                        ("200 OK", String::new(), b"{}".to_vec())
                    } else {
                        ("404 Not Found", String::new(), b"{}".to_vec())
                    };
                    write!(socket, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n", body.len()).unwrap();
                    let mut remaining = if method == "HEAD" { &[] } else { body.as_slice() };
                    // write_all can restart the socket timeout after each partial write, and a single
                    // large write can keep blocking while the peer's buffer grows; write bounded
                    // chunks so the stop flag is observed promptly.
                    while !remaining.is_empty() && !worker_stop.load(Ordering::Relaxed) {
                        match socket.write(&remaining[..remaining.len().min(64 * 1024)]) {
                            Ok(written) => {
                                assert!(written > 0, "registry response write made no progress");
                                remaining = &remaining[written..];
                            }
                            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                            Err(error) => {
                                assert!(matches!(
                                    error.kind(),
                                    std::io::ErrorKind::BrokenPipe
                                        | std::io::ErrorKind::ConnectionReset
                                        | std::io::ErrorKind::ConnectionAborted
                                ) || (worker_stop.load(Ordering::Relaxed)
                                    && matches!(
                                        error.kind(),
                                        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                                    )));
                                break;
                            }
                        }
                    }
                }
            });
            Self {
                url: format!("http://{address}"),
                requests,
                methods,
                revalidations,
                routes,
                authorized_requests,
                throttled,
                statuses,
                stop,
                worker: Some(worker),
            }
        }
    }

    impl Drop for RegistryServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            let result = self.worker.take().unwrap().join();
            if !thread::panicking() {
                result.unwrap();
            }
        }
    }

    thread_local! {
        static RETRY_MESSAGES: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    tokio::task_local! {
        pub(crate) static RETRY_DELAY: Duration;
    }

    fn capture_retry(message: &str) {
        RETRY_MESSAGES.with(|messages| messages.borrow_mut().push(message.to_string()));
    }

    fn http_client(retries: u32) -> Result<Http, String> {
        super::http_client(retries, retry_deadline(Instant::now(), EXTENSION_TIMEOUT))
    }

    async fn discover(
        location: &str,
        token: Option<&str>,
        retries: u32,
        warn: impl FnMut(&str, &str, &str) -> Result<(), String>,
    ) -> Result<Vec<Value>, String> {
        super::discover(location, token, retries, retry_deadline(Instant::now(), EXTENSION_TIMEOUT), warn).await
    }

    #[tokio::test]
    async fn catalog_not_modified_updates_pagination_and_honors_response_age() {
        let first = "/v2/_catalog?n=100";
        let next = "/v2/_catalog?n=100&last=one";
        let mut fixture = routes(false);
        fixture.get_mut(first).unwrap().0.push_str("ETag: \"updated\"\r\nAge: 899\r\n");
        let server = RegistryServer::new(fixture, None);
        server.statuses.lock().unwrap().insert(first.into(), "304 Not Modified");
        let base = registry_url(&server.url).unwrap();
        let http = http_client(0).unwrap();
        let previous = Page {
            document: json!({"repositories": ["dsc/resource/test.oci"]}),
            etag: Some("\"old\"".into()),
            link: None,
            freshness: Freshness { control: Some("max-age=900".into()), ..Freshness::default() },
        };
        let (page, cacheable) = fetch_catalog_page(&http, &base, &base.join(first).unwrap(), &mut None, Some(&previous)).await.unwrap();
        assert_eq!(page.document, previous.document);
        assert_eq!(page.etag.as_deref(), Some("\"updated\""));
        assert!(page.link.unwrap().contains(next));
        assert!(!cacheable);
    }

    #[tokio::test]
    async fn discovery_cache_coalesces_cold_calls_and_revalidates_known_tags() {
        for etag in [false, true] {
            let mut routes = routes(false);
            let catalog = "/v2/_catalog?n=100";
            let tags = "/v2/dsc/resource/test.oci/tags/list?n=100";
            for path in [catalog, tags] {
                let (_, bytes) = routes.get_mut(path).unwrap();
                let mut document: Value = serde_json::from_slice(bytes).unwrap();
                document["echo"] = json!("unused-extension-field");
                *bytes = serde_json::to_vec(&document).unwrap();
            }
            let tag = "/v2/dsc/resource/test.oci/manifests/example-1.0.0";
            let (headers, body) = routes.get_mut(tag).unwrap();
            if etag {
                headers.push_str("ETag: \"index\"\r\n");
            } else {
                headers.push_str(&format!("Docker-Content-Digest: sha256:{}\r\n",
                    discovery_cache::hex(&Sha256::digest(body))));
            }

            let server = RegistryServer::new(routes, None);
            let cache = tempfile::tempdir().unwrap();
            let lookup = |refresh| discover_cached(&server.url, None, 0,
                retry_deadline(Instant::now(), EXTENSION_TIMEOUT), Some(cache.path()), refresh,
                |_, _, error| panic!("{error}"));
            let (first, second) = tokio::join!(lookup(false), lookup(false));
            let first = first.unwrap();
            assert_eq!(first.len(), 1);
            assert_eq!(first, second.unwrap());
            assert_eq!(first, lookup(false).await.unwrap());
            assert_eq!(server.requests.lock().unwrap().len(), 6);
            let store = Store::open(cache.path(), &registry_url(&server.url).unwrap(), None).unwrap();
            let mut snapshot = store.load().unwrap().unwrap();
            assert!(snapshot.pages.values().all(|page| page.document.get("echo").is_none()));
            assert!(snapshot.pages.values().all(|page| page.document.get("name").is_none()));
            snapshot.checked = 1;
            store.save(snapshot).unwrap();
            server.methods.lock().unwrap().clear();
            assert_eq!(first, lookup(false).await.unwrap());
            assert!(!server.methods.lock().unwrap().iter().any(|call| call.contains("_catalog")));
            server.methods.lock().unwrap().clear();
            server.revalidations.lock().unwrap().clear();
            assert_eq!(first, lookup(true).await.unwrap());
            let calls = server.methods.lock().unwrap();
            assert!(calls.iter().any(|call| call.contains("_catalog")));
            assert!(calls.contains(&format!("{} {tag}", if etag { "GET" } else { "HEAD" })));
            assert_eq!(calls.iter().filter(|call| call.ends_with(tag)).count(), 1);
            let metadata_calls: Vec<_> = calls.iter().filter(|call| call.as_str() != "GET /v2/").cloned().collect();
            assert_eq!(*server.revalidations.lock().unwrap(), metadata_calls);
        }
    }

    #[tokio::test]
    async fn not_modified_does_not_extend_stored_expires() {
        let first = "/v2/_catalog?n=100";
        let server = RegistryServer::new(routes(false), None);
        server.statuses.lock().unwrap().insert(first.into(), "304 Not Modified");
        let base = registry_url(&server.url).unwrap();
        let http = http_client(0).unwrap();
        let previous = Page {
            document: json!({"repositories":[]}),
            etag: Some("\"old\"".into()),
            link: None,
            freshness: Freshness { expires: Some("Sun, 06 Nov 1994 08:49:37 GMT".into()), ..Freshness::default() },
        };
        let (_, cacheable) = fetch_catalog_page(&http, &base, &base.join(first).unwrap(), &mut None, Some(&previous)).await.unwrap();
        assert!(!cacheable);
    }

    #[tokio::test]
    async fn registry_freshness_accounts_for_date_and_vary() {
        let first = "/v2/_catalog?n=100";
        let now = SystemTime::now();
        let old = httpdate::fmt_http_date(now - Duration::from_secs(899));
        let future = httpdate::fmt_http_date(now + Duration::from_mins(30));
        let expired = httpdate::fmt_http_date(now + Duration::from_mins(31));
        for headers in [
            format!("Cache-Control: max-age=900\r\nDate: {old}\r\n"),
            format!("Date: {future}\r\nExpires: {expired}\r\n"),
            "Vary: Accept\r\nVary: *\r\n".to_string(),
        ] {
            let mut fixture = routes(false);
            fixture.get_mut(first).unwrap().0.push_str(&headers);
            let server = RegistryServer::new(fixture, None);
            let base = registry_url(&server.url).unwrap();
            let http = http_client(0).unwrap();
            let (_, cacheable) = fetch_catalog_page(&http, &base, &base.join(first).unwrap(), &mut None, None).await.unwrap();
            assert!(!cacheable, "{headers}");
        }
    }

    #[tokio::test]
    async fn persisted_refresh_replaces_changed_and_removed_tags() {
        let catalog = "/v2/_catalog?n=100";
        let tag = "/v2/dsc/resource/test.oci/manifests/example-1.0.0";
        let mut fixture = routes(false);
        fixture.get_mut(tag).unwrap().0.push_str("ETag: \"old\"\r\n");
        let server = RegistryServer::new(fixture, None);
        let cache = tempfile::tempdir().unwrap();
        let lookup = || discover_cached(&server.url, None, 0,
            retry_deadline(Instant::now(), EXTENSION_TIMEOUT), Some(cache.path()), false,
            |_, _, error| { panic!("{error}") });
        let store = Store::open(cache.path(), &registry_url(&server.url).unwrap(), None).unwrap();
        assert_eq!(lookup().await.unwrap().len(), 1);
        let mut snapshot = store.load().unwrap().unwrap();
        snapshot.expire_catalog();
        store.save(snapshot).unwrap();
        {
            let mut next = version_routes(false, "2.0.0");
            let (mut headers, body) = routes(false).remove(tag).unwrap();
            headers.push_str("ETag: \"updated\"\r\n");
            let mut index: Value = serde_json::from_slice(&body).unwrap();
            let digest = format!("sha256:{}", "b".repeat(64));
            index["manifests"][0]["digest"] = json!(digest);
            next.insert(tag.into(), (headers, serde_json::to_vec(&index).unwrap()));
            let list = "/v2/dsc/resource/test.oci/tags/list?n=100";
            let tags = json!({"name":"dsc/resource/test.oci","tags":["example-1.0.0","example-2.0.0"]});
            next.get_mut(list).unwrap().1 = serde_json::to_vec(&tags).unwrap();
            *server.routes.lock().unwrap() = next;
        }
        server.methods.lock().unwrap().clear();
        lookup().await.unwrap();
        assert!(server.methods.lock().unwrap().contains(&format!("GET {catalog}")));
        let mut snapshot = store.load().unwrap().unwrap();
        assert_eq!(snapshot.indexes.len(), 2);
        let updated = snapshot.indexes.values().find(|index| index.etag.as_deref() == Some("\"updated\"")).unwrap();
        assert_eq!(updated.candidate.as_ref().unwrap().descriptor["digest"], format!("sha256:{}", "b".repeat(64)));
        snapshot.checked = 1;
        store.save(snapshot).unwrap();
        *server.routes.lock().unwrap() = version_routes(false, "2.0.0");
        assert_eq!(lookup().await.unwrap()[0]["version"], "2.0.0");
        let snapshot = store.load().unwrap().unwrap();
        assert_eq!(snapshot.indexes.len(), 1);
        assert!(snapshot.indexes.keys().all(|key| key.ends_with(":example-2.0.0")));
    }

    #[tokio::test]
    async fn rate_limited_head_falls_back_to_get_and_disables_head() {
        let tag = "/v2/dsc/resource/test.oci/manifests/example-1.0.0";
        let server = RegistryServer::new(routes(false), None);
        let cache = tempfile::tempdir().unwrap();
        let lookup = |refresh| discover_cached(&server.url, None, 0,
            retry_deadline(Instant::now(), Duration::ZERO), Some(cache.path()), refresh,
            |_, _, error| { panic!("{error}") });
        let expected = lookup(false).await.unwrap();
        server.throttled.lock().unwrap().insert(tag.into(), 1);
        server.methods.lock().unwrap().clear();
        assert_eq!(lookup(true).await.unwrap(), expected);
        assert!(server.methods.lock().unwrap().contains(&format!("HEAD {tag}")));
        assert!(server.methods.lock().unwrap().contains(&format!("GET {tag}")));
        server.methods.lock().unwrap().clear();
        assert_eq!(lookup(true).await.unwrap(), expected);
        let methods = server.methods.lock().unwrap();
        assert!(!methods.contains(&format!("HEAD {tag}")));
        assert!(methods.contains(&format!("GET {tag}")));
    }

    #[tokio::test]
    async fn unusable_head_skips_remaining_probes_in_the_refresh() {
        let prefix = "/v2/dsc/resource/test.oci";
        let mut fixture = routes(false);
        let first = format!("{prefix}/manifests/example-1.0.0");
        let second = format!("{prefix}/manifests/example-2.0.0");
        fixture.extend(version_routes(false, "2.0.0"));
        fixture.get_mut(&format!("{prefix}/tags/list?n=100")).unwrap().1 =
            serde_json::to_vec(&json!({"tags":["example-1.0.0","example-2.0.0"]})).unwrap();
        let server = RegistryServer::new(fixture, None);
        let cache = tempfile::tempdir().unwrap();
        let lookup = |refresh| discover_cached(&server.url, None, 0, Instant::now(),
            Some(cache.path()), refresh, |_, _, error| panic!("{error}"));
        let expected = lookup(false).await.unwrap();
        assert_eq!(expected.len(), 2);
        server.throttled.lock().unwrap().insert(first.clone(), 1);
        server.methods.lock().unwrap().clear();
        assert_eq!(lookup(true).await.unwrap(), expected);
        let methods = server.methods.lock().unwrap();
        assert!(methods.contains(&format!("HEAD {first}")));
        assert!(!methods.contains(&format!("HEAD {second}")));
        assert!(methods.contains(&format!("GET {second}")));
    }

    #[tokio::test]
    async fn discovery_ignores_unused_child_descriptor_fields_with_or_without_cache() {
        let mut fixture = routes(false);
        let tag = "/v2/dsc/resource/test.oci/manifests/example-1.0.0";
        let credential = "unused-descriptor-fixture-token";
        let bytes = &mut fixture.get_mut(tag).unwrap().1;
        let mut index: Value = serde_json::from_slice(bytes).unwrap();
        index["manifests"][0]["annotations"] = json!({"unused": credential});
        *bytes = serde_json::to_vec(&index).unwrap();
        let server = RegistryServer::new(fixture, Some(credential));
        let cache = tempfile::tempdir().unwrap();
        let lookup = |root| discover_with_pins(&server.url, Some(credential), 0, Instant::now(),
            root, false, |_, _, error| panic!("{error}"));
        let (uncached, _) = lookup(None).await.unwrap();
        let (cached, _) = lookup(Some(cache.path())).await.unwrap();
        assert_eq!(cached.len(), 1);
        assert_eq!(uncached[0].metadata, cached[0].metadata);
        assert_eq!(uncached[0].install_context(), cached[0].install_context());
        server.requests.lock().unwrap().clear();
        assert_eq!(lookup(Some(cache.path())).await.unwrap().0[0].metadata, cached[0].metadata);
        assert!(server.requests.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn invalid_cached_artifact_does_not_hide_live_discovery_results() {
        let server = RegistryServer::new(routes(false), None);
        let cache = tempfile::tempdir().unwrap();
        let lookup = || discover_cached(&server.url, None, 0, Instant::now(),
            Some(cache.path()), false, |repository, _, _| {
                assert_eq!(repository, "_cache");
                Ok(())
            });
        let expected = lookup().await.unwrap();
        assert_eq!(expected.len(), 1);
        let store = Store::open(cache.path(), &registry_url(&server.url).unwrap(), None).unwrap();
        let mut snapshot = store.load().unwrap().unwrap();
        snapshot.indexes.values_mut().next().unwrap().digest = "invalid".into();
        store.save(snapshot).unwrap();
        server.requests.lock().unwrap().clear();
        assert_eq!(lookup().await.unwrap(), expected);
        assert!(server.requests.lock().unwrap().iter().any(|path| path.starts_with("/v2/_catalog")));
    }

    #[tokio::test]
    async fn discovery_waits_for_cache_lock_with_zero_retry_budget() {
        let server = RegistryServer::new(routes(false), None);
        let cache = tempfile::tempdir().unwrap();
        let store = Store::open(cache.path(), &registry_url(&server.url).unwrap(), None).unwrap();
        let lock = store.lock(Instant::now()).await.unwrap();
        let (result, ()) = tokio::join!(
            discover_cached(&server.url, None, 0, Instant::now(), Some(cache.path()), false,
                |_, _, error| { panic!("{error}") }),
            async {
                tokio::time::sleep(Duration::from_millis(50)).await;
                drop(lock);
            }
        );
        assert_eq!(result.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn discovery_does_not_scan_past_a_held_snapshot_lock() {
        let server = RegistryServer::new(routes(false), None);
        let cache = tempfile::tempdir().unwrap();
        let lookup = |refresh| discover_cached(&server.url, None, 0,
            Instant::now(), Some(cache.path()), refresh, |_, _, _| Ok(()));
        assert_eq!(lookup(false).await.unwrap().len(), 1);
        let store = Store::open(cache.path(), &registry_url(&server.url).unwrap(), None).unwrap();
        let _lock = store.lock(Instant::now()).await.unwrap();
        server.requests.lock().unwrap().clear();
        let mut expired = store.load().unwrap().unwrap();
        assert!(expired.fresh());
        expired.checked = 1;
        store.save(expired).unwrap();
        let (forced, ordinary) = tokio::join!(lookup(true), lookup(false));
        for result in [forced, ordinary] {
            assert_eq!(result.unwrap_err(), discovery_cache::unavailable());
        }
        assert!(server.requests.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn synthesized_metadata_does_not_reflect_scalar_credentials() {
        for token in ["null", "true"] {
            let server = RegistryServer::new(routes(false), Some(token));
            let cache = tempfile::tempdir().unwrap();
            let result = discover_cached(&server.url, Some(token), 0, Instant::now(), Some(cache.path()), false,
                |_, _, error| { panic!("{error}") }).await.unwrap();
            assert_eq!(result.len(), 1);
            let store = Store::open(cache.path(), &registry_url(&server.url).unwrap(), Some(token)).unwrap();
            assert!(store.load().unwrap().unwrap().fresh());
        }
    }

    #[tokio::test]
    async fn discovery_cache_does_not_cross_credentials_or_publish_partial_refresh() {
        let accepted = "configured-credential-one";
        let server = RegistryServer::new(routes(false), Some(accepted));
        let cache = tempfile::tempdir().unwrap();
        let lookup = |token, refresh| discover_cached(&server.url, token, 0,
            retry_deadline(Instant::now(), EXTENSION_TIMEOUT), Some(cache.path()), refresh,
            |_, _, _| Ok(()));
        assert_eq!(lookup(Some(accepted), false).await.unwrap().len(), 1);
        let enabled = Store::open(cache.path(), &registry_url(&server.url).unwrap(), Some(accepted)).unwrap();
        let rotated = "configured-credential-two";
        assert!(lookup(Some(rotated), false).await.unwrap().is_empty());
        assert!(lookup(None, false).await.unwrap().is_empty());
        assert!(enabled.load().unwrap().unwrap().fresh());
        server.statuses.lock().unwrap().insert("/v2/_catalog?n=100".into(), "403 Forbidden");
        assert!(lookup(Some(accepted), true).await.unwrap().is_empty());
        assert!(enabled.load().unwrap().is_none());
        assert!(lookup(Some(accepted), false).await.unwrap().is_empty());
    }

    fn take_retry_messages() -> Vec<String> {
        RETRY_MESSAGES.with(|messages| messages.take())
    }

    fn retry_delay(message: &str) -> u64 {
        message.split("retrying in ").nth(1).unwrap().split(' ').next().unwrap().parse().unwrap()
    }

    #[tokio::test]
    async fn retries_only_throttled_requests_with_exponential_backoff() {
        let server = RegistryServer::new(routes(false), None);
        let path = "/v2/_catalog?n=100";
        let url = format!("{}{path}", server.url);
        server.throttled.lock().unwrap().insert(path.into(), 2);
        let http = Http { retries: 2, debug: capture_retry, ..http_client(0).unwrap() };
        take_retry_messages();
        let started = std::time::Instant::now();
        let response = http.send(|client| client.get(&url)).await.unwrap();
        let elapsed = started.elapsed();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(server.requests.lock().unwrap().len(), 3);
        let messages = take_retry_messages();
        assert_eq!(messages.len(), 2);
        assert!(messages[0].contains("1 retries remaining"), "{}", messages[0]);
        assert!(messages[1].contains("0 retries remaining"), "{}", messages[1]);
        let first = retry_delay(&messages[0]);
        assert!((500..=1000).contains(&first), "{first}");
        assert_eq!(retry_delay(&messages[1]), first * 2);
        assert!(elapsed >= Duration::from_millis(first * 3), "{elapsed:?} < {}ms", first * 3);

        let missing = format!("{}/missing", server.url);
        let response = http.send(|client| client.get(&missing)).await.unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert_eq!(server.requests.lock().unwrap().len(), 4);
        assert!(take_retry_messages().is_empty());
    }

    #[tokio::test]
    async fn exhausted_or_disabled_retries_fail_with_rate_limit_error() {
        for retries in [0, 1] {
            let server = RegistryServer::new(routes(false), None);
            let path = "/v2/_catalog?n=100";
            let url = format!("{}{path}", server.url);
            server.throttled.lock().unwrap().insert(path.into(), 5);
            let http = Http { retries, debug: capture_retry, ..http_client(0).unwrap() };
            take_retry_messages();
            let error = http.send(|client| client.get(&url)).await.unwrap_err();
            assert_eq!(error, t!("oci.rateLimited", retries = retries).to_string());
            assert_eq!(server.requests.lock().unwrap().len(), retries as usize + 1);
            assert_eq!(take_retry_messages().len(), retries as usize);
        }
    }

    #[tokio::test]
    async fn zero_retry_timeout_still_allows_initial_requests() {
        let server = RegistryServer::new(routes(false), None);
        let path = "/v2/_catalog?n=100";
        let url = format!("{}{path}", server.url);
        server.throttled.lock().unwrap().insert(path.into(), 1);
        let http = Http {
            debug: capture_retry,
            ..super::http_client(2, retry_deadline(Instant::now(), Duration::ZERO)).unwrap()
        };
        let error = http.send(|client| client.get(&url)).await.unwrap_err();
        assert_eq!(error, t!("oci.retryDeadline").to_string());
        assert_eq!(take_retry_messages(), [t!("oci.retryDeadline").to_string()]);
        assert_eq!(server.requests.lock().unwrap().len(), 1);
        assert_eq!(http.send(|client| client.get(&url)).await.unwrap().status(), StatusCode::OK);
        assert_eq!(server.requests.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn pull_token_retries_throttled_probe_and_grant_with_repository_scope() {
        let mut routes = routes(false);
        routes.insert("/oauth2/token".into(), (String::new(), serde_json::to_vec(&json!({"token": "pull-token"})).unwrap()));
        let grant = "/oauth2/token?service=test&scope=repository%3Adsc%2Fresource%2Ftest.oci%3Apull";
        for (retries, throttled) in [(1, 1), (0, 1)] {
            for path in ["/v2/", grant] {
                let server = RegistryServer::new(routes.clone(), Some("pull-token"));
                server.throttled.lock().unwrap().insert(path.into(), throttled);
                let base = registry_url(&server.url).unwrap();
                let authority = &base[url::Position::BeforeHost..url::Position::AfterPort];
                let reference: Reference = format!("{authority}/dsc/resource/test.oci:latest").parse().unwrap();
                let http = Http { debug: capture_retry, ..http_client(retries).unwrap() };
                let result = pull_token(&http, &base, &reference, None).await;
                let requests = server.requests.lock().unwrap();
                assert_eq!(requests.iter().filter(|request| *request == path).count(), retries as usize + 1, "{path}");
                if retries == 0 {
                    assert_eq!(result.unwrap_err(), t!("oci.rateLimited", retries = 0).to_string(), "{path}");
                } else {
                    assert_eq!(result.unwrap().as_deref(), Some("pull-token"), "{path}");
                    assert!(requests.iter().any(|request| request == grant));
                }
            }
        }
        take_retry_messages();
    }

    #[tokio::test]
    async fn pull_token_honors_bearer_challenge_on_successful_probe() {
        let mut routes = routes(false);
        routes.insert("/oauth2/token".into(), (String::new(), serde_json::to_vec(&json!({"token": "pull-token"})).unwrap()));
        routes.insert("/v2/".into(), (
            "WWW-Authenticate: Bearer realm=\"http://{address}/oauth2/token\",service=\"test\"\r\n".into(),
            b"{}".to_vec(),
        ));
        let server = RegistryServer::new(routes, Some("pull-token"));
        let base = registry_url(&server.url).unwrap();
        let authority = &base[url::Position::BeforeHost..url::Position::AfterPort];
        let reference: Reference = format!("{authority}/dsc/resource/test.oci:latest").parse().unwrap();
        let token = pull_token(&http_client(0).unwrap(), &base, &reference, None).await.unwrap();
        assert_eq!(token.as_deref(), Some("pull-token"));
        assert!(server.requests.lock().unwrap().iter()
            .any(|path| path == "/oauth2/token?service=test&scope=repository%3Adsc%2Fresource%2Ftest.oci%3Apull"));
    }

    #[tokio::test]
    async fn pull_token_rejects_probe_errors_and_allows_unchallenged_401() {
        let mut grant_routes = routes(false);
        grant_routes.insert("/oauth2/token".into(), (String::new(), serde_json::to_vec(&json!({"token": "pull-token"})).unwrap()));
        for status in ["403 Forbidden", "404 Not Found", "500 Internal Server Error"] {
            let server = RegistryServer::new(grant_routes.clone(), Some("pull-token"));
            server.statuses.lock().unwrap().insert("/v2/".into(), status);
            let base = registry_url(&server.url).unwrap();
            let authority = &base[url::Position::BeforeHost..url::Position::AfterPort];
            let reference: Reference = format!("{authority}/dsc/resource/test.oci:latest").parse().unwrap();
            let result = pull_token(&http_client(0).unwrap(), &base, &reference, None).await;
            assert_eq!(result, Err(t!("oci.transport").to_string()), "{status}");
            assert_eq!(*server.requests.lock().unwrap(), ["/v2/"], "{status}");
        }

        let server = RegistryServer::new(routes(false), Some("pull-token"));
        let base = registry_url(&server.url).unwrap();
        let authority = &base[url::Position::BeforeHost..url::Position::AfterPort];
        let reference: Reference = format!("{authority}/dsc/resource/test.oci:latest").parse().unwrap();
        assert_eq!(pull_token(&http_client(0).unwrap(), &base, &reference, None).await, Ok(None));
        assert_eq!(*server.requests.lock().unwrap(), ["/v2/"]);
    }

    #[tokio::test]
    async fn tag_lists_require_a_tags_member() {
        for (body, expected) in [(json!({"errors":[]}), Err(invalid())), (json!({"tags":null}), Ok(Vec::new()))] {
            let mut routes = routes(false);
            routes.get_mut("/v2/dsc/resource/test.oci/tags/list?n=100").unwrap().1 = serde_json::to_vec(&body).unwrap();
            let server = RegistryServer::new(routes, None);
            let base = registry_url(&server.url).unwrap();
            let authority = &base[url::Position::BeforeHost..url::Position::AfterPort];
            let reference: Reference = format!("{authority}/dsc/resource/test.oci:latest").parse().unwrap();
            assert_eq!(list_tags(&http_client(0).unwrap(), &base, &reference, &mut None, None, &mut None).await, expected, "{body}");
        }
    }

    #[tokio::test]
    async fn discovery_retries_throttled_tag_and_manifest_requests() {
        let server = RegistryServer::new(routes(false), None);
        for path in ["/v2/dsc/resource/test.oci/tags/list?n=100", "/v2/dsc/resource/test.oci/manifests/example-1.0.0"] {
            server.throttled.lock().unwrap().insert(path.into(), 1);
        }
        let resources = discover(&server.url, None, 1, |_, _, error| panic!("{error}")).await.unwrap();
        assert_eq!(resources.len(), 1);
        assert!(server.throttled.lock().unwrap().values().all(|remaining| *remaining == 0));
    }

    #[tokio::test]
    async fn discovery_negotiates_and_reuses_repository_tokens_after_anonymous_probe() {
        for (protected, challenged) in [
            ("/v2/dsc/resource/test.oci/", "/v2/dsc/resource/test.oci/tags/list?n=100"),
            ("/v2/dsc/resource/test.oci/manifests/", "/v2/dsc/resource/test.oci/manifests/example-1.0.0"),
        ] {
            let server = RegistryServer::new_scoped(routes(false), &[
                ("/v2/_catalog", CATALOG_SCOPE), (protected, REPOSITORY_SCOPE),
            ]);
            let resources = discover(&server.url, None, 0, |_, _, error| panic!("{error}")).await.unwrap();
            assert_eq!(resources.len(), 1);
            let requests = server.requests.lock().unwrap();
            assert_eq!(requests.iter().filter(|path| path.as_str() == challenged).count(), 2);
            assert_eq!(requests.iter().filter(|path| path.starts_with("/oauth2/token?")).count(), 2);
            assert_eq!(requests.iter().filter(|path| path.ends_with("scope=repository%3Adsc%2Fresource%2Ftest.oci%3Apull")).count(), 1);
            let authorized = server.authorized_requests.lock().unwrap();
            assert!(authorized.iter().all(|(path, auth)| {
                if path.starts_with("/v2/_catalog") {
                    auth == &format!("Bearer {CATALOG_TOKEN}")
                } else {
                    path.starts_with(protected) && auth == &format!("Bearer {REPOSITORY_TOKEN}")
                }
            }));
            assert_eq!(authorized.iter().filter(|(path, _)| path == challenged).count(), 1);
        }
    }

    #[tokio::test]
    async fn repository_unauthorized_responses_do_not_replace_or_loop_on_tokens() {
        const CHALLENGED: &str = "/v2/dsc/resource/test.oci/tags/list?n=100";
        for (configured_token, expected_requests, expected_grants) in [
            (None, 2, 1), (Some("configured-token"), 1, 0),
        ] {
            let mut routes = routes(false);
            routes.insert("/oauth2/token".into(), (String::new(), json!({"token":"wrong-token"}).to_string().into_bytes()));
            let server = RegistryServer::new_scoped(routes, &[(CHALLENGED, REPOSITORY_SCOPE)]);
            let mut warnings = Vec::new();
            let resources = discover(&server.url, configured_token, 0, |_, _, error| {
                warnings.push(error.to_string());
                Ok(())
            }).await.unwrap();
            assert!(resources.is_empty());
            assert_eq!(warnings, [t!("oci.transport").to_string()]);
            let requests = server.requests.lock().unwrap();
            assert_eq!(requests.iter().filter(|path| path.as_str() == CHALLENGED).count(), expected_requests);
            assert_eq!(requests.iter().filter(|path| path.starts_with("/oauth2/token?")).count(), expected_grants);
        }

        let mut routes = routes(false);
        routes.get_mut(CHALLENGED).unwrap().0 = "WWW-Authenticate: Basic realm=\"test\"\r\n".to_string();
        let server = RegistryServer::new_scoped(routes, &[(CHALLENGED, REPOSITORY_SCOPE)]);
        server.statuses.lock().unwrap().insert(CHALLENGED.into(), "401 Unauthorized");
        let resources = discover(&server.url, None, 0, |_, _, error| {
            assert_eq!(error, t!("oci.transport"));
            Ok(())
        }).await.unwrap();
        assert!(resources.is_empty());
        let requests = server.requests.lock().unwrap();
        assert_eq!(requests.iter().filter(|path| path.as_str() == CHALLENGED).count(), 1);
        assert!(!requests.iter().any(|path| path.starts_with("/oauth2/token?")));
    }

    #[tokio::test]
    async fn late_manifest_challenge_rejects_earlier_metadata_containing_the_token() {
        const EARLIER: &str = "/v2/dsc/resource/test.oci/manifests/example-1.0.0";
        const LATER: &str = "/v2/dsc/resource/test.oci/manifests/example-2.0.0";
        let mut routes = routes(false);
        let mut index: Value = serde_json::from_slice(&routes[EARLIER].1).unwrap();
        index["annotations"]["org.opencontainers.image.description"] = json!(REPOSITORY_TOKEN);
        routes.get_mut(EARLIER).unwrap().1 = index.to_string().into_bytes();
        routes.insert(LATER.into(), version_routes(false, "2.0.0").remove(LATER).unwrap());
        routes.get_mut("/v2/dsc/resource/test.oci/tags/list?n=100").unwrap().1 =
            json!({"tags":["example-1.0.0", "example-2.0.0"]}).to_string().into_bytes();
        routes.insert("/v2/dsc/resource/test.oci/tags/list?n=100&last=example-2.0.0".into(),
            (String::new(), json!({"tags":[]}).to_string().into_bytes()));
        let server = RegistryServer::new_scoped(routes, &[(LATER, REPOSITORY_SCOPE)]);
        let mut warnings = Vec::new();
        let resources = discover(&server.url, None, 0, |_, tag, error| {
            warnings.push((tag.to_string(), error.to_string()));
            Ok(())
        }).await.unwrap();
        assert_eq!(resources.len(), 1);
        assert_eq!(resources[0]["version"], "2.0.0");
        assert_eq!(warnings, [("example-1.0.0".into(), t!("oci.credentialMetadata").to_string())]);
    }

    #[tokio::test]
    async fn encoded_credential_in_repository_is_not_returned_with_or_without_cache() {
        let token = "zzz";
        let mut fixture = routes(false);
        let reflected: Vec<_> = fixture.iter().filter(|(path, _)| path.contains("/dsc/resource/test.oci/"))
            .map(|(path, response)| (path.replace("/dsc/resource/test.oci/", "/dsc/resource/enp6/"), response.clone()))
            .collect();
        fixture.extend(reflected);
        fixture.get_mut("/v2/_catalog?n=100").unwrap().1 =
            json!({"repositories":["dsc/resource/test.oci","dsc/resource/enp6"]}).to_string().into_bytes();
        let server = RegistryServer::new(fixture, Some(token));
        let cache = tempfile::tempdir().unwrap();
        for root in [None, Some(cache.path())] {
            let mut warnings = Vec::new();
            let (artifacts, complete) = discover_with_pins(&server.url, Some(token), 0, Instant::now(),
                root, false, |_, _, error| { warnings.push(error.to_owned()); Ok(()) }).await.unwrap();
            assert!(!complete);
            assert_eq!(artifacts.len(), 1);
            assert_eq!(artifacts[0].reference.repository(), "dsc/resource/test.oci");
            assert_eq!(warnings, [t!("oci.credentialMetadata").to_string()]);
        }
        let base = registry_url(&server.url).unwrap();
        assert!(Store::open(cache.path(), &base, Some(token)).unwrap().load().unwrap().is_none());
    }

    #[tokio::test]
    async fn negotiated_catalog_credential_is_not_returned_with_or_without_cache() {
        let tag = "/v2/dsc/resource/test.oci/manifests/example-1.0.0";
        let mut fixture = routes(false);
        let mut index: Value = serde_json::from_slice(&fixture[tag].1).unwrap();
        index["annotations"]["org.opencontainers.image.description"] = json!(CATALOG_TOKEN);
        fixture.get_mut(tag).unwrap().1 = index.to_string().into_bytes();
        let server = RegistryServer::new_scoped(fixture, &[("/v2/_catalog", CATALOG_SCOPE)]);
        let cache = tempfile::tempdir().unwrap();
        for root in [None, Some(cache.path())] {
            let mut warnings = Vec::new();
            let (artifacts, _) = discover_with_pins(&server.url, None, 0, Instant::now(), root, false,
                |_, _, error| { warnings.push(error.to_owned()); Ok(()) }).await.unwrap();
            assert!(artifacts.is_empty());
            assert_eq!(warnings, [t!("oci.credentialMetadata").to_string()]);
        }
    }

    #[tokio::test]
    async fn negotiated_catalog_is_not_reused_across_scans() {
        let tag = "/v2/dsc/resource/test.oci/manifests/example-1.0.0";
        let server = RegistryServer::new_scoped(routes(false), &[("/v2/_catalog", CATALOG_SCOPE)]);
        let cache = tempfile::tempdir().unwrap();
        let store = Store::open(cache.path(), &registry_url(&server.url).unwrap(), None).unwrap();
        let discover = || discover_with_pins(&server.url, None, 0, Instant::now(),
            Some(cache.path()), false, |_, _, _| Ok(()));
        let (artifacts, complete) = discover().await.unwrap();
        assert_eq!(artifacts.len(), 1);
        assert!(complete);
        assert!(store.load().unwrap().is_none());

        {
            let mut routes = server.routes.lock().unwrap();
            let bytes = &mut routes.get_mut(tag).unwrap().1;
            let mut index: Value = serde_json::from_slice(bytes).unwrap();
            index["annotations"]["org.opencontainers.image.description"] = json!(CATALOG_TOKEN);
            *bytes = serde_json::to_vec(&index).unwrap();
        }
        server.requests.lock().unwrap().clear();
        let (artifacts, complete) = discover().await.unwrap();
        assert!(artifacts.is_empty());
        assert!(!complete);
        assert!(store.load().unwrap().is_none());
        assert!(server.requests.lock().unwrap().iter().any(|path| path.starts_with("/v2/_catalog")));
    }

    #[tokio::test]
    async fn weak_index_etag_does_not_reuse_a_pin_when_bytes_change() {
        let tag = "/v2/dsc/resource/test.oci/manifests/example-1.0.0";
        let mut fixture = routes(false);
        fixture.get_mut(tag).unwrap().0.push_str("ETag: W/\"stable\"\r\n");
        let server = RegistryServer::new(fixture, None);
        let cache = tempfile::tempdir().unwrap();
        let discover = |refresh| discover_with_pins(&server.url, None, 0, Instant::now(),
            Some(cache.path()), refresh, |_, _, error| panic!("{error}"));
        let original = discover(false).await.unwrap().0[0].install_context();
        server.routes.lock().unwrap().get_mut(tag).unwrap().1.push(b' ');
        assert_ne!(discover(true).await.unwrap().0[0].install_context(), original);
    }

    #[tokio::test]
    async fn repository_warnings_redact_tokens_negotiated_before_or_after_an_error() {
        let repository = format!("dsc/resource/{REPOSITORY_TOKEN}");
        let tag_before = format!("aaa-{REPOSITORY_TOKEN}");
        let tag_after = format!("zzz-{REPOSITORY_TOKEN}");
        let tags_path = format!("/v2/{repository}/tags/list?n=100");
        let index_path = format!("/v2/{repository}/manifests/example-1.0.0");
        for protected in [&tags_path, &index_path] {
            let mut routes = routes(false);
            let (_, index) = routes.remove("/v2/dsc/resource/test.oci/manifests/example-1.0.0").unwrap();
            routes.insert(index_path.clone(), (String::new(), index));
            routes.get_mut("/v2/_catalog?n=100").unwrap().1 =
                json!({"repositories":[repository]}).to_string().into_bytes();
            routes.get_mut("/v2/_catalog?n=100&last=one").unwrap().1 =
                json!({"repositories":[]}).to_string().into_bytes();
            routes.insert(tags_path.clone(), (String::new(),
                json!({"tags":[tag_before, "example-1.0.0", tag_after]}).to_string().into_bytes()));
            routes.insert("/oauth2/token".into(), (String::new(),
                json!({"token":REPOSITORY_TOKEN}).to_string().into_bytes()));
            let server = RegistryServer::new_scoped(routes, &[(protected, REPOSITORY_SCOPE)]);
            let mut warnings = Vec::new();
            let artifacts = discover(&server.url, None, 0, |repo, tag, error| {
                warnings.push((repo.to_string(), tag.to_string(), error.to_string()));
                Ok(())
            }).await.unwrap();
            assert!(artifacts.is_empty());
            let warning = |tag: &str, error: &str| ("[redacted]".to_string(), tag.to_string(), error.to_string());
            assert_eq!(warnings, [
                warning("", &t!("oci.transport")),
                warning("[redacted]", &t!("oci.transport")),
                warning("[redacted]", &t!("oci.transport")),
                warning("example-1.0.0", &t!("oci.credentialMetadata")),
            ]);
        }
    }

    #[test]
    fn registry_server_stops_without_draining_response_body() {
        let server = RegistryServer::new(
            BTreeMap::from([(
                "/oversized".into(),
                (String::new(), vec![b' '; LIMIT + 1]),
            )]),
            None,
        );
        let address = server.url.strip_prefix("http://").unwrap();
        let mut socket = std::net::TcpStream::connect(address).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        write!(socket, "GET /oversized HTTP/1.1\r\nHost: {address}\r\n\r\n").unwrap();
        let mut reader = BufReader::new(socket);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        assert_eq!(line, "HTTP/1.1 200 OK\r\n");
        let (completed, wait) = std::sync::mpsc::channel();
        let worker = thread::spawn(move || {
            drop(server);
            completed.send(()).unwrap();
        });
        let result = wait.recv_timeout(Duration::from_secs(10));
        drop(reader);
        worker.join().unwrap();
        result.unwrap();
    }

    pub(crate) fn routes(corrupt: bool) -> BTreeMap<String, (String, Vec<u8>)> {
        version_routes(corrupt, "1.0.0")
    }

    fn version_routes(corrupt: bool, version: &str) -> BTreeMap<String, (String, Vec<u8>)> {
        let annotations = json!({
            "com.microsoft.dsc.resource.id":"Test.Oci/Example",
            "com.microsoft.dsc.version":version,
            "com.microsoft.dsc.kind":"resource",
            "com.microsoft.dsc.capabilities": if corrupt { "not-json" } else { "[\"get\",\"set\",\"test\"]" },
            "com.microsoft.dsc.require-adapter":"",
            "com.microsoft.dsc.publisher":"Test publisher",
            "org.opencontainers.image.description":"Index annotation description",
            "org.opencontainers.image.created":"2026-11-22T00:00:00Z"
        });
        let (os, arch) = host_platform().unwrap();
        let child = json!({
            "mediaType": IMAGE, "digest": format!("sha256:{}", "a".repeat(64)), "size": 1472,
            "platform": {"os": os, "architecture": arch}
        });
        let index = json!({"schemaVersion":2,"mediaType":INDEX,"artifactType":ARTIFACT,
                        "annotations":annotations,"manifests":[child]});
        let prefix = "/v2/dsc/resource/test.oci";
        BTreeMap::from([
            (
                "/v2/_catalog?n=100".into(),
                (
                    "Link: </v2/_catalog?n=100&last=one>; rel=\"next\"\r\n".into(),
                    serde_json::to_vec(
                        &json!({"repositories":["dsc/resource/test.oci","unrelated"]}),
                    )
                    .unwrap(),
                ),
            ),
            (
                "/v2/_catalog?n=100&last=one".into(),
                (
                    String::new(),
                    serde_json::to_vec(&json!({"repositories":["dsc/resource/test.oci"]})).unwrap(),
                ),
            ),
            (
                format!("{prefix}/tags/list?n=100"),
                (
                    String::new(),
                    serde_json::to_vec(
                        &json!({"name":"dsc/resource/test.oci","tags":[format!("example-{version}")]}),
                    )
                    .unwrap(),
                ),
            ),
            (
                format!("{prefix}/tags/list?n=100&last=example-{version}"),
                (
                    String::new(),
                    serde_json::to_vec(&json!({"name":"dsc/resource/test.oci","tags":[]})).unwrap(),
                ),
            ),
            (
                format!("{prefix}/manifests/example-{version}"),
                (
                    format!("Content-Type: {INDEX}\r\n"),
                    serde_json::to_vec(&index).unwrap(),
                ),
            ),
        ])
    }

    #[tokio::test]
    async fn paginated_discovery_reads_only_index_annotations_for_both_auth_modes() {
        for token in [None, Some("test-token")] {
            let server = RegistryServer::new(routes(false), token);
            let resources = discover(&server.url, token, 0, |_, _, error| panic!("{error}"))
                .await
                .unwrap();
            assert_eq!(resources.len(), 1);
            assert_eq!(resources[0]["type"], "Test.Oci/Example");
            assert_eq!(resources[0]["capabilities"], json!(["get", "set", "test"]));
            assert_eq!(resources[0]["kind"], "resource");
            assert_eq!(resources[0]["author"], "Test publisher");
            assert_eq!(resources[0]["description"], "Index annotation description");
            assert_eq!(resources[0]["requireAdapter"], Value::Null);
            let requests = server.requests.lock().unwrap();
            assert_eq!(
                requests
                    .iter()
                    .filter(|path| path.contains("/manifests/"))
                    .count(),
                1
            );
            assert!(!requests.iter().any(|path| path.contains("/blobs/") || path.contains("/manifests/sha256:")));
            assert!(
                requests
                    .iter()
                    .any(|path| path.contains("_catalog?n=100&last=one"))
            );
        }
    }

    #[tokio::test]
    async fn annotation_metadata_preserves_adapter_and_filters_host_platform() {
        for compatible in [false, true] {
            let mut routes = routes(false);
            let path = "/v2/dsc/resource/test.oci/manifests/example-1.0.0";
            let mut index: Value = serde_json::from_slice(&routes[path].1).unwrap();
            index["annotations"]["com.microsoft.dsc.require-adapter"] = json!("Test/Adapter");
            if !compatible {
                let os = if std::env::consts::OS == "windows" { "linux" } else { "windows" };
                index["manifests"][0]["platform"]["os"] = json!(os);
            }
            routes.get_mut(path).unwrap().1 = serde_json::to_vec(&index).unwrap();
            let server = RegistryServer::new(routes, None);
            let resources = discover(&server.url, None, 0, |_, _, error| panic!("{error}"))
                .await.unwrap();
            if compatible {
                assert_eq!(resources[0]["requireAdapter"], "Test/Adapter");
                assert!(resources[0].get("manifest").is_none());
                assert!(resources[0].get("schema").is_none());
            } else {
                assert!(resources.is_empty());
            }
        }
    }

    #[tokio::test]
    async fn rejects_missing_or_malformed_listing_annotations() {
        for (key, value) in [
            ("com.microsoft.dsc.kind", Value::Null),
            ("com.microsoft.dsc.capabilities", Value::Null),
            ("com.microsoft.dsc.capabilities", json!("[42]")),
            ("com.microsoft.dsc.require-adapter", json!(42)),
            ("org.opencontainers.image.description", json!(42)),
        ] {
            let mut routes = routes(false);
            let path = "/v2/dsc/resource/test.oci/manifests/example-1.0.0";
            let mut index: Value = serde_json::from_slice(&routes[path].1).unwrap();
            index["annotations"][key] = value;
            routes.get_mut(path).unwrap().1 = serde_json::to_vec(&index).unwrap();
            let server = RegistryServer::new(routes, None);
            let mut warnings = Vec::new();
            let resources = discover(&server.url, None, 0, |_, _, error| {
                warnings.push(error.to_string());
                Ok(())
            }).await.unwrap();
            assert!(resources.is_empty(), "{key}");
            assert_eq!(warnings, [invalid()], "{key}");
        }
    }

    #[tokio::test]
    async fn anonymous_catalog_negotiates_and_reuses_token_for_pagination() {
        for key in ["token", "access_token"] {
            let mut routes = routes(false);
            routes.insert(
                "/oauth2/token".into(),
                (
                    String::new(),
                    serde_json::to_vec(&json!({key: "catalog-token"})).unwrap(),
                ),
            );
            let server = RegistryServer::new(routes, Some("catalog-token"));
            let http = http_client(0).unwrap();
            let (repositories, _) = catalog(&http, &registry_url(&server.url).unwrap(), None, &mut None, |error| {
                panic!("{error}")
            })
            .await
            .unwrap();
            assert_eq!(
                repositories,
                BTreeSet::from(["dsc/resource/test.oci".into()])
            );
            let requests = server.requests.lock().unwrap();
            let grants: Vec<_> = requests
                .iter()
                .filter(|path| path.starts_with("/oauth2/token?"))
                .collect();
            assert_eq!(grants.len(), 1);
            let grant = Url::parse(&format!("{}{}", server.url, grants[0])).unwrap();
            let parameters: BTreeMap<_, _> = grant.query_pairs().collect();
            assert_eq!(parameters["service"], "test");
            assert_eq!(parameters["scope"], "registry:catalog:*");
        }
    }

    #[tokio::test]
    async fn anonymous_catalog_rejects_invalid_grant_without_echoing_body() {
        let mut routes = routes(false);
        routes.insert(
            "/oauth2/token".into(),
            (
                String::new(),
                br#"{"error":"confidential-response"}"#.to_vec(),
            ),
        );
        let server = RegistryServer::new(routes, Some("catalog-token"));
        let mut warnings = Vec::new();
        let (repositories, _) = catalog(
            &http_client(0).unwrap(),
            &registry_url(&server.url).unwrap(),
            None,
            &mut None,
            |error| {
                warnings.push(error.to_string());
                Ok(())
            },
        )
        .await
        .unwrap();
        assert!(repositories.is_empty());
        assert_eq!(warnings, [t!("oci.token").to_string()]);
        assert!(!warnings[0].contains("confidential-response"));
    }

    #[tokio::test]
    async fn catalog_permissions_and_corrupt_content_are_warned() {
        let server = RegistryServer::new(routes(false), Some("required-token"));
        let mut warnings = Vec::new();
        assert!(
            discover(&server.url, None, 0, |_, _, error| {
                warnings.push(error.to_string());
                Ok(())
            })
            .await
            .unwrap()
            .is_empty()
        );
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("401"));
        let server = RegistryServer::new(routes(true), None);
        let mut warnings = Vec::new();
        assert!(
            discover(&server.url, None, 0, |_, _, error| {
                warnings.push(error.to_string());
                Ok(())
            })
            .await
            .unwrap()
            .is_empty()
        );
        assert_eq!(warnings, [invalid()]);
    }

    #[tokio::test]
    async fn pagination_and_repository_failures_preserve_other_discovered_resources() {
        for failure in ["catalog-page", "repository", "tag-page", "tag-loop"] {
            let mut routes = BTreeMap::new();
            for (repository, version) in [
                ("a-first", "1.0.0"),
                ("b-broken", "2.0.0"),
                ("c-last", "3.0.0"),
            ] {
                for (path, (headers, body)) in version_routes(false, version) {
                    if path.starts_with("/v2/dsc/resource/") {
                        routes.insert(
                            path.replace("test.oci", repository),
                            (
                                headers,
                                String::from_utf8(body)
                                    .unwrap()
                                    .replace("test.oci", repository)
                                    .into_bytes(),
                            ),
                        );
                    }
                }
            }
            routes.insert(
                "/v2/_catalog?n=100".into(),
                (
                    if failure == "catalog-page" {
                        "Link: </v2/_catalog?n=100&last=one>; rel=\"next\"\r\n".into()
                    } else {
                        String::new()
                    },
                    serde_json::to_vec(&json!({"repositories":[
                        "dsc/resource/a-first", 42, "dsc/resource/b-broken", "dsc/resource/c-last"
                    ]}))
                    .unwrap(),
                ),
            );
            let prefix = "/v2/dsc/resource/b-broken/tags/list";
            match failure {
                "repository" | "catalog-page" => {
                    routes.remove(&format!("{prefix}?n=100"));
                }
                "tag-page" => {
                    routes.remove(&format!("{prefix}?n=100&last=example-2.0.0"));
                }
                "tag-loop" => {
                    routes
                        .get_mut(&format!("{prefix}?n=100&last=example-2.0.0"))
                        .unwrap()
                        .1 = serde_json::to_vec(
                        &json!({"name":"dsc/resource/b-broken","tags":["example-2.0.0"]}),
                    )
                    .unwrap();
                }
                _ => unreachable!(),
            }
            let server = RegistryServer::new(routes, None);
            let mut warnings = Vec::new();
            let resources = discover(&server.url, None, 0, |repository, _, error| {
                warnings.push((repository.to_string(), error.to_string()));
                Ok(())
            })
            .await
            .unwrap();
            let versions: Vec<_> = resources
                .iter()
                .map(|resource| resource["version"].as_str().unwrap())
                .collect();
            assert!(versions.contains(&"1.0.0"), "{failure}");
            assert!(versions.contains(&"3.0.0"), "{failure}");
            if matches!(failure, "tag-page" | "tag-loop") {
                assert!(versions.contains(&"2.0.0"), "{failure}");
            }
            assert!(
                warnings
                    .iter()
                    .any(|(repository, _)| repository == "dsc/resource/b-broken")
            );
            assert!(
                warnings
                    .iter()
                    .any(|(repository, _)| repository == "_catalog")
            );
        }
    }

    #[tokio::test]
    async fn malformed_metadata_retains_healthy_versions_before_and_after_failures() {
        let prefix = "/v2/dsc/resource/test.oci";
        let mut all_routes = BTreeMap::new();
        for version in 1..=6 {
            let version = format!("{version}.0.0");
            let mut routes = version_routes(version == "5.0.0", &version);
            let index_path = format!("{prefix}/manifests/example-{version}");
            let mut index: Value = serde_json::from_slice(&routes[&index_path].1).unwrap();
            match version.as_str() {
                "2.0.0" => routes.get_mut(&index_path).unwrap().1 = b"confidential-body".to_vec(),
                "3.0.0" => {
                    index["manifests"][0]["platform"]["architecture"] = json!("invalid");
                    routes.get_mut(&index_path).unwrap().1 = serde_json::to_vec(&index).unwrap();
                }
                "4.0.0" => {
                    index["annotations"]["com.microsoft.dsc.kind"] = json!("invalid");
                    routes.get_mut(&index_path).unwrap().1 = serde_json::to_vec(&index).unwrap();
                }
                _ => {}
            }
            all_routes.extend(routes);
        }
        all_routes.get_mut(&format!("{prefix}/tags/list?n=100")).unwrap().1 =
            serde_json::to_vec(&json!({"name": "dsc/resource/test.oci", "tags": (1..=6).map(|version| format!("example-{version}.0.0")).collect::<Vec<_>>()})).unwrap();
        let server = RegistryServer::new(all_routes, None);
        let mut warnings = Vec::new();
        let resources = discover(&server.url, None, 0, |repository, tag, error| {
            warnings.push((repository.to_string(), tag.to_string(), error.to_string()));
            Ok(())
        })
        .await
        .unwrap();
        assert_eq!(
            resources
                .iter()
                .map(|resource| resource["version"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["1.0.0", "6.0.0"]
        );
        assert_eq!(warnings.len(), 4);
        for (warning, version) in warnings.iter().zip(2..=5) {
            assert_eq!(warning.0, "dsc/resource/test.oci");
            assert_eq!(warning.1, format!("example-{version}.0.0"));
            assert!(!warning.2.contains("confidential-body"));
        }
    }

    #[tokio::test]
    async fn manifest_accepts_exact_limit_and_rejects_declared_oversize() {
        for size in [LIMIT, LIMIT + 1] {
            let path = "/v2/dsc/resource/test.oci/manifests/example-1.0.0";
            let server = RegistryServer::new(
                BTreeMap::from([(
                    path.into(),
                    (format!("Content-Type: {INDEX}\r\n"), vec![b' '; size]),
                )]),
                Some("test-token"),
            );
            let base = registry_url(&server.url).unwrap();
            let authority = &base[url::Position::BeforeHost..url::Position::AfterPort];
            let reference: Reference = format!("{authority}/dsc/resource/test.oci:example-1.0.0")
                .parse()
                .unwrap();
            let result = manifest(
                &http_client(0).unwrap(),
                &base,
                &reference,
                &mut Some("test-token".into()),
            )
            .await;
            if size == LIMIT {
                assert_eq!(result.unwrap().len(), LIMIT);
            } else {
                assert_eq!(result.unwrap_err(), t!("oci.limit").to_string());
            }
        }
    }

    #[tokio::test]
    async fn tag_and_digest_manifest_streams_stop_at_limit_before_eof() {
        for selector in ["example-1.0.0".to_string(), format!("sha256:{}", "a".repeat(64))] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            let (release, wait) = std::sync::mpsc::channel();
            let worker = thread::spawn(move || {
                let (mut socket, _) = listener.accept().unwrap();
                socket
                    .set_write_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut reader = BufReader::new(socket.try_clone().unwrap());
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let path = line.split_whitespace().nth(1).unwrap().to_string();
                loop {
                    line.clear();
                    reader.read_line(&mut line).unwrap();
                    if line == "\r\n" {
                        break;
                    }
                }
                socket.write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n").unwrap();
                for chunk in [vec![b' '; LIMIT], vec![b' '; 1]] {
                    if write!(socket, "{:x}\r\n", chunk.len())
                        .and_then(|()| socket.write_all(&chunk))
                        .and_then(|()| socket.write_all(b"\r\n"))
                        .is_err()
                    {
                        break;
                    }
                }
                // Keep EOF withheld until the bounded reader has returned.
                wait.recv_timeout(Duration::from_secs(10)).unwrap();
                path
            });
            let base = registry_url(&format!("http://{address}")).unwrap();
            let separator = if selector.starts_with("sha256:") {
                "@"
            } else {
                ":"
            };
            let reference: Reference =
                format!("{address}/dsc/resource/test.oci{separator}{selector}")
                    .parse()
                    .unwrap();
            let result = tokio::time::timeout(
                Duration::from_secs(5),
                manifest(&http_client(0).unwrap(), &base, &reference, &mut None),
            )
            .await;
            release.send(()).unwrap();
            assert_eq!(
                worker.join().unwrap(),
                format!("/v2/dsc/resource/test.oci/manifests/{selector}")
            );
            assert_eq!(result.unwrap().unwrap_err(), t!("oci.limit").to_string());
        }
    }

    #[tokio::test]
    async fn retry_deadline_applies_after_successful_headers() {
        assert_stalled_retry_expires(true).await;
    }

    #[tokio::test]
    async fn retry_deadline_applies_before_headers() {
        assert_stalled_retry_expires(false).await;
    }

    #[tokio::test]
    async fn catalog_retry_deadline_covers_token_grant_and_authenticated_replay() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

        for stall_grant in [true, false] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let base = registry_url(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
            let challenge = format!("HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Bearer realm=\"{}token\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n", base);
            let throttled = "HTTP/1.1 429 Too Many Requests\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
            let grant = "HTTP/1.1 200 OK\r\nContent-Length: 16\r\nConnection: close\r\n\r\n{\"token\":\"test\"}";
            let (reached_stall, stalled) = tokio::sync::oneshot::channel();
            let server = tokio::spawn(async move {
                let requests = if stall_grant {
                    vec![("/v2/_catalog", throttled), ("/v2/_catalog", challenge.as_str()), ("/token", "")]
                } else {
                    vec![("/v2/_catalog", challenge.as_str()), ("/token", throttled), ("/token", grant), ("/v2/_catalog", "")]
                };
                for (path, response) in requests {
                    let (mut socket, _) = listener.accept().await.unwrap();
                    let mut reader = BufReader::new(&mut socket);
                    let mut line = String::new();
                    reader.read_line(&mut line).await.unwrap();
                    assert!(line.starts_with(&format!("GET {path}")));
                    loop {
                        line.clear();
                        assert_ne!(reader.read_line(&mut line).await.unwrap(), 0);
                        if line == "\r\n" {
                            break;
                        }
                    }
                    if response.is_empty() {
                        reached_stall.send(()).unwrap();
                        std::future::pending::<()>().await;
                        return;
                    }
                    socket.write_all(response.as_bytes()).await.unwrap();
                }
            });
            let http = super::http_client(1, Instant::now() + Duration::from_secs(1)).unwrap();
            let result = tokio::time::timeout(Duration::from_secs(3), RETRY_DELAY.scope(
                Duration::from_millis(10), catalog(&http, &base, None, &mut None, |error| Err(error.to_string())),
            )).await;
            server.abort();
            assert!(server.await.unwrap_err().is_cancelled());
            stalled.await.unwrap();
            assert_eq!(result.unwrap().unwrap_err(), t!("oci.retryDeadline").to_string());
        }
    }

    async fn assert_stalled_retry_expires(send_retry_headers: bool) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let (release, wait) = std::sync::mpsc::channel::<()>();
        let worker = thread::spawn(move || {
            for retry in [false, true] {
                let mut socket = loop {
                    match listener.accept() {
                        Ok((socket, _)) => break socket,
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            if !matches!(wait.recv_timeout(Duration::from_millis(5)), Err(std::sync::mpsc::RecvTimeoutError::Timeout)) {
                                return;
                            }
                        }
                        Err(error) => panic!("accept failed: {error}"),
                    }
                };
                socket.set_nonblocking(false).unwrap();
                socket.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                let mut reader = BufReader::new(&socket);
                let mut line = String::new();
                loop {
                    line.clear();
                    assert_ne!(reader.read_line(&mut line).unwrap(), 0);
                    if line == "\r\n" {
                        break;
                    }
                }
                if retry {
                    if send_retry_headers {
                        socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n").unwrap();
                    }
                    let _ = wait.recv_timeout(Duration::from_secs(5));
                } else {
                    socket.write_all(b"HTTP/1.1 429 Too Many Requests\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
                }
            }
        });
        let http = Http {
            debug: capture_retry,
            ..super::http_client(1, Instant::now() + Duration::from_secs(1)).unwrap()
        };
        let result = tokio::time::timeout(Duration::from_secs(3), RETRY_DELAY.scope(
            Duration::from_millis(10), async {
                let response = http.send(|client| client.get(format!("http://{address}/"))).await?;
                assert!(send_retry_headers);
                assert_eq!(response.status(), StatusCode::OK);
                limited_bytes(response).await
            },
        )).await;
        drop(release);
        worker.join().unwrap();
        assert_eq!(result.unwrap().unwrap_err(), t!("oci.retryDeadline").to_string());
        assert_eq!(take_retry_messages().last(), Some(&t!("oci.retryDeadline").to_string()));
    }

    #[test]
    fn rejects_duplicate_platforms_and_invalid_descriptors() {
        let routes = routes(false);
        let mut index: Value =
            serde_json::from_slice(&routes["/v2/dsc/resource/test.oci/manifests/example-1.0.0"].1)
                .unwrap();
        let child = index["manifests"][0].clone();
        index["manifests"].as_array_mut().unwrap().push(child);
        assert!(select_child(&index, host_platform().unwrap()).is_err());
        assert!(!descriptor_valid(&json!({"digest":"sha256:bad","size":1})));
        assert!(registry_url("http://remote.example").is_err());
    }
}

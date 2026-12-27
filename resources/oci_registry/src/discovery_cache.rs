// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use aho_corasick::{AhoCorasick, BuildError};
use crate::install::{check_path, create_directory};
use base64::{Engine as _, engine::general_purpose::{STANDARD_NO_PAD, URL_SAFE_NO_PAD}};
use reqwest::Url;
use ring::{hmac, rand::{SecureRandom, SystemRandom}};
use rust_i18n::t;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{BufReader, Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::time::{Instant, sleep_until};

pub(crate) const TTL: Duration = Duration::from_mins(5);
pub(crate) const CATALOG_TTL: Duration = Duration::from_mins(15);
pub(crate) const LOCK_WAIT: Duration = Duration::from_secs(2);
const HEAD_BUDGET: Duration = Duration::from_secs(4);
pub(crate) const DIRECTORY: &str = "oci-discovery-v7";
const MAX_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct Page {
    pub document: Value,
    pub etag: Option<String>,
    pub link: Option<String>,
    pub freshness: Freshness,
}

#[derive(Clone, Default, Deserialize, Serialize)]
pub(crate) struct Freshness {
    pub control: Option<String>,
    pub date: Option<String>,
    pub expires: Option<String>,
}

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct Candidate {
    pub reference: String,
    pub metadata: Value,
    pub descriptor: Value,
}

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct Index {
    pub digest: String,
    pub etag: Option<String>,
    pub head_usable: bool,
    pub candidate: Option<Candidate>,
    pub freshness: Freshness,
}

#[derive(Default, Deserialize, Serialize)]
pub(crate) struct Snapshot {
    binding: String,
    pub checked: u64,
    #[serde(default)]
    catalog_checked: u64,
    pub pages: BTreeMap<String, Page>,
    pub indexes: BTreeMap<String, Index>,
}

impl Snapshot {
    pub fn fresh(&self) -> bool {
        within(self.checked, TTL) && self.catalog_fresh()
    }

    fn catalog_fresh(&self) -> bool {
        within(self.catalog_checked, CATALOG_TTL)
    }

    #[cfg(test)]
    pub(crate) fn expire_catalog(&mut self) {
        self.catalog_checked = 0;
    }

    pub fn candidates(&self) -> impl Iterator<Item = &Candidate> {
        self.indexes.values().filter_map(|index| index.candidate.as_ref())
    }
}

fn now() -> Option<u64> {
    SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_millis().try_into().ok()
}

fn within(checked: u64, ttl: Duration) -> bool {
    now().and_then(|now| now.checked_sub(checked)).is_some_and(|age| Duration::from_millis(age) < ttl)
}

pub(crate) fn unavailable() -> String {
    t!("oci.discoveryCache").to_string()
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::with_capacity(bytes.len() * 2), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}

pub(crate) struct Store {
    directory: PathBuf,
    binding: String,
}

fn trusted_file(path: &Path) -> Result<Option<File>, String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file()
            && dsc_lib_security_context::has_user_tree_permissions(path) && private_permissions(path) =>
            File::open(path).map(Some).map_err(|_| unavailable()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        _ => Err(unavailable()),
    }
}

fn private_permissions(path: &Path) -> bool {
    #[cfg(windows)]
    { dsc_lib_security_context::has_private_user_permissions(path) }
    #[cfg(not(windows))]
    { let _ = path; true }
}

fn private_tempfile(directory: &Path) -> Result<tempfile::NamedTempFile, String> {
    let file = tempfile::NamedTempFile::new_in(directory).map_err(|_| unavailable())?;
    if !private_permissions(file.path()) { return Err(unavailable()); }
    Ok(file)
}

fn local_key(directory: &Path) -> Result<[u8; 32], String> {
    let path = directory.join("key");
    if trusted_file(&path)?.is_none() {
        let mut key = [0; 32];
        SystemRandom::new().fill(&mut key).map_err(|_| unavailable())?;
        let mut file = private_tempfile(directory)?;
        file.write_all(&key).map_err(|_| unavailable())?;
        if let Err(error) = file.persist_noclobber(&path)
            && error.error.kind() != std::io::ErrorKind::AlreadyExists {
            return Err(unavailable());
        }
    }
    let mut key = [0; 32];
    trusted_file(&path)?.ok_or_else(unavailable)?.read_exact(&mut key).map_err(|_| unavailable())?;
    Ok(key)
}

impl Store {
    pub fn open(root: &Path, base: &Url, token: Option<&str>) -> Result<Self, String> {
        let cache = root.join(DIRECTORY);
        let slot = format!("{}-{}-{}", hex(&Sha256::digest(base.as_str())), std::env::consts::OS, std::env::consts::ARCH);
        let directory = cache.join(slot);
        check_path(&directory, root).map_err(|_| unavailable())?;
        #[cfg(windows)]
        if !cache.is_dir() {
            create_directory(root).map_err(|_| unavailable())?;
            check_path(root, root).map_err(|_| unavailable())?;
            if let Err(error) = dsc_lib_security_context::create_private_user_directory(&cache)
                && error.kind() != std::io::ErrorKind::AlreadyExists {
                return Err(unavailable());
            }
        }
        #[cfg(windows)]
        if cache.is_dir() {
            check_path(&cache, root).map_err(|_| unavailable())?;
            if !private_permissions(&cache) { return Err(unavailable()); }
        }
        create_directory(&directory).map_err(|_| unavailable())?;
        check_path(&directory, root).map_err(|_| unavailable())?;
        if !private_permissions(&directory) { return Err(unavailable()); }
        let binding = if let Some(token) = token {
            let key = hmac::Key::new(hmac::HMAC_SHA256, &local_key(&directory)?);
            hex(hmac::sign(&key, token.as_bytes()).as_ref())
        } else {
            String::new()
        };
        // One hex digit gives sixteen reusable credential slots. A collision shares
        // the same lock, but never hits a snapshot bound to the other credential.
        let directory = directory.join(if binding.is_empty() { "anonymous" } else { &binding[..1] });
        check_path(&directory, root).map_err(|_| unavailable())?;
        create_directory(&directory).map_err(|_| unavailable())?;
        check_path(&directory, root).map_err(|_| unavailable())?;
        if !private_permissions(&directory) { return Err(unavailable()); }
        Ok(Self { directory, binding })
    }

    pub fn load(&self) -> Result<Option<Snapshot>, String> {
        Ok(self.read_snapshot()?.filter(|snapshot| snapshot.binding == self.binding))
    }

    fn read_snapshot(&self) -> Result<Option<Snapshot>, String> {
        let Some(file) = trusted_file(&self.directory.join("snapshot.json"))? else { return Ok(None); };
        if file.metadata().map_err(|_| unavailable())?.len() > MAX_BYTES {
            return Err(unavailable());
        }
        let snapshot: Snapshot = serde_json::from_reader(BufReader::new(file.take(MAX_BYTES)))
            .map_err(|_| unavailable())?;
        Ok(Some(snapshot))
    }

    pub async fn lock(&self, deadline: Instant) -> Result<File, String> {
        let path = self.directory.join("refresh.lock");
        let file = if let Some(file) = trusted_file(&path)? {
            file
        } else {
            let file = private_tempfile(&self.directory)?;
            match file.persist_noclobber(&path) {
                Ok(file) => file,
                Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists =>
                    trusted_file(&path)?.ok_or_else(unavailable)?,
                Err(_) => return Err(unavailable()),
            }
        };
        // Windows requires write access for the exclusive lock. The path was checked above.
        let file = if cfg!(windows) {
            fs::OpenOptions::new().read(true).write(true).open(path).map_err(|_| unavailable())?
        } else {
            file
        };
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(file),
                Err(std::fs::TryLockError::WouldBlock) if Instant::now() < deadline =>
                    sleep_until((Instant::now() + Duration::from_millis(25)).min(deadline)).await,
                Err(_) => return Err(unavailable()),
            }
        }
    }

    pub fn save(&self, mut snapshot: Snapshot) -> Result<(), String> {
        snapshot.binding.clone_from(&self.binding);
        if snapshot.checked == 0 {
            return Err(unavailable());
        }
        let bytes = serde_json::to_vec(&snapshot).map_err(|_| unavailable())?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(unavailable());
        }
        let mut file = private_tempfile(&self.directory)?;
        file.write_all(&bytes).map_err(|_| unavailable())?;
        file.persist(self.directory.join("snapshot.json")).map_err(|_| unavailable())?;
        Ok(())
    }

    pub fn discard(&self) -> Result<(), String> {
        if self.read_snapshot().is_ok_and(|snapshot| snapshot.is_some_and(|snapshot| snapshot.binding != self.binding)) {
            return Ok(());
        }
        match fs::remove_file(self.directory.join("snapshot.json")) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(_) => Err(unavailable()),
        }
    }
}

#[derive(Default)]
pub(crate) struct Scan {
    pub previous: Snapshot,
    pub next: Snapshot,
    pub reuse_catalog: bool,
    bytes: u64,
    credentials: BTreeSet<Arc<str>>,
    head_elapsed: Duration,
    pub incomplete: bool,
}

impl Scan {
    pub fn head_budget(&self) -> Duration {
        HEAD_BUDGET.saturating_sub(self.head_elapsed)
    }

    pub fn record_head_probe(&mut self, elapsed: Duration, usable: bool) {
        self.head_elapsed = if usable { self.head_elapsed.saturating_add(elapsed) } else { HEAD_BUDGET };
    }

    pub fn new(previous: Snapshot, refresh: bool) -> Self {
        let reuse_catalog = !refresh && previous.catalog_fresh();
        let checked = now().unwrap_or_default();
        let catalog_checked = if reuse_catalog { previous.catalog_checked } else { checked };
        Self { previous, reuse_catalog, next: Snapshot { checked, catalog_checked, ..Snapshot::default() }, ..Self::default() }
    }

    pub fn entry_size(&mut self, key: &str, value: &impl Serialize) -> bool {
        if self.incomplete {
            return false;
        }
        self.bytes += key.len() as u64 + serde_json::to_vec(value).map_or(MAX_BYTES, |bytes| bytes.len() as u64);
        if self.bytes > MAX_BYTES {
            self.incomplete = true;
        }
        !self.incomplete
    }

    pub fn remember_credential(&mut self, token: Arc<str>) {
        if !token.is_empty() {
            self.credentials.insert(token);
        }
    }

    pub fn check_credentials(&mut self) {
        if self.incomplete || self.credentials.is_empty() {
            return;
        }
        self.incomplete = (|| {
            let matcher = CredentialMatcher::new(self.credentials.iter().map(AsRef::as_ref)).ok()?;
            let value = serde_json::to_value(&self.next).ok()?;
            let reflected = |text: &str| matcher.is_reflected(text);
            Some(crate::oci::matches_credential(&value, false, &reflected)
                || self.next.pages.values().any(|page|
                    crate::oci::matches_credential(&page.document, true, &reflected))
                || self.next.indexes.values().any(|index|
                    index.candidate.as_ref().is_some_and(|candidate|
                        crate::oci::matches_credential(&candidate.descriptor, true, &reflected))))
        })().unwrap_or(true);
    }
}

pub(crate) struct CredentialMatcher(AhoCorasick);

impl CredentialMatcher {
    pub fn new<'a>(tokens: impl Iterator<Item = &'a str>) -> Result<Self, BuildError> {
        AhoCorasick::new(tokens.flat_map(|token| [
            token.to_owned(), STANDARD_NO_PAD.encode(token.as_bytes()), URL_SAFE_NO_PAD.encode(token.as_bytes()),
        ])).map(Self)
    }

    pub fn is_reflected(&self, text: &str) -> bool {
        let encoded_credential = |text: &[u8]| text.split(|byte|
            !byte.is_ascii_alphanumeric() && !matches!(byte, b'+' | b'/' | b'-' | b'_'))
            .filter(|word| word.len() >= 2)
            .any(|word| [&STANDARD_NO_PAD, &URL_SAFE_NO_PAD].iter()
                .any(|engine| engine.decode(word).is_ok_and(|bytes| self.0.is_match(&bytes))));
        let mut decoded = std::borrow::Cow::Borrowed(text.as_bytes());
        for _ in 0..8 {
            if self.0.is_match(decoded.as_ref()) || encoded_credential(&decoded)
                || (decoded.contains(&b'+') && self.0.is_match(&decoded.iter()
                    .map(|&byte| if byte == b'+' { b' ' } else { byte }).collect::<Vec<_>>())) {
                return true;
            }
            if !decoded.contains(&b'%') {
                return false;
            }
            let next: Vec<_> = percent_encoding::percent_decode(&decoded).collect();
            if next == decoded.as_ref() {
                return false;
            }
            decoded = std::borrow::Cow::Owned(next);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completed_snapshot_rejects_earlier_grants_in_encoded_pagination() {
        let mut scan = Scan::default();
        scan.remember_credential(Arc::from("earlier/grant"));
        scan.next.pages.insert("https://registry.test/v2/_catalog?last=earlier%252fgrant".into(), Page {
            document: serde_json::json!({"repositories": []}),
            etag: None,
            link: None,
            freshness: Freshness::default(),
        });
        scan.remember_credential(Arc::from("later-grant"));
        scan.check_credentials();
        assert!(scan.incomplete);
    }

    #[test]
    fn completed_snapshot_rejects_base64_grants_in_retained_headers() {
        for encoded in ["w78=", "w78", "fn5+", "fn5-"] {
            let mut scan = Scan::default();
            let token = if encoded.starts_with("w78") { "\u{ff}" } else { "~~~" };
            scan.remember_credential(Arc::from(token));
            scan.next.pages.insert("page".into(), Page {
                document: serde_json::json!({"repositories":[]}),
                etag: Some(format!("\"{encoded}\"")),
                link: None,
                freshness: Freshness::default(),
            });
            scan.check_credentials();
            assert!(scan.incomplete);
        }
        for in_header in [true, false] {
            let mut scan = Scan::default();
            scan.remember_credential(Arc::from("fixture-token"));
            let encoded = base64::engine::general_purpose::STANDARD.encode("Bearer fixture-token");
            scan.next.indexes.insert("tag".into(), Index {
                digest: "digest".into(),
                etag: in_header.then(|| format!("W/\"{encoded}\"")),
                head_usable: false,
                candidate: Some(Candidate {
                    reference: "reference".into(),
                    metadata: serde_json::json!({"description": if in_header { "" } else { &encoded }}),
                    descriptor: Value::Null,
                }),
                freshness: Freshness::default(),
            });
            scan.check_credentials();
            assert!(scan.incomplete, "in_header={in_header}");
        }
    }

    #[test]
    fn completed_snapshot_rejects_grants_reflected_as_json_scalars() {
        for (credential, echo) in [
            ("123456", serde_json::json!(123456)),
            ("true", serde_json::json!(true)),
            ("null", serde_json::Value::Null),
        ] {
            let mut scan = Scan::default();
            scan.next.pages.insert("page".into(), Page {
                document: serde_json::json!({"repositories": [], "echo": echo}),
                etag: Some("validator".into()),
                link: Some("next".into()),
                freshness: Freshness {
                    control: Some("max-age=900".into()),
                    date: Some("date".into()),
                    expires: Some("expires".into()),
                },
            });
            scan.remember_credential(Arc::from(credential));
            scan.check_credentials();
            assert!(scan.incomplete, "cache accepted a reflected {echo}");
        }
    }

    #[test]
    fn credential_slots_keep_independent_snapshots_and_locks() {
        let root = tempfile::tempdir().unwrap();
        let base = Url::parse("https://registry.test/").unwrap();
        let first = Store::open(root.path(), &base, Some("first")).unwrap();
        let second = Store::open(root.path(), &base, None).unwrap();
        for store in [&first, &second] {
            store.save(Scan::new(Snapshot::default(), false).next).unwrap();
        }
        assert_ne!(first.directory, second.directory);
        assert!(first.load().unwrap().unwrap().fresh());
        assert!(second.load().unwrap().unwrap().fresh());
    }

    #[tokio::test]
    async fn rotating_credentials_reuse_bounded_slots_without_racing_refresh() {
        let root = tempfile::tempdir().unwrap();
        let base = Url::parse("https://registry.test/").unwrap();
        let mut used = BTreeMap::new();
        for rotation in 0..64 {
            let store = Store::open(root.path(), &base, Some(&format!("rotated-token-{rotation}"))).unwrap();
            if let Some(previous) = used.get(&store.directory) {
                let previous: &Store = previous;
                let guard = previous.lock(Instant::now()).await.unwrap();
                assert!(store.lock(Instant::now()).await.is_err());
                assert!(store.load().unwrap().is_none());
                assert!(previous.load().unwrap().is_some());
                drop(guard);
            }
            let _guard = store.lock(Instant::now()).await.unwrap();
            store.discard().unwrap();
            if let Some(previous) = used.get(&store.directory) {
                assert!(previous.load().unwrap().is_some());
            }
            store.save(Scan::new(Snapshot::default(), false).next).unwrap();
            if let Some(previous) = used.insert(store.directory.clone(), store) {
                assert!(previous.load().unwrap().is_none());
            }
        }
        let directory = used.keys().next().unwrap().parent().unwrap();
        assert!(fs::read_dir(directory).unwrap().count() <= 16 + 1); // Credential slots and HMAC key.
    }
}

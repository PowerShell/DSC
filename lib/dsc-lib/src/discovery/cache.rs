// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use crate::DscError;
use rust_i18n::t;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::value::{RawValue, to_raw_value};
use std::{
    collections::HashMap,
    fs::{File, Metadata},
    io::{BufWriter, ErrorKind, Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use tracing::warn;

const MAX_BYTES: u64 = 8 * 1024 * 1024;
const MAX_ENTRY_BYTES: usize = 1024 * 1024;
const FORMAT_VERSION: u32 = 1;
const ENGINE_VERSION: &str = env!("CARGO_PKG_VERSION");
const EXPIRY_DAYS: u64 = 30;

/// Select which discovery metadata to invalidate. Installed resources are not affected.
pub enum Invalidation<'a> {
    /// Drop all parsed manifests and in-process provider snapshots.
    All,
    /// Drop entries under the specified file or directory.
    Path(&'a Path),
    /// Drop the specified provider's in-process snapshot. Does not clear provider-owned storage.
    Extension(&'a crate::types::FullyQualifiedTypeName),
}

/// Invalidate cached discovery data. A path selects a manifest or a directory and its descendants.
///
/// # Errors
///
/// Returns an error if the persistent cache cannot be safely updated.
pub fn invalidate(scope: Invalidation<'_>) -> Result<(), DscError> {
    if !matches!(scope, Invalidation::Extension(_))
        && let Some(mut cache) = ManifestCache::open(false)?
    {
        cache.invalidate(&scope)?;
    }
    super::command_discovery::invalidate(&scope);
    Ok(())
}

#[derive(Deserialize, Serialize, PartialEq, Eq)]
struct Fingerprint {
    len: u64,
    modified: SystemTime,
    #[cfg(unix)]
    identity: (u64, u64, i64, i64),
    #[cfg(windows)]
    created: u64,
}

impl Fingerprint {
    fn new(metadata: &Metadata) -> Option<Self> {
        if !metadata.is_file() {
            return None;
        }
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        #[cfg(windows)]
        use std::os::windows::fs::MetadataExt;
        Some(Self {
            len: metadata.len(),
            modified: metadata.modified().ok()?,
            #[cfg(unix)]
            identity: (
                metadata.dev(),
                metadata.ino(),
                metadata.ctime(),
                metadata.ctime_nsec(),
            ),
            #[cfg(windows)]
            created: metadata.creation_time(),
        })
    }
}

#[derive(Deserialize, Serialize)]
struct Entry {
    fingerprint: Fingerprint,
    parsed: Box<RawValue>,
    used_day: u64,
}

#[derive(Deserialize, Serialize)]
struct DiskCache<T, E> {
    format: u32,
    engine: T,
    entries: E,
}

pub(crate) struct ManifestCache {
    entries: HashMap<PathBuf, Entry>,
    file: PathBuf,
    _lock: File,
    dirty: bool,
    day: u64,
    new_bytes: usize,
}

impl ManifestCache {
    pub(crate) fn for_discovery() -> Option<Self> {
        if crate::settings::global::get_or_init()
            .resolved()
            .resource_path
            .restricted
            .value
        {
            return None;
        }
        Self::open(true).map_err(report_error).ok().flatten()
    }

    fn open(create: bool) -> Result<Option<Self>, DscError> {
        let directory = crate::cache::root()?.with_file_name("discovery-cache");
        Self::open_at(&directory, create)
    }

    fn open_at(directory: &Path, create: bool) -> Result<Option<Self>, DscError> {
        if !create && !directory.try_exists()? {
            return Ok(None);
        }
        crate::cache::check_directory(directory, directory)?;
        crate::cache::create_directory(directory)?;
        crate::cache::check_directory(directory, directory)?;
        let lock = crate::cache::open_lock(&directory.join("lock"))?;
        lock.lock()?;
        let file = directory.join("manifests.json");
        let (mut entries, mut dirty) = match std::fs::symlink_metadata(&file) {
            Ok(metadata)
                if metadata.is_file()
                    && dsc_lib_security_context::has_user_tree_permissions(&file) =>
            {
                let snapshot = (metadata.len() <= MAX_BYTES).then(|| {
                    let mut bytes = Vec::new();
                    File::open(&file)?
                        .take(MAX_BYTES + 1)
                        .read_to_end(&mut bytes)?;
                    Ok::<_, DscError>(serde_json::from_slice::<
                        DiskCache<String, HashMap<PathBuf, Entry>>,
                    >(&bytes)?)
                });
                match snapshot {
                    Some(Ok(snapshot))
                        if snapshot.format == FORMAT_VERSION
                            && snapshot.engine == ENGINE_VERSION =>
                    {
                        (snapshot.entries, false)
                    }
                    Some(Err(error)) => {
                        report_error(error);
                        (HashMap::new(), true)
                    }
                    _ => (HashMap::new(), true),
                }
            }
            Ok(_) => return Err(std::io::Error::from(ErrorKind::PermissionDenied).into()),
            Err(error) if error.kind() == ErrorKind::NotFound => (HashMap::new(), false),
            Err(error) => return Err(error.into()),
        };
        let day = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs() / 86_400);
        let original_count = entries.len();
        entries.retain(|_, entry| day.saturating_sub(entry.used_day) < EXPIRY_DAYS);
        dirty |= entries.len() != original_count;
        Ok(Some(Self {
            entries,
            file,
            _lock: lock,
            dirty,
            day,
            new_bytes: 0,
        }))
    }

    pub(crate) fn parse<T: DeserializeOwned + Serialize>(
        &mut self,
        path: &Path,
        parse: impl FnOnce() -> Result<T, DscError>,
    ) -> Result<T, DscError> {
        let Some(key) = std::path::absolute(path)
            .ok()
            .filter(|p| p.to_str().is_some())
        else {
            return parse();
        };
        let fingerprint = || {
            std::fs::metadata(path)
                .ok()
                .as_ref()
                .and_then(Fingerprint::new)
        };
        let Some(before) = fingerprint() else {
            return parse();
        };
        if let Some(entry) = self.entries.get_mut(&key)
            && entry.fingerprint == before
        {
            match serde_json::from_str(entry.parsed.get()) {
                Ok(parsed) => {
                    if entry.used_day != self.day {
                        entry.used_day = self.day;
                        self.dirty = true;
                    }
                    return Ok(parsed);
                }
                Err(error) => report_error(error),
            }
        }
        self.dirty |= self.entries.remove(&key).is_some();
        let parsed = parse()?;
        if before.len <= MAX_ENTRY_BYTES as u64
            && self.new_bytes < MAX_BYTES as usize
            && fingerprint().as_ref() == Some(&before)
        {
            match to_raw_value(&parsed) {
                Ok(value) if value.get().len() <= MAX_ENTRY_BYTES => {
                    self.new_bytes += value.get().len() + key.as_os_str().len() + 128;
                    self.entries.insert(
                        key,
                        Entry {
                            fingerprint: before,
                            parsed: value,
                            used_day: self.day,
                        },
                    );
                    self.dirty = true;
                }
                Ok(_) => (),
                Err(error) => report_error(error),
            }
        }
        Ok(parsed)
    }

    pub(crate) fn finish(mut self) {
        if self.dirty {
            let _ = self.save().map_err(report_error);
        }
    }

    fn invalidate(&mut self, scope: &Invalidation<'_>) -> Result<(), DscError> {
        let previous_count = self.entries.len();
        match scope {
            Invalidation::All => self.entries.clear(),
            Invalidation::Path(path) => {
                let path = std::path::absolute(path)?;
                let canonical = path.canonicalize().ok();
                self.entries.retain(|entry, _| {
                    !entry.starts_with(&path)
                        && !canonical.as_ref().is_some_and(|p| entry.starts_with(p))
                });
            }
            Invalidation::Extension(_) => return Ok(()),
        }
        if self.dirty || self.entries.len() != previous_count {
            self.save()?;
        }
        Ok(())
    }

    fn save(&mut self) -> Result<(), DscError> {
        let mut entries: Vec<_> = self.entries.iter().collect();
        entries.sort_unstable_by_key(|(path, entry)| (std::cmp::Reverse(entry.used_day), *path));
        let mut size = 128 + ENGINE_VERSION.len();
        let mut retained = HashMap::new();
        for (path, entry) in entries {
            let bytes = serde_json::to_string(path)?.len()
                + serde_json::to_string(&entry.fingerprint)?.len()
                + entry.parsed.get().len()
                + 64;
            if size + bytes <= MAX_BYTES as usize {
                size += bytes;
                retained.insert(path, entry);
            }
        }
        let snapshot = DiskCache {
            format: FORMAT_VERSION,
            engine: ENGINE_VERSION,
            entries: retained,
        };
        let mut temporary =
            tempfile::NamedTempFile::new_in(self.file.parent().expect("cache file has a parent"))?;
        let mut writer = BufWriter::new(temporary.as_file_mut());
        serde_json::to_writer(&mut writer, &snapshot)?;
        writer.flush()?;
        drop(writer);
        temporary.persist(&self.file).map_err(|error| error.error)?;
        Ok(())
    }
}

fn report_error(error: impl std::fmt::Display) {
    warn!(
        "{}",
        t!("discovery.manifestCacheUnavailable", error = error)
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persists_manifest_entries_and_invalidates_only_the_selected_directory() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("cache");
        let first_dir = root.path().join("path");
        let second_dir = root.path().join("path-other");
        std::fs::create_dir(&first_dir).unwrap();
        std::fs::create_dir(&second_dir).unwrap();
        let first = first_dir.join("one.yaml");
        let second = second_dir.join("two.yaml");
        std::fs::write(&first, "first").unwrap();
        std::fs::write(&second, "second").unwrap();

        let mut cache = ManifestCache::open_at(&directory, true).unwrap().unwrap();
        assert_eq!(
            cache.parse(&first, || Ok(String::from("first"))).unwrap(),
            "first"
        );
        assert_eq!(
            cache.parse(&second, || Ok(String::from("second"))).unwrap(),
            "second"
        );
        cache.finish();

        let mut cache = ManifestCache::open_at(&directory, false).unwrap().unwrap();
        assert_eq!(
            cache
                .parse::<String>(&first, || panic!("expected a cache hit"))
                .unwrap(),
            "first"
        );
        cache.invalidate(&Invalidation::Path(&first_dir)).unwrap();
        drop(cache);

        let mut cache = ManifestCache::open_at(&directory, false).unwrap().unwrap();
        assert_eq!(
            cache
                .parse(&first, || Ok(String::from("reparsed")))
                .unwrap(),
            "reparsed"
        );
        assert_eq!(
            cache
                .parse::<String>(&second, || panic!("unrelated entry was invalidated"))
                .unwrap(),
            "second"
        );
        std::fs::write(&second, "changed in place").unwrap();
        assert_eq!(
            cache
                .parse(&second, || Ok(std::fs::read_to_string(&second)?))
                .unwrap(),
            "changed in place"
        );
    }

    #[test]
    fn rebuilds_a_corrupt_snapshot_and_skips_large_entries() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("cache");
        let manifest = root.path().join("manifest.yaml");
        std::fs::write(&manifest, "manifest").unwrap();
        let mut cache = ManifestCache::open_at(&directory, true).unwrap().unwrap();
        cache
            .parse(&manifest, || Ok(String::from("original")))
            .unwrap();
        cache.finish();
        std::fs::write(directory.join("manifests.json"), "{").unwrap();

        let mut cache = ManifestCache::open_at(&directory, false).unwrap().unwrap();
        let oversized = "a".repeat(MAX_ENTRY_BYTES);
        assert_eq!(
            cache.parse(&manifest, || Ok(oversized.clone())).unwrap(),
            oversized
        );
        cache.finish();

        let cache = ManifestCache::open_at(&directory, false).unwrap().unwrap();
        assert!(!cache.dirty);
        assert!(cache.entries.is_empty());
    }
}

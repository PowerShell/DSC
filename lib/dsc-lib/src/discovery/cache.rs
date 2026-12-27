// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use crate::DscError;
use dsc_lib_security_context::{SecurityContext, get_security_context};
use rust_i18n::t;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::value::{RawValue, to_raw_value};
use std::{
    collections::HashMap,
    env,
    fs::{File, TryLockError},
    io::{BufWriter, ErrorKind, Read, Seek, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use tracing::warn;
use uuid::Uuid;

const MAX_BYTES: u64 = 8 * 1024 * 1024;
const MAX_ENTRY_BYTES: usize = 1024 * 1024;
// Bump when the disk layout or cached manifest parsing/serialization changes,
// including new accepted fields or defaults, even when the crate version is unchanged.
const FORMAT_VERSION: u32 = 4;
const ENGINE_VERSION: &str = env!("CARGO_PKG_VERSION");
const EXPIRY_DAYS: u64 = 30;

/// Select which discovery metadata to invalidate. Installed resources are not affected.
pub enum Invalidation<'a> {
    /// Drop all parsed manifests and in-process provider snapshots.
    All,
    /// Drop entries under the specified file or directory.
    Path(&'a Path),
    /// Drop the specified provider's in-process snapshot, without touching parsed manifests.
    /// The next local scan invokes providers again; provider-owned storage is not affected.
    Extension(&'a crate::types::FullyQualifiedTypeName),
}

/// Invalidate cached discovery data. A path selects a manifest or a directory and its descendants.
/// Every scope also refreshes cached resource schemas, which are keyed by type and version.
/// Previously returned or deserialized resources cannot repopulate the refreshed schema cache.
/// Subsequent lookups through [`crate::DscManager`] refresh their selected resources and extensions.
/// For a directly managed [`super::Discovery`], call [`super::Discovery::clear_cache`] before reuse.
///
/// # Errors
///
/// Returns an error if the persistent cache cannot be safely updated.
pub fn invalidate(scope: Invalidation<'_>) -> Result<(), DscError> {
    let disk_result = (|| {
        if !matches!(scope, Invalidation::Extension(_))
            && let Some((mut cache, lock)) = ManifestCache::open(false)?
        {
            cache.invalidate(&scope, &lock)?;
        }
        Ok(())
    })();
    super::command_discovery::invalidate(&scope);
    disk_result
}

#[derive(Deserialize, Serialize, PartialEq, Eq)]
struct Fingerprint {
    len: u64,
    modified: SystemTime,
    #[cfg(unix)]
    identity: (u64, u64, i64, i64),
    #[cfg(windows)]
    changed: i64,
}

impl Fingerprint {
    fn from_path(path: &Path) -> Option<Self> {
        #[cfg(windows)]
        let file = File::open(path).ok()?;
        #[cfg(windows)]
        let metadata = file.metadata().ok()?;
        #[cfg(not(windows))]
        let metadata = std::fs::metadata(path).ok()?;
        if !metadata.is_file() {
            return None;
        }
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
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
            changed: windows_change_time(&file)?,
        })
    }
}

#[cfg(windows)]
fn windows_change_time(file: &File) -> Option<i64> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{FILE_BASIC_INFO, FileBasicInfo, GetFileInformationByHandleEx},
    };
    let mut info = FILE_BASIC_INFO::default();
    // The handle is borrowed from an open File, and the buffer matches FileBasicInfo.
    unsafe {
        GetFileInformationByHandleEx(
            HANDLE(file.as_raw_handle()),
            FileBasicInfo,
            (&raw mut info).cast(),
            u32::try_from(std::mem::size_of::<FILE_BASIC_INFO>()).ok()?,
        )
    }
    .ok()?;
    (info.ChangeTime > 0).then_some(info.ChangeTime)
}

#[derive(Deserialize, Serialize)]
struct Entry {
    fingerprint: Fingerprint,
    parsed: Box<RawValue>,
    used_day: u64,
    #[serde(skip)]
    new: bool,
}

impl Entry {
    fn size(&self, path: &Path) -> Result<usize, DscError> {
        Ok(Self::overhead(path, &self.fingerprint)? + self.parsed.get().len())
    }

    fn overhead(path: &Path, fingerprint: &Fingerprint) -> Result<usize, DscError> {
        Ok(serde_json::to_string(path)?.len() + serde_json::to_string(fingerprint)?.len() + 64)
    }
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
    revision: Vec<u8>,
    dirty: bool,
    day: u64,
    today_bytes: Option<usize>,
}

impl ManifestCache {
    pub(crate) fn for_discovery() -> Option<Self> {
        // An unelevated process with the same identity can modify per-user cache data.
        if get_security_context() == SecurityContext::Admin
            || crate::settings::global::get_or_init()
                .resolved()
                .resource_path
                .restricted
                .value
        {
            return None;
        }
        Self::open(true)
            .map_err(report_error)
            .ok()
            .flatten()
            .map(|(cache, _lock)| cache)
    }

    fn open(create: bool) -> Result<Option<(Self, File)>, DscError> {
        let (variable, folder) = if cfg!(windows) {
            ("LOCALAPPDATA", "dsc")
        } else {
            ("HOME", ".dsc")
        };
        let base = env::var_os(variable)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .ok_or_else(|| {
                DscError::Operation(
                    t!("discovery.manifestCachePath", variable = variable).to_string(),
                )
            })?;
        let directory = base.join(folder).join("discovery-cache");
        Self::open_at(&directory, create)
    }

    fn open_at(directory: &Path, create: bool) -> Result<Option<(Self, File)>, DscError> {
        if create {
            crate::cache::check_directory(directory, directory)?;
            crate::cache::create_directory(directory)?;
        } else if !directory.try_exists()? {
            return Ok(None);
        }
        crate::cache::check_directory(directory, directory)?;
        let Some(lock) = Self::lock(directory, !create)? else {
            return Ok(None);
        };
        let revision = Self::read_revision(&lock)?;
        let file = directory.join("manifests.json");
        let (mut entries, mut dirty) = match std::fs::symlink_metadata(&file) {
            Ok(metadata) if metadata.is_file() => {
                #[cfg(windows)]
                {
                    use std::os::windows::fs::MetadataExt;
                    if metadata.file_attributes() & 0x400 != 0 {
                        return Err(crate::cache::invalid_path(&file));
                    }
                }
                #[cfg(not(windows))]
                if !dsc_lib_security_context::has_user_tree_permissions(&file) {
                    return Err(crate::cache::invalid_path(&file));
                }
                let snapshot_file = File::open(&file)?;
                #[cfg(windows)]
                if !dsc_lib_security_context::has_private_user_file_permissions(&snapshot_file) {
                    return Err(crate::cache::invalid_path(&file));
                }
                let snapshot = (metadata.len() <= MAX_BYTES).then(|| {
                    let mut bytes = Vec::new();
                    snapshot_file.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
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
            Ok(_) => return Err(crate::cache::invalid_path(&file)),
            Err(error) if error.kind() == ErrorKind::NotFound => (HashMap::new(), false),
            Err(error) => return Err(error.into()),
        };
        let day = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs() / 86_400);
        let original_count = entries.len();
        entries.retain(|_, entry| day.saturating_sub(entry.used_day) < EXPIRY_DAYS);
        dirty |= entries.len() != original_count;
        Ok(Some((
            Self {
                entries,
                file,
                revision,
                dirty,
                day,
                today_bytes: None,
            },
            lock,
        )))
    }

    fn lock(directory: &Path, wait: bool) -> Result<Option<File>, DscError> {
        let path = directory.join("lock");
        #[cfg(not(windows))]
        let lock = crate::cache::open_lock(&path)?;
        #[cfg(windows)]
        let lock = Self::open_private_lock(&path)?;
        if wait {
            lock.lock()?;
        } else {
            match lock.try_lock() {
                Ok(()) => (),
                Err(TryLockError::WouldBlock) => return Ok(None),
                Err(TryLockError::Error(error)) => return Err(error.into()),
            }
        }
        Ok(Some(lock))
    }

    #[cfg(windows)]
    fn open_private_lock(path: &Path) -> Result<File, DscError> {
        use dsc_lib_security_context::{create_private_user_file, has_private_user_file_permissions};
        use std::os::windows::fs::OpenOptionsExt;
        use windows::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        let mut options = File::options();
        options.read(true).write(true).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0);
        let file = match options.open(path) {
            Err(error) if error.kind() == ErrorKind::NotFound => match create_private_user_file(path) {
                Err(error) if error.kind() == ErrorKind::AlreadyExists => options.open(path)?,
                result => result?,
            },
            result => result?,
        };
        if !has_private_user_file_permissions(&file) {
            return Err(crate::cache::invalid_path(path));
        }
        Ok(file)
    }

    fn read_revision(lock: &File) -> std::io::Result<Vec<u8>> {
        let mut revision = Vec::new();
        lock.take(16).read_to_end(&mut revision)?;
        Ok(revision)
    }

    pub(crate) fn parse<T: DeserializeOwned + Serialize>(
        &mut self,
        path: &Path,
        cacheable: impl Fn(&T) -> bool,
        parse: impl FnOnce() -> Result<T, DscError>,
    ) -> Result<T, DscError> {
        let Some(key) = std::path::absolute(path)
            .ok()
            .filter(|p| p.to_str().is_some())
        else {
            return parse();
        };
        let fingerprint = || Fingerprint::from_path(path);
        let Some(before) = fingerprint() else {
            return parse();
        };
        if let Some(entry) = self.entries.get_mut(&key)
            && entry.fingerprint == before
        {
            match serde_json::from_str(entry.parsed.get()) {
                Ok(parsed) if cacheable(&parsed) => {
                    if entry.used_day != self.day {
                        entry.used_day = self.day;
                        self.dirty = true;
                        if let Some(bytes) = self.today_bytes {
                            self.today_bytes = entry.size(&key).inspect_err(|error| report_error(error))
                                .ok().map(|size| bytes + size);
                        }
                    }
                    return Ok(parsed);
                }
                Ok(_) => (),
                Err(error) => report_error(error),
            }
        }
        if let Some(entry) = self.entries.remove(&key) {
            self.dirty |= !entry.new;
            if entry.used_day == self.day && let Some(bytes) = self.today_bytes {
                self.today_bytes = entry.size(&key).inspect_err(|error| report_error(error))
                    .ok().map(|size| bytes - size);
            }
        }
        let parsed = parse()?;
        if cacheable(&parsed)
            && before.len <= MAX_ENTRY_BYTES as u64
            && self.today_bytes.is_none_or(|bytes| bytes < MAX_BYTES as usize)
            && fingerprint().as_ref() == Some(&before)
        {
            let _ = self.admit(key, before, &parsed).map_err(report_error);
        }
        Ok(parsed)
    }

    fn admit(&mut self, key: PathBuf, fingerprint: Fingerprint, parsed: &impl Serialize) -> Result<(), DscError> {
        let bytes = match self.today_bytes {
            Some(bytes) => bytes,
            None => self.entries.iter().filter(|(_, entry)| entry.used_day == self.day)
                .try_fold(128 + ENGINE_VERSION.len(), |total, (path, entry)| Ok::<_, DscError>(total + entry.size(path)?))?,
        };
        self.today_bytes = Some(bytes);
        let overhead = Entry::overhead(&key, &fingerprint)?;
        if bytes + overhead >= MAX_BYTES as usize {
            return Ok(());
        }
        let parsed = to_raw_value(parsed)?;
        let size = parsed.get().len();
        if size <= MAX_ENTRY_BYTES && bytes + overhead + size <= MAX_BYTES as usize {
            self.today_bytes = Some(bytes + overhead + size);
            self.entries.insert(key, Entry { fingerprint, parsed, used_day: self.day, new: true });
        }
        Ok(())
    }

    pub(crate) fn finish(self) {
        if self.dirty || (self.today_bytes.is_some() && self.entries.values().any(|entry| entry.new)) {
            let _ = self.publish().map_err(report_error);
        }
    }

    fn publish(&self) -> Result<(), DscError> {
        let directory = self.file.parent().expect("cache file has a parent");
        crate::cache::check_directory(directory, directory)?;
        // Manifest import can execute schema helpers, so no lock is held between
        // reading and publishing the snapshot. Discard writes after invalidation.
        if let Some(lock) = Self::lock(directory, false)?
            && Self::read_revision(&lock)? == self.revision
        {
            self.save(&lock, false)?;
        }
        Ok(())
    }

    fn invalidate(&mut self, scope: &Invalidation<'_>, lock: &File) -> Result<(), DscError> {
        match scope {
            Invalidation::All => self.entries.clear(),
            Invalidation::Path(path) => {
                let path = std::path::absolute(path)?;
                let canonical = path.canonicalize().ok();
                self.entries.retain(|entry, _| {
                    !Self::path_starts_with(entry, &path)
                        && !canonical.as_ref().is_some_and(|p| {
                            entry
                                .canonicalize()
                                .is_ok_and(|entry| Self::path_starts_with(&entry, p))
                        })
                });
            }
            Invalidation::Extension(_) => return Ok(()),
        }
        self.save(lock, true)
    }

    fn path_starts_with(path: &Path, prefix: &Path) -> bool {
        #[cfg(windows)]
        {
            let mut components = path.components();
            prefix.components().all(|component| {
                components.next().is_some_and(|part| {
                    part.as_os_str().eq_ignore_ascii_case(component.as_os_str())
                })
            })
        }
        #[cfg(not(windows))]
        path.starts_with(prefix)
    }

    fn save(&self, mut lock: &File, force: bool) -> Result<(), DscError> {
        let mut entries: Vec<_> = self.entries.iter().collect();
        entries.sort_unstable_by_key(|(path, entry)| (std::cmp::Reverse(entry.used_day), entry.new, *path));
        let mut size = 128 + ENGINE_VERSION.len();
        let mut retained = HashMap::new();
        let mut retained_new = false;
        for (path, entry) in entries {
            let bytes = entry.size(path)?;
            if size + bytes <= MAX_BYTES as usize {
                size += bytes;
                retained_new |= entry.new;
                retained.insert(path, entry);
            }
        }
        if !force && !self.dirty && !retained_new {
            return Ok(());
        }
        let snapshot = DiskCache {
            format: FORMAT_VERSION,
            engine: ENGINE_VERSION,
            entries: retained,
        };
        let directory = self.file.parent().expect("cache file has a parent");
        #[cfg(not(windows))]
        let mut temporary = tempfile::NamedTempFile::new_in(directory)?;
        #[cfg(windows)]
        let mut temporary = {
            let temporary = tempfile::Builder::new()
                .make_in(directory, dsc_lib_security_context::create_private_user_file)?;
            if !dsc_lib_security_context::has_private_user_file_permissions(temporary.as_file()) {
                return Err(crate::cache::invalid_path(temporary.path()));
            }
            temporary
        };
        let mut writer = BufWriter::new(temporary.as_file_mut());
        serde_json::to_writer(&mut writer, &snapshot)?;
        writer.flush()?;
        drop(writer);
        // Advance the lock file's revision before publishing, including for an
        // empty invalidation, so an older scan cannot recreate removed entries.
        lock.rewind()?;
        lock.write_all(Uuid::new_v4().as_bytes())?;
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

    fn read_cache(directory: &Path) -> ManifestCache {
        ManifestCache::open_at(directory, true).unwrap().unwrap().0
    }

    #[test]
    fn identifies_an_invalid_snapshot_path() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("manifests.json");
        std::fs::create_dir(&file).unwrap();
        let error = ManifestCache::open_at(root.path(), false).err().unwrap();
        assert!(error.to_string().contains(file.to_str().unwrap()));
        assert!(file.is_dir());
    }

    #[cfg(windows)]
    #[test]
    fn windows_snapshots_do_not_inherit_read_access() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("cache");
        std::fs::create_dir(&directory).unwrap();
        let output = std::process::Command::new("icacls.exe")
            .arg(&directory)
            .args(["/grant", "*S-1-5-32-545:(OI)(CI)(RX)"])
            .output().unwrap();
        assert!(output.status.success(), "icacls: {}", String::from_utf8_lossy(&output.stderr));

        let snapshot = directory.join("manifests.json");
        std::fs::write(&snapshot, "{}").unwrap();
        assert!(ManifestCache::open_at(&directory, true).is_err(), "accepted a snapshot with inherited read access");
        std::fs::remove_file(&snapshot).unwrap();

        let manifest = root.path().join("manifest.yaml");
        std::fs::write(&manifest, "manifest").unwrap();
        let mut cache = read_cache(&directory);
        cache.parse(&manifest, |_| true, || Ok("parsed".to_owned())).unwrap();
        cache.finish();
        let mut reopened = read_cache(&directory);
        assert_eq!(reopened.parse::<String>(&manifest, |_| true, || panic!("expected a private cache hit")).unwrap(), "parsed");
    }

    #[cfg(windows)]
    #[test]
    fn windows_discovery_locks_do_not_inherit_foreign_write_access() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("cache");
        std::fs::create_dir(&directory).unwrap();
        let output = std::process::Command::new("icacls.exe")
            .arg(&directory)
            .args(["/grant", "*S-1-5-32-545:(OI)(IO)M"])
            .output().unwrap();
        assert!(output.status.success(), "icacls: {}", String::from_utf8_lossy(&output.stderr));

        let path = directory.join("lock");
        std::fs::write(&path, "existing revision").unwrap();
        let error = ManifestCache::open_at(&directory, false).err().expect("accepted an inherited write permission on the lock");
        assert!(error.to_string().contains(path.to_str().unwrap()));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "existing revision");
        std::fs::remove_file(&path).unwrap();

        let (_, lock) = ManifestCache::open_at(&directory, true).unwrap().unwrap();
        assert!(dsc_lib_security_context::has_private_user_file_permissions(&lock));
        assert!(ManifestCache::open_at(&directory, true).unwrap().is_none());
        drop(lock);
        assert!(ManifestCache::open_at(&directory, false).unwrap().is_some());
    }

    #[test]
    fn warm_cache_persists_new_manifests_when_space_remains() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("cache");
        let original = root.path().join("original.yaml");
        let added = root.path().join("added.yaml");
        std::fs::write(&original, "original").unwrap();
        let mut cache = read_cache(&directory);
        cache.parse(&original, |_| true, || Ok("original".to_owned())).unwrap();
        cache.finish();

        std::fs::write(&added, "added").unwrap();
        let mut warm = read_cache(&directory);
        warm.parse(&added, |_| true, || Ok("added".to_owned())).unwrap();
        warm.finish();

        let mut reopened = read_cache(&directory);
        for (path, expected) in [(&original, "original"), (&added, "added")] {
            let cached = reopened.parse::<String>(path, |_| true, || panic!("reparsed {}", path.display())).unwrap();
            assert_eq!(cached, expected);
        }
    }

    #[test]
    fn saturated_same_day_cache_does_not_republish_after_a_miss() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("cache");
        let payload = "a".repeat(MAX_ENTRY_BYTES / 2);
        let mut cache = read_cache(&directory);
        for index in 0..(MAX_BYTES as usize / payload.len() + 1) {
            let path = root.path().join(format!("warm-{index}.yaml"));
            std::fs::write(&path, "manifest").unwrap();
            cache.parse(&path, |_| true, || Ok(payload.clone())).unwrap();
        }
        cache.finish();

        let mut warm = read_cache(&directory);
        let revision = warm.revision.clone();
        let miss = root.path().join("a-miss.yaml");
        std::fs::write(&miss, "another manifest").unwrap();
        assert_eq!(warm.parse(&miss, |_| true, || Ok(payload.clone())).unwrap(), payload);
        assert!(!warm.entries.contains_key(&miss), "new entry displaced a current-day entry");
        warm.finish();
        assert_eq!(read_cache(&directory).revision, revision, "warm miss republished the snapshot");
    }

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

        let mut cache = read_cache(&directory);
        assert_eq!(
            cache.parse(&first, |_| true, || Ok(String::from("first"))).unwrap(),
            "first"
        );
        assert_eq!(
            cache.parse(&second, |_| true, || Ok(String::from("second"))).unwrap(),
            "second"
        );
        cache.finish();

        let (mut cache, lock) = ManifestCache::open_at(&directory, false).unwrap().unwrap();
        assert_eq!(
            cache
                .parse::<String>(&first, |_| true, || panic!("expected a cache hit"))
                .unwrap(),
            "first"
        );
        cache
            .invalidate(&Invalidation::Path(&first_dir), &lock)
            .unwrap();
        drop(lock);

        let mut cache = read_cache(&directory);
        assert_eq!(
            cache
                .parse(&first, |_| true, || Ok(String::from("reparsed")))
                .unwrap(),
            "reparsed"
        );
        assert_eq!(
            cache
                .parse::<String>(&second, |_| true, || panic!("unrelated entry was invalidated"))
                .unwrap(),
            "second"
        );
        std::fs::write(&second, "changed in place").unwrap();
        assert_eq!(
            cache
                .parse(&second, |_| true, || Ok(std::fs::read_to_string(&second)?))
                .unwrap(),
            "changed in place"
        );
    }

    #[test]
    fn another_discovery_bypasses_a_busy_cache() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("cache");
        let (_, lock) = ManifestCache::open_at(&directory, true).unwrap().unwrap();
        let other_directory = directory.clone();
        let (sender, receiver) = std::sync::mpsc::channel();
        let other = std::thread::spawn(move || {
            sender
                .send(ManifestCache::open_at(&other_directory, true).map(|cache| cache.is_none()))
                .unwrap();
        });
        let result = receiver.recv_timeout(std::time::Duration::from_secs(5));
        drop(lock);
        other.join().unwrap();
        assert!(result.unwrap().unwrap());
        assert!(ManifestCache::open_at(&directory, true).unwrap().is_some());
    }

    #[test]
    fn scan_cannot_republish_after_invalidation() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("cache");
        let manifest = root.path().join("manifest.yaml");
        std::fs::write(&manifest, "manifest").unwrap();
        let mut scan = read_cache(&directory);
        scan.parse(&manifest, |_| true, || Ok(String::from("parsed")))
            .unwrap();

        let (mut cache, lock) = ManifestCache::open_at(&directory, true).unwrap().unwrap();
        cache
            .invalidate(&Invalidation::Path(&manifest), &lock)
            .unwrap();
        drop(lock);

        scan.finish();
        assert!(read_cache(&directory).entries.is_empty());
    }

    #[test]
    fn reparses_same_length_edit_with_restored_modification_time() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("cache");
        let manifest = root.path().join("manifest.yaml");
        std::fs::write(&manifest, "first").unwrap();
        let modified = std::fs::metadata(&manifest).unwrap().modified().unwrap();
        let mut cache = read_cache(&directory);
        cache
            .parse(&manifest, |_| true, || {
                std::fs::read_to_string(&manifest).map_err(Into::into)
            })
            .unwrap();
        assert_eq!(
            cache
                .parse::<String>(&manifest, |_| true, || panic!("expected a cache hit"))
                .unwrap(),
            "first"
        );
        std::fs::write(&manifest, "other").unwrap();
        File::options()
            .write(true)
            .open(&manifest)
            .unwrap()
            .set_modified(modified)
            .unwrap();
        assert_eq!(
            cache
                .parse(&manifest, |_| true, || std::fs::read_to_string(&manifest)
                    .map_err(Into::into))
                .unwrap(),
            "other"
        );
    }

    #[cfg(unix)]
    #[test]
    fn invalidates_entries_cached_through_a_directory_alias() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("cache");
        let target = root.path().join("target");
        let alias = root.path().join("alias");
        std::fs::create_dir(&target).unwrap();
        std::os::unix::fs::symlink(&target, &alias).unwrap();
        std::fs::write(target.join("manifest.yaml"), "manifest").unwrap();
        let key = alias.join("manifest.yaml");
        let (mut cache, lock) = ManifestCache::open_at(&directory, true).unwrap().unwrap();
        cache.parse(&key, |_| true, || Ok(String::from("cached"))).unwrap();
        cache
            .invalidate(&Invalidation::Path(&target), &lock)
            .unwrap();
        assert_eq!(
            cache.parse(&key, |_| true, || Ok(String::from("reparsed"))).unwrap(),
            "reparsed"
        );
    }

    #[cfg(windows)]
    #[test]
    fn invalidates_a_verbatim_cache_key_using_a_normal_path() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("cache");
        let manifest = root.path().join("manifest.yaml");
        std::fs::write(&manifest, "manifest").unwrap();
        let key = manifest.canonicalize().unwrap();
        let (mut cache, lock) = ManifestCache::open_at(&directory, true).unwrap().unwrap();
        cache.parse(&key, |_| true, || Ok(String::from("cached"))).unwrap();
        cache
            .invalidate(
                &Invalidation::Path(&root.path().join("MANIFEST.yaml")),
                &lock,
            )
            .unwrap();
        assert_eq!(
            cache.parse(&key, |_| true, || Ok(String::from("reparsed"))).unwrap(),
            "reparsed"
        );
    }

    #[test]
    fn rebuilds_a_corrupt_snapshot_and_skips_large_entries() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("cache");
        let manifest = root.path().join("manifest.yaml");
        std::fs::write(&manifest, "manifest").unwrap();
        let mut cache = read_cache(&directory);
        cache
            .parse(&manifest, |_| true, || Ok(String::from("original")))
            .unwrap();
        cache.finish();
        std::fs::write(directory.join("manifests.json"), "{").unwrap();

        let mut cache = read_cache(&directory);
        let oversized = "a".repeat(MAX_ENTRY_BYTES);
        assert_eq!(
            cache.parse(&manifest, |_| true, || Ok(oversized.clone())).unwrap(),
            oversized
        );
        cache.finish();

        let cache = read_cache(&directory);
        assert!(!cache.dirty);
        assert!(cache.entries.is_empty());
    }
}

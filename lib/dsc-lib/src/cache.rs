// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use crate::{
    discovery::command_discovery::{
        DSC_ADAPTED_RESOURCE_EXTENSIONS, DSC_CONFIG_RESOURCE_EXTENSIONS, DSC_RESOURCE_EXTENSIONS,
        ImportedManifest, load_manifest,
    },
    dscerror::DscError,
    types::{FullyQualifiedTypeName, ResourceVersion},
};
use rust_i18n::t;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, Metadata, TryLockError},
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

const LAST_USED: &str = ".dsc-last-used";
const LOCK_FILE: &str = ".dsc-cache.lock";
const SETTINGS_FILE: &str = "Microsoft.DSC.Cache.settings.json";
const SETTINGS_LOCK_FILE: &str = ".dsc-cache-settings.lock";
const REJECTED: &str = ".dsc-rejected";
const DAY: u64 = 86_400;
const MB: u64 = 1024 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CacheSettings {
    /// Remove versions unused for this many days. Zero disables age-based cleanup.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(extend("default" = 30, "maximum" = 4_294_967_295_u64))]
    pub remove_after_days_last_used: Option<u32>,
    /// Maximum total resource cache size in MiB. Zero disables size-based cleanup.
    #[serde(rename = "maxCacheSizeMB", skip_serializing_if = "Option::is_none")]
    #[schemars(extend("default" = 50, "maximum" = 4_294_967_295_u64))]
    pub max_cache_size_mb: Option<u32>,
}

impl CacheSettings {
    fn effective(&self) -> Self {
        Self {
            remove_after_days_last_used: Some(self.remove_after_days_last_used.unwrap_or(30)),
            max_cache_size_mb: Some(self.max_cache_size_mb.unwrap_or(50)),
        }
    }
}

/// Return the per-user artifact cache defined by the registry RFC.
///
/// # Errors
///
/// Returns an error when the user's application data or home path is missing or relative.
pub fn root() -> Result<PathBuf, DscError> {
    let variable = if cfg!(windows) { "APPDATA" } else { "HOME" };
    let base = std::env::var_os(variable).map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .ok_or_else(|| DscError::Extension(t!("extensions.install.cachePath", variable = variable).to_string()))?;
    Ok(if cfg!(windows) { base } else { base.join(".config") }.join("dsc").join("cache"))
}

pub(crate) fn invalid_path(path: &Path) -> DscError {
    DscError::Operation(t!("cache.invalidPath", path = path.display()).to_string())
}

fn is_link(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    metadata.is_symlink()
}

fn metadata(path: &Path) -> Result<Option<Metadata>, DscError> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => Ok(Some(metadata)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

pub(crate) fn check_directory(path: &Path, boundary: &Path) -> Result<(), DscError> {
    if !path.starts_with(boundary) {
        return Err(invalid_path(path));
    }
    for ancestor in path.ancestors() {
        if let Some(metadata) = metadata(ancestor)?
            && (is_link(&metadata) || !metadata.is_dir()) {
            return Err(invalid_path(ancestor));
        }
        if ancestor.exists() && !dsc_lib_security_context::has_user_directory_permissions(ancestor, false) {
            return Err(invalid_path(ancestor));
        }
        if ancestor == boundary {
            break;
        }
    }
    for ancestor in boundary.ancestors().skip(1) {
        if ancestor.exists() && !dsc_lib_security_context::has_user_directory_permissions(ancestor, true) {
            return Err(invalid_path(ancestor));
        }
    }
    Ok(())
}

pub(crate) fn create_directory(path: &Path) -> Result<(), DscError> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path)?;
    Ok(())
}

pub(crate) fn open_lock(path: &Path) -> Result<File, DscError> {
    if let Some(metadata) = metadata(path)?
        && (is_link(&metadata) || !metadata.is_file()) {
        return Err(invalid_path(path));
    }
    let mut options = File::options();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let metadata = file.metadata()?;
        if !metadata.is_file() || metadata.uid() != nix::unistd::Uid::effective().as_raw()
            || metadata.mode() & 0o077 != 0 {
            return Err(invalid_path(path));
        }
    }
    Ok(file)
}

pub(crate) fn begin_install() -> Result<File, DscError> {
    begin_install_at(&root()?)
}

fn begin_install_at(root: &Path) -> Result<File, DscError> {
    check_directory(root, root)?;
    create_directory(root)?;
    check_directory(root, root)?;
    let lock = open_lock(&root.join(LOCK_FILE))?;
    lock.lock_shared()?;
    Ok(lock)
}

fn settings_path(root: &Path) -> Result<PathBuf, DscError> {
    Ok(root.parent().ok_or_else(|| invalid_path(root))?.join(SETTINGS_FILE))
}

fn read_settings(root: &Path) -> Result<CacheSettings, DscError> {
    let path = settings_path(root)?;
    let Some(metadata) = metadata(&path)? else { return Ok(CacheSettings::default()); };
    if is_link(&metadata) || !metadata.is_file() {
        return Err(invalid_path(&path));
    }
    Ok(serde_json::from_reader(File::open(path)?)?)
}

/// Read effective per-user cache cleanup settings.
///
/// # Errors
///
/// Returns an error for an invalid path, unreadable settings, or invalid settings JSON.
pub fn get_settings() -> Result<CacheSettings, DscError> {
    Ok(read_settings(&root()?)?.effective())
}

/// Persist specified properties, preserving other settings.
///
/// # Errors
///
/// Returns an error if existing settings cannot be read or the update cannot be saved.
pub fn set_settings(input: &CacheSettings) -> Result<CacheSettings, DscError> {
    write_settings(&root()?, input)
}

fn write_settings(root: &Path, input: &CacheSettings) -> Result<CacheSettings, DscError> {
    let path = settings_path(root)?;
    let parent = path.parent().ok_or_else(|| invalid_path(&path))?;
    check_directory(parent, parent)?;
    create_directory(parent)?;
    check_directory(parent, parent)?;
    let lock = open_lock(&parent.join(SETTINGS_LOCK_FILE))?;
    lock.lock()?;
    let mut settings = read_settings(root)?;
    if input.remove_after_days_last_used.is_some() {
        settings.remove_after_days_last_used = input.remove_after_days_last_used;
    }
    if input.max_cache_size_mb.is_some() {
        settings.max_cache_size_mb = input.max_cache_size_mb;
    }
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    serde_json::to_writer(&mut file, &settings)?;
    file.flush()?;
    file.persist(&path).map_err(|error| error.error)?;
    Ok(settings.effective())
}

struct Entry {
    directory: PathBuf,
    manifests: Vec<PathBuf>,
    compatible: bool,
    last_used: SystemTime,
    size: u64,
}

fn version_directories(root: &Path) -> Result<Vec<PathBuf>, DscError> {
    let mut directories = vec![root.join("resource")];
    // resource/<package>/<namespace>/<type>/<version>
    for _ in 0..4 {
        let mut children = Vec::new();
        for directory in directories {
            let Some(metadata) = metadata(&directory)? else { continue };
            if is_link(&metadata) || !metadata.is_dir() {
                continue;
            }
            for entry in fs::read_dir(&directory)? {
                let entry = entry?;
                let metadata = fs::symlink_metadata(entry.path())?;
                if metadata.is_dir() && !is_link(&metadata) {
                    children.push(entry.path());
                }
            }
        }
        directories = children;
    }
    directories.sort();
    Ok(directories)
}

fn matches_identity(directory: &Path, resource_type: &FullyQualifiedTypeName, version: &ResourceVersion) -> bool {
    let mut parts = directory.components().rev();
    let Some(version_part) = parts.next() else { return false };
    let Some(name) = parts.next() else { return false };
    let Some(namespace) = parts.next() else { return false };
    let Some((expected_namespace, expected_name)) = resource_type.split_once('/') else { return false };
    version_part.as_os_str() == version.to_string().as_str()
        && name.as_os_str().to_string_lossy().eq_ignore_ascii_case(expected_name)
        && namespace.as_os_str().to_string_lossy().eq_ignore_ascii_case(expected_namespace)
}

fn tree_size(directory: &Path) -> Result<u64, DscError> {
    if !dsc_lib_security_context::has_user_tree_permissions(directory) {
        return Err(invalid_path(directory));
    }
    let mut directories = vec![directory.to_path_buf()];
    let mut size = 0_u64;
    while let Some(directory) = directories.pop() {
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            let metadata = fs::symlink_metadata(entry.path())?;
            if is_link(&metadata) || (!metadata.is_file() && !metadata.is_dir()) {
                return Err(invalid_path(&entry.path()));
            }
            if metadata.is_dir() {
                directories.push(entry.path());
            } else {
                size = size.checked_add(metadata.len())
                    .ok_or_else(|| invalid_path(&entry.path()))?;
            }
        }
    }
    Ok(size)
}

fn installation_is_compatible(directory: &Path) -> Result<bool, DscError> {
    let installation = directory.join(".dsc-install.json");
    let Some(metadata) = metadata(&installation)? else { return Ok(true) };
    if is_link(&metadata) || !metadata.is_file() { return Err(invalid_path(&installation)); }
    let platform: serde_json::Value = serde_json::from_slice(&fs::read(&installation)?)?;
    let host_os = platform["hostOs"].as_str().ok_or_else(|| invalid_path(&installation))?;
    let host_arch = platform["hostArch"].as_str().ok_or_else(|| invalid_path(&installation))?;
    Ok(host_os == std::env::consts::OS && host_arch == std::env::consts::ARCH)
}

fn read_entry(directory: &Path) -> Result<Option<Entry>, DscError> {
    if metadata(&directory.join(REJECTED))?.is_some() {
        return Err(invalid_path(directory));
    }
    let size = tree_size(directory)?;
    let compatible = installation_is_compatible(directory)?;
    let mut manifests = Vec::new();
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if !DSC_RESOURCE_EXTENSIONS.iter().chain(DSC_ADAPTED_RESOURCE_EXTENSIONS.iter())
            .chain(DSC_CONFIG_RESOURCE_EXTENSIONS.iter()).any(|suffix| name.ends_with(suffix)) {
            continue;
        }
        let path = entry.path();
        let metadata = fs::symlink_metadata(&path)?;
        if is_link(&metadata) || !metadata.is_file() {
            return Err(invalid_path(&path));
        }
        for manifest in load_manifest(&path)? {
            if let ImportedManifest::Resource(resource) = manifest {
                if !matches_identity(directory, &resource.type_name, &resource.version) {
                    return Err(invalid_path(&path));
                }
                manifests.push(path.clone());
            }
        }
    }
    if manifests.is_empty() { return Ok(None); }
    manifests.sort();
    let last_used = match metadata(&directory.join(LAST_USED))? {
        Some(metadata) if !is_link(&metadata) && metadata.is_file() => metadata.modified()?,
        Some(_) => return Err(invalid_path(&directory.join(LAST_USED))),
        // Existing caches have no usage marker; retain their installation time.
        None => fs::metadata(directory)?.modified()?,
    };
    Ok(Some(Entry { directory: directory.to_path_buf(), manifests, compatible, last_used, size }))
}

/// Discover cached resource versions, applying age and least-recently-used size limits.
///
/// # Errors
///
/// Returns an error for invalid settings, unsafe cache roots, or failed I/O and cleanup.
/// Invalid individual entries are warned about and left untouched.
pub fn discover(mut warn: impl FnMut(&str)) -> Result<Vec<PathBuf>, DscError> {
    let root = root()?;
    discover_at(&root, &read_settings(&root)?, SystemTime::now(), &mut warn)
}

fn discover_at(
    root: &Path,
    settings: &CacheSettings,
    now: SystemTime,
    warn: &mut impl FnMut(&str),
) -> Result<Vec<PathBuf>, DscError> {
    check_directory(root, root)?;
    if metadata(root)?.is_none() {
        return Ok(Vec::new());
    }
    let lock = open_lock(&root.join(LOCK_FILE))?;
    let cleanup = match lock.try_lock() {
        Ok(()) => true,
        Err(TryLockError::WouldBlock) => {
            // An installer or invocation holds a shared lease. Never evict an active version.
            lock.lock_shared()?;
            false
        },
        Err(TryLockError::Error(error)) => return Err(error.into()),
    };
    let mut entries = Vec::new();
    for directory in version_directories(root)? {
        match check_directory(&directory, root).and_then(|()| read_entry(&directory)) {
            Ok(Some(entry)) => entries.push(entry),
            Ok(None) => {},
            Err(error) => warn(&t!("cache.invalidEntry", path = directory.display(), error = error)),
        }
    }
    entries.sort_by(|left, right| left.last_used.cmp(&right.last_used).then(left.directory.cmp(&right.directory)));
    let days = settings.remove_after_days_last_used.unwrap_or(30);
    let limit = u64::from(settings.max_cache_size_mb.unwrap_or(50)) * MB;
    let mut total = entries.iter().try_fold(0_u64, |sum, entry| sum.checked_add(entry.size))
        .ok_or_else(|| invalid_path(root))?;
    let mut manifests = Vec::new();
    for entry in entries {
        let expired = days != 0 && now.duration_since(entry.last_used)
            .is_ok_and(|age| age >= Duration::from_secs(u64::from(days) * DAY));
        if cleanup && (expired || (limit != 0 && total > limit)) {
            let mut detached = false;
            let result = (|| -> Result<(), DscError> {
                check_directory(&entry.directory, root)?;
                let tombstone = tempfile::Builder::new().prefix(".cleanup-").tempdir_in(root)?;
                fs::rename(&entry.directory, tombstone.path().join("version"))?;
                detached = true;
                tombstone.close()?;
                Ok(())
            })();
            if let Err(error) = result {
                warn(&t!("cache.invalidEntry", path = entry.directory.display(), error = error));
            }
            if detached {
                total -= entry.size;
            } else if entry.compatible {
                manifests.extend(entry.manifests);
            }
        } else if entry.compatible {
            manifests.extend(entry.manifests);
        }
    }
    Ok(manifests)
}

pub(crate) fn use_resource(path: Option<&Path>) -> Result<Option<File>, DscError> {
    let Some(path) = path else { return Ok(None) };
    let Ok(root) = root() else { return Ok(None) };
    use_resource_at(&root, path)
}

pub(crate) fn protect_resource(path: Option<&Path>) -> Result<Option<File>, DscError> {
    let Some(path) = path else { return Ok(None) };
    let Ok(root) = root() else { return Ok(None) };
    lease_resource_at(&root, path, false)
}

pub(crate) fn protect_discovered_resource(path: &Path) -> Result<Option<File>, DscError> {
    let Some(lease) = protect_resource(Some(path))? else { return Ok(None) };
    let directory = path.parent().ok_or_else(|| invalid_path(path))?;
    Ok(read_entry(directory)?.is_some_and(|entry| entry.compatible
        && entry.manifests.iter().any(|manifest| manifest == path)).then_some(lease))
}

pub(crate) fn reject_resource(path: &Path) -> Result<(), DscError> {
    reject_resource_at(&root()?, path)
}

fn reject_resource_at(root: &Path, path: &Path) -> Result<(), DscError> {
    let _lease = lease_resource_at(root, path, false)?.ok_or_else(|| invalid_path(path))?;
    let directory = path.parent().ok_or_else(|| invalid_path(path))?;
    tempfile::NamedTempFile::new_in(directory)?.persist_noclobber(directory.join(REJECTED))
        .map_err(|error| error.error)?;
    Ok(())
}

pub(crate) fn is_resource_path(path: &Path) -> bool {
    root().is_ok_and(|root| resource_relative_path(&root, path).is_some())
}

fn resource_relative_path(root: &Path, path: &Path) -> Option<PathBuf> {
    use path_absolutize::Absolutize;
    let normalize = |path: &Path| -> Option<PathBuf> {
        let path = path.absolutize().ok()?;
        #[cfg(windows)]
        return Some(PathBuf::from(path.to_string_lossy()
            .replace(r"\\?\UNC\", r"\\").trim_start_matches(r"\\?\")));
        #[cfg(not(windows))]
        Some(path.into_owned())
    };
    let path = normalize(path)?;
    let relative = path.strip_prefix(normalize(root)?.join("resource")).ok()?;
    (relative.components().count() == 5).then(|| relative.to_path_buf())
}

fn is_missing_resource(resource: &dyn crate::resources::resource_invoke::ResourceInvoke) -> Result<bool, DscError> {
    if let Some(path) = resource.as_dsc_resource().and_then(crate::dscresources::dscresource::DscResource::cache_path)
        && is_resource_path(path) {
        return Ok(!path.try_exists()?);
    }
    Ok(false)
}

pub(crate) fn has_missing_resources(resources: &crate::discovery::DiscoveryCache) -> Result<bool, DscError> {
    for resource in resources.values().flatten() {
        if is_missing_resource(resource.as_ref())? {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(crate) fn remove_missing_resources(resources: &mut crate::discovery::DiscoveryCache) -> Result<bool, DscError> {
    let mut removed = false;
    for versions in resources.values_mut() {
        let mut index = 0;
        while index < versions.len() {
            if is_missing_resource(versions[index].as_ref())? {
                removed = true;
                versions.remove(index);
            } else {
                index += 1;
            }
        }
    }
    resources.retain(|_, versions| !versions.is_empty());
    Ok(removed)
}

fn use_resource_at(root: &Path, path: &Path) -> Result<Option<File>, DscError> {
    lease_resource_at(root, path, true)
}

pub(crate) fn lease_resource_at(root: &Path, path: &Path, mark_used: bool) -> Result<Option<File>, DscError> {
    if resource_relative_path(root, path).is_none() { return Ok(None); }
    let lock = begin_install_at(root)?;
    let directory = path.parent().ok_or_else(|| invalid_path(path))?;
    check_directory(directory, root)?;
    let manifest_metadata = fs::symlink_metadata(path)?;
    if is_link(&manifest_metadata) || !manifest_metadata.is_file() {
        return Err(invalid_path(path));
    }
    let path = path.canonicalize()?;
    let relative_root = root.join("resource").canonicalize()?;
    let relative = path.strip_prefix(&relative_root).map_err(|_| invalid_path(&path))?;
    if relative.components().count() != 5 { return Err(invalid_path(&path)); }
    let directory = path.parent().ok_or_else(|| invalid_path(&path))?;
    check_directory(directory, &root.canonicalize()?)?;
    if metadata(&directory.join(REJECTED))?.is_some() {
        return Err(invalid_path(directory));
    }
    if !dsc_lib_security_context::has_user_tree_permissions(directory) {
        return Err(invalid_path(directory));
    }
    if !mark_used { return Ok(Some(lock)); }
    let marker = directory.join(LAST_USED);
    if let Some(metadata) = metadata(&marker)?
        && (is_link(&metadata) || !metadata.is_file()) {
        return Err(invalid_path(&marker));
    }
    let mut options = File::options();
    options.write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(marker)?;
    file.set_modified(SystemTime::now())?;
    Ok(Some(lock))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture(root: &Path, version: &str, last_used: SystemTime, bytes: usize) -> PathBuf {
        let directory = root.join("resource").join("package").join("Test.Cache").join("Example").join(version);
        fs::create_dir_all(&directory).unwrap();
        let manifest = directory.join("example.dsc.resource.json");
        fs::write(&manifest, json!({
            "$schema":"https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json",
            "type":"Test.Cache/Example", "version": version,
            "get":{"executable":"test-cache"}
        }).to_string()).unwrap();
        fs::write(directory.join("implementation"), vec![0_u8; bytes]).unwrap();
        let marker = File::create(directory.join(LAST_USED)).unwrap();
        marker.set_modified(last_used).unwrap();
        manifest
    }

    fn discover_test(root: &Path, settings: &CacheSettings, now: SystemTime) -> Vec<PathBuf> {
        discover_at(root, settings, now, &mut |warning| panic!("{warning}")).unwrap()
    }

    #[test]
    fn cache_cleanup_observes_default_age_boundary_without_refreshing_discovery() {
        let root = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        let expired = fixture(root.path(), "1.0.0", now - Duration::from_secs(31 * DAY), 0);
        let boundary = fixture(root.path(), "2.0.0", now - Duration::from_secs(30 * DAY), 0);
        let recent_time = now - Duration::from_secs(29 * DAY);
        let recent = fixture(root.path(), "3.0.0", recent_time, 0);
        let recorded_time = fs::metadata(recent.parent().unwrap().join(LAST_USED)).unwrap().modified().unwrap();
        assert_eq!(discover_test(root.path(), &CacheSettings::default(), now), vec![recent.clone()]);
        assert!(!expired.exists());
        assert!(!boundary.exists());
        assert_eq!(fs::metadata(recent.parent().unwrap().join(LAST_USED)).unwrap().modified().unwrap(), recorded_time);
        assert_eq!(discover_test(root.path(), &CacheSettings::default(), now), vec![recent]);
    }

    #[test]
    fn cache_discovery_skips_incompatible_oci_platforms() {
        let root = tempfile::tempdir().unwrap();
        let manifest = fixture(root.path(), "1.0.0", SystemTime::now(), 0);
        let installation = manifest.parent().unwrap().join(".dsc-install.json");
        fs::write(&installation, json!({"hostOs":"other", "hostArch":"other"}).to_string()).unwrap();
        assert!(discover_test(root.path(), &CacheSettings::default(), SystemTime::now()).is_empty());
        assert!(manifest.exists());
        fs::write(&installation, json!({
            "hostOs":std::env::consts::OS, "hostArch":std::env::consts::ARCH
        }).to_string()).unwrap();
        assert_eq!(discover_test(root.path(), &CacheSettings::default(), SystemTime::now()), vec![manifest]);
    }

    #[test]
    fn cache_cleanup_includes_foreign_platform_versions() {
        for expired in [true, false] {
            let root = tempfile::tempdir().unwrap();
            let now = SystemTime::now();
            let manifest = fixture(root.path(), "1.0.0", now - Duration::from_secs(31 * DAY), 2_000_000);
            fs::write(manifest.parent().unwrap().join(".dsc-install.json"),
                json!({"hostOs":"other", "hostArch":"other"}).to_string()).unwrap();
            let settings = CacheSettings {
                remove_after_days_last_used: Some(if expired { 30 } else { 0 }),
                max_cache_size_mb: Some(if expired { 0 } else { 1 }),
            };
            assert!(discover_test(root.path(), &settings, now).is_empty());
            assert!(!manifest.exists());
        }
    }

    #[test]
    fn cache_cleanup_leaves_malformed_platform_metadata_untouched() {
        for platform in [
            serde_json::Value::Null, json!({}), json!({"hostOs":0,"hostArch":"other"}),
            json!({"hostOs":"other","hostArch":false}),
        ] {
            let root = tempfile::tempdir().unwrap();
            let now = SystemTime::now();
            let manifest = fixture(root.path(), "1.0.0", now - Duration::from_secs(31 * DAY), 2_000_000);
            fs::write(manifest.parent().unwrap().join(".dsc-install.json"), platform.to_string()).unwrap();
            let mut warnings = Vec::new();
            let settings = CacheSettings { max_cache_size_mb: Some(1), ..Default::default() };
            assert!(discover_at(root.path(), &settings, now, &mut |warning| warnings.push(warning.to_string())).unwrap().is_empty());
            assert_eq!(warnings.len(), 1);
            assert!(manifest.exists());
        }
    }

    #[cfg(unix)]
    #[test]
    fn lock_files_are_private_and_reject_readable_existing_locks_before_waiting() {
        use std::os::unix::fs::PermissionsExt;
        let parent = tempfile::tempdir().unwrap();
        let root = parent.path().join("cache");
        fs::create_dir(&root).unwrap();
        fs::set_permissions(&root, fs::Permissions::from_mode(0o755)).unwrap();
        drop(begin_install_at(&root).unwrap());
        write_settings(&root, &CacheSettings::default()).unwrap();
        for path in [root.join(LOCK_FILE), parent.path().join(SETTINGS_LOCK_FILE)] {
            assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
            fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
            let reader = File::open(&path).unwrap();
            reader.lock().unwrap();
            assert!(open_lock(&path).is_err());
            drop(reader);
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
            assert!(open_lock(&path).is_ok());
        }
    }

    #[test]
    fn rejected_versions_cannot_be_rediscovered_selected_or_invoked() {
        let root = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        let rejected = fixture(root.path(), "1.0.0", now, 0);
        let healthy = fixture(root.path(), "2.0.0", now, 0);
        reject_resource_at(root.path(), &rejected).unwrap();
        assert!(lease_resource_at(root.path(), &rejected, false).is_err());
        assert!(use_resource_at(root.path(), &rejected).is_err());
        let mut warnings = Vec::new();
        assert_eq!(discover_at(root.path(), &CacheSettings::default(), now,
            &mut |warning| warnings.push(warning.to_string())).unwrap(), vec![healthy]);
        assert_eq!(warnings.len(), 1);
        assert!(rejected.exists());
    }

    #[cfg(unix)]
    #[test]
    fn cache_rejects_manifest_links_and_linked_invocation_directories() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let root = tempfile::tempdir().unwrap();
        let target = fixture(root.path(), "1.0.0", SystemTime::now(), 0);
        let directory = root.path().join("resource").join("linked").join("Test.Cache").join("Example").join("1.0.0");
        fs::create_dir_all(&directory).unwrap();
        let link = directory.join("example.dsc.resource.json");
        symlink(&target, &link).unwrap();
        assert!(lease_resource_at(root.path(), &link, false).is_err());
        fs::set_permissions(&directory, fs::Permissions::from_mode(0o777)).unwrap();
        assert!(use_resource_at(root.path(), &link).is_err());
        fs::set_permissions(&directory, fs::Permissions::from_mode(0o700)).unwrap();
        fs::remove_file(&link).unwrap();
        fs::remove_dir(&directory).unwrap();
        symlink(target.parent().unwrap(), &directory).unwrap();
        assert!(lease_resource_at(root.path(), &link, false).is_err());
        assert!(use_resource_at(root.path(), &target).unwrap().is_some());
    }

    #[cfg(unix)]
    #[test]
    fn cache_permissions_protect_new_hierarchy_and_reject_writable_entries() {
        use std::os::unix::fs::PermissionsExt;
        let parent = tempfile::tempdir().unwrap();
        let root = parent.path().join("dsc/cache");
        drop(begin_install_at(&root).unwrap());
        for path in [&root, &parent.path().join("dsc")] {
            assert_eq!(fs::metadata(path).unwrap().permissions().mode() & 0o077, 0);
        }
        let now = SystemTime::now();
        let manifest = fixture(&root, "1.0.0", now, 0);
        let directory = manifest.parent().unwrap();
        fs::set_permissions(directory, fs::Permissions::from_mode(0o777)).unwrap();
        let mut warnings = Vec::new();
        assert!(discover_at(&root, &CacheSettings::default(), now, &mut |warning| warnings.push(warning.to_string())).unwrap().is_empty());
        assert_eq!(warnings.len(), 1);
        assert!(use_resource_at(&root, &manifest).is_err());
        fs::set_permissions(directory, fs::Permissions::from_mode(0o700)).unwrap();
        fs::set_permissions(&root, fs::Permissions::from_mode(0o777)).unwrap();
        assert!(discover_at(&root, &CacheSettings::default(), now, &mut |_| {}).is_err());
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn cache_rejects_replaceable_backing_ancestors_behind_symlink_chains() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let parent = tempfile::tempdir().unwrap();
        let backing = parent.path().join("backing");
        fs::create_dir_all(backing.join("home")).unwrap();
        symlink("backing/home", parent.path().join("first")).unwrap();
        symlink("first", parent.path().join("second")).unwrap();
        let root = parent.path().join("second/dsc/cache");
        fs::set_permissions(&backing, fs::Permissions::from_mode(0o777)).unwrap();
        assert!(begin_install_at(&root).is_err());
        assert!(!root.exists());
        fs::set_permissions(&backing, fs::Permissions::from_mode(0o700)).unwrap();
        drop(begin_install_at(&root).unwrap());
        let manifest = fixture(&root, "1.0.0", SystemTime::now(), 0);
        fs::set_permissions(&backing, fs::Permissions::from_mode(0o777)).unwrap();
        assert!(use_resource_at(&root, &manifest).is_err());
        assert!(discover_at(&root, &CacheSettings::default(), SystemTime::now(), &mut |_| {}).is_err());
        fs::set_permissions(&backing, fs::Permissions::from_mode(0o1777)).unwrap();
        assert!(use_resource_at(&root, &manifest).unwrap().is_some());
        assert_eq!(discover_test(&root, &CacheSettings::default(), SystemTime::now()).len(), 1);
    }

    #[test]
    fn cache_selection_leases_do_not_refresh_usage() {
        let root = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        let manifest = fixture(root.path(), "1.0.0", now - Duration::from_secs(31 * DAY), 0);
        let marker = manifest.parent().unwrap().join(LAST_USED);
        let before = fs::metadata(&marker).unwrap().modified().unwrap();
        let lease = lease_resource_at(root.path(), &manifest, false).unwrap().unwrap();
        assert_eq!(fs::metadata(marker).unwrap().modified().unwrap(), before);
        assert_eq!(discover_test(root.path(), &CacheSettings::default(), now), vec![manifest.clone()]);
        drop(lease);
        assert!(discover_test(root.path(), &CacheSettings::default(), now).is_empty());
        assert!(!manifest.exists());
    }

    #[cfg(windows)]
    #[test]
    fn cache_rejects_other_windows_writers_at_discovery_and_invocation() {
        for target in ["root", "version", "nested", "payload", "manifest"] {
            let root = tempfile::tempdir().unwrap();
            let now = SystemTime::now();
            let manifest = fixture(root.path(), "1.0.0", now, 0);
            let directory = manifest.parent().unwrap();
            let nested = directory.join("bin");
            fs::create_dir(&nested).unwrap();
            let payload = nested.join("implementation");
            fs::write(&payload, "implementation").unwrap();
            assert_eq!(discover_test(root.path(), &CacheSettings::default(), now), vec![manifest.clone()]);
            let path = match target {
                "root" => root.path(),
                "version" => directory,
                "nested" => &nested,
                "manifest" => &manifest,
                _ => &payload,
            };
            let output = std::process::Command::new("icacls.exe")
                .arg(path).args(["/grant", "*S-1-1-0:M", "/Q"]).output().unwrap();
            assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
            let result = discover_at(root.path(), &CacheSettings::default(), now, &mut |_| {});
            if target == "root" { assert!(result.is_err()); } else { assert!(result.unwrap().is_empty()); }
            assert!(manifest.exists());
            assert!(lease_resource_at(root.path(), &manifest, false).is_err());
            assert!(use_resource_at(root.path(), &manifest).is_err());
        }
    }

    #[cfg(unix)]
    #[test]
    fn cache_rejects_writable_payloads_during_discovery_selection_and_invocation() {
        use std::os::unix::fs::PermissionsExt;
        for nested_directory in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let now = SystemTime::now();
            let manifest = fixture(root.path(), "1.0.0", now, 0);
            let directory = manifest.parent().unwrap();
            let bin = directory.join("bin");
            fs::create_dir(&bin).unwrap();
            let executable = bin.join("implementation");
            fs::write(&executable, "implementation").unwrap();
            let target = if nested_directory { &bin } else { &executable };
            fs::set_permissions(target, fs::Permissions::from_mode(if nested_directory { 0o777 } else { 0o666 })).unwrap();
            let mut warnings = Vec::new();
            assert!(discover_at(root.path(), &CacheSettings::default(), now,
                &mut |warning| warnings.push(warning.to_string())).unwrap().is_empty());
            assert_eq!(warnings.len(), 1);
            assert!(manifest.exists());
            assert!(lease_resource_at(root.path(), &manifest, false).is_err());
            assert!(use_resource_at(root.path(), &manifest).is_err());
            fs::set_permissions(target, fs::Permissions::from_mode(0o755)).unwrap();
            assert!(use_resource_at(root.path(), &manifest).is_ok());
        }
    }

    #[test]
    fn cache_cleanup_evicts_least_recently_used_versions_until_under_limit() {
        let root = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        let latest = fixture(root.path(), "1.0.0", now, 600_000);
        let oldest = fixture(root.path(), "2.0.0", now - Duration::from_secs(DAY), 600_000);
        let middle = fixture(root.path(), "3.0.0", now - Duration::from_secs(100), 600_000);
        let settings = CacheSettings { max_cache_size_mb: Some(1), ..Default::default() };
        assert_eq!(discover_test(root.path(), &settings, now), vec![latest.clone()]);
        assert!(!oldest.exists());
        assert!(!middle.exists());
        assert!(tree_size(latest.parent().unwrap()).unwrap() <= MB);
    }

    #[test]
    fn cache_cleanup_keeps_exact_size_limit_and_zero_disables_both_limits() {
        let root = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        let manifest = fixture(root.path(), "1.0.0", now, 0);
        let directory = manifest.parent().unwrap();
        let manifest_size = fs::metadata(&manifest).unwrap().len();
        File::options().write(true).open(directory.join("implementation")).unwrap().set_len(MB - manifest_size).unwrap();
        let settings = CacheSettings { remove_after_days_last_used: Some(0), max_cache_size_mb: Some(1) };
        assert_eq!(discover_test(root.path(), &settings, now), vec![manifest.clone()]);
        File::options().write(true).open(directory.join("implementation")).unwrap().set_len(MB + 1).unwrap();
        let disabled = CacheSettings { max_cache_size_mb: Some(0), ..settings };
        assert_eq!(discover_test(root.path(), &disabled, now + Duration::from_secs(365 * DAY)), vec![manifest.clone()]);
        assert!(discover_test(root.path(), &CacheSettings { max_cache_size_mb: Some(1), ..disabled }, now).is_empty());
        assert!(!manifest.exists());
    }

    #[test]
    fn cache_usage_is_persisted_and_active_leases_prevent_cleanup() {
        let root = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        let manifest = fixture(root.path(), "1.0.0", now - Duration::from_secs(60 * DAY), 2_000_000);
        let lease = use_resource_at(root.path(), &manifest).unwrap().unwrap();
        let used = fs::metadata(manifest.parent().unwrap().join(LAST_USED)).unwrap().modified().unwrap();
        assert!(used >= now);
        let settings = CacheSettings { max_cache_size_mb: Some(1), ..Default::default() };
        assert_eq!(discover_test(root.path(), &settings, now), vec![manifest.clone()]);
        drop(lease);
        assert!(discover_test(root.path(), &settings, now).is_empty());
        assert!(!manifest.exists());
    }

    #[test]
    fn cache_tracking_does_not_probe_invalid_cache_for_unrelated_resources() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("cache");
        fs::write(&root, "not a directory").unwrap();
        let manifest = temp.path().join("local.dsc.resource.json");
        fs::write(&manifest, "{}").unwrap();
        assert!(use_resource_at(&root, &manifest).unwrap().is_none());
        assert!(use_resource_at(&root, &temp.path().join("missing")).unwrap().is_none());
    }

    #[test]
    fn cache_tracking_waits_for_cleanup_before_resolving_the_manifest() {
        let root = tempfile::tempdir().unwrap();
        let manifest = root.path().join("resource").join("package").join("Test.Cache")
            .join("Example").join("1.0.0").join("example.dsc.resource.json");
        let lock = open_lock(&root.path().join(LOCK_FILE)).unwrap();
        lock.lock().unwrap();
        let path = root.path().to_path_buf();
        let (finished, result) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            finished.send(use_resource_at(&path, &manifest).map(|lease| lease.is_some())).unwrap();
        });
        assert!(result.recv_timeout(Duration::from_millis(100)).is_err());
        fixture(root.path(), "1.0.0", SystemTime::now(), 0);
        drop(lock);
        assert!(result.recv_timeout(Duration::from_secs(10)).unwrap().unwrap());
        worker.join().unwrap();
    }

    #[test]
    fn cache_cleanup_uses_installation_time_for_legacy_entries_and_ignores_staging() {
        let root = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        let manifest = fixture(root.path(), "1.0.0", now, 0);
        let directory = manifest.parent().unwrap();
        fs::remove_file(directory.join(LAST_USED)).unwrap();
        let mut options = File::options();
        options.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            // Directory handles require backup semantics and FILE_WRITE_ATTRIBUTES.
            options.access_mode(0x100).custom_flags(0x0200_0000);
        }
        options.open(directory).unwrap().set_modified(now - Duration::from_secs(31 * DAY)).unwrap();
        let staging = root.path().join(".install-pending");
        fs::create_dir(&staging).unwrap();
        fs::write(staging.join("payload"), "pending").unwrap();
        assert!(discover_test(root.path(), &CacheSettings::default(), now).is_empty());
        assert!(!manifest.exists());
        assert!(staging.join("payload").exists());
    }

    #[test]
    fn cache_cleanup_warns_about_mismatched_entries_without_deleting_them() {
        let root = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        let invalid = fixture(root.path(), "1.0.0", now - Duration::from_secs(60 * DAY), 0);
        let wrong = invalid.parent().unwrap().parent().unwrap().join("2.0.0");
        fs::rename(invalid.parent().unwrap(), &wrong).unwrap();
        let valid = fixture(root.path(), "3.0.0", now, 0);
        let mut warnings = Vec::new();
        let paths = discover_at(root.path(), &CacheSettings::default(), now, &mut |warning| warnings.push(warning.to_string())).unwrap();
        assert_eq!(paths, vec![valid]);
        assert_eq!(warnings.len(), 1);
        assert!(wrong.exists());
    }

    #[test]
    fn cache_settings_apply_defaults_and_preserve_partial_updates_and_disabled_limits() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("cache");
        assert_eq!(read_settings(&root).unwrap().effective(), CacheSettings {
            remove_after_days_last_used: Some(30), max_cache_size_mb: Some(50),
        });
        write_settings(&root, &CacheSettings { max_cache_size_mb: Some(0), ..Default::default() }).unwrap();
        let updated = write_settings(&root, &CacheSettings { remove_after_days_last_used: Some(7), ..Default::default() }).unwrap();
        assert_eq!(updated, CacheSettings { remove_after_days_last_used: Some(7), max_cache_size_mb: Some(0) });
        fs::write(settings_path(&root).unwrap(), "{").unwrap();
        assert!(read_settings(&root).is_err());
        assert!(write_settings(&root, &CacheSettings::default()).is_err());
        assert_eq!(fs::read_to_string(settings_path(&root).unwrap()).unwrap(), "{");
    }

    #[cfg(unix)]
    #[test]
    fn cache_cleanup_never_follows_links() {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("cache");
        let outside = temp.path().join("outside");
        let now = SystemTime::now();
        let manifest = fixture(&outside, "1.0.0", now - Duration::from_secs(60 * DAY), 0);
        fs::create_dir_all(root.join("resource")).unwrap();
        symlink(outside.join("resource").join("package"), root.join("resource").join("linked")).unwrap();
        assert!(discover_test(&root, &CacheSettings::default(), now).is_empty());
        assert!(manifest.exists());
        let nested = fixture(&root, "1.0.0", now - Duration::from_secs(60 * DAY), 0);
        symlink(&outside, nested.parent().unwrap().join("link")).unwrap();
        let mut warnings = Vec::new();
        assert!(discover_at(&root, &CacheSettings::default(), now, &mut |warning| warnings.push(warning.to_string())).unwrap().is_empty());
        assert_eq!(warnings.len(), 1);
        assert!(nested.exists());
        assert!(manifest.exists());
    }
}

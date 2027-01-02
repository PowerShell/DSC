// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use crate::oci::{self, ARTIFACT, IMAGE};
use oci_client::Reference;
use rust_i18n::t;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::{Read, Seek, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::time::Instant;

const MANIFEST_LIMIT: u64 = 1024 * 1024; // 1 MiB
const ZIP_LIMIT: u64 = 256 * 1024 * 1024; // 256 MiB
const EXPANDED_LIMIT: u64 = 1024 * 1024 * 1024; // 1 GiB

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    #[serde(rename = "type")]
    pub type_name: String,
    pub version: String,
    pub registry: String,
    #[serde(rename = "installContext")]
    pub install_context: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Installed {
    pub manifest_path: PathBuf,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct CacheMetadata {
    zip_digest: String,
    host_os: String,
    host_arch: String,
}

fn invalid() -> String {
    t!("install.invalid").to_string()
}

fn io_error(error: impl std::fmt::Display) -> String {
    t!("install.io", error = error).to_string()
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8] = b"0123456789abcdef";
    bytes.iter().flat_map(|byte| [
        char::from(DIGITS[usize::from(byte >> 4)]),
        char::from(DIGITS[usize::from(byte & 15)]),
    ]).collect()
}

fn reserved_device_name(value: &str) -> bool {
    matches!(value.split('.').next().unwrap_or("").to_ascii_uppercase().as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "COM1" | "COM2" | "COM3" | "COM4" | "COM5" |
        "COM6" | "COM7" | "COM8" | "COM9" | "LPT1" | "LPT2" | "LPT3" | "LPT4" |
        "LPT5" | "LPT6" | "LPT7" | "LPT8" | "LPT9")
}

fn component(value: &str) -> bool {
    !value.is_empty()
        && value.as_bytes()[0].is_ascii_alphanumeric()
        && value.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
        && !value.ends_with('.')
        && !reserved_device_name(value)
}

fn filesystem_component(value: &str) -> bool {
    !value.is_empty() && value != "." && value != ".."
        && !value.ends_with(['.', ' '])
        && !value.chars().any(|character| character.is_control() || "<>:\"/\\|?*".contains(character))
        && !reserved_device_name(value)
}

fn title(descriptor: &Value) -> Result<&str, String> {
    descriptor["annotations"]["org.opencontainers.image.title"].as_str()
        .filter(|name| filesystem_component(name)).ok_or_else(invalid)
}

fn validate_descriptor(descriptor: &Value, limit: u64) -> Result<u64, String> {
    if !oci::descriptor_valid(descriptor) {
        return Err(invalid());
    }
    descriptor["size"].as_u64().filter(|size| *size <= limit).ok_or_else(invalid)
}

fn redirected_blob_request(
    client: &reqwest::Client, base: &reqwest::Url, url: &reqwest::Url, token: Option<&str>,
) -> reqwest::RequestBuilder {
    let request = client.get(url.clone()).timeout(Duration::from_secs(300));
    if url.origin() == base.origin() && let Some(token) = token {
        request.bearer_auth(token)
    } else {
        request
    }
}

async fn download(
    http: &oci::Http,
    base: &reqwest::Url,
    reference: &Reference,
    token: &mut Option<Arc<str>>,
    descriptor: &Value,
    output: &mut (impl Write + Seek),
) -> Result<(), String> {
    if download_if_present(http, base, reference, token, descriptor, output).await? {
        Ok(())
    } else {
        Err(t!("install.integrity").to_string())
    }
}

async fn download_if_present(
    http: &oci::Http,
    base: &reqwest::Url,
    reference: &Reference,
    token: &mut Option<Arc<str>>,
    descriptor: &Value,
    output: &mut (impl Write + Seek),
) -> Result<bool, String> {
    let (blob, limit) = match descriptor["mediaType"].as_str() {
        Some(IMAGE) => (false, 8 * 1024 * 1024),
        Some("application/json") => (true, MANIFEST_LIMIT),
        Some("application/zip") => (true, ZIP_LIMIT),
        _ => return Err(invalid()),
    };
    let size = validate_descriptor(descriptor, limit)?;
    let digest = descriptor["digest"].as_str().ok_or_else(invalid)?;
    let mut url = oci::repository_url(base, reference, &[if blob { "blobs" } else { "manifests" }, digest])?;
    let mut redirects = 0;
    let mut redirected_after_retry = false;
    let response = loop {
        let response = if redirects == 0 {
            oci::send_repository(http, base, reference, token, |client| {
                let request = client.get(url.clone()).timeout(Duration::from_secs(300));
                if blob { request } else { request.header(reqwest::header::ACCEPT, IMAGE) }
            }).await?
        } else {
            // Follow storage redirects without negotiating credentials or sending them cross-origin.
            http.send_with_retry_context(redirected_after_retry, |client| {
                redirected_blob_request(client, base, &url, token.as_deref())
            }).await?
        };
        if blob && response.status().is_redirection() && redirects < 5 {
            let location = response.headers().get(reqwest::header::LOCATION)
                .and_then(|location| location.to_str().ok()).ok_or_else(invalid)?;
            let next = url.join(location).map_err(|_| invalid())?;
            if !next.username().is_empty() || next.password().is_some()
                || !(next.scheme() == "https" || next.origin() == base.origin()) {
                return Err(invalid());
            }
            redirected_after_retry = response.is_retry();
            url = next;
            redirects += 1;
            continue;
        }
        break response;
    };
    if !blob && response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(false);
    }
    response.read_body(async |mut response| {
        if !response.status().is_success()
            || response.content_length().is_some_and(|length| length != size) {
            return Err(t!("install.integrity").to_string());
        }
        let mut length = 0_u64;
        let mut hash = Sha256::new();
        while let Some(bytes) = response.chunk().await.map_err(|_| t!("oci.transport").to_string())? {
            length += bytes.len() as u64;
            if length > size {
                return Err(t!("install.integrity").to_string());
            }
            output.write_all(&bytes).map_err(io_error)?;
            hash.update(&bytes);
        }
        if length != size || format!("sha256:{}", hex(&hash.finalize())) != digest {
            return Err(t!("install.integrity").to_string());
        }
        Ok(())
    }).await?;
    output.rewind().map_err(io_error)?;
    Ok(true)
}

fn manifest_filename(manifest: &Value, request: &Request, advertised_adapter: &Value) -> Result<String, String> {
    if !manifest["type"].as_str().is_some_and(|name| name.eq_ignore_ascii_case(&request.type_name))
        || manifest["version"] != request.version
        || match (&manifest["requireAdapter"], advertised_adapter) {
            (Value::Null, Value::Null) => false,
            (Value::String(actual), Value::String(expected)) => !actual.eq_ignore_ascii_case(expected),
            _ => true,
        } {
        return Err(invalid());
    }
    let slug = request.type_name.split_once('/').ok_or_else(invalid)?.1.to_lowercase();
    Ok(format!("{slug}{}", if manifest.get("requireAdapter").is_some_and(|value| !value.is_null()) {
        ".dsc.adaptedResource.json"
    } else {
        ".dsc.resource.json"
    }))
}

fn implementation_manifest(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    ["resource", "adaptedresource", "configresource", "manifests", "action", "extension"].iter().any(|kind|
        ["json", "yaml", "yml"].iter().any(|format| name.ends_with(&format!(".dsc.{kind}.{format}"))))
}

fn extract(zip: &mut File, directory: &Path) -> Result<(), String> {
    let mut archive = zip::ZipArchive::new(zip).map_err(io_error)?;
    if archive.len() > 4096 {
        return Err(invalid());
    }
    let mut names = BTreeSet::new();
    let mut total = 0_u64;
    // Validate every entry before decompressing or writing any of them.
    for index in 0..archive.len() {
        let entry = archive.by_index(index).map_err(io_error)?;
        let name = match entry.name() {
            Err(err) => return Err(err.to_string()),
            Ok(name) => name.to_string().trim_end_matches('/').to_string(),
        };
        if name.split('/').any(|part| !filesystem_component(part))
            || matches!(name.split('/').next().unwrap_or("").to_ascii_lowercase().as_str(),
                ".dsc-last-used" | ".dsc-install.json" | ".dsc-rejected")
            || implementation_manifest(&name)
            || entry.enclosed_name().is_none()
            || entry.unix_mode().is_some_and(|mode| !matches!(mode & 0o170_000, 0 | 0o100_000 | 0o040_000))
            || (entry.is_dir() && entry.size() != 0)
            || !names.insert(name.to_ascii_lowercase())
            || entry.size() > ZIP_LIMIT {
            return Err(invalid());
        }
        total = total.checked_add(entry.size()).ok_or_else(invalid)?;
        if total > EXPANDED_LIMIT {
            return Err(invalid());
        }
    }
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).map_err(io_error)?;
        let path = directory.join(entry.enclosed_name().ok_or_else(invalid)?);
        if entry.is_dir() {
            create_directory(&path)?;
            continue;
        }
        create_directory(path.parent().ok_or_else(invalid)?)?;
        let mut file = File::options().write(true).create_new(true).open(&path).map_err(io_error)?;
        let size = entry.size();
        let copied = std::io::copy(&mut (&mut entry).take(size + 1), &mut file).map_err(io_error)?;
        if copied != size {
            return Err(t!("install.integrity").to_string());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(entry.unix_mode().unwrap_or(0o644) & 0o755))
                .map_err(io_error)?;
        }
    }
    Ok(())
}

pub(crate) fn check_path(path: &Path, boundary: &Path) -> Result<(), String> {
    if !path.starts_with(boundary) { return Err(invalid()); }
    for ancestor in path.ancestors() {
        match fs::symlink_metadata(ancestor) {
            Ok(metadata) if metadata.is_symlink() || !metadata.is_dir() => return Err(invalid()),
            Ok(metadata) => {
                #[cfg(windows)]
                {
                    use std::os::windows::fs::MetadataExt;
                    if metadata.file_attributes() & 0x400 != 0 {
                        return Err(invalid());
                    }
                }
                if !dsc_lib_security_context::has_user_directory_permissions(ancestor, false) {
                    return Err(invalid());
                }
                #[cfg(not(windows))]
                let _ = metadata;
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {},
            Err(error) => return Err(io_error(error)),
        }
        if ancestor == boundary { break; }
    }
    for ancestor in boundary.ancestors().skip(1) {
        if ancestor.exists() && !dsc_lib_security_context::has_user_directory_permissions(ancestor, true) {
            return Err(invalid());
        }
    }
    Ok(())
}

pub(crate) fn create_directory(path: &Path) -> Result<(), String> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path).map_err(io_error)
}

fn cached_manifest(cache: &Path, destination: &Path, filename: &str, manifest: &[u8], zip_digest: &str) -> Result<Option<Installed>, String> {
    check_path(destination, cache)?;
    if !destination.exists() {
        return Ok(None);
    }
    if !dsc_lib_security_context::has_user_tree_permissions(destination) {
        return Err(invalid());
    }
    let path = destination.join(filename);
    let metadata = fs::symlink_metadata(&path).map_err(io_error)?;
    if !metadata.is_file() || metadata.is_symlink() || fs::read(&path).map_err(io_error)? != manifest {
        return Err(t!("install.integrity").to_string());
    }
    let metadata: CacheMetadata = serde_json::from_slice(
        &fs::read(destination.join(".dsc-install.json")).map_err(io_error)?
    ).map_err(|_| invalid())?;
    if metadata.zip_digest != zip_digest || metadata.host_os != std::env::consts::OS
        || metadata.host_arch != std::env::consts::ARCH {
        return Err(t!("install.integrity").to_string());
    }
    Ok(Some(Installed { manifest_path: path }))
}

async fn find_artifact(
    http: &oci::Http, location: &str, token: Option<&str>, retries: u32, request: &Request,
) -> Result<oci::Artifact, String> {
    let rate_limited_error = t!("oci.rateLimited", retries = retries).to_string();
    let mut rate_limited = None;
    let mut artifacts = oci::discover_artifacts(http, location, token, Some((&request.type_name, &request.version)),
        |_, tag, error| {
            if tag.is_empty() {
                if error == rate_limited_error || error == t!("oci.retryDeadline") {
                    rate_limited = Some(error.to_string());
                }
                eprintln!("{}", serde_json::json!({"warn": error}));
                Ok(())
            } else {
                Err(error.to_string())
            }
        }).await?
        .into_iter().filter(|artifact|
            artifact.metadata["type"].as_str().is_some_and(|name| name.eq_ignore_ascii_case(&request.type_name))
                && artifact.metadata["version"] == request.version);
    let artifact = artifacts.next()
        .ok_or_else(|| rate_limited.unwrap_or_else(|| t!("install.notFound").to_string()))?;
    if artifacts.next().is_some() {
        return Err(t!("install.ambiguous").to_string());
    }
    Ok(artifact)
}

fn cached_artifact(
    cache: &Path, base: &reqwest::Url, token: Option<&str>, request: &Request,
) -> Result<Option<(oci::Artifact, crate::discovery_cache::Store)>, String> {
    let store = crate::discovery_cache::Store::open(cache, base, token)?;
    let Some(snapshot) = store.load()?.filter(crate::discovery_cache::Snapshot::fresh) else {
        return Ok(None);
    };
    let mut found = None;
    for index in snapshot.indexes.values() {
        let Some(candidate) = &index.candidate else { continue; };
        if !candidate.metadata["type"].as_str().is_some_and(|name| name.eq_ignore_ascii_case(&request.type_name))
            || candidate.metadata["version"] != request.version {
            continue;
        }
        let artifact = oci::Artifact::from_candidate(candidate, &index.digest)?;
        if let Some(context) = &request.install_context {
            if artifact.install_context() == *context {
                return Ok(Some((artifact, store)));
            }
        } else if found.replace(artifact).is_some() {
            return Err(t!("install.ambiguous").to_string());
        }
    }
    Ok(found.map(|artifact| (artifact, store)))
}

async fn fetch_artifact(
    http: &oci::Http, base: &reqwest::Url, token: Option<&str>, retries: u32, request: &Request, cache: &Path,
) -> Result<(oci::Artifact, Option<Arc<str>>, Vec<u8>), String> {
    let cached = if cache.join(crate::discovery_cache::DIRECTORY).is_dir() {
        match cached_artifact(cache, base, token, request) {
            Err(error) if error == crate::discovery_cache::unavailable() => {
                eprintln!("{}", serde_json::json!({"warn": error}));
                None
            }
            result => result?,
        }
    } else {
        None
    };
    let mut bytes = std::io::Cursor::new(Vec::new());
    if let Some((artifact, store)) = cached {
        let mut repository_token = oci::pull_token(http, base, &artifact.reference, token).await?.map(Arc::from);
        if download_if_present(http, base, &artifact.reference, &mut repository_token, &artifact.descriptor, &mut bytes).await? {
            return Ok((artifact, repository_token, bytes.into_inner()));
        }
        invalidate_artifact(&store, &artifact).await?;
        if request.install_context.is_some() {
            return Err(t!("install.integrity").to_string());
        }
    }
    let artifact = if let Some(context) = &request.install_context {
        oci::pinned_artifact(http, base, token, context, &request.type_name, &request.version).await?
    } else {
        find_artifact(http, base.as_str(), token, retries, request).await?
    };
    let mut repository_token = artifact.repository_token.clone();
    download(http, base, &artifact.reference, &mut repository_token, &artifact.descriptor, &mut bytes).await?;
    Ok((artifact, repository_token, bytes.into_inner()))
}

async fn invalidate_artifact(store: &crate::discovery_cache::Store, artifact: &oci::Artifact) -> Result<(), String> {
    let _guard = store.lock(Instant::now()).await?;
    let reference = artifact.reference.to_string();
    if store.load()?.is_some_and(|snapshot| snapshot.candidates().any(|candidate|
        candidate.reference == reference && candidate.descriptor == artifact.descriptor)) {
        store.discard()?;
    }
    Ok(())
}

pub async fn install(location: &str, token: Option<&str>, retries: u32, retry_deadline: Instant, request: &Request, cache: &Path) -> Result<Installed, String> {
    let (namespace, resource) = request.type_name.split_once('/').ok_or_else(invalid)?;
    if !cache.is_absolute() || !filesystem_component(namespace) || !filesystem_component(resource)
        || !component(&request.version) || semver::Version::parse(&request.version).is_err() {
        return Err(invalid());
    }
    let http = oci::http_client(retries, retry_deadline)?;
    let base = oci::registry_url(location)?;
    let (artifact, mut repository_token, bytes) = fetch_artifact(&http, &base, token, retries, request, cache).await?;
    let document: Value = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
    let verify_credentials = |token: Option<&str>| {
        if token.filter(|token| !token.is_empty()).is_some_and(|token|
            artifact.contains_credential(token) || oci::contains_credential(&document, token)) {
            Err(t!("oci.credentialMetadata").to_string())
        } else {
            Ok(())
        }
    };
    verify_credentials(repository_token.as_deref())?;
    let (name, version) = oci::identity(&document)?;
    if !name.eq_ignore_ascii_case(&request.type_name) || version != request.version
        || document["mediaType"] != IMAGE || document["artifactType"] != ARTIFACT {
        return Err(invalid());
    }
    let layers = document["layers"].as_array().ok_or_else(invalid)?;
    let layer = |media_type: &str| -> Result<&Value, String> {
        let mut matches = layers.iter().filter(|layer| layer["mediaType"] == media_type);
        let result = matches.next().ok_or_else(invalid)?;
        if matches.next().is_some() { return Err(invalid()); }
        Ok(result)
    };
    let resource_layer = layer("application/json")?;
    let zip_layer = layer("application/zip")?;
    validate_descriptor(zip_layer, ZIP_LIMIT)?;
    for descriptor in [resource_layer, zip_layer] {
        if descriptor["annotations"]["com.microsoft.dsc.resource.id"] != name
            || descriptor["annotations"]["com.microsoft.dsc.resource.version"] != version {
            return Err(invalid());
        }
    }
    let zip_title = title(zip_layer)?;
    let package = zip_title.strip_suffix(".zip").filter(|package| component(package)).ok_or_else(invalid)?;
    if !artifact.reference.repository().strip_prefix("dsc/resource/")
        .is_some_and(|repository| repository.eq_ignore_ascii_case(package)) {
        return Err(invalid());
    }
    let mut manifest = std::io::Cursor::new(Vec::new());
    download(&http, &base, &artifact.reference, &mut repository_token,
        resource_layer, &mut manifest).await?;
    verify_credentials(repository_token.as_deref())?;
    let content: Value = serde_json::from_slice(manifest.get_ref()).map_err(|_| invalid())?;
    let filename = manifest_filename(&content, request, &artifact.metadata["requireAdapter"])?;
    dsc_lib::discovery::command_discovery::load_registry_resource_manifest(&content).map_err(|_| invalid())?;
    let content_contains_token = |token: Option<&str>| token.filter(|token| !token.is_empty())
        .is_some_and(|token| oci::contains_credential(&content, token));
    if title(resource_layer)? != filename || content_contains_token(repository_token.as_deref()) {
        return Err(invalid());
    }
    // A package can come from different registries; isolate their cache entries.
    let origin = hex(&Sha256::digest(base.as_str().as_bytes()));
    let destination = cache.join("resource").join(format!("{package}-{origin}-{}-{}", std::env::consts::OS, std::env::consts::ARCH))
        .join(namespace).join(resource).join(&request.version);
    let zip_digest = zip_layer["digest"].as_str().ok_or_else(invalid)?;
    if let Some(installed) = cached_manifest(cache, &destination, &filename, manifest.get_ref(), zip_digest)? {
        return Ok(installed);
    }
    check_path(cache, cache)?;
    create_directory(cache)?;
    check_path(cache, cache)?;
    let staging = tempfile::Builder::new().prefix(".install-").tempdir_in(cache).map_err(io_error)?;
    let mut zip = tempfile::tempfile_in(cache).map_err(io_error)?;
    let had_token = repository_token.is_some();
    download(&http, &base, &artifact.reference, &mut repository_token,
        zip_layer, &mut zip).await?;
    if !had_token && repository_token.is_some() {
        verify_credentials(repository_token.as_deref())?;
        if content_contains_token(repository_token.as_deref()) {
            return Err(invalid());
        }
    }
    extract(&mut zip, staging.path())?;
    publish(cache, staging.path(), &destination, &filename, manifest.get_ref(), zip_digest)
}

fn publish(cache: &Path, staging: &Path, destination: &Path, filename: &str, manifest: &[u8], zip_digest: &str) -> Result<Installed, String> {
    fs::write(staging.join(filename), manifest).map_err(io_error)?;
    let metadata = CacheMetadata {
        zip_digest: zip_digest.to_string(),
        host_os: std::env::consts::OS.to_string(),
        host_arch: std::env::consts::ARCH.to_string(),
    };
    let metadata = serde_json::to_vec(&metadata).map_err(io_error)?;
    fs::write(staging.join(".dsc-install.json"), &metadata).map_err(io_error)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for path in [staging.join(filename), staging.join(".dsc-install.json")] {
            fs::set_permissions(path, fs::Permissions::from_mode(0o600)).map_err(io_error)?;
        }
    }
    if !dsc_lib_security_context::has_user_tree_permissions(staging) {
        return Err(invalid());
    }
    let parent = destination.parent().ok_or_else(invalid)?;
    check_path(parent, cache)?;
    create_directory(parent)?;
    check_path(parent, cache)?;
    // A failed download or extraction never exposes a partially installed resource.
    match fs::rename(staging, destination) {
        Ok(()) => {},
        Err(error) if destination.is_dir() =>
            return cached_manifest(cache, destination, filename, manifest, zip_digest)?.ok_or_else(|| io_error(error)),
        Err(error) => return Err(io_error(error)),
    }
    Ok(Installed { manifest_path: destination.join(filename) })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::oci::tests::{CATALOG_SCOPE, REPOSITORY_SCOPE, REPOSITORY_TOKEN, RETRY_DELAY, RegistryServer, routes};
    use serde_json::json;
    use std::{collections::BTreeMap, io::Cursor};
    use zip::write::SimpleFileOptions;

    async fn install(location: &str, token: Option<&str>, retries: u32, request: &Request, cache: &Path) -> Result<Installed, String> {
        super::install(location, token, retries, oci::retry_deadline(Instant::now(), oci::EXTENSION_TIMEOUT), request, cache).await
    }

    pub(crate) fn test_archive(name: &str) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        writer.start_file(name, SimpleFileOptions::default().unix_permissions(0o755)).unwrap();
        writer.write_all(b"implementation").unwrap();
        writer.finish().unwrap().into_inner()
    }

    #[test]
    fn windows_created_unix_package_retains_executable_mode() {
        // Generated on Windows by Build-DscResourcePackage for a Linux target.
        let bytes = [
            80, 75, 3, 4, 20, 0, 0, 0, 8, 0, 160, 83, 140, 93, 92, 235, 222, 194,
            16, 0, 0, 0, 14, 0, 0, 0, 14, 0, 0, 0, 105, 109, 112, 108, 101, 109,
            101, 110, 116, 97, 116, 105, 111, 110, 203, 204, 45, 200, 73, 205, 77,
            205, 43, 73, 44, 201, 204, 207, 3, 0, 80, 75, 1, 2, 20, 3, 20, 0,
            0, 0, 8, 0, 160, 83, 140, 93, 92, 235, 222, 194, 16, 0, 0, 0, 14, 0,
            0, 0, 14, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 237, 129, 0, 0, 0, 0,
            105, 109, 112, 108, 101, 109, 101, 110, 116, 97, 116, 105, 111, 110,
            80, 75, 5, 6, 0, 0, 0, 0, 1, 0, 1, 0, 60, 0, 0, 0, 60, 0, 0, 0, 0, 0,
        ];
        let mut reader = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap();
        assert_eq!(reader.by_name("implementation").unwrap().unix_mode().unwrap() & 0o777, 0o755);
        let mut archive = tempfile::tempfile().unwrap();
        archive.write_all(&bytes).unwrap();
        let directory = tempfile::tempdir().unwrap();
        extract(&mut archive, directory.path()).unwrap();
        let executable = directory.path().join("implementation");
        assert_eq!(fs::read(&executable).unwrap(), b"implementation");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(executable).unwrap().permissions().mode() & 0o777, 0o755);
        }
    }

    pub(crate) fn descriptor(bytes: &[u8], media: &str, filename: Option<&str>) -> Value {
        let mut value = json!({
            "mediaType":media, "digest":format!("sha256:{}", hex(&Sha256::digest(bytes))), "size":bytes.len()
        });
        if let Some(filename) = filename {
            value["annotations"] = json!({
                "org.opencontainers.image.title": filename,
                "com.microsoft.dsc.resource.id":"Test.Oci/Example",
                "com.microsoft.dsc.resource.version":"1.0.0"
            });
        }
        value
    }

    pub(crate) fn install_routes(zip: Vec<u8>) -> BTreeMap<String, (String, Vec<u8>)> {
        let manifest = serde_json::to_vec(&json!({
            "$schema":"https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json",
            "type":"Test.Oci/Example", "version":"1.0.0",
            "get":{"executable":"implementation"},
            "schema":{"embedded":{"type":"object"}}
        })).unwrap();
        install_routes_with_manifest(zip, manifest)
    }

    fn install_routes_with_manifest(zip: Vec<u8>, manifest: Vec<u8>) -> BTreeMap<String, (String, Vec<u8>)> {
        let mut routes = routes(false);
        let content: Value = serde_json::from_slice(&manifest).unwrap();
        let filename = manifest_filename(&content, &request(), &content["requireAdapter"]).unwrap();
        let resource = descriptor(&manifest, "application/json", Some(&filename));
        let implementation = descriptor(&zip, "application/zip", Some("Test.Oci.zip"));
        let index_route = routes.get_mut("/v2/dsc/resource/test.oci/manifests/example-1.0.0").unwrap();
        let mut index: Value = serde_json::from_slice(&index_route.1).unwrap();
        let child = serde_json::to_vec(&json!({
            "schemaVersion":2, "mediaType":IMAGE, "artifactType":ARTIFACT,
            "annotations": index["annotations"],
            "layers":[implementation, resource]
        })).unwrap();
        let mut child_descriptor = descriptor(&child, IMAGE, None);
        child_descriptor["platform"] = index["manifests"][0]["platform"].clone();
        index["manifests"] = json!([child_descriptor]);
        index_route.1 = serde_json::to_vec(&index).unwrap();
        for (operation, descriptor, bytes) in [
            ("manifests", &child_descriptor, child),
            ("blobs", &resource, manifest),
            ("blobs", &implementation, zip),
        ] {
            routes.insert(format!("/v2/dsc/resource/test.oci/{operation}/{}", descriptor["digest"].as_str().unwrap()),
                (format!("Content-Type: {}\r\n", descriptor["mediaType"].as_str().unwrap()), bytes));
        }
        routes
    }

    fn request() -> Request {
        Request { type_name: "Test.Oci/Example".into(), version: "1.0.0".into(), registry: "test".into(), install_context: None }
    }

    #[tokio::test]
    async fn selected_discovery_pin_survives_a_repointed_tag_but_never_substitutes() {
        const PREFIX: &str = "/v2/dsc/resource/test.oci/manifests/";
        let tag = format!("{PREFIX}example-1.0.0");
        let mut routes = install_routes(test_archive("original"));
        let old_index = routes[&tag].clone();
        let old_digest = format!("sha256:{}", hex(&Sha256::digest(&old_index.1)));
        let pinned_path = format!("{PREFIX}{old_digest}");
        routes.insert(pinned_path.clone(), old_index);
        let server = RegistryServer::new(routes, None);
        let cache = tempfile::tempdir().unwrap();
        let discover = |refresh| oci::discover_with_pins(&server.url, None, 0, Instant::now(),
            Some(cache.path()), refresh, |_, _, error| panic!("{error}"));
        let pin = discover(false).await.unwrap().0[0].install_context();
        assert_eq!(pin, format!("dsc/resource/test.oci@{old_digest}"));
        server.requests.lock().unwrap().clear();
        assert_eq!(discover(false).await.unwrap().0[0].install_context(), pin);
        assert!(server.requests.lock().unwrap().is_empty());

        server.routes.lock().unwrap().extend(install_routes(test_archive("replacement")));
        assert_ne!(discover(true).await.unwrap().0[0].install_context(), pin);
        let mut request = request();
        request.install_context = Some(pin);
        server.requests.lock().unwrap().clear();
        let installed = install(&server.url, None, 0, &request, cache.path()).await.unwrap();
        assert!(installed.manifest_path.with_file_name("original").is_file());
        assert!(!installed.manifest_path.with_file_name("replacement").exists());
        {
            let requests = server.requests.lock().unwrap();
            assert!(requests.contains(&pinned_path));
            assert!(!requests.contains(&tag));
            assert!(!requests.iter().any(|path| path.contains("_catalog")));
        }
        server.requests.lock().unwrap().clear();
        server.routes.lock().unwrap().remove(&pinned_path);
        assert!(install(&server.url, None, 0, &request, cache.path()).await.is_err());
        assert!(!server.requests.lock().unwrap().contains(&tag));
    }

    #[tokio::test]
    async fn missing_pinned_child_invalidates_discovery_without_falling_back() {
        let routes = install_routes(test_archive("original"));
        let child = routes.keys().find(|path| path.contains("/manifests/sha256:")).unwrap().clone();
        let server = RegistryServer::new(routes, None);
        let cache = tempfile::tempdir().unwrap();
        let discover = || oci::discover_with_pins(&server.url, None, 0, Instant::now(),
            Some(cache.path()), false, |_, _, error| panic!("{error}"));
        let mut request = request();
        request.install_context = Some(discover().await.unwrap().0[0].install_context());
        server.statuses.lock().unwrap().insert(child.clone(), "404 Not Found");
        server.requests.lock().unwrap().clear();

        let error = install(&server.url, None, 0, &request, cache.path()).await.unwrap_err();
        assert_eq!(error, t!("install.integrity").to_string());
        assert_eq!(*server.requests.lock().unwrap(), ["/v2/".to_owned(), child]);
        let base = oci::registry_url(&server.url).unwrap();
        let store = crate::discovery_cache::Store::open(cache.path(), &base, None).unwrap();
        assert!(store.load().unwrap().is_none());
    }

    #[tokio::test]
    async fn invalid_discovery_pins_never_reach_blob_download() {
        const REPOSITORY: &str = "dsc/resource/test.oci";
        let mut routes = install_routes(test_archive("original"));
        let index = routes[&format!("/v2/{REPOSITORY}/manifests/example-1.0.0")].clone();
        let digest = format!("sha256:{}", hex(&Sha256::digest(&index.1)));
        let wrong_digest = format!("sha256:{}", "0".repeat(64));
        routes.insert(format!("/v2/{REPOSITORY}/manifests/{digest}"), index.clone());
        routes.insert(format!("/v2/{REPOSITORY}/manifests/{wrong_digest}"), index);
        let server = RegistryServer::new(routes, None);
        let base = oci::registry_url(&server.url).unwrap();
        let cache = tempfile::tempdir().unwrap();
        let http = oci::http_client(0, Instant::now()).unwrap();
        let pin = format!("{REPOSITORY}@{digest}");
        let control = oci::pinned_artifact(&http, &base, None, &pin, "Test.Oci/Example", "1.0.0").await.unwrap();
        assert_eq!(control.install_context(), pin);

        for (context, name, version, request_path) in [
            (REPOSITORY.to_owned(), "Test.Oci/Example", "1.0.0", None),
            (format!("dsc/resource/missing@{digest}"), "Test.Oci/Example", "1.0.0",
                Some(format!("/v2/dsc/resource/missing/manifests/{digest}"))),
            (format!("{REPOSITORY}@{wrong_digest}"), "Test.Oci/Example", "1.0.0",
                Some(format!("/v2/{REPOSITORY}/manifests/{wrong_digest}"))),
            (pin.clone(), "Test.Oci/Other", "1.0.0", Some(format!("/v2/{REPOSITORY}/manifests/{digest}"))),
            (pin.clone(), "Test.Oci/Example", "2.0.0", Some(format!("/v2/{REPOSITORY}/manifests/{digest}"))),
        ] {
            let request = Request {
                type_name: name.into(), version: version.into(), install_context: Some(context), ..request()
            };
            server.requests.lock().unwrap().clear();
            let error = install(&server.url, None, 0, &request, cache.path()).await.unwrap_err();
            if request_path.as_deref().is_some_and(|path| path.contains("/missing/")) {
                assert_eq!(error, t!("oci.transport").to_string());
            } else {
                assert_eq!(error, t!("oci.document").to_string());
            }
            let expected = request_path.map_or_else(Vec::new, |path| vec!["/v2/".to_owned(), path]);
            assert_eq!(*server.requests.lock().unwrap(), expected);
        }
    }

    #[tokio::test]
    async fn install_uses_discovered_child_digest_and_still_checks_registry_access() {
        let credential = "configured-test-credential";
        let routes = install_routes(test_archive("implementation"));
        let child = routes.keys().find(|path| path.contains("/manifests/sha256:")).unwrap().clone();
        let server = RegistryServer::new(routes, Some(credential));
        let cache = tempfile::tempdir().unwrap();
        let discovered = oci::discover_cached(&server.url, Some(credential), 0,
            oci::retry_deadline(Instant::now(), oci::EXTENSION_TIMEOUT), Some(cache.path()), false,
            |_, _, error| panic!("{error}")).await.unwrap();
        assert_eq!(discovered.len(), 1);
        server.requests.lock().unwrap().clear();
        server.statuses.lock().unwrap().insert(child.clone(), "403 Forbidden");
        assert!(install(&server.url, Some(credential), 0, &request(), cache.path()).await.is_err());
        assert_eq!(*server.requests.lock().unwrap(), [child.clone()]);
        server.statuses.lock().unwrap().insert(child.clone(), "404 Not Found");
        server.requests.lock().unwrap().clear();
        let store = crate::discovery_cache::Store::open(cache.path(), &oci::registry_url(&server.url).unwrap(), Some(credential)).unwrap();
        {
            let _lock = store.lock(Instant::now()).await.unwrap();
            let error = install(&server.url, Some(credential), 0, &request(), cache.path()).await.unwrap_err();
            assert_eq!(error, crate::discovery_cache::unavailable());
            assert_eq!(*server.requests.lock().unwrap(), [child.clone()]);
        }
        server.requests.lock().unwrap().clear();
        assert!(install(&server.url, Some(credential), 0, &request(), cache.path()).await.is_err());
        {
            let requests = server.requests.lock().unwrap();
            assert_eq!(requests[0], child);
            assert_eq!(requests.iter().filter(|path| path.contains("_catalog?n=100&last=")).count(), 1);
        }
        assert!(store.load().unwrap().is_none());
        server.statuses.lock().unwrap().remove(&child);
        oci::discover_cached(&server.url, Some(credential), 0,
            oci::retry_deadline(Instant::now(), oci::EXTENSION_TIMEOUT), Some(cache.path()), false,
            |_, _, error| panic!("{error}")).await.unwrap();
        server.requests.lock().unwrap().clear();
        let installed = install(&server.url, Some(credential), 0, &request(), cache.path()).await.unwrap();
        assert!(installed.manifest_path.is_file());
        let requests = server.requests.lock().unwrap();
        assert_eq!(requests.len(), 3);
        assert_eq!(requests[0], child);
        assert!(requests[1..].iter().all(|path| path.contains("/blobs/sha256:")));
    }

    #[tokio::test]
    async fn blob_redirect_inherits_deadline_only_after_retry() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        use tokio::net::{TcpListener, TcpStream};

        async fn read_request(socket: &mut TcpStream) -> String {
            let mut reader = BufReader::new(socket);
            let mut request = String::new();
            loop {
                let mut line = String::new();
                assert_ne!(reader.read_line(&mut line).await.unwrap(), 0);
                if line == "\r\n" {
                    return request;
                }
                request.push_str(&line);
            }
        }

        for throttled in [false, true] {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let base = oci::registry_url(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
            let reference: Reference = format!("{}/dsc/resource/test.oci:latest", listener.local_addr().unwrap()).parse().unwrap();
            let (reached_target, target_requested) = tokio::sync::oneshot::channel();
            let serve = async move {
                if throttled {
                    let (mut socket, _) = listener.accept().await.unwrap();
                    read_request(&mut socket).await;
                    socket.write_all(b"HTTP/1.1 429 Too Many Requests\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await.unwrap();
                }
                let (mut socket, _) = listener.accept().await.unwrap();
                read_request(&mut socket).await;
                socket.write_all(b"HTTP/1.1 307 Temporary Redirect\r\nLocation: /payload\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await.unwrap();
                let (mut target, _) = listener.accept().await.unwrap();
                assert!(read_request(&mut target).await.starts_with("GET /payload HTTP/1.1\r\n"));
                reached_target.send(()).unwrap();
                if throttled {
                    std::future::pending::<()>().await;
                } else {
                    target.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}").await.unwrap();
                }
            };
            let server = tokio::spawn(serve);
            let budget = if throttled { Duration::from_secs(1) } else { Duration::ZERO };
            let http = oci::http_client(1, Instant::now() + budget).unwrap();
            let mut output = Cursor::new(Vec::new());
            let blob = descriptor(b"{}", "application/json", None);
            let result = tokio::time::timeout(Duration::from_secs(3), RETRY_DELAY.scope(
                Duration::from_millis(10), download(&http, &base, &reference, &mut None, &blob, &mut output),
            )).await;
            server.abort();
            if let Err(error) = server.await {
                assert!(error.is_cancelled(), "{error}");
            }
            target_requested.await.unwrap();
            if throttled {
                assert_eq!(result.unwrap().unwrap_err(), t!("oci.retryDeadline").to_string());
            } else {
                result.unwrap().unwrap();
                assert_eq!(output.into_inner(), b"{}");
            }
        }
    }

    #[tokio::test]
    async fn install_reuses_repository_tokens_from_discovery_or_downloads() {
        for (protected, challenged) in [
            ("/v2/dsc/resource/test.oci/", "/tags/list?n=100"),
            ("/v2/dsc/resource/test.oci/manifests/sha256:", "/manifests/sha256:"),
            ("/v2/dsc/resource/test.oci/blobs/", "/blobs/"),
        ] {
            let routes = install_routes(test_archive("implementation"));
            let child = routes.keys().find(|path| path.contains("/manifests/sha256:")).unwrap().clone();
            let server = RegistryServer::new_scoped(routes, &[
                ("/v2/_catalog", CATALOG_SCOPE), (protected, REPOSITORY_SCOPE),
                ("/v2/dsc/resource/test.oci/blobs/", REPOSITORY_SCOPE),
            ]);
            let cache = tempfile::tempdir().unwrap();
            let installed = install(&server.url, None, 0, &request(), cache.path()).await.unwrap();
            assert!(installed.manifest_path.is_file());
            let requests = server.requests.lock().unwrap();
            assert_eq!(requests.iter().filter(|path| path.as_str() == "/v2/").count(), 1);
            assert_eq!(requests.iter().filter(|path| path.starts_with("/oauth2/token?")).count(), 2);
            let challenged_path = requests.iter().find(|path| path.contains(challenged)).unwrap();
            assert_eq!(requests.iter().filter(|path| *path == challenged_path).count(), 2);
            let authorized = server.authorized_requests.lock().unwrap();
            assert_eq!(authorized.iter().filter(|(path, auth)|
                path.contains("/blobs/") && auth == &format!("Bearer {REPOSITORY_TOKEN}")).count(), 2);
            assert_eq!(authorized.iter().filter(|(path, auth)|
                path == &child && auth == &format!("Bearer {REPOSITORY_TOKEN}")).count(),
                usize::from(challenged != "/blobs/"));
        }
    }

    #[tokio::test]
    async fn install_rejects_earlier_manifest_content_containing_a_token_acquired_for_the_zip() {
        let archive = test_archive("implementation");
        let zip_descriptor = descriptor(&archive, "application/zip", None);
        let zip_path = format!("/v2/dsc/resource/test.oci/blobs/{}", zip_descriptor["digest"].as_str().unwrap());
        let manifest = json!({
            "$schema": "https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json",
            "type": "Test.Oci/Example", "version": "1.0.0", "description": REPOSITORY_TOKEN,
            "get": {"executable": "implementation"}
        });
        let routes = install_routes_with_manifest(archive, manifest.to_string().into_bytes());
        let server = RegistryServer::new_scoped(routes, &[(&zip_path, REPOSITORY_SCOPE)]);
        let cache = tempfile::tempdir().unwrap();
        assert_eq!(install(&server.url, None, 0, &request(), cache.path()).await.unwrap_err(), invalid());
        assert_eq!(fs::read_dir(cache.path()).unwrap().count(), 0);
        let authorized = server.authorized_requests.lock().unwrap();
        assert!(authorized.iter().any(|(path, auth)| path == &zip_path
            && auth == &format!("Bearer {REPOSITORY_TOKEN}")));
    }

    #[tokio::test]
    async fn blob_redirects_do_not_negotiate_credentials_at_the_storage_endpoint() {
        let mut routes = install_routes(test_archive("implementation"));
        let path = routes.keys().find(|path| path.contains("/blobs/")).unwrap().clone();
        routes.get_mut(&path).unwrap().0 = "Location: /storage\r\n".to_string();
        let server = RegistryServer::new_scoped(routes, &[("/storage", REPOSITORY_SCOPE)]);
        server.statuses.lock().unwrap().insert(path, "307 Temporary Redirect");
        let cache = tempfile::tempdir().unwrap();
        assert_eq!(install(&server.url, None, 0, &request(), cache.path()).await.unwrap_err(),
            t!("install.integrity").to_string());
        let requests = server.requests.lock().unwrap();
        assert!(requests.iter().any(|path| path == "/storage"));
        assert!(!requests.iter().any(|path| path.starts_with("/oauth2/token?")));
    }

    #[test]
    fn blob_redirects_strip_credentials_when_the_origin_changes() {
        let registry = oci::registry_url("https://registry.example").unwrap();
        let _ = oci::http_client(0, Instant::now()).unwrap();
        let client = reqwest::Client::new();
        for (location, same_origin) in [
            ("https://registry.example/storage", true),
            ("https://registry.example:8443/storage", false),
            ("https://storage.example/blob", false),
        ] {
            let url = reqwest::Url::parse(location).unwrap();
            let request = redirected_blob_request(&client, &registry, &url, Some(REPOSITORY_TOKEN))
                .build().unwrap();
            assert_eq!(request.headers().contains_key(reqwest::header::AUTHORIZATION), same_origin);
        }
    }

    #[tokio::test]
    async fn install_accepts_safe_payload_filenames() {
        for name in ["package/__init__.py", ".config/settings.json", "data/my file.txt", "data/\u{e9}.txt"] {
            let server = RegistryServer::new(install_routes(test_archive(name)), None);
            let cache = tempfile::tempdir().unwrap();
            let installed = install(&server.url, None, 0, &request(), cache.path()).await.unwrap();
            assert!(installed.manifest_path.parent().unwrap().join(name).is_file());
        }
        assert!(filesystem_component("_Contoso"));
        for name in ["..", ".", "a\\b", "NUL.txt", "C:", "trailing ", "trailing."] {
            assert!(!filesystem_component(name), "{name}");
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn install_allows_symlinked_ancestors_but_not_managed_directories() {
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir().unwrap();
        let backing = temp.path().join("backing");
        fs::create_dir(&backing).unwrap();
        let home = backing.join("home");
        fs::create_dir(&home).unwrap();
        let link = temp.path().join("link");
        std::os::unix::fs::symlink(&home, &link).unwrap();
        let server = RegistryServer::new(install_routes(test_archive("implementation")), None);
        let cache = link.join("cache");
        fs::set_permissions(&backing, fs::Permissions::from_mode(0o777)).unwrap();
        assert!(install(&server.url, None, 0, &request(), &cache).await.is_err());
        assert!(!cache.exists());
        fs::set_permissions(&backing, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(install(&server.url, None, 0, &request(), &cache).await.is_ok());
        fs::set_permissions(&backing, fs::Permissions::from_mode(0o777)).unwrap();
        assert!(install(&server.url, None, 0, &request(), &cache).await.is_err());
        fs::set_permissions(&backing, fs::Permissions::from_mode(0o1777)).unwrap();
        assert!(install(&server.url, None, 0, &request(), &cache).await.is_ok());
        assert!(check_path(&link, &link).is_err());
    }

    #[tokio::test]
    async fn install_rejects_invalid_manifest_contracts_without_poisoning_the_cache() {
        let valid = json!({
            "$schema":"https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json",
            "type":"Test.Oci/Example", "version":"1.0.0",
            "get":{"executable":"implementation"},
            "schema":{"embedded":{"type":"object"}}
        });
        for field in ["$schema", "get", "kind", "unknown"] {
            let mut manifest = valid.clone();
            match field {
                "$schema" => { manifest.as_object_mut().unwrap().remove(field); },
                "get" => manifest[field] = json!({"executable":42}),
                "kind" => manifest[field] = json!("adapter"),
                _ => manifest[field] = json!(true),
            }
            let server = RegistryServer::new(install_routes_with_manifest(
                test_archive("implementation"), serde_json::to_vec(&manifest).unwrap()), None);
            let cache = tempfile::tempdir().unwrap();
            assert!(install(&server.url, None, 0, &request(), cache.path()).await.is_err(), "{field}");
            assert_eq!(fs::read_dir(cache.path()).unwrap().count(), 0, "{field}");
            let mut corrected = valid.clone();
            if field == "kind" {
                corrected["kind"] = json!("adapter");
                corrected["adapter"] = json!({"inputKind":"single", "list":{"executable":"implementation"}});
            }
            let server = RegistryServer::new(install_routes_with_manifest(
                test_archive("implementation"), serde_json::to_vec(&corrected).unwrap()), None);
            assert!(install(&server.url, None, 0, &request(), cache.path()).await.is_ok(), "{field}");
        }
    }

    #[tokio::test]
    async fn install_retries_throttled_downloads_within_the_registry_budget() {
        let zip = test_archive("implementation");
        let routes = install_routes(zip.clone());
        let child = routes.keys().find(|path| path.contains("/manifests/sha256:")).unwrap().clone();
        let zip_blob = format!("/v2/dsc/resource/test.oci/blobs/sha256:{}", hex(&Sha256::digest(&zip)));
        let blobs: Vec<_> = routes.keys().filter(|path| path.contains("/blobs/")).cloned().collect();
        let count = |server: &RegistryServer, path: &str| server.requests.lock().unwrap().iter().filter(|request| *request == path).count();

        let server = RegistryServer::new(routes.clone(), None);
        for path in blobs.iter().chain([&child]) {
            server.throttled.lock().unwrap().insert(path.clone(), 1);
        }

        let cache = tempfile::tempdir().unwrap();
        let installed = install(&server.url, None, 1, &request(), cache.path()).await.unwrap();
        assert!(installed.manifest_path.is_file());
        for path in blobs.iter().chain([&child]) {
            assert_eq!(count(&server, path), 2, "{path}");
        }

        let catalog = "/v2/_catalog?n=100".to_string();
        for (retries, path, throttled) in [(0, &child, 1), (1, &zip_blob, 2), (0, &catalog, 1)] {
            let server = RegistryServer::new(routes.clone(), None);
            server.throttled.lock().unwrap().insert(path.clone(), throttled);
            let cache = tempfile::tempdir().unwrap();
            let error = install(&server.url, None, retries, &request(), cache.path()).await.unwrap_err();
            assert_eq!(error, t!("oci.rateLimited", retries = retries).to_string());
            assert_eq!(count(&server, path), retries as usize + 1);
            assert!(!cache.path().join("resource").exists());
        }
    }

    #[tokio::test]
    async fn install_shares_retry_time_between_lookup_and_download() {
        let zip = test_archive("implementation");
        let blob = format!("/v2/dsc/resource/test.oci/blobs/sha256:{}", hex(&Sha256::digest(&zip)));
        let catalog = "/v2/_catalog?n=100";
        let server = RegistryServer::new(install_routes(zip), None);
        server.throttled.lock().unwrap().extend([(catalog.into(), 1), (blob.clone(), 2)]);
        let cache = tempfile::tempdir().unwrap();
        let started = Instant::now();
        let budget = Duration::from_secs(2);
        let request = request();
        let error = RETRY_DELAY.scope(Duration::from_millis(500),
            super::install(&server.url, None, 2, started + budget, &request, cache.path()))
            .await.unwrap_err();
        assert_eq!(error, t!("oci.retryDeadline").to_string());
        assert!(started.elapsed() < budget, "elapsed: {:?}", started.elapsed());
        let requests = server.requests.lock().unwrap();
        assert_eq!(requests.iter().filter(|path| *path == catalog).count(), 2);
        assert!((1..=2).contains(&requests.iter().filter(|path| *path == &blob).count()));
        assert!(!cache.path().join("resource").exists());
    }

    #[tokio::test]
    async fn install_preserves_catalog_retry_deadline_error() {
        let server = RegistryServer::new(install_routes(test_archive("implementation")), None);
        server.throttled.lock().unwrap().insert("/v2/_catalog?n=100".into(), 1);
        let cache = tempfile::tempdir().unwrap();
        let error = super::install(&server.url, None, 1, Instant::now(), &request(), cache.path())
            .await.unwrap_err();
        assert_eq!(error, t!("oci.retryDeadline").to_string());
        assert_eq!(*server.requests.lock().unwrap(), ["/v2/_catalog?n=100"]);
    }

    #[tokio::test]
    async fn install_downloads_verified_layers_and_preserves_existing_versions() {
        for token in [None, Some("private-registry-token")] {
            let server = RegistryServer::new(install_routes(test_archive("bin/implementation")), token);
            let cache = tempfile::tempdir().unwrap();
            let installed = install(&server.url, token, 0, &request(), cache.path()).await.unwrap();
            assert!(installed.manifest_path.starts_with(cache.path().join("resource")));
            let directory = installed.manifest_path.parent().unwrap();
            assert!(directory.ends_with(Path::new("Test.Oci").join("Example").join("1.0.0")));
            assert_eq!(fs::read(directory.join("bin").join("implementation")).unwrap(), b"implementation");
            let manifest: Value = serde_json::from_slice(&fs::read(&installed.manifest_path).unwrap()).unwrap();
            assert_eq!(manifest["type"], "Test.Oci/Example");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                assert_eq!(fs::metadata(directory.join("bin/implementation")).unwrap().permissions().mode() & 0o777, 0o755);
            }

            fs::create_dir(directory.parent().unwrap().join("2.0.0")).unwrap();
            let blobs = server.requests.lock().unwrap().iter().filter(|path| path.contains("/blobs/")).count();
            assert_eq!(blobs, 2);
            let repeated = install(&server.url, token, 0, &request(), cache.path()).await.unwrap();
            assert_eq!(repeated.manifest_path, installed.manifest_path);
            assert!(directory.parent().unwrap().join("2.0.0").is_dir());
            assert_eq!(server.requests.lock().unwrap().iter().filter(|path| path.contains("/blobs/")).count(), blobs + 1);
        }
    }

    #[tokio::test]
    async fn install_ignores_unrelated_malformed_versions_but_rejects_malformed_matches() {
        for requested_tag in [false, true] {
            let mut routes = install_routes(test_archive("implementation"));
            routes.get_mut("/v2/dsc/resource/test.oci/tags/list?n=100").unwrap().1 =
                serde_json::to_vec(&json!({"name":"dsc/resource/test.oci", "tags":["example-1.0.0", "example-2.0.0"]})).unwrap();
            routes.insert("/v2/dsc/resource/test.oci/tags/list?n=100&last=example-2.0.0".into(),
                (String::new(), serde_json::to_vec(&json!({"name":"dsc/resource/test.oci", "tags":[]})).unwrap()));
            let route = if requested_tag { "example-1.0.0" } else { "example-2.0.0" };
            routes.insert(format!("/v2/dsc/resource/test.oci/manifests/{route}"),
                ("Content-Type: application/json\r\n".into(), b"not-json".to_vec()));
            let server = RegistryServer::new(routes, None);
            let cache = tempfile::tempdir().unwrap();
            let result = install(&server.url, None, 0, &request(), cache.path()).await;
            assert_eq!(result.is_err(), requested_tag, "{:?}; requests: {:?}", result.as_ref().err(), server.requests.lock().unwrap());
        }
    }

    #[tokio::test]
    async fn install_ignores_an_unavailable_unrelated_repository() {
        let mut routes = install_routes(test_archive("implementation"));
        let catalog = &mut routes.get_mut("/v2/_catalog?n=100").unwrap().1;
        let mut document: Value = serde_json::from_slice(catalog).unwrap();
        document["repositories"].as_array_mut().unwrap().push(json!("dsc/resource/inaccessible"));
        *catalog = serde_json::to_vec(&document).unwrap();
        let server = RegistryServer::new(routes, None);
        let cache = tempfile::tempdir().unwrap();
        assert!(install(&server.url, None, 0, &request(), cache.path()).await.is_ok());
    }

    #[tokio::test]
    async fn install_rejects_digest_mismatches_without_exposing_partial_installs() {
        for media in [IMAGE, "application/json", "application/zip"] {
            let mut routes = install_routes(test_archive("implementation"));
            let (_, bytes) = routes.iter_mut().find(|(path, (headers, _))|
                path.contains(if media == IMAGE { "/manifests/sha256:" } else { "/blobs/" })
                    && headers.contains(media)).unwrap().1;
            bytes[0] ^= 1;
            let server = RegistryServer::new(routes, None);
            let cache = tempfile::tempdir().unwrap();
            assert!(install(&server.url, None, 0, &request(), cache.path()).await.is_err());
            assert!(!cache.path().join("resource").exists());
            assert_eq!(fs::read_dir(cache.path()).unwrap().count(), 0);
        }
    }

    #[tokio::test]
    async fn install_rejects_unsafe_archives_and_manifest_smuggling() {
        for name in ["../escape", "/absolute", "C:/escape", "bin\\escape",
            "bin/hidden.dsc.resource.json", "hidden.dsc.extension.yaml", "CON", "trailing.",
            ".dsc-last-used", ".dsc-last-used/payload", ".DSC-INSTALL.JSON/payload",
            ".dsc-rejected", ".DSC-REJECTED/payload"] {
            let server = RegistryServer::new(install_routes(test_archive(name)), None);
            let cache = tempfile::tempdir().unwrap();
            assert!(install(&server.url, None, 0, &request(), cache.path()).await.is_err(), "{name}");
            assert_eq!(fs::read_dir(cache.path()).unwrap().count(), 0, "{name}");
        }
    }

    #[tokio::test]
    async fn install_rejects_escaped_credentials_in_resource_content() {
        let token = "private-registry-token";
        for schema_key in [false, true] {
            let mut manifest = json!({
                "$schema":"https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json",
                "type":"Test.Oci/Example", "version":"1.0.0",
                "get":{"executable":"implementation"}
            });
            if schema_key {
                manifest["schema"] = json!({"embedded":{"type":"object","properties":{token:{"type":"string"}}}});
            } else {
                manifest["description"] = json!(token);
            }
            let manifest = manifest.to_string().replace(token, r"\u0070rivate-registry-token").into_bytes();
            let server = RegistryServer::new(install_routes_with_manifest(test_archive("implementation"), manifest), Some(token));
            let cache = tempfile::tempdir().unwrap();
            assert!(install(&server.url, Some(token), 0, &request(), cache.path()).await.is_err());
            assert_eq!(fs::read_dir(cache.path()).unwrap().count(), 0);
        }
    }

    #[tokio::test]
    async fn install_rejects_exchanged_tokens_in_child_metadata_and_cache_identity() {
        let token = "exchanged-token";
        for reflected_reference in [false, true] {
            let package = if reflected_reference { format!("test.oci-{token}") } else { "test.oci".to_string() };
            let repository = format!("dsc/resource/{package}");
            let mut routes: BTreeMap<_, _> = install_routes(test_archive("implementation")).into_iter()
                .map(|(path, (headers, body))| {
                    let body = if path.contains("_catalog") || path.contains("/tags/") {
                        String::from_utf8(body).unwrap().replace("dsc/resource/test.oci", &repository).into_bytes()
                    } else { body };
                    (path.replace("dsc/resource/test.oci", &repository), (headers, body))
                }).collect();
            let child_path = routes.keys().find(|path| path.contains("/manifests/sha256:")).unwrap().clone();
            let mut child: Value = serde_json::from_slice(&routes[&child_path].1).unwrap();
            child["layers"][0]["annotations"]["org.opencontainers.image.title"] = json!(format!("{package}.zip"));
            if !reflected_reference { child["annotations"]["test.secret"] = json!(token); }
            let child = serde_json::to_vec(&child).unwrap();
            let mut child_descriptor = descriptor(&child, IMAGE, None);
            let index_path = format!("/v2/{repository}/manifests/example-1.0.0");
            let mut index: Value = serde_json::from_slice(&routes[&index_path].1).unwrap();
            child_descriptor["platform"] = index["manifests"][0]["platform"].clone();
            index["manifests"] = json!([child_descriptor]);
            routes.get_mut(&index_path).unwrap().1 = serde_json::to_vec(&index).unwrap();
            routes.insert(format!("/v2/{repository}/manifests/{}", child_descriptor["digest"].as_str().unwrap()),
                (format!("Content-Type: {IMAGE}\r\n"), child));
            routes.insert("/oauth2/token".into(), (String::new(), json!({"token":token}).to_string().into_bytes()));
            let server = RegistryServer::new(routes, Some(token));
            let cache = tempfile::tempdir().unwrap();
            let error = install(&server.url, None, 0, &request(), cache.path()).await.unwrap_err();
            assert_eq!(error, t!("oci.credentialMetadata").to_string());
            assert!(!error.contains(token));
            assert_eq!(fs::read_dir(cache.path()).unwrap().count(), 0);
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn install_rejects_writable_payloads_before_reuse_or_publication() {
        use std::os::unix::fs::PermissionsExt;
        for nested_directory in [false, true] {
            let server = RegistryServer::new(install_routes(test_archive("bin/implementation")), None);
            let cache = tempfile::tempdir().unwrap();
            let installed = install(&server.url, None, 0, &request(), cache.path()).await.unwrap();
            let bin = installed.manifest_path.parent().unwrap().join("bin");
            let target = if nested_directory { bin } else { bin.join("implementation") };
            fs::set_permissions(&target, fs::Permissions::from_mode(if nested_directory { 0o777 } else { 0o666 })).unwrap();
            assert!(install(&server.url, None, 0, &request(), cache.path()).await.is_err());
        }
        let cache = tempfile::tempdir().unwrap();
        let staging = tempfile::tempdir_in(cache.path()).unwrap();
        let payload = staging.path().join("implementation");
        fs::write(&payload, "implementation").unwrap();
        fs::set_permissions(payload, fs::Permissions::from_mode(0o666)).unwrap();
        let destination = cache.path().join("resource/package/Test.Oci/Example/1.0.0");
        assert!(publish(cache.path(), staging.path(), &destination, "example.dsc.resource.json", b"{}", "digest").is_err());
        assert!(!destination.exists());
    }

    #[tokio::test]
    async fn install_rejects_adapter_mismatches_before_publication() {
        let manifest = serde_json::to_vec(&json!({
            "$schema":"https://aka.ms/dsc/schemas/v3/bundled/resource/adapted/manifest.json",
            "type":"Test.Oci/Example", "version":"1.0.0",
            "requireAdapter":"Test/OtherAdapter", "capabilities":["get"], "content":{}
        })).unwrap();
        let server = RegistryServer::new(install_routes_with_manifest(test_archive("implementation"), manifest), None);
        let cache = tempfile::tempdir().unwrap();
        assert!(install(&server.url, None, 0, &request(), cache.path()).await.is_err());
        assert_eq!(fs::read_dir(cache.path()).unwrap().count(), 0);
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn install_rejects_other_windows_writers_before_reuse_or_publication() {
        for target in ["root", "version", "nested", "payload"] {
            let server = RegistryServer::new(install_routes(test_archive("bin/implementation")), None);
            let cache = tempfile::tempdir().unwrap();
            let installed = install(&server.url, None, 0, &request(), cache.path()).await.unwrap();
            let directory = installed.manifest_path.parent().unwrap();
            let nested = directory.join("bin");
            let payload = nested.join("implementation");
            let path = match target {
                "root" => cache.path(),
                "version" => directory,
                "nested" => &nested,
                _ => &payload,
            };
            let output = std::process::Command::new("icacls.exe")
                .arg(path).args(["/grant", "*S-1-1-0:M", "/Q"]).output().unwrap();
            assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
            assert!(install(&server.url, None, 0, &request(), cache.path()).await.is_err(), "{target}");
        }
        let cache = tempfile::tempdir().unwrap();
        let staging = tempfile::tempdir_in(cache.path()).unwrap();
        let payload = staging.path().join("implementation");
        fs::write(&payload, "implementation").unwrap();
        let output = std::process::Command::new("icacls.exe")
            .arg(payload).args(["/grant", "*S-1-1-0:M", "/Q"]).output().unwrap();
        assert!(output.status.success());
        let destination = cache.path().join("resource/package/Test.Oci/Example/1.0.0");
        assert!(publish(cache.path(), staging.path(), &destination, "example.dsc.resource.json", b"{}", "digest").is_err());
        assert!(!destination.exists());
    }

    #[test]
    fn manifest_adapter_identity_is_case_insensitive_but_not_optional() {
        let mut manifest = json!({
            "type":"Test.Oci/Example", "version":"1.0.0", "requireAdapter":"Test/Adapter"
        });
        assert!(manifest_filename(&manifest, &request(), &json!("test/adapter")).is_ok());
        for expected in [Value::Null, json!("Test/OtherAdapter"), json!(42)] {
            assert!(manifest_filename(&manifest, &request(), &expected).is_err());
        }
        manifest["requireAdapter"] = Value::Null;
        assert!(manifest_filename(&manifest, &request(), &json!("Test/Adapter")).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn publication_rejects_untrusted_cache_directories() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        let cache = root.path().join("cache");
        create_directory(&cache).unwrap();
        assert_eq!(fs::metadata(&cache).unwrap().permissions().mode() & 0o077, 0);
        let staging = tempfile::tempdir_in(&cache).unwrap();
        let destination = cache.join("resource/package/Test.Oci/Example/1.0.0");
        fs::set_permissions(&cache, fs::Permissions::from_mode(0o777)).unwrap();
        assert!(publish(&cache, staging.path(), &destination, "example.dsc.resource.json", b"{}", "digest").is_err());
        assert!(!destination.exists());
        fs::set_permissions(&cache, fs::Permissions::from_mode(0o700)).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn extraction_clears_group_and_other_write_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let cache = tempfile::tempdir().unwrap();
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, mode) in [("bin/script", 0o777), ("data", 0o666)] {
            writer.start_file(name, SimpleFileOptions::default().unix_permissions(mode)).unwrap();
            writer.write_all(b"payload").unwrap();
        }
        let mut archive = tempfile::tempfile().unwrap();
        archive.write_all(&writer.finish().unwrap().into_inner()).unwrap();
        extract(&mut archive, cache.path()).unwrap();
        for (name, expected) in [("bin/script", 0o755), ("data", 0o644)] {
            assert_eq!(fs::metadata(cache.path().join(name)).unwrap().permissions().mode() & 0o777, expected);
        }
        assert_eq!(fs::metadata(cache.path().join("bin")).unwrap().permissions().mode() & 0o077, 0);
    }

    #[tokio::test]
    async fn install_refuses_identity_mismatches_and_oversized_layers_before_downloading() {
        for mismatch in [false, true] {
            let mut routes = install_routes(test_archive("implementation"));
            let child_path = routes.keys().find(|path| path.contains("/manifests/sha256:")).unwrap().clone();
            let mut child: Value = serde_json::from_slice(&routes[&child_path].1).unwrap();
            if mismatch {
                child["annotations"]["com.microsoft.dsc.resource.id"] = json!("Other/Resource");
            } else {
                child["layers"][0]["size"] = json!(ZIP_LIMIT + 1);
            }
            let bytes = serde_json::to_vec(&child).unwrap();
            let mut index: Value = serde_json::from_slice(&routes["/v2/dsc/resource/test.oci/manifests/example-1.0.0"].1).unwrap();
            let mut child_descriptor = descriptor(&bytes, IMAGE, None);
            child_descriptor["platform"] = index["manifests"][0]["platform"].clone();
            index["manifests"] = json!([child_descriptor]);
            routes.get_mut("/v2/dsc/resource/test.oci/manifests/example-1.0.0").unwrap().1 = serde_json::to_vec(&index).unwrap();
            routes.insert(format!("/v2/dsc/resource/test.oci/manifests/{}", child_descriptor["digest"].as_str().unwrap()),
                (format!("Content-Type: {IMAGE}\r\n"), bytes));
            let server = RegistryServer::new(routes, None);
            let cache = tempfile::tempdir().unwrap();
            assert!(install(&server.url, None, 0, &request(), cache.path()).await.is_err());
            assert!(!server.requests.lock().unwrap().iter().any(|path| path.contains("/blobs/")));
            assert_eq!(fs::read_dir(cache.path()).unwrap().count(), 0);
        }
    }
}

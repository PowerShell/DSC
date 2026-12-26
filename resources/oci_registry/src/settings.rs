// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use dsc_lib_security_context::{SecurityContext, get_security_context, has_admin_file_permissions, has_admin_permissions, protect_admin_path};
use rust_i18n::t;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

pub const SETTINGS_FILE: &str = "Microsoft.Registry.OpenContainerInitaitive.settings.json";
pub const POLICY_FILE: &str = "Microsoft.Registry.OpenContainerInitaitive.policy.json";

const DEFAULT_REGISTRY_NAME: &str = "Microsoft";
const DEFAULT_REGISTRY_LOCATION: &str = "orasdscartifacts.azurecr.io";
pub const DEFAULT_RETRIES: u32 = 5;
pub const MAX_RETRIES: u32 = 10;
pub const DEFAULT_DISCOVER_RETRY_TIMEOUT_SECONDS: u32 = 300;
const MAX_DISCOVER_RETRY_TIMEOUT_SECONDS: u32 = 300;
const DISCOVER_RETRY_TIMEOUT_PROPERTY: &str = "discoverTotalRetryTimeoutSeconds";

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum Scope {
    #[default]
    CurrentUser,
    AllUsers,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Authentication {
    pub secret_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secret_vault: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Registry {
    pub location: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub authentication: Option<Authentication>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(max = 10))]
    pub retries: Option<u32>,
}

impl Registry {
    /// Returns the number of HTTP 429 retries for this registry, applying the default when unset.
    #[must_use]
    pub fn retries(&self) -> u32 {
        self.retries.unwrap_or(DEFAULT_RETRIES)
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Settings {
    pub registries: BTreeMap<String, Registry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub discover_total_retry_timeout_seconds: Option<u32>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RegistryList {
    #[serde(rename = "_name", skip_serializing_if = "Option::is_none")]
    #[schemars(extend("readOnly" = true))]
    pub name: Option<String>,
    #[serde(default)]
    pub scope: Scope,
    #[serde(default)]
    pub policy: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub registries: Option<BTreeMap<String, Registry>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(max = MAX_DISCOVER_RETRY_TIMEOUT_SECONDS))]
    pub discover_total_retry_timeout_seconds: Option<u32>,
}

fn validate_discover_retry_timeout(seconds: Option<u32>) -> Result<(), String> {
    if seconds.is_some_and(|seconds| seconds > MAX_DISCOVER_RETRY_TIMEOUT_SECONDS) {
        return Err(t!("settings.discoverRetryTimeout", max = MAX_DISCOVER_RETRY_TIMEOUT_SECONDS).to_string());
    }
    Ok(())
}

impl Settings {
    pub fn discover_retry_timeout_seconds(&self) -> u32 {
        self.discover_total_retry_timeout_seconds.unwrap_or(DEFAULT_DISCOVER_RETRY_TIMEOUT_SECONDS)
    }

    fn validate(&self) -> Result<(), String> {
        validate_discover_retry_timeout(self.discover_total_retry_timeout_seconds)?;
        for (name, registry) in &self.registries {
            if name.eq_ignore_ascii_case("local") {
                return Err(t!("settings.reservedName", name = name).to_string());
            }
            if name.trim().is_empty()
                || registry.authentication.as_ref().is_some_and(|auth| {
                    auth.secret_name.trim().is_empty()
                        || auth
                            .secret_vault
                            .as_ref()
                            .is_some_and(|vault| vault.trim().is_empty())
                })
            {
                return Err(t!("settings.invalid").to_string());
            }
            if registry.retries.is_some_and(|retries| retries > MAX_RETRIES) {
                return Err(t!("settings.retries", name = name, max = MAX_RETRIES).to_string());
            }
            crate::oci::registry_url(&registry.location)?;
        }
        Ok(())
    }
}

pub fn settings_path(scope: Scope, policy: bool) -> Result<PathBuf, String> {
    if policy && scope != Scope::AllUsers {
        return Err(t!("settings.scope").to_string());
    }
    let root = match scope {
        Scope::CurrentUser => {
            #[cfg(windows)]
            {
                environment_path("LOCALAPPDATA")?.join("dsc")
            }
            #[cfg(not(windows))]
            {
                environment_path("HOME")?.join(".dsc")
            }
        }
        Scope::AllUsers => {
            #[cfg(windows)]
            {
                environment_path("ProgramData")?.join("dsc")
            }
            #[cfg(target_os = "macos")]
            {
                PathBuf::from("/Library/Application Support/dsc")
            }
            #[cfg(not(any(windows, target_os = "macos")))]
            {
                PathBuf::from("/etc/dsc")
            }
        }
    };
    Ok(root.join(if policy { POLICY_FILE } else { SETTINGS_FILE }))
}

fn environment_path(name: &str) -> Result<PathBuf, String> {
    std::env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| t!("settings.missingPath", name = name).to_string())
}

#[cfg(test)]
fn read(path: &Path) -> Result<Settings, String> {
    read_scoped(path, Scope::CurrentUser)
}

fn read_scoped(path: &Path, scope: Scope) -> Result<Settings, String> {
    let file = match fs::File::open(path) {
        Ok(file) => Some(file),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            None
        }
        Err(error) => {
            return Err(t!("settings.path", path = path.display(), error = error).to_string());
        }
    };
    read_opened_settings(path, file, scope)
}

fn read_opened_settings(path: &Path, file: Option<fs::File>, scope: Scope) -> Result<Settings, String> {
    let Some(file) = file else {
        return Ok(Settings {
            registries: if scope == Scope::CurrentUser {
                BTreeMap::from([(DEFAULT_REGISTRY_NAME.to_string(), Registry {
                    location: DEFAULT_REGISTRY_LOCATION.to_string(),
                    authentication: None,
                    retries: None,
                })])
            } else {
                BTreeMap::new()
            },
            discover_total_retry_timeout_seconds: None,
        });
    };
    if scope == Scope::AllUsers {
        validate_machine_source(path)?;
        if !has_admin_file_permissions(&file) {
            return Err(t!("settings.insecurePath", path = path.display()).to_string());
        }
    }
    let settings: Settings = serde_json::from_reader(file).map_err(|error| {
        t!("settings.invalidFile", path = path.display(), error = error).to_string()
    })?;
    settings.validate().map_err(|error| {
        t!("settings.invalidFile", path = path.display(), error = error).to_string()
    })?;
    Ok(settings)
}

pub fn merge(paths: &[(PathBuf, Scope)]) -> Result<Settings, String> {
    let mut effective = Settings::default();
    for (path, scope) in paths {
        let settings = read_scoped(path, *scope)?;
        effective.registries.extend(settings.registries);
        if settings.discover_total_retry_timeout_seconds.is_some() {
            effective.discover_total_retry_timeout_seconds = settings.discover_total_retry_timeout_seconds;
        }
    }
    Ok(effective)
}

pub fn effective() -> Result<Settings, String> {
    let machine = settings_path(Scope::AllUsers, false)?;
    let policy = settings_path(Scope::AllUsers, true)?;
    merge(&[
        (machine, Scope::AllUsers),
        (settings_path(Scope::CurrentUser, false)?, Scope::CurrentUser),
        (policy, Scope::AllUsers),
    ])
}

/// Validate resource input shared by the command-line and JSON-RPC operations.
///
/// # Errors
///
/// Returns an error when registries are invalid, policy targets a non-`allUsers` scope, or `set` omits registries.
pub fn validate_input(input: &RegistryList, set: bool) -> Result<(), String> {
    if let Some(registries) = &input.registries {
        Settings {
            registries: registries.clone(),
            discover_total_retry_timeout_seconds: input.discover_total_retry_timeout_seconds,
        }.validate()?;
    } else {
        validate_discover_retry_timeout(input.discover_total_retry_timeout_seconds)?;
    }
    if input.policy && input.scope != Scope::AllUsers {
        return Err(t!("settings.scope").to_string());
    }
    if set && input.registries.is_none() {
        return Err(t!("settings.required").to_string());
    }
    Ok(())
}

pub fn get(input: &RegistryList) -> Result<RegistryList, String> {
    let path = settings_path(input.scope, input.policy)?;
    let settings = read_scoped(&path, input.scope)?;
    Ok(RegistryList {
        name: None,
        registries: Some(settings.registries),
        discover_total_retry_timeout_seconds: settings.discover_total_retry_timeout_seconds,
        ..input.clone()
    })
}

fn validate_set_input(input: &RegistryList) -> Result<(PathBuf, Settings), String> {
    let path = settings_path(input.scope, input.policy)?;
    let settings = Settings {
        registries: input
            .registries
            .clone()
            .ok_or_else(|| t!("settings.required").to_string())?,
        discover_total_retry_timeout_seconds: input.discover_total_retry_timeout_seconds,
    };
    settings.validate()?;
    if input.scope == Scope::AllUsers && get_security_context() != SecurityContext::Admin {
        return Err(t!("settings.elevated").to_string());
    }
    if input.scope == Scope::AllUsers {
        validate_machine_source(&path)?;
    }
    Ok((path, settings))
}

pub fn set(input: &RegistryList) -> Result<(RegistryList, Vec<String>), String> {
    let (path, settings) = validate_set_input(input)?;
    let (current, differences) = test(input)?;
    if differences.is_empty() {
        return Ok((current, differences));
    }
    write(&path, &settings, input.scope)?;
    Ok((get(input)?, differences))
}

pub fn test(input: &RegistryList) -> Result<(RegistryList, Vec<String>), String> {
    let state = get(input)?;
    let mut differences = Vec::new();
    if input
        .registries
        .as_ref()
        .is_some_and(|desired| state.registries.as_ref() != Some(desired))
    {
        differences.push("registries".to_string());
    }
    if (input.registries.is_some() || input.discover_total_retry_timeout_seconds.is_some())
        && input.discover_total_retry_timeout_seconds != state.discover_total_retry_timeout_seconds
    {
        differences.push(DISCOVER_RETRY_TIMEOUT_PROPERTY.to_string());
    }
    Ok((state, differences))
}

pub fn preview(input: &RegistryList) -> Result<(RegistryList, Vec<String>), String> {
    let (_, settings) = validate_set_input(input)?;
    let (state, differences) = test(input)?;
    Ok((RegistryList {
        registries: Some(settings.registries),
        discover_total_retry_timeout_seconds: settings.discover_total_retry_timeout_seconds,
        ..state
    }, differences))
}

fn validate_machine_source(path: &Path) -> Result<(), String> {
    let mut resolved = None;
    for ancestor in path.ancestors() {
        match fs::canonicalize(ancestor) {
            Ok(canonical) => {
                let suffix = path.strip_prefix(ancestor).expect("ancestor is a prefix");
                resolved = Some(if suffix.as_os_str().is_empty() { canonical } else { canonical.join(suffix) });
                break;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {},
            Err(error) => return Err(t!("settings.path", path = ancestor.display(), error = error).to_string()),
        }
    }
    let resolved = resolved.ok_or_else(|| t!("settings.insecurePath", path = path.display()).to_string())?;
    for source in [path, resolved.as_path()] {
    for (index, ancestor) in source.ancestors().enumerate() {
        match fs::metadata(ancestor) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(t!("settings.path", path = ancestor.display(), error = error).to_string()),
            Ok(_) => {},
        }
        if !has_admin_permissions(ancestor, index > 1) {
            return Err(t!("settings.insecurePath", path = ancestor.display()).to_string());
        }
    }
    }
    Ok(())
}

fn create_settings_directory(path: &Path, scope: Scope) -> std::io::Result<()> {
    if scope == Scope::AllUsers {
        match dsc_lib_security_context::create_admin_directory(path) {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists && path.is_dir() => {
                return if has_admin_permissions(path, false) { Ok(()) }
                    else { Err(std::io::ErrorKind::PermissionDenied.into()) };
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let parent = path.parent().ok_or(error)?;
                create_settings_directory(parent, scope)?;
                return create_settings_directory(path, scope);
            }
            Err(error) => return Err(error),
        }
    }
    fs::create_dir_all(path)
}

fn write(path: &Path, settings: &Settings, scope: Scope) -> Result<(), String> {
    let write_file = || -> Result<(), Box<dyn std::error::Error>> {
        let parent = path
            .parent()
            .ok_or_else(|| std::io::Error::other(t!("settings.invalid").to_string()))?;
        create_settings_directory(parent, scope)?;
        let mut file = tempfile::NamedTempFile::new_in(parent)?;
        serde_json::to_writer_pretty(&mut file, settings)?;
        file.write_all(b"\n")?;
        if scope == Scope::AllUsers {
            protect_admin_path(file.path(), false)?;
        } else {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                file.as_file().set_permissions(fs::Permissions::from_mode(0o600))?;
            }
        }
        file.as_file().sync_all()?;
        file.persist(path)?;
        Ok(())
    };
    write_file()
        .map_err(|error| t!("settings.path", path = path.display(), error = error).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn settings(value: serde_json::Value) -> Settings {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn policy_wins_and_distinct_registries_survive() {
        let dir = tempfile::tempdir().unwrap();
        let paths: Vec<_> = ["machine", "user", "policy"]
            .iter()
            .map(|name| dir.path().join(name))
            .collect();
        for (path, value) in paths.iter().zip([
            json!({"registries":{"shared":{"location":"machine.example"},"machine":{"location":"machine.example"}}}),
            json!({"registries":{"shared":{"location":"user.example"},"user":{"location":"user.example"}}}),
            json!({"registries":{"shared":{"location":"policy.example"},"policy":{"location":"policy.example"}}}),
        ]) {
            write(path, &settings(value), Scope::CurrentUser).unwrap();
        }
        let sources: Vec<_> = paths.iter().cloned().map(|path| (path, Scope::CurrentUser)).collect();
        let result = merge(&sources).unwrap().registries;
        assert_eq!(result.len(), 4);
        assert_eq!(result["shared"].location, "policy.example");
        fs::remove_file(&paths[2]).unwrap();
        assert_eq!(merge(&sources).unwrap().registries["shared"].location, "user.example");
    }

    #[test]
    fn retries_are_per_registry_and_compared_by_test() {
        let value = json!({"registries":{
            "throttled":{"location":"example.com","retries":0},
            "default":{"location":"other.example"}
        }});
        let parsed = settings(value.clone());
        assert_eq!(parsed.registries["throttled"].retries(), 0);
        assert_eq!(parsed.registries["default"].retries(), DEFAULT_RETRIES);
        assert_eq!(serde_json::to_value(&parsed).unwrap(), value);
        assert_ne!(parsed.registries["default"], Registry { retries: Some(DEFAULT_RETRIES), ..parsed.registries["default"].clone() });
        assert!(serde_json::from_value::<Settings>(json!({"registries":{"a":{"location":"example.com","retries":-1}}})).is_err());
        assert!(serde_json::from_value::<Settings>(json!({"registries":{},"retries":1})).is_err());
        assert!(settings(json!({"registries":{"a":{"location":"example.com","retries":MAX_RETRIES}}})).validate().is_ok());
        assert!(settings(json!({"registries":{"a":{"location":"example.com","retries":MAX_RETRIES + 1}}})).validate().is_err());
        let schema = serde_json::to_value(schemars::schema_for!(RegistryList)).unwrap();
        assert_eq!(schema["$defs"]["Registry"]["properties"]["retries"]["maximum"], MAX_RETRIES);
    }

    #[test]
    fn discover_retry_timeout_inherits_and_explicit_zero_overrides() {
        let dir = tempfile::tempdir().unwrap();
        let sources: Vec<_> = ["machine", "user", "policy"].into_iter()
            .map(|name| (dir.path().join(name), Scope::CurrentUser))
            .collect();
        let write_budget = |index: usize, budget| {
            let (path, scope) = &sources[index];
            write(path, &Settings {
                discover_total_retry_timeout_seconds: budget,
                ..Settings::default()
            }, *scope).unwrap();
        };
        write_budget(0, Some(60));
        write_budget(1, None);
        write_budget(2, None);
        assert_eq!(merge(&sources).unwrap().discover_retry_timeout_seconds(), 60);
        write_budget(1, Some(45));
        assert_eq!(merge(&sources).unwrap().discover_retry_timeout_seconds(), 45);
        write_budget(2, Some(0));
        assert_eq!(merge(&sources).unwrap().discover_retry_timeout_seconds(), 0);
    }

    #[test]
    fn discover_retry_timeout_is_validated_for_test_and_persisted_settings() {
        for (seconds, valid) in [(0, true), (300, true), (301, false)] {
            let input: RegistryList = serde_json::from_value(json!({(DISCOVER_RETRY_TIMEOUT_PROPERTY): seconds})).unwrap();
            assert_eq!(validate_input(&input, false).is_ok(), valid);
            let value = json!({"registries":{}, (DISCOVER_RETRY_TIMEOUT_PROPERTY): seconds});
            assert_eq!(settings(value.clone()).validate().is_ok(), valid);
            assert_eq!(serde_json::to_value(settings(value.clone())).unwrap(), value);
        }
        let schema = serde_json::to_value(schemars::schema_for!(RegistryList)).unwrap();
        let field = &schema["properties"][DISCOVER_RETRY_TIMEOUT_PROPERTY];
        assert_eq!(field["minimum"], 0);
        assert_eq!(field["maximum"], 300);
    }

    #[test]
    fn validates_registry_shape_and_references() {
        for value in [
            json!({"registries":{"":{"location":"example.com"}}}),
            json!({"registries":{"local":{"location":"example.com"}}}),
            json!({"registries":{"a":{"location":"example.com","authentication":{"secretName":""}}}}),
            json!({"registries":{"a":{"location":"https://user:password@example.com"}}}),
        ] {
            assert!(settings(value).validate().is_err());
        }
        assert!(
            serde_json::from_value::<Settings>(json!({"registries":{"a":{
                "location":"example.com","authentication":{}
            }}}))
            .is_err()
        );
    }

    #[test]
    fn registry_map_schema_and_round_trip() {
        let value = json!({"registries":{
            "public":{"location":"example.com"},
            "private":{"location":"private.example","authentication":{"secretName":"access"}}
        }});
        let input: RegistryList = serde_json::from_value(value.clone()).unwrap();
        let registries = input.registries.unwrap();
        assert_eq!(registries.len(), 2);
        assert_eq!(registries["public"].location, "example.com");
        assert_eq!(serde_json::to_value(Settings { registries, ..Settings::default() }).unwrap(), value);
        let schema = serde_json::to_value(schemars::schema_for!(RegistryList)).unwrap();
        assert_eq!(schema["properties"]["registries"]["type"], json!(["object", "null"]));
        assert_eq!(schema["properties"]["registries"]["additionalProperties"]["$ref"], "#/$defs/Registry");
        assert!(serde_json::from_value::<RegistryList>(json!({"registries":[]})).is_err());
        assert!(serde_json::from_value::<Settings>(json!({"registries":[]})).is_err());
    }

    #[test]
    #[cfg(unix)]
    fn non_admin_preview_enforces_set_privileges() {
        if get_security_context() == SecurityContext::Admin { return; }
        for policy in [false, true] {
            let input = RegistryList {
                scope: Scope::AllUsers, policy, registries: Some(BTreeMap::new()), ..RegistryList::default()
            };
            let expected = t!("settings.elevated").to_string();
            assert_eq!(preview(&input).unwrap_err(), expected);
            assert_eq!(set(&input).unwrap_err(), expected);
        }
    }

    #[test]
    #[cfg(unix)]
    fn machine_settings_remain_readable_but_not_writable_by_other_users() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        for (scope, expected) in [(Scope::CurrentUser, 0o600), (Scope::AllUsers, 0o644)] {
            let path = dir.path().join(format!("{scope:?}")).join(SETTINGS_FILE);
            write(&path, &Settings::default(), scope).unwrap();
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                expected
            );
        }
    }

    #[test]
    #[cfg(unix)]
    fn machine_settings_directories_are_traversable_under_restrictive_umask() {
        use std::os::unix::fs::PermissionsExt;
        const CHILD: &str = "DSC_TEST_MACHINE_DIRECTORY_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let status = std::process::Command::new("sh")
                .args(["-c", "umask 077; exec \"$@\"", "sh"])
                .arg(std::env::current_exe().unwrap())
                .args(["--exact", "settings::tests::machine_settings_directories_are_traversable_under_restrictive_umask", "--nocapture"])
                .env(CHILD, "1")
                .status().unwrap();
            assert!(status.success());
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let parent = dir.path().join("new").join("dsc");
        let path = parent.join(SETTINGS_FILE);
        write(&path, &Settings::default(), Scope::AllUsers).unwrap();
        for created in [parent.clone(), parent.parent().unwrap().to_path_buf()] {
            assert_eq!(fs::metadata(created).unwrap().permissions().mode() & 0o777, 0o755);
        }
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o644);
        assert_eq!(fs::metadata(dir.path()).unwrap().permissions().mode() & 0o777, 0o700);
        fs::set_permissions(&parent, fs::Permissions::from_mode(0o700)).unwrap();
        let result = write(&path, &Settings::default(), Scope::AllUsers);
        if get_security_context() == SecurityContext::Admin { result.unwrap(); }
        else { assert!(result.is_err()); }
        assert_eq!(fs::metadata(&parent).unwrap().permissions().mode() & 0o777, 0o700);
    }

    #[test]
    fn rejects_untrusted_machine_settings_before_reading_content() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(SETTINGS_FILE);
        fs::write(&path, "{invalid-machine-settings").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o666)).unwrap();
        }
        assert!(read_scoped(&path, Scope::AllUsers).unwrap_err().contains("must be owned and writable only"));
        assert!(!has_admin_file_permissions(&fs::File::open(&path).unwrap()));
        fs::remove_file(&path).unwrap();
        assert!(read_scoped(&path, Scope::AllUsers).unwrap().registries.is_empty());
    }

    #[test]
    fn absent_machine_snapshot_does_not_reopen_a_later_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(SETTINGS_FILE);
        let absent = match fs::File::open(&path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            result => panic!("expected missing settings, got {result:?}"),
        };
        fs::write(&path, "{invalid-late-settings").unwrap();
        assert!(read_opened_settings(&path, absent, Scope::AllUsers).unwrap().registries.is_empty());
        assert!(read_scoped(&path, Scope::AllUsers).is_err());
    }

    #[test]
    fn parses_the_opened_file_instead_of_a_replacement() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(SETTINGS_FILE);
        write(&path, &settings(json!({"registries":{"original":{"location":"example.com"}}})), Scope::CurrentUser).unwrap();
        let opened = fs::File::open(&path).unwrap();
        fs::rename(&path, dir.path().join("original.json")).unwrap();
        fs::write(&path, "{invalid-replacement").unwrap();
        let snapshot = read_opened_settings(&path, Some(opened), Scope::CurrentUser).unwrap();
        assert_eq!(snapshot.registries["original"].location, "example.com");
        assert!(read(&path).is_err());
    }

    #[test]
    #[cfg(windows)]
    fn new_machine_paths_have_protected_administrator_permissions() {
        if get_security_context() != SecurityContext::Admin { return; }
        let dir = tempfile::tempdir().unwrap();
        let parent = dir.path().join("machine");
        let path = parent.join(SETTINGS_FILE);
        write(&path, &Settings::default(), Scope::AllUsers).unwrap();
        assert!(has_admin_permissions(&parent, false));
        assert!(has_admin_permissions(&path, false));
        assert!(has_admin_file_permissions(&fs::File::open(&path).unwrap()));
        write(&path, &Settings::default(), Scope::AllUsers).unwrap();
        assert!(has_admin_permissions(&path, false));
    }

    #[test]
    #[cfg(unix)]
    fn trusted_machine_sources_reject_replaceable_symlink_targets() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        if get_security_context() != SecurityContext::Admin { return; }
        let trusted = tempfile::tempdir().unwrap();
        let target = tempfile::tempdir().unwrap();
        let file = target.path().join(SETTINGS_FILE);
        write(&file, &Settings::default(), Scope::CurrentUser).unwrap();
        assert!(validate_machine_source(&file).is_ok());
        let link = trusted.path().join(SETTINGS_FILE);
        symlink(&file, &link).unwrap();
        assert!(validate_machine_source(&link).is_ok());
        fs::set_permissions(target.path(), fs::Permissions::from_mode(0o777)).unwrap();
        assert!(validate_machine_source(&link).is_err());
    }
    #[test]
    fn file_replacement_empty_and_malformed_settings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(SETTINGS_FILE);
        let defaults = read(&path).unwrap().registries;
        assert_eq!(defaults.len(), 1);
        assert_eq!(defaults[DEFAULT_REGISTRY_NAME].location, DEFAULT_REGISTRY_LOCATION);
        assert!(defaults[DEFAULT_REGISTRY_NAME].authentication.is_none());
        assert!(!path.exists());
        write(
            &path,
            &settings(json!({"registries":{"a":{"location":"example.com"}}})),
            Scope::CurrentUser,
        )
        .unwrap();
        write(&path, &Settings::default(), Scope::CurrentUser).unwrap();
        assert!(read(&path).unwrap().registries.is_empty());
        fs::write(&path, "{").unwrap();
        assert!(read(&path).is_err());
        assert!(settings_path(Scope::CurrentUser, true).is_err());
    }

    #[test]
    fn extensions_use_defaults_without_persisted_settings_and_honor_overrides() {
        let dir = tempfile::tempdir().unwrap();
        let paths = [
            (dir.path().join("machine"), Scope::AllUsers),
            (dir.path().join("user"), Scope::CurrentUser),
            (dir.path().join("policy"), Scope::AllUsers),
        ];
        let defaults = merge(&paths).unwrap();
        assert_eq!(defaults.discover_retry_timeout_seconds(), 300);
        let defaults = defaults.registries;
        assert_eq!(defaults.len(), 1);
        assert_eq!(defaults[DEFAULT_REGISTRY_NAME].location, DEFAULT_REGISTRY_LOCATION);
        assert!(paths.iter().all(|(path, _)| !path.exists()));

        let user = &paths[1].0;
        write(user, &settings(json!({"registries":{(DEFAULT_REGISTRY_NAME):{"location":"override.example"}}})),
            Scope::CurrentUser).unwrap();
        assert_eq!(merge(&paths).unwrap().registries[DEFAULT_REGISTRY_NAME].location, "override.example");
        write(user, &Settings::default(), Scope::CurrentUser).unwrap();
        assert!(merge(&paths).unwrap().registries.is_empty());
        fs::remove_file(user).unwrap();
        assert_eq!(merge(&paths).unwrap().registries[DEFAULT_REGISTRY_NAME], defaults[DEFAULT_REGISTRY_NAME]);
    }
}

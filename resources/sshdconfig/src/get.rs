// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

#[cfg(windows)]
use {
    dsc_lib_registry::{config::{Registry, RegistryValueData}, RegistryHelper},
    crate::args::DefaultShell,
    crate::metadata::windows::{DEFAULT_SHELL, DEFAULT_SHELL_CMD_OPTION, DEFAULT_SHELL_ESCAPE_ARGS, REGISTRY_PATH},
};

use rust_i18n::t;
use serde_json::{Map, Value};
use tracing::{debug, trace, warn};

use crate::args::Setting;
use crate::canonical_properties::CanonicalProperty;
use crate::error::SshdConfigError;
use crate::inputs::{CommandInfo, SSHD_CONFIG_FILEPATH};
use crate::parser::parse_text_to_map;
use crate::repeat_keyword::SUBSYSTEM_KEYWORD;
use crate::util::{
    build_command_info,
    extract_sshd_defaults,
    invoke_sshd_config_validation,
    read_sshd_config
};

/// Invoke the get command.
///
/// # Errors
///
/// This function will return an error if the desired settings cannot be retrieved.
pub fn invoke_get(input: Option<&String>, setting: &Setting) -> Result<Map<String, Value>, SshdConfigError> {
    debug!("{} {:?}", t!("get.debugSetting").to_string(), setting);
    trace!("{} {:?}", t!("get.traceInput").to_string(), input);
    match *setting {
        Setting::SshdConfig => {
            let cmd_info = build_command_info(input, true)?;
            get_sshd_settings(&cmd_info, true)
        },
        Setting::WindowsGlobal => get_default_shell(),
        _ => {
            Err(SshdConfigError::InvalidInput(t!("get.invalidSetting", setting = format!("{:?}", setting)).to_string()))
        }
    }
}

#[cfg(windows)]
fn get_default_shell() -> Result<Map<String, Value>, SshdConfigError> {
    let registry_helper = RegistryHelper::new(REGISTRY_PATH, Some(DEFAULT_SHELL.to_string()), None)?;
    let default_shell: Registry = registry_helper.get()?;
    let mut shell = None;
    // default_shell is a single string consisting of the shell exe path
    if let Some(value) = default_shell.value_data {
        match value {
            RegistryValueData::String(s) => {
                shell = Some(s);
            }
            _ => return Err(SshdConfigError::InvalidInput(t!("get.defaultShellMustBeString").to_string())),
        }
    }

    let registry_helper = RegistryHelper::new(REGISTRY_PATH, Some(DEFAULT_SHELL_CMD_OPTION.to_string()), None)?;
    let option: Registry = registry_helper.get()?;
    let mut cmd_option = None;
    if let Some(value) = option.value_data {
        match value {
            RegistryValueData::String(s) => cmd_option = Some(s),
            _ => return Err(SshdConfigError::InvalidInput(t!("get.defaultShellCmdOptionMustBeString").to_string())),
        }
    }

    let registry_helper = RegistryHelper::new(REGISTRY_PATH, Some(DEFAULT_SHELL_ESCAPE_ARGS.to_string()), None)?;
    let escape_args: Registry = registry_helper.get()?;
    let mut escape_arguments = None;
    if let Some(value) = escape_args.value_data {
        if let RegistryValueData::DWord(b) = value {
            if b == 0 || b == 1 {
                escape_arguments = if b == 1 { Some(true) } else { Some(false) };
            } else {
                return Err(SshdConfigError::InvalidInput(t!("get.defaultShellEscapeArgsMustBe0Or1", input = b).to_string()));
            }
        } else {
            return Err(SshdConfigError::InvalidInput(t!("get.defaultShellEscapeArgsMustBeDWord").to_string()));
        }
    }

    let result = DefaultShell {
        shell,
        cmd_option,
        escape_arguments
    };

    match serde_json::to_value(result)? {
        Value::Object(map) => Ok(map),
        _ => Ok(Map::new()),
    }
}

#[cfg(not(windows))]
fn get_default_shell() -> Result<Map<String, Value>, SshdConfigError> {
    Err(SshdConfigError::InvalidInput(t!("get.windowsOnly").to_string()))
}

/// Retrieve sshd settings.
///
/// # Arguments
///
/// * `cmd_info` - `CommandInfo` struct containing optional filters, filepath, and includeDefaults flag.
///
/// # Errors
///
/// This function will return an error if it cannot retrieve the sshd settings.
pub fn get_sshd_settings(cmd_info: &CommandInfo, is_get: bool) -> Result<Map<String, Value>, SshdConfigError> {
    let sshd_config_text = invoke_sshd_config_validation(cmd_info.sshd_args.clone())?;
    let mut result = parse_text_to_map(&sshd_config_text)?;
    let mut inherited_defaults: Vec<String> = Vec::new();

    // parse settings from sshd_config file
    let sshd_config_file = read_sshd_config(cmd_info.filepath.clone())?;
    let explicit_settings = parse_text_to_map(&sshd_config_file)?;

    // handle special cases for keywords
    if explicit_settings.contains_key("include") {
        warn!("{}", t!("get.includeWarning").to_string());
    }

    if explicit_settings.contains_key("match") {
        let Some(match_value) = explicit_settings.get("match") else {
            return Err(SshdConfigError::InvalidInput(t!("get.matchParsingError").to_string()));
        };
        result.insert("match".to_string(), match_value.clone());
    }

    // sshd -T strips the quotes that preserve values containing spaces (e.g. Windows group names
    // like "openssh users" or paths like "C:\Program Files\ssh\banner.txt") and normalizes their
    // casing. Prefer the value parsed directly from the config file, which retains the quoting and
    // the original casing, for any keyword whose explicit value contains whitespace.
    prefer_explicit_values_with_spaces(&mut result, &explicit_settings);

    if cmd_info.include_defaults {
        // get default from SSHD -T with empty config
        let mut defaults = extract_sshd_defaults()?;
        for key in explicit_settings.keys() {
            if defaults.contains_key(key) {
                defaults.remove(key);
            }
        }
        // Update inherited_defaults with any keys that are not explicitly set
        // check result for any keys that are in defaults
        for (key, value) in &result {
            if let Some(default) = defaults.get(key) && default == value {
                inherited_defaults.push(key.clone());
            }
        }
    } else {
        // only need to return keys that are explicitly set in the config file. sshd doesn't define
        // any subsystem by default, so the subsystems it reports are always explicitly set, either
        // in the config file or in a file it includes.
        result.retain(|key, _| key == SUBSYSTEM_KEYWORD || explicit_settings.contains_key(key));
    }

    if !cmd_info.input.is_empty() {
        // Filter result based on the keys provided in the input JSON.
        // If a provided key is not found in the result, its value is null.
        result.retain(|key, _| cmd_info.input.contains_key(key));
        inherited_defaults.retain(|key| cmd_info.input.contains_key(key));
        for key in cmd_info.input.keys() {
            result.entry(key.clone()).or_insert(Value::Null);
        }
    }

    if cmd_info.filepath.is_some() {
        result.insert(SSHD_CONFIG_FILEPATH.to_string(), serde_json::to_value(cmd_info.filepath.clone())?);
    }
    if cmd_info.include_defaults && is_get {
        result.insert(CanonicalProperty::InheritedDefaults.to_string(), serde_json::to_value(inherited_defaults)?);
    }
    Ok(result)
}

fn prefer_explicit_values_with_spaces(result: &mut Map<String, Value>, explicit_settings: &Map<String, Value>) {
    for (keyword, value) in explicit_settings {
        if !contains_whitespace(value) {
            continue;
        }
        if keyword == SUBSYSTEM_KEYWORD
            && let (Some(Value::Array(effective)), Value::Array(explicit)) = (result.get_mut(keyword), value) {
                restore_explicit_subsystem_casing(effective, explicit);
                continue;
            }
        result.insert(keyword.clone(), value.clone());
    }
}

/// Restore the casing that the config file uses for the values of the effective subsystems.
///
/// The effective subsystems can include entries from included files, so they can't be replaced with
/// the entries from the config file as a whole. When a subsystem is defined more than once, sshd
/// uses the first definition. An entry from the config file is therefore only used when it's the
/// same as the effective entry, ignoring the case of the value.
///
/// # Arguments
///
/// * `effective` - The subsystem entries reported by `sshd -T`.
/// * `explicit` - The subsystem entries parsed from the config file.
fn restore_explicit_subsystem_casing(effective: &mut [Value], explicit: &[Value]) {
    for entry in effective {
        let matching = explicit.iter().find(|candidate| {
            candidate["name"] == entry["name"]
                && matches!(
                    (candidate["value"].as_str(), entry["value"].as_str()),
                    (Some(candidate), Some(value)) if candidate.eq_ignore_ascii_case(value)
                )
        });
        if let Some(matching) = matching {
            *entry = matching.clone();
        }
    }
}

/// Whether the value, or any value nested within it, is a string containing whitespace.
fn contains_whitespace(value: &Value) -> bool {
    match value {
        Value::String(s) => s.contains(char::is_whitespace),
        Value::Array(items) => items.iter().any(contains_whitespace),
        Value::Object(map) => map.values().any(contains_whitespace),
        _ => false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn overrides_split_group_list_with_quoted_file_value() {
        // sshd -T stripped the quotes and split "openssh users" into two entries.
        let mut result = Map::new();
        result.insert("allowgroups".to_string(), json!(["administrators", "openssh", "users"]));

        // The raw config file parse preserved the quoted grouping.
        let mut explicit_settings = Map::new();
        explicit_settings.insert("allowgroups".to_string(), json!(["administrators", "openssh users"]));

        prefer_explicit_values_with_spaces(&mut result, &explicit_settings);

        assert_eq!(
            result.get("allowgroups").unwrap(),
            &json!(["administrators", "openssh users"])
        );
    }

    #[test]
    fn overrides_single_value_keyword_with_quoted_file_value() {
        let mut result = Map::new();
        result.insert("banner".to_string(), json!("c:\\program files\\ssh\\sample_banner.txt"));

        let mut explicit_settings = Map::new();
        explicit_settings.insert("banner".to_string(), json!("C:\\Program Files\\ssh\\sample_banner.txt"));

        prefer_explicit_values_with_spaces(&mut result, &explicit_settings);

        assert_eq!(
            result.get("banner").unwrap(),
            &json!("C:\\Program Files\\ssh\\sample_banner.txt")
        );
    }

    #[test]
    fn overrides_nested_value_with_spaces() {
        let mut result = Map::new();
        result.insert("subsystem".to_string(), json!([{"name": "sftp", "value": "c:/program files/openssh/sftp-server.exe"}]));

        let mut explicit_settings = Map::new();
        explicit_settings.insert("subsystem".to_string(), json!([{"name": "sftp", "value": "C:/Program Files/OpenSSH/sftp-server.exe"}]));

        prefer_explicit_values_with_spaces(&mut result, &explicit_settings);

        assert_eq!(
            result.get("subsystem").unwrap(),
            &json!([{"name": "sftp", "value": "C:/Program Files/OpenSSH/sftp-server.exe"}])
        );
    }

    #[test]
    fn keeps_included_subsystems_when_file_value_has_spaces() {
        // The first two entries are from an included file. The config file defines "shared" again,
        // but sshd uses the first definition.
        let mut result = Map::new();
        result.insert("subsystem".to_string(), json!([
            {"name": "included", "value": "/usr/bin/included -a"},
            {"name": "shared", "value": "/usr/bin/shared"},
            {"name": "powershell", "value": "c:/program files/powershell/7/pwsh.exe -sshs"}
        ]));

        let mut explicit_settings = Map::new();
        explicit_settings.insert("subsystem".to_string(), json!([
            {"name": "powershell", "value": "C:/Program Files/PowerShell/7/pwsh.exe -sshs"},
            {"name": "shared", "value": "/usr/bin/ignored -b"}
        ]));

        prefer_explicit_values_with_spaces(&mut result, &explicit_settings);

        assert_eq!(
            result.get("subsystem").unwrap(),
            &json!([
                {"name": "included", "value": "/usr/bin/included -a"},
                {"name": "shared", "value": "/usr/bin/shared"},
                {"name": "powershell", "value": "C:/Program Files/PowerShell/7/pwsh.exe -sshs"}
            ])
        );
    }

    #[test]
    fn leaves_keyword_absent_from_file_untouched() {
        // allowgroups is present in sshd -T output but not explicitly set in the config file.
        let mut result = Map::new();
        result.insert("allowgroups".to_string(), json!(["administrators", "openssh", "users"]));

        let explicit_settings = Map::new();

        prefer_explicit_values_with_spaces(&mut result, &explicit_settings);

        assert_eq!(
            result.get("allowgroups").unwrap(),
            &json!(["administrators", "openssh", "users"])
        );
    }

    #[test]
    fn leaves_value_without_spaces_untouched() {
        let mut result = Map::new();
        result.insert("port".to_string(), json!([22]));
        result.insert("allowgroups".to_string(), json!(["administrators"]));

        let mut explicit_settings = Map::new();
        explicit_settings.insert("port".to_string(), json!([2222]));
        explicit_settings.insert("allowgroups".to_string(), json!(["openssh"]));

        prefer_explicit_values_with_spaces(&mut result, &explicit_settings);

        assert_eq!(result.get("port").unwrap(), &json!([22]));
        assert_eq!(result.get("allowgroups").unwrap(), &json!(["administrators"]));
    }
}

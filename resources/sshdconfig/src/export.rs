// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use rust_i18n::t;
use serde_json::{Map, Value};
use std::path::Path;

use crate::args::Setting;
use crate::build_command_info;
use crate::canonical_properties::{CanonicalProperty, CanonicalProperties};
use crate::error::SshdConfigError;
use crate::get_sshd_settings;
use crate::inputs::SSHD_CONFIG_FILEPATH;
use crate::repeat_keyword::{find_name_value_entry_index, NameValueEntry};

/// The keyword that the `Subsystem` and `SubsystemList` resources export.
const SUBSYSTEM_KEYWORD: &str = "subsystem";

/// How the entries of a repeatable keyword are grouped into exported instances.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ExportShape {
    /// One instance per entry, in the shape of `Microsoft.OpenSSH.SSHD/Subsystem`.
    PerEntry,
    /// A single instance containing every entry, in the shape of
    /// `Microsoft.OpenSSH.SSHD/SubsystemList`.
    List,
}

/// Export the subsystem entries of `sshd_config` as resource instances.
///
/// The optional input is a filter instance in the shape of the resource. It can define
/// `sshd_config_filepath` to export from a file other than the default, and `subsystem` to limit
/// the exported entries. The `name` of a subsystem filter supports the asterisk (`*`) wildcard,
/// and the `value`, when defined, must match exactly.
///
/// # Arguments
///
/// * `input` - The optional filter instance as JSON.
/// * `setting` - The setting to export. `SshdConfigRepeat` returns one instance per subsystem
///   entry and `SshdConfigRepeatList` returns a single instance containing every entry.
///
/// # Returns
///
/// The exported instances, in the order the entries are defined in `sshd_config`.
///
/// # Errors
///
/// This function will return an error if the setting isn't a repeatable keyword setting, if the
/// filter is invalid, or if the sshd settings can't be retrieved.
pub fn invoke_export_instances(input: Option<&String>, setting: &Setting) -> Result<Vec<Map<String, Value>>, SshdConfigError> {
    let shape = match setting {
        Setting::SshdConfigRepeat => ExportShape::PerEntry,
        Setting::SshdConfigRepeatList => ExportShape::List,
        _ => return Err(SshdConfigError::InvalidInput(t!("export.invalidSetting", setting = format!("{setting:?}")).to_string())),
    };

    // DSC omits the argument when there's no filter, but tolerate an empty string too.
    let input = input.filter(|json| !json.trim().is_empty());
    let mut cmd_info = build_command_info(input, false)?;
    let filters = extract_subsystem_filters(&mut cmd_info.input)?;

    // Only retrieve the subsystem keyword from the explicit settings in the file.
    cmd_info.input = Map::new();
    cmd_info.input.insert(SUBSYSTEM_KEYWORD.to_string(), Value::Null);
    let settings = get_sshd_settings(&cmd_info, false)?;

    Ok(build_subsystem_instances(&settings, &filters, cmd_info.filepath.as_deref(), shape))
}

/// Extract the subsystem filters from the filter instance.
///
/// The `subsystem` property is an object for `Microsoft.OpenSSH.SSHD/Subsystem` and an array of
/// objects for `Microsoft.OpenSSH.SSHD/SubsystemList`. Both shapes are accepted. The canonical
/// `_exist` property is ignored because export only returns entries that exist.
///
/// # Arguments
///
/// * `input` - The filter properties that remain after extracting the command options.
///
/// # Returns
///
/// The subsystem filters. An empty list means that every entry is exported.
///
/// # Errors
///
/// This function will return an error if the filter defines a property that export doesn't
/// support or if a subsystem filter isn't an object with a non-empty `name`.
fn extract_subsystem_filters(input: &mut Map<String, Value>) -> Result<Vec<NameValueEntry>, SshdConfigError> {
    input.remove(CanonicalProperty::Exist.as_str());
    let subsystem = input.remove(SUBSYSTEM_KEYWORD);

    if let Some(property) = input.keys().next() {
        return Err(SshdConfigError::InvalidInput(t!("export.unsupportedFilterProperty", property = property).to_string()));
    }

    let candidates = match subsystem {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(items)) => items,
        Some(item) => vec![item],
    };

    let mut filters = Vec::with_capacity(candidates.len());
    for candidate in candidates {
        let filter: NameValueEntry = serde_json::from_value(candidate)
            .map_err(|e| SshdConfigError::InvalidInput(t!("export.invalidSubsystemFilter", error = e.to_string()).to_string()))?;
        if filter.name.is_empty() {
            return Err(SshdConfigError::InvalidInput(t!("export.subsystemFilterNameRequired").to_string()));
        }
        filters.push(filter);
    }

    Ok(filters)
}

/// Build the exported instances from the retrieved sshd settings.
///
/// # Arguments
///
/// * `settings` - The sshd settings, where `subsystem` is an array of name-value entries.
/// * `filters` - The subsystem filters. An entry is exported when it matches any filter, or when
///   there are no filters.
/// * `filepath` - The `sshd_config` file the user asked to export from, if any. It's added to
///   every instance so the exported instances refer to the same file.
/// * `shape` - How to group the entries into instances.
///
/// # Returns
///
/// One instance per matching entry for `ExportShape::PerEntry`, or exactly one instance for
/// `ExportShape::List`, even when no entry matches.
fn build_subsystem_instances(settings: &Map<String, Value>, filters: &[NameValueEntry], filepath: Option<&Path>, shape: ExportShape) -> Vec<Map<String, Value>> {
    let entries: Vec<Value> = match settings.get(SUBSYSTEM_KEYWORD) {
        Some(Value::Array(entries)) => entries.iter().filter(|entry| matches_any_filter(entry, filters)).cloned().collect(),
        _ => Vec::new(),
    };

    let new_instance = || {
        let mut instance = Map::new();
        if let Some(filepath) = filepath {
            instance.insert(SSHD_CONFIG_FILEPATH.to_string(), Value::String(filepath.to_string_lossy().into_owned()));
        }
        instance
    };

    match shape {
        ExportShape::PerEntry => entries.into_iter().map(|entry| {
            let mut instance = new_instance();
            instance.insert(SUBSYSTEM_KEYWORD.to_string(), entry);
            instance.insert(CanonicalProperty::Exist.to_string(), Value::Bool(true));
            instance
        }).collect(),
        ExportShape::List => {
            let mut instance = new_instance();
            instance.insert(SUBSYSTEM_KEYWORD.to_string(), Value::Array(entries));
            vec![instance]
        }
    }
}

/// Check whether a subsystem entry matches any of the filters.
///
/// # Arguments
///
/// * `entry` - The subsystem entry as an object with `name` and `value` properties.
/// * `filters` - The filters to match against. No filters matches every entry.
fn matches_any_filter(entry: &Value, filters: &[NameValueEntry]) -> bool {
    if filters.is_empty() {
        return true;
    }

    let Some(name) = entry.get("name").and_then(Value::as_str) else {
        return false;
    };
    let value = entry.get("value").and_then(Value::as_str);

    filters.iter().any(|filter| {
        matches_wildcard(&filter.name, name)
            && filter.value.as_deref().is_none_or(|expected| value == Some(expected))
    })
}

/// Match text against a pattern where the asterisk (`*`) matches any number of characters.
///
/// The comparison is case-sensitive, like the lookup of subsystem entries for get and set.
///
/// # Arguments
///
/// * `pattern` - The pattern, like `sftp`, `s*`, or `*shell*`.
/// * `text` - The text to match.
fn matches_wildcard(pattern: &str, text: &str) -> bool {
    let mut segments = pattern.split('*');
    // `split` always returns at least one segment, which must match the start of the text.
    let first = segments.next().unwrap_or_default();
    let Some(mut remaining) = text.strip_prefix(first) else {
        return false;
    };

    let Some(last) = segments.next_back() else {
        // The pattern doesn't contain a wildcard, so it must match the text exactly.
        return remaining.is_empty();
    };

    for segment in segments {
        match remaining.find(segment) {
            Some(index) => remaining = &remaining[index + segment.len()..],
            None => return false,
        }
    }

    remaining.ends_with(last)
}

pub fn invoke_export(input: Option<&String>, compare: bool) -> Result<Map<String, Value>, SshdConfigError> {
    let cmd_info = build_command_info(input, false)?;
    let mut result = get_sshd_settings(&cmd_info, false)?;

    // For sshd-config-repeat operations (single entry like subsystem)
    // Check if the requested entry exists in the actual state
    if compare && !cmd_info.input.is_empty() {
        let mut exist = false;

        for (keyword, input_value) in &cmd_info.input {
            if !CanonicalProperties::is_canonical(keyword)
                && let Some(actual_value) = result.get(keyword) {
                    if let Value::Array(entries) = actual_value {
                        // As more keywords are supported, different structured formats may be needed.
                        if let Ok(entry) = serde_json::from_value::<NameValueEntry>(input_value.clone()) {
                            let match_value = entry.value.as_deref();
                            if find_name_value_entry_index(entries, &entry.name, match_value).is_some() {
                                exist = true;
                            }
                        }
                    } else {
                        // Direct value comparison for non-array keywords
                        if actual_value == input_value {
                            exist = true;
                        }
                    }
                }
            // The only result should be the input to match the expected output for DSC
            result.insert(keyword.clone(), input_value.clone());
        }
        result.insert(CanonicalProperty::Exist.to_string(), Value::Bool(exist));
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::PathBuf;

    fn settings() -> Map<String, Value> {
        json!({
            "subsystem": [
                {"name": "sftp", "value": "sftp-server.exe"},
                {"name": "powershell", "value": "c:/progra~1/powershell/7/pwsh.exe -sshs -NoLogo"},
                {"name": "shell2", "value": "/usr/bin/shell2"}
            ]
        }).as_object().unwrap().clone()
    }

    fn filters(value: Value) -> Vec<NameValueEntry> {
        let mut input = json!({"subsystem": value}).as_object().unwrap().clone();
        extract_subsystem_filters(&mut input).unwrap()
    }

    #[test]
    fn wildcard_matches_expected_names() {
        assert!(matches_wildcard("sftp", "sftp"));
        assert!(matches_wildcard("*", "sftp"));
        assert!(matches_wildcard("*", ""));
        assert!(matches_wildcard("s*", "sftp"));
        assert!(matches_wildcard("*tp", "sftp"));
        assert!(matches_wildcard("*shell*", "powershell"));
        assert!(matches_wildcard("p*r*l", "powershell"));
        assert!(matches_wildcard("s**p", "sftp"));
        assert!(!matches_wildcard("sftp", "sftp2"));
        assert!(!matches_wildcard("SFTP", "sftp"));
        assert!(!matches_wildcard("s*x", "sftp"));
        assert!(!matches_wildcard("a*a", "a"));
        assert!(!matches_wildcard("", "sftp"));
    }

    #[test]
    fn per_entry_export_returns_one_instance_per_subsystem() {
        let instances = build_subsystem_instances(&settings(), &[], None, ExportShape::PerEntry);
        assert_eq!(instances.len(), 3);
        assert_eq!(Value::Object(instances[0].clone()), json!({
            "subsystem": {"name": "sftp", "value": "sftp-server.exe"},
            "_exist": true
        }));
        assert_eq!(instances[1]["subsystem"]["name"], json!("powershell"));
        assert_eq!(instances[2]["subsystem"]["name"], json!("shell2"));
    }

    #[test]
    fn list_export_returns_single_instance_with_every_subsystem() {
        let instances = build_subsystem_instances(&settings(), &[], None, ExportShape::List);
        assert_eq!(instances.len(), 1);
        assert_eq!(Value::Object(instances[0].clone()), Value::Object(settings()));
    }

    #[test]
    fn export_adds_requested_filepath_to_every_instance() {
        let filepath = PathBuf::from("/tmp/sshd_config");
        let per_entry = build_subsystem_instances(&settings(), &[], Some(&filepath), ExportShape::PerEntry);
        assert!(per_entry.iter().all(|instance| instance[SSHD_CONFIG_FILEPATH] == json!("/tmp/sshd_config")));
        let list = build_subsystem_instances(&settings(), &[], Some(&filepath), ExportShape::List);
        assert_eq!(list[0][SSHD_CONFIG_FILEPATH], json!("/tmp/sshd_config"));
    }

    #[test]
    fn export_without_subsystems_returns_no_entries() {
        for settings in [Map::new(), json!({"subsystem": null}).as_object().unwrap().clone()] {
            assert!(build_subsystem_instances(&settings, &[], None, ExportShape::PerEntry).is_empty());
            let list = build_subsystem_instances(&settings, &[], None, ExportShape::List);
            assert_eq!(Value::Object(list[0].clone()), json!({"subsystem": []}));
        }
    }

    #[test]
    fn single_filter_limits_exported_entries() {
        let by_wildcard = build_subsystem_instances(&settings(), &filters(json!({"name": "*shell*"})), None, ExportShape::PerEntry);
        assert_eq!(by_wildcard.len(), 2);
        assert_eq!(by_wildcard[0]["subsystem"]["name"], json!("powershell"));
        assert_eq!(by_wildcard[1]["subsystem"]["name"], json!("shell2"));

        let by_value = build_subsystem_instances(&settings(), &filters(json!({"name": "s*", "value": "sftp-server.exe"})), None, ExportShape::PerEntry);
        assert_eq!(by_value.len(), 1);
        assert_eq!(by_value[0]["subsystem"]["name"], json!("sftp"));

        let no_match = build_subsystem_instances(&settings(), &filters(json!({"name": "sftp", "value": "other"})), None, ExportShape::PerEntry);
        assert!(no_match.is_empty());
    }

    #[test]
    fn list_filter_matches_any_entry() {
        let filters = filters(json!([{"name": "sftp"}, {"name": "shell*"}]));
        let instances = build_subsystem_instances(&settings(), &filters, None, ExportShape::List);
        assert_eq!(instances.len(), 1);
        assert_eq!(instances[0]["subsystem"], json!([
            {"name": "sftp", "value": "sftp-server.exe"},
            {"name": "shell2", "value": "/usr/bin/shell2"}
        ]));
    }

    #[test]
    fn filter_extraction_ignores_exist_and_accepts_missing_subsystem() {
        let mut input = json!({"_exist": true}).as_object().unwrap().clone();
        assert!(extract_subsystem_filters(&mut input).unwrap().is_empty());
        assert!(filters(json!([])).is_empty());
        assert!(filters(Value::Null).is_empty());
    }

    #[test]
    fn filter_extraction_rejects_invalid_filters() {
        for invalid in [json!({"port": 22}), json!({"subsystem": "sftp"}), json!({"subsystem": {"value": "x"}}), json!({"subsystem": {"name": ""}}), json!({"subsystem": [42]})] {
            let mut input = invalid.as_object().unwrap().clone();
            let error = extract_subsystem_filters(&mut input).unwrap_err();
            assert!(matches!(error, SshdConfigError::InvalidInput(_)), "{invalid}: {error}");
        }
    }

    #[test]
    fn export_instances_rejects_settings_without_instances() {
        for setting in [Setting::SshdConfig, Setting::WindowsGlobal] {
            let error = invoke_export_instances(None, &setting).unwrap_err();
            assert!(matches!(error, SshdConfigError::InvalidInput(_)), "{setting:?}: {error}");
        }
    }
}

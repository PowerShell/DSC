// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use dsc_lib::{
    discovery::{command_discovery::CommandDiscovery, discovery_trait::{DiscoveryFilter, DiscoveryKind, ResourceDiscovery}},
    progress::ProgressFormat,
    types::TypeNameFilter,
};

#[test]
fn filtered_empty_scan_does_not_hide_installed_resources() {
    const CHILD: &str = "DSC_TEST_FILTERED_DISCOVERY_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("installed.dsc.resource.json"), serde_json::json!({
            "$schema": "https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json",
            "type": "Test/Installed",
            "version": "1.0.0",
            "get": { "executable": "unused" },
            "schema": { "embedded": { "type": "object" } }
        }).to_string()).unwrap();
        // Isolate process-wide discovery and settings caches from other integration tests.
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "discovery::filtered_empty_scan_does_not_hide_installed_resources", "--nocapture"])
            .env(CHILD, "1")
            .env("DSC_RESTRICTED_PATH", dir.path())
            .env("HOME", dir.path())
            .env("LOCALAPPDATA", dir.path())
            .env("ProgramData", dir.path())
            .status().unwrap();
        assert!(status.success());
        return;
    }
    dsc_lib::settings::global::get_or_init().load();
    let mut discovery = CommandDiscovery::new(ProgressFormat::None);
    let absent = TypeNameFilter::parse("Test/Absent").unwrap();
    assert!(discovery.list_available(&DiscoveryKind::Resource, &absent, None).unwrap().is_empty());
    let mut lookup = CommandDiscovery::new(ProgressFormat::None);
    let installed = "Test/Installed".parse().unwrap();
    let found = lookup.find(&[DiscoveryFilter::new(&installed, None, None)]).unwrap();
    let resource = &found[&installed][0];
    assert_eq!(resource.as_dsc_resource().unwrap().registry.as_deref(), Some("local"));
    assert!(resource.as_dsc_resource().unwrap().path.is_some());
}

    #[test]
    fn filtered_scans_replace_extension_contributions() {
        const CHILD: &str = "DSC_TEST_EXTENSION_RESCAN_ROOT";
        if std::env::var_os(CHILD).is_none() {
            let dir = tempfile::tempdir().unwrap();
            let pwsh = which::which("pwsh").unwrap();
            for (provider, description) in [("filesystem", "filesystem"), ("A", "A"), ("B", "B")] {
                let manifest = serde_json::json!({
                    "$schema": "https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json",
                    "type": "Test/Installed", "version": "1.0.0", "description": description,
                    "get": { "executable": "unused" }, "schema": { "embedded": { "type": "object" } }
                });
                if provider == "filesystem" {
                    std::fs::write(dir.path().join("local.dsc.resource.json"), manifest.to_string()).unwrap();
                } else {
                    let result = dir.path().join(format!("{provider}.results.json"));
                    std::fs::write(&result, serde_json::json!({"manifestContent": manifest}).to_string()).unwrap();
                    let escaped = result.to_string_lossy().replace('\'', "''");
                    std::fs::write(dir.path().join(format!("{provider}.dsc.extension.json")), serde_json::json!({
                        "$schema": "https://aka.ms/dsc/schemas/v3/bundled/extension/manifest.json",
                        "type": format!("Test/{provider}"), "version": "1.0.0",
                        "discover": { "executable": pwsh, "args": ["-NoProfile", "-NonInteractive", "-Command",
                            format!("Get-Content -LiteralPath '{escaped}'")] }
                    }).to_string()).unwrap();
                }
            }
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "discovery::filtered_scans_replace_extension_contributions", "--nocapture"])
                .env(CHILD, dir.path())
                .env("DSC_RESTRICTED_PATH", std::env::join_paths([dir.path(), pwsh.parent().unwrap()]).unwrap())
                .env("HOME", dir.path()).env("LOCALAPPDATA", dir.path()).env("ProgramData", dir.path())
                .status().unwrap();
            assert!(status.success());
            return;
        }
        dsc_lib::settings::global::get_or_init().load();
        let mut discovery = CommandDiscovery::new(ProgressFormat::None);
        let filter = TypeNameFilter::parse("Test/Installed").unwrap();
        for _ in 0..4 {
            let found = discovery.list_available(&DiscoveryKind::Resource, &filter, None).unwrap();
            let resources = &found[&"Test/Installed".parse().unwrap()];
            assert_eq!(resources.len(), 3);
            let descriptions: Vec<_> = resources.iter().map(|resource| match resource {
                dsc_lib::discovery::command_discovery::ImportedManifest::Resource(resource) => resource.description.as_deref().unwrap(),
                _ => panic!("expected resource"),
            }).collect();
            assert_eq!(descriptions[0], "filesystem");
            assert!(descriptions.contains(&"A") && descriptions.contains(&"B"));
        }
        std::fs::write(std::path::PathBuf::from(std::env::var_os(CHILD).unwrap()).join("A.results.json"), "").unwrap();
        let found = discovery.list_available(&DiscoveryKind::Resource, &filter, None).unwrap();
        assert_eq!(found[&"Test/Installed".parse().unwrap()].len(), 2);
    }

    #[test]
    #[cfg(unix)]
    fn discovery_recovers_after_directory_read_error() {
        use std::os::unix::fs::PermissionsExt;
        if nix::unistd::Uid::effective().is_root() { return; }
        const CHILD: &str = "DSC_TEST_UNREADABLE_DISCOVERY_ROOT";
        if std::env::var_os(CHILD).is_none() {
            let dir = tempfile::tempdir().unwrap();
            let locked = dir.path().join("locked");
            std::fs::create_dir(&locked).unwrap();
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "discovery::discovery_recovers_after_directory_read_error", "--nocapture"])
                .env(CHILD, &locked).env("DSC_RESTRICTED_PATH", &locked)
                .env("HOME", dir.path()).env("LOCALAPPDATA", dir.path())
                .status().unwrap();
            assert!(status.success());
            return;
        }
        let path = std::path::PathBuf::from(std::env::var_os(CHILD).unwrap());
        dsc_lib::settings::global::get_or_init().load();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
        let mut discovery = CommandDiscovery::new(ProgressFormat::None);
        let result = discovery.discover(&DiscoveryKind::Resource, &TypeNameFilter::default());
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(matches!(result, Err(dsc_lib::dscerror::DscError::Io(_))));
        CommandDiscovery::new(ProgressFormat::None).discover(&DiscoveryKind::Resource, &TypeNameFilter::default()).unwrap();
    }

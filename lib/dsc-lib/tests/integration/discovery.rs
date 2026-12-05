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

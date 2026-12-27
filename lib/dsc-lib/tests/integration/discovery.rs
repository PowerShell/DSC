// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use dsc_lib::{
    discovery::{command_discovery::CommandDiscovery, discovery_trait::{DiscoveryFilter, DiscoveryKind, ResourceDiscovery}},
    progress::ProgressFormat,
    types::TypeNameFilter,
};

#[test]
fn during_deployment_refreshes_try_which_results() {
    use dsc_lib::configure::config_doc::ResourceDiscoveryMode;
    use std::{env, fs, path::PathBuf, process::Command};

    const CHILD: &str = "DSC_TEST_TRY_WHICH_REFRESH_ROOT";
    let exe = format!("discovery-test-tool{}", env::consts::EXE_SUFFIX);
    let Some(root) = env::var_os(CHILD) else {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("tool.dsc.resource.json"), serde_json::json!({
            "$schema": "https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json",
            "type": "Test/InstalledTool", "version": "1.0.0",
            "condition": format!("[not(equals(tryWhich('{exe}'), null()))]"),
            "get": { "executable": exe }, "schema": { "embedded": { "type": "object" } }
        }).to_string()).unwrap();
        let status = Command::new(env::current_exe().unwrap())
            .args(["--exact", "discovery::during_deployment_refreshes_try_which_results", "--nocapture"])
            .env(CHILD, dir.path()).env("DSC_RESTRICTED_PATH", dir.path())
            .env("HOME", dir.path()).env("LOCALAPPDATA", dir.path()).env("ProgramData", dir.path())
            .status().unwrap();
        assert!(status.success());
        return;
    };

    dsc_lib::settings::global::get_or_init().load();
    let mut discovery = CommandDiscovery::new(ProgressFormat::None);
    discovery.set_discovery_mode(&ResourceDiscoveryMode::DuringDeployment);
    let resource = "Test/InstalledTool".parse().unwrap();
    let filters = [DiscoveryFilter::new(&resource, None, None)];
    assert!(!discovery.find(&filters).unwrap().contains_key(&resource));

    let executable = PathBuf::from(root).join(exe);
    fs::write(&executable, "").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
    }
    assert!(discovery.find(&filters).unwrap().contains_key(&resource));
}

#[test]
fn configuration_conditions_use_fresh_try_which_results() {
    use dsc_lib::configure::Configurator;
    use std::{env, fs, path::PathBuf, process::Command};

    const CHILD: &str = "DSC_TEST_TRY_WHICH_CONFIG_ROOT";
    let exe = format!("configuration-test-tool{}", env::consts::EXE_SUFFIX);
    let Some(root) = env::var_os(CHILD) else {
        let dir = tempfile::tempdir().unwrap();
        let staged = dir.path().join("staged");
        fs::write(&staged, "").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&staged, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let pwsh = which::which("pwsh").unwrap();
        let script = dir.path().join("tool-setup.ps1");
        fs::write(&script, format!(r"
param([switch]$Install)
$destination = Join-Path $PSScriptRoot '{exe}'
if ($Install -and -not (Test-Path -LiteralPath $destination)) {{
    Move-Item -LiteralPath (Join-Path $PSScriptRoot 'staged') -Destination $destination -ErrorAction Stop
}}
[Console]::WriteLine('{{}}')
")).unwrap();
        fs::write(dir.path().join("setup.dsc.resource.json"), serde_json::json!({
            "$schema": "https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json",
            "type": "Test/ToolSetup", "version": "1.0.0",
            "get": { "executable": pwsh, "args": ["-NoProfile", "-File", script] },
            "set": { "executable": pwsh, "args": ["-NoProfile", "-File", script, "-Install"], "return": "state" },
            "schema": { "embedded": { "type": "object" } }
        }).to_string()).unwrap();
        let status = Command::new(env::current_exe().unwrap())
            .args(["--exact", "discovery::configuration_conditions_use_fresh_try_which_results", "--nocapture"])
            .env(CHILD, dir.path())
            .env("DSC_RESTRICTED_PATH", env::join_paths([dir.path(), pwsh.parent().unwrap()]).unwrap())
            .env("HOME", dir.path()).env("LOCALAPPDATA", dir.path()).env("ProgramData", dir.path())
            .status().unwrap();
        assert!(status.success());
        return;
    };

    dsc_lib::settings::global::get_or_init().load();
    let configuration = serde_json::json!({
        "$schema": "https://aka.ms/dsc/schemas/v3/bundled/config/document.json",
        "directives": { "resourceDiscovery": "duringDeployment" },
        "resources": [
            { "type": "Test/ToolSetup", "name": "install", "properties": { "lookup": format!("[tryWhich('{exe}')]") } },
            { "type": "Test/ToolSetup", "name": "use-tool",
              "condition": format!("[not(equals(tryWhich('{exe}'), null()))]"),
              "properties": {},
              "dependsOn": ["[resourceId('Test/ToolSetup', 'install')]"] }
        ]
    });
    let mut configurator = Configurator::new(&configuration.to_string(), ProgressFormat::None).unwrap();
    let result = configurator.invoke_set(true).unwrap();
    assert!(PathBuf::from(root).join(exe).is_file());
    assert!(!result.had_errors);
    assert_eq!(result.results.iter().map(|resource| resource.name.as_str()).collect::<Vec<_>>(), ["install", "use-tool"]);
}

#[test]
fn overlapping_deployment_lookups_retain_installed_adapter_candidates() {
    use dsc_lib::configure::config_doc::ResourceDiscoveryMode;
    use std::{path::PathBuf, time::{Duration, Instant}};
    const CHILD: &str = "DSC_TEST_ADAPTER_OVERLAP_ROOT";
    if std::env::var_os(CHILD).is_none() {
        let dir = tempfile::tempdir().unwrap();
        let pwsh = which::which("pwsh").unwrap();
        let listed = dir.path().join("listed.json");
        std::fs::write(&listed, serde_json::json!({
            "type": "Test/AdaptedA", "version": "1.0.0", "kind": "resource",
            "capabilities": ["get"], "requireAdapter": "Test/AdapterA",
            "path": dir.path().join("A.dsc.resource.json"), "description": "installed"
        }).to_string()).unwrap();
        let metadata = dir.path().join("metadata.json");
        std::fs::write(&metadata, ["A", "B"].map(|name| serde_json::json!({
            "resourceMetadata": {
                "type": format!("Test/Adapted{name}"), "version": "1.0.0", "kind": "resource",
                "capabilities": ["get"], "requireAdapter": format!("Test/Adapter{name}")
            },
            "registry": "test-registry"
        }).to_string()).join("\n")).unwrap();
        let read_command = |path: &std::path::Path| serde_json::json!({
            "executable": pwsh,
            "args": ["-NoProfile", "-NonInteractive", "-Command",
                format!("Get-Content -LiteralPath '{}'", path.to_string_lossy().replace('\'', "''"))]
        });
        let gate = dir.path().join("gate.ps1");
        std::fs::write(&gate, r#"
param([string]$Root)
Set-Content -LiteralPath (Join-Path $Root 'adapter-ready') -Value ready
$deadline = (Get-Date).AddSeconds(30)
while (-not (Test-Path -LiteralPath (Join-Path $Root 'adapter-release'))) {
    if ((Get-Date) -gt $deadline) { throw 'Adapter test gate timed out' }
    Start-Sleep -Milliseconds 20
}
"#).unwrap();
        for (name, list) in [
            ("A", read_command(&listed)),
            ("B", serde_json::json!({
                "executable": pwsh,
                "args": ["-NoProfile", "-NonInteractive", "-File", gate, "-Root", dir.path()]
            })),
        ] {
            std::fs::write(dir.path().join(format!("{name}.dsc.resource.json")), serde_json::json!({
                "$schema": "https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json",
                "type": format!("Test/Adapter{name}"), "version": "1.0.0", "kind": "adapter",
                "get": { "executable": "unused" },
                "adapter": { "config": "full", "list": list },
                "schema": { "embedded": { "type": "object" } }
            }).to_string()).unwrap();
        }
        std::fs::write(dir.path().join("registry.dsc.extension.json"), serde_json::json!({
            "$schema": "https://aka.ms/dsc/schemas/v3/bundled/extension/manifest.json",
            "type": "Test/Registry", "version": "1.0.0", "discover": read_command(&metadata)
        }).to_string()).unwrap();
        std::fs::write(dir.path().join("unrelated.dsc.resource.json"), serde_json::json!({
            "$schema": "https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json",
            "type": "Test/Unrelated", "version": "1.0.0", "get": { "executable": "unused" },
            "schema": { "embedded": { "type": "object" } }
        }).to_string()).unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "discovery::overlapping_deployment_lookups_retain_installed_adapter_candidates", "--nocapture"])
            .env(CHILD, dir.path())
            .env("DSC_RESTRICTED_PATH", std::env::join_paths([dir.path(), pwsh.parent().unwrap()]).unwrap())
            .env("HOME", dir.path()).env("LOCALAPPDATA", dir.path()).env("ProgramData", dir.path())
            .status().unwrap();
        assert!(status.success());
        return;
    }
    dsc_lib::settings::global::get_or_init().load();
    let path = PathBuf::from(std::env::var_os(CHILD).unwrap());
    let first = std::thread::spawn(|| {
        let mut discovery = CommandDiscovery::new(ProgressFormat::None);
        discovery.set_discovery_mode(&ResourceDiscoveryMode::DuringDeployment);
        let a = "Test/AdaptedA".parse().unwrap();
        let b = "Test/AdaptedB".parse().unwrap();
        let adapter_a = "Test/AdapterA".parse().unwrap();
        let adapter_b = "Test/AdapterB".parse().unwrap();
        discovery.find(&[
            DiscoveryFilter::new(&a, None, Some(adapter_a)),
            DiscoveryFilter::new(&b, None, Some(adapter_b)),
        ])
    });
    let deadline = Instant::now() + Duration::from_secs(20);
    while !path.join("adapter-ready").exists() && !first.is_finished() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    let ready = path.join("adapter-ready").exists();
    let mut second = CommandDiscovery::new(ProgressFormat::None);
    second.set_discovery_mode(&ResourceDiscoveryMode::DuringDeployment);
    let unrelated = "Test/Unrelated".parse().unwrap();
    let second_result = second.find(&[DiscoveryFilter::new(&unrelated, None, None)]);
    std::fs::write(path.join("adapter-release"), "release").unwrap();
    let first_result = first.join().unwrap();
    assert!(ready, "first lookup did not reach the adapter gate");
    assert!(second_result.unwrap().contains_key(&unrelated));
    let found = first_result.unwrap();
    let a = "Test/AdaptedA".parse().unwrap();
    let installed = found[&a][0].as_dsc_resource().unwrap();
    assert_eq!(installed.description.as_deref(), Some("installed"));
    assert!(installed.path.is_some());
    assert_eq!(installed.registry.as_deref(), Some("local"));
}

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
fn overlapping_filtered_discovery_keeps_local_candidates() {
    use std::{env, fs, path::PathBuf, process::Command, thread, time::{Duration, Instant}};

    const CHILD: &str = "DSC_TEST_FILTERED_OVERLAP_ROOT";
    let Some(root) = env::var_os(CHILD) else {
        let dir = tempfile::tempdir().unwrap();
        let pwsh = which::which("pwsh").unwrap();
        let gate = dir.path().join("gate.ps1");
        fs::write(&gate, r"
Set-Content -LiteralPath (Join-Path $PSScriptRoot 'network-ready') -Value ready
$deadline = (Get-Date).AddSeconds(30)
while (-not (Test-Path -LiteralPath (Join-Path $PSScriptRoot 'network-release'))) {
    if ((Get-Date) -gt $deadline) { throw 'Discovery test gate timed out' }
    Start-Sleep -Milliseconds 20
}
").unwrap();
        for name in ["First", "Second"] {
            fs::write(dir.path().join(format!("{name}.dsc.resource.json")), serde_json::json!({
                "$schema": "https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json",
                "type": format!("Test/{name}"), "version": "1.0.0", "get": { "executable": "unused" },
                "schema": { "embedded": { "type": "object" } }
            }).to_string()).unwrap();
        }
        fs::write(dir.path().join("network.dsc.extension.json"), serde_json::json!({
            "$schema": "https://aka.ms/dsc/schemas/v3/bundled/extension/manifest.json",
            "type": "Test/Network", "version": "1.0.0",
            "discover": { "executable": pwsh, "args": ["-NoProfile", "-NonInteractive", "-File", gate], "network": true }
        }).to_string()).unwrap();
        let status = Command::new(env::current_exe().unwrap())
            .args(["--exact", "discovery::overlapping_filtered_discovery_keeps_local_candidates", "--nocapture"])
            .env(CHILD, dir.path())
            .env("DSC_RESTRICTED_PATH", env::join_paths([dir.path(), pwsh.parent().unwrap()]).unwrap())
            .env("HOME", dir.path()).env("LOCALAPPDATA", dir.path()).env("ProgramData", dir.path())
            .status().unwrap();
        assert!(status.success());
        return;
    };
    let root = PathBuf::from(root);
    dsc_lib::settings::global::get_or_init().load();
    let first = thread::spawn(|| {
        CommandDiscovery::new(ProgressFormat::None)
            .list_available(&DiscoveryKind::Resource, &TypeNameFilter::parse("Test/First").unwrap(), None)
    });
    let ready = root.join("network-ready");
    let deadline = Instant::now() + Duration::from_secs(20);
    while !ready.exists() && !first.is_finished() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20));
    }
    let result = CommandDiscovery::new(ProgressFormat::None)
        .discover(&DiscoveryKind::Resource, &TypeNameFilter::parse("Test/Second").unwrap());
    let (done, invalidated) = std::sync::mpsc::channel();
    let invalidation_path = root.join("Second.dsc.resource.json");
    let invalidation = thread::spawn(move || {
        use dsc_lib::discovery::cache::{Invalidation, invalidate};
        done.send(invalidate(Invalidation::Path(&invalidation_path))).unwrap();
    });
    let invalidated_while_running = invalidated.recv_timeout(Duration::from_secs(5));
    fs::write(root.join("network-release"), "release").unwrap();
    invalidation.join().unwrap();
    invalidated_while_running.expect("invalidation waited for the network provider").unwrap();
    let found = first.join().unwrap().unwrap();
    assert!(ready.exists(), "first listing did not reach the network gate");
    result.unwrap();
    assert_eq!(found.len(), 1);
    assert!(found.contains_key(&"Test/First".parse().unwrap()));
}

#[test]
#[cfg(unix)]
fn overlapping_network_discovery_preserves_provider_order() {
    use dsc_lib::configure::config_doc::ResourceDiscoveryMode;
    use serde_json::json;
    use std::{env, fs, path::PathBuf, process::Command, sync::{Mutex, mpsc}, thread, time::{Duration, Instant}};
    use tracing::{Event, Metadata, Subscriber, span::{Attributes, Id, Record}};

    struct NotifyNetworkWait(mpsc::Sender<()>, Option<Mutex<mpsc::Receiver<()>>>);
    impl Subscriber for NotifyNetworkWait {
        fn enabled(&self, metadata: &Metadata<'_>) -> bool { metadata.name() == "network_discovery_wait" }
        fn new_span(&self, _: &Attributes<'_>) -> Id { Id::from_u64(1) }
        fn record(&self, _: &Id, _: &Record<'_>) {}
        fn record_follows_from(&self, _: &Id, _: &Id) {}
        fn event(&self, event: &Event<'_>) {
            if self.enabled(event.metadata()) {
                self.0.send(()).unwrap();
                if let Some(proceed) = &self.1 {
                    proceed.lock().unwrap().recv_timeout(Duration::from_secs(10)).unwrap();
                }
            }
        }
        fn enter(&self, _: &Id) {}
        fn exit(&self, _: &Id) {}
    }

    const CHILD: &str = "DSC_TEST_NETWORK_PROVIDER_ORDER_ROOT";
    let Some(root) = env::var_os(CHILD) else {
        let dir = tempfile::tempdir().unwrap();
        let status = Command::new(env::current_exe().unwrap())
            .args(["--exact", "discovery::overlapping_network_discovery_preserves_provider_order", "--nocapture"])
            .env(CHILD, dir.path()).env("DSC_RESTRICTED_PATH", env::join_paths([dir.path(), std::path::Path::new("/bin")]).unwrap())
            .env("HOME", dir.path()).env("LOCALAPPDATA", dir.path()).env("ProgramData", dir.path())
            .status().unwrap();
        assert!(status.success());
        return;
    };
    let root = PathBuf::from(root);
    fs::write(root.join("provider.sh"), r#"
set -eu
printf 'called\n' >> "$1.calls"
if [ "$1" = A ] || [ "$1" = B ]; then
    attempts=0
    while [ ! -f "$1.release" ]; do
        [ "$attempts" -lt 300 ] || exit 1
        /bin/sleep 0.1
        attempts=$((attempts + 1))
    done
fi
/bin/cat "$1.jsonl"
"#).unwrap();
    let write_provider = |name, types: &[&str]| {
        let results = types.iter().map(|resource_type| json!({
            "manifestContent": {
                "$schema": "https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json",
                "type": resource_type, "version": "1.0.0", "description": name,
                "get": { "executable": "/bin/sh" }
            }
        }).to_string()).collect::<Vec<_>>().join("\n");
        fs::write(root.join(format!("{name}.jsonl")), results).unwrap();
        fs::write(root.join(format!("{name}.dsc.extension.json")), json!({
            "$schema": "https://aka.ms/dsc/schemas/v3/bundled/extension/manifest.json",
            "type": format!("Test/{name}"), "version": "1.0.0",
            "discover": { "executable": "/bin/sh", "args": ["./provider.sh", name], "network": true }
        }).to_string()).unwrap();
    };
    write_provider("B", &["Test/Shared", "Test/OnlyB"]);
    dsc_lib::settings::global::get_or_init().load();
    let first = thread::spawn(|| CommandDiscovery::new(ProgressFormat::None)
        .list_available(&DiscoveryKind::Resource, &TypeNameFilter::default(), None));
    let called = root.join("B.calls");
    let deadline = Instant::now() + Duration::from_secs(10);
    while !called.exists() && !first.is_finished() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20));
    }
    assert!(called.exists(), "first lookup did not reach provider B");

    write_provider("A", &["Test/Shared"]);
    let mut refresh = CommandDiscovery::new(ProgressFormat::None);
    refresh.set_discovery_mode(&ResourceDiscoveryMode::DuringDeployment);
    refresh.discover(&DiscoveryKind::Resource, &TypeNameFilter::default()).unwrap();

    let start_lookup = |types: &[&str], proceed| {
        let types = types.iter().map(|name| name.parse().unwrap()).collect::<Vec<_>>();
        let (entered, wait_for_overlap) = mpsc::channel();
        let lookup = thread::spawn(move || {
            tracing::subscriber::with_default(NotifyNetworkWait(entered, proceed), || {
                let filters = types.iter().map(|name| DiscoveryFilter::new(name, None, None)).collect::<Vec<_>>();
                CommandDiscovery::new(ProgressFormat::None).find(&filters)
            })
        });
        (lookup, wait_for_overlap)
    };
    let (second, second_started) = start_lookup(&["Test/Shared", "Test/OnlyB"], None);
    let entered = second_started.recv_timeout(Duration::from_secs(10));
    fs::write(root.join("B.release"), "").unwrap();
    entered.expect("second lookup did not reach network discovery while B was running");
    first.join().unwrap().unwrap();

    // The third lookup overlaps the second run, but not B's original run.
    let a_called = root.join("A.calls");
    let deadline = Instant::now() + Duration::from_secs(10);
    while !a_called.exists() && !second.is_finished() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20));
    }
    let (third, third_started) = start_lookup(&["Test/OnlyB"], None);
    let entered = third_started.recv_timeout(Duration::from_secs(10));
    fs::write(root.join("A.release"), "").unwrap();
    assert!(a_called.exists(), "second lookup did not reach provider A");
    entered.expect("third lookup did not reach network discovery while A was running");
    let found = second.join().unwrap().unwrap();
    assert_eq!(found[&"Test/Shared".parse().unwrap()][0].as_dsc_resource().unwrap().description.as_deref(), Some("A"));
    assert!(found.contains_key(&"Test/OnlyB".parse().unwrap()));
    assert!(third.join().unwrap().unwrap().contains_key(&"Test/OnlyB".parse().unwrap()));
    assert_eq!(fs::read_to_string(a_called).unwrap(), "called\n", "the third lookup should reuse A's original results");
    assert_eq!(fs::read_to_string(&called).unwrap(), "called\ncalled\n", "only the second lookup should reuse B's original results");

    // Both lookups overlap the same listing. Let the A-only lookup finish first
    // so it can publish without visiting B before the B-only lookup takes the lock.
    fs::remove_file(&called).unwrap();
    fs::remove_file(root.join("B.release")).unwrap();
    let listing = thread::spawn(|| CommandDiscovery::new(ProgressFormat::None)
        .list_available(&DiscoveryKind::Resource, &TypeNameFilter::default(), None));
    let deadline = Instant::now() + Duration::from_secs(10);
    while !called.exists() && !listing.is_finished() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20));
    }
    assert!(called.exists(), "second listing did not reach provider B");
    let (only_a, a_started) = start_lookup(&["Test/Shared"], None);
    let (continue_b, b_gate) = mpsc::channel();
    let (only_b, b_started) = start_lookup(&["Test/OnlyB"], Some(Mutex::new(b_gate)));
    let a_entered = a_started.recv_timeout(Duration::from_secs(10));
    let b_entered = b_started.recv_timeout(Duration::from_secs(10));
    fs::write(root.join("B.release"), "").unwrap();
    a_entered.expect("A-only lookup did not overlap the listing");
    b_entered.expect("B-only lookup did not overlap the listing");
    listing.join().unwrap().unwrap();
    let a_result = only_a.join();
    continue_b.send(()).unwrap();
    assert!(a_result.unwrap().unwrap().contains_key(&"Test/Shared".parse().unwrap()));
    assert!(only_b.join().unwrap().unwrap().contains_key(&"Test/OnlyB".parse().unwrap()));
    assert_eq!(fs::read_to_string(called).unwrap(), "called\n", "A-only lookup dropped B's reusable snapshot");
}

#[test]
fn standalone_reverse_requests_refresh_secret_providers_after_invalidation() {
    use dsc_lib::{configure::context::Context, discovery::cache::{Invalidation, invalidate}, resources::invoke_result::GetResult};
    use serde_json::json;
    use std::{env, fs, path::{Path, PathBuf}, process::Command};

    const CHILD: &str = "DSC_TEST_SECRET_SNAPSHOT_ROOT";
    let Some(root) = env::var_os(CHILD) else {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).unwrap();
        let fixtures = repo.join("extensions/test/jsonrpc");
        let pwsh = which::which("pwsh").unwrap();
        fs::write(root.join("consumer.dsc.resource.json"), json!({
            "$schema": "https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json",
            "type": "Test/JsonRpcSecretConsumer", "version": "0.1.0",
            "jsonrpc": {
                "executable": pwsh, "args": ["-NoProfile", "-File", fixtures.join("discover/discover.ps1"), "-ResourceMode"],
                "initializeTimeoutMS": 5000, "requestTimeoutMS": 5000, "shutdownTimeoutMS": 5000
            },
            "get": {}, "schema": { "embedded": {
                "$schema": "https://json-schema.org/draft/2020-12/schema", "type": "object",
                "properties": { "authenticated": { "type": "boolean" } }
            } }
        }).to_string()).unwrap();
        let mut provider: serde_json::Value = serde_json::from_slice(&fs::read(
            fixtures.join("secret/secret.dsc.extension.json")
        ).unwrap()).unwrap();
        provider["secret"]["jsonrpc"]["executable"] = json!(pwsh);
        provider["secret"]["jsonrpc"]["args"][4] = json!(fixtures.join("secret/secret.ps1"));
        fs::write(root.join("secret.dsc.extension.json"), provider.to_string()).unwrap();
        let status = Command::new(env::current_exe().unwrap())
            .args(["--exact", "discovery::standalone_reverse_requests_refresh_secret_providers_after_invalidation", "--nocapture"])
            .env(CHILD, root)
            .env("DSC_RESTRICTED_PATH", env::join_paths([root, pwsh.parent().unwrap()]).unwrap())
            .env("HOME", root).env("LOCALAPPDATA", root).env("ProgramData", root)
            .env("DSC_TEST_EXTENSION_RPC_SETTINGS", root.join("settings.json"))
            .env("DSC_TEST_EXTENSION_RPC_LOG", root.join("rpc.log"))
            .env("DSC_RESOURCE_REUSE", "true")
            .env_remove("DSC_RESOURCE_REUSE_FORBIDDEN").env_remove("DSC_TEST_SECRET_RPC_FAULT")
            .status().unwrap();
        assert!(status.success());
        return;
    };
    let root = PathBuf::from(root);
    dsc_lib::settings::global::get_or_init().load();
    let mut discovery = CommandDiscovery::new(ProgressFormat::None);
    let consumer = "Test/JsonRpcSecretConsumer".parse().unwrap();
    let resources = discovery.find(&[DiscoveryFilter::new(&consumer, None, None)]).unwrap();
    let resource = &resources[&consumer][0];
    let context = Context::new();
    fs::write(root.join("settings.json"), json!({
        "requests": [{"name": "test", "expected": {"secureString": "fixture"}}],
        "secrets": {"/test": {"secureString": "fixture"}}
    }).to_string()).unwrap();
    assert!(matches!(resource.get("", &context).unwrap(), GetResult::Resource(result)
        if result.actual_state == json!({"authenticated": true})));

    let original = root.join("secret.dsc.extension.json");
    let mut provider: serde_json::Value = serde_json::from_slice(&fs::read(&original).unwrap()).unwrap();
    provider["type"] = json!("Test/ReplacementSecret");
    provider["secret"]["jsonrpc"]["args"].as_array_mut().unwrap().extend([json!("-ValueOverride"), json!("replacement")]);
    let pwsh = &provider["secret"]["jsonrpc"]["executable"];
    fs::write(root.join("mixed.dsc.manifests.json"), json!({
        "actions": [{
            "$schema": "https://aka.ms/dsc/schemas/v3/bundled/action/manifest.json",
            "type": "Test/ActionWithSchema", "version": "1.0.0",
            "invoke": {
                "executable": pwsh,
                "inputSchema": { "command": {
                    "executable": pwsh,
                    "args": ["-NoProfile", "-Command", r#"Set-Content -LiteralPath 'schema-called' -Value 'ran'; '{"type":"object"}'"#]
                } }
            }
        }],
        "extensions": [provider]
    }).to_string()).unwrap();
    fs::remove_file(original).unwrap();
    invalidate(Invalidation::All).unwrap();
    fs::write(root.join("settings.json"), json!({
        "requests": [{"name": "test", "expected": {"secureString": "replacement"}}],
        "secrets": {"/test": {"secureString": "fixture"}}
    }).to_string()).unwrap();
    assert!(matches!(context.complete_resource_operation(resource.get("", &context)).unwrap(), GetResult::Resource(result)
        if result.actual_state == json!({"authenticated": true})));
    let log = fs::read_to_string(root.join("rpc.log")).unwrap();
    let starts = log.lines().map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .filter(|event| event["role"] == "discover" && event["event"] == "start").count();
    assert_eq!(starts, 1, "the resource process should be reused across invalidation");
    let marker = root.join("schema-called");
    assert!(!marker.exists(), "extension refresh ran an action schema command");
    discovery.discover(&DiscoveryKind::Action, &TypeNameFilter::default()).unwrap();
    assert!(marker.exists(), "action discovery should still load the action schema");
}

#[test]
#[cfg(unix)]
fn lookup_keeps_its_installer_after_a_rescan() {
    use dsc_lib::configure::config_doc::ResourceDiscoveryMode;
    use dsc_lib::discovery::cache::{Invalidation, invalidate};
    use std::{env, fs, path::PathBuf, process::Command, thread, time::{Duration, Instant}};

    const CHILD: &str = "DSC_TEST_INSTALLER_SNAPSHOT_ROOT";
    const MODE: &str = "DSC_TEST_INSTALLER_SNAPSHOT_MODE";
    let Some(root) = env::var_os(CHILD) else {
        let gated_discover = r#"
: > "$1/ready"
attempts=0
while [ ! -f "$1/release" ]; do
    [ "$attempts" -lt 300 ] || exit 1
    sleep 0.1
    attempts=$((attempts + 1))
done
cat "$1/remote.json"
"#;
        let install = r#"
set -eu
umask 077
directory="$5/resource/test-package/Test/Remote/1.0.0"
mkdir -p "$directory"
cp "$1/template.json" "$directory/remote.dsc.resource.json"
cat "$1/install-result.json"
"#;
        let local_discover = r#"cat "$1/remote.json""#;
        for (mode, discover) in [
            ("incompatible", local_discover), ("malformed", local_discover),
            ("wrong-identity", local_discover), ("network", gated_discover),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            let installed = root.join(".config/dsc/cache/resource/test-package/Test/Remote/1.0.0/remote.dsc.resource.json");
            fs::write(root.join("install-result.json"), serde_json::json!({"manifestPath": installed}).to_string()).unwrap();
            fs::write(root.join("template.json"), serde_json::json!({
                "$schema": "https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json",
                "type": "Test/Remote", "version": "1.0.0", "get": { "executable": "/bin/sh" },
                "schema": { "embedded": {
                    "$schema": "https://json-schema.org/draft/2020-12/schema", "type": "object",
                    "properties": { "installed": { "type": "boolean" } }
                } }
            }).to_string()).unwrap();
            let metadata = serde_json::json!({
                "resourceMetadata": { "type": "Test/Remote", "version": "1.0.0", "kind": "resource", "capabilities": ["get"] },
                "registry": "test-registry", "installer": "Test/Installer"
            });
            if mode != "network" {
                let other = root.join(".config/dsc/cache/resource/test-package/Test/Other/1.0.0/other.dsc.resource.json");
                fs::create_dir_all(other.parent().unwrap()).unwrap();
                fs::write(&other, serde_json::json!({
                    "$schema": "https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json",
                    "type": "Test/Other", "version": "1.0.0", "get": { "executable": "/bin/sh" }
                }).to_string()).unwrap();
                fs::write(root.join("remote.json"), format!("{metadata}\n{}\n", serde_json::json!({"manifestPath": other}))).unwrap();
            } else {
                fs::write(root.join("remote.json"), metadata.to_string()).unwrap();
            }
            fs::write(root.join("remote.dsc.extension.json"), serde_json::json!({
                "$schema": "https://aka.ms/dsc/schemas/v3/bundled/extension/manifest.json", "type": "Test/Provider", "version": "1.0.0",
                "discover": { "executable": "/bin/sh", "args": ["-c", discover, "provider", root], "network": mode == "network" }
            }).to_string()).unwrap();
            fs::write(root.join("installer.dsc.extension.json"), serde_json::json!({
                "$schema": "https://aka.ms/dsc/schemas/v3/bundled/extension/manifest.json", "type": "Test/Installer", "version": "1.0.0",
                "install": { "executable": "/bin/sh", "args": ["-c", install, "installer", root,
                    {"inputArg": "--input"}, {"cacheArg": "--cache"}] }
            }).to_string()).unwrap();
            let status = Command::new(env::current_exe().unwrap())
                .args(["--exact", "discovery::lookup_keeps_its_installer_after_a_rescan", "--nocapture"])
                .env(CHILD, root).env(MODE, mode).env("HOME", root).env("PATH", "/bin").env("DSC_RESOURCE_PATH", root)
                .env_remove("DSC_RESTRICTED_PATH").env_remove("DSC_RESOURCE_INSTALL_FORBIDDEN")
                .status().unwrap();
            assert!(status.success(), "{mode} installation discovery failed");
        }
        return;
    };
    let root = PathBuf::from(root);
    dsc_lib::settings::global::get_or_init().load();
    let mode = env::var(MODE).unwrap();
    if mode != "network" {
        let mut discovery = CommandDiscovery::new(ProgressFormat::None);
        discovery.discover(&DiscoveryKind::Resource, &TypeNameFilter::default()).unwrap();
        fs::remove_file(root.join("installer.dsc.extension.json")).unwrap();
        discovery.discover(&DiscoveryKind::Extension, &TypeNameFilter::default()).unwrap();
        assert!(!discovery.get_extensions().contains_key(&"Test/Installer".parse().unwrap()));
        let remote = "Test/Remote".parse().unwrap();
        let other = "Test/Other".parse().unwrap();
        let other_found = discovery.find(&[DiscoveryFilter::new(&other, None, None)]).unwrap();
        let found = discovery.find(&[DiscoveryFilter::new(&remote, None, None)]).unwrap();
        let installed = found[&remote][0].as_dsc_resource().unwrap().path.as_ref().unwrap();
        let mut changed: serde_json::Value = serde_json::from_slice(&fs::read(installed).unwrap()).unwrap();
        changed["description"] = "still installed".into();
        fs::write(installed, changed.to_string()).unwrap();
        let platform = installed.parent().unwrap().join(".dsc-install.json");
        fs::write(&platform, serde_json::json!({
            "hostOs": env::consts::OS, "hostArch": env::consts::ARCH
        }).to_string()).unwrap();

        invalidate(Invalidation::All).unwrap();
        let refreshed = discovery.find(&[DiscoveryFilter::new(&remote, None, None)]).unwrap();
        let retained = refreshed[&remote][0].as_dsc_resource().unwrap();
        assert_eq!(retained.path.as_ref(), Some(installed));
        assert_eq!(retained.description.as_deref(), Some("still installed"));

        fs::remove_file(root.join("remote.dsc.extension.json")).unwrap();
        let other_path = other_found[&other][0].as_dsc_resource().unwrap().path.as_ref().unwrap().clone();
        drop(other_found);
        fs::remove_file(other_path).unwrap();
        let after = discovery.find(&[
            DiscoveryFilter::new(&remote, None, None),
            DiscoveryFilter::new(&other, None, None),
        ]).unwrap();
        assert!(!after.contains_key(&other));
        assert_eq!(after[&remote][0].as_dsc_resource().unwrap().description.as_deref(), Some("still installed"));

        let sibling = installed.with_file_name("sibling.dsc.resource.json");
        match mode.as_str() {
            "incompatible" => fs::write(platform, serde_json::json!({
                "hostOs": "windows", "hostArch": env::consts::ARCH
            }).to_string()).unwrap(),
            "malformed" => fs::write(sibling, "{").unwrap(),
            "wrong-identity" => {
                changed["type"] = "Test/Other".into();
                fs::write(sibling, changed.to_string()).unwrap();
            },
            _ => unreachable!(),
        }
        invalidate(Invalidation::All).unwrap();
        let after = discovery.find(&[DiscoveryFilter::new(&remote, None, None)]).unwrap();
        assert!(!after.contains_key(&remote));
        return;
    }
    let lookup = thread::spawn(|| {
        let remote = "Test/Remote".parse().unwrap();
        CommandDiscovery::new(ProgressFormat::None).find(&[DiscoveryFilter::new(&remote, None, None)])
    });
    let ready = root.join("ready");
    let deadline = Instant::now() + Duration::from_secs(20);
    while !ready.exists() && !lookup.is_finished() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20));
    }
    assert!(ready.exists(), "lookup did not reach network discovery");
    fs::remove_file(root.join("installer.dsc.extension.json")).unwrap();
    let mut refresh = CommandDiscovery::new(ProgressFormat::None);
    refresh.set_discovery_mode(&ResourceDiscoveryMode::DuringDeployment);
    let refreshed = refresh.discover(&DiscoveryKind::Resource, &TypeNameFilter::default());
    fs::write(root.join("release"), "release").unwrap();
    refreshed.unwrap();
    assert!(!refresh.get_extensions().contains_key(&"Test/Installer".parse().unwrap()));
    let found = lookup.join().unwrap().unwrap();
    assert!(found[&"Test/Remote".parse().unwrap()][0].as_dsc_resource().unwrap().path.is_some());
}

#[test]
#[cfg(unix)]
fn local_refresh_keeps_published_adapters_until_providers_finish() {
    use dsc_lib::configure::config_doc::ResourceDiscoveryMode;
    use dsc_lib::discovery::cache::{Invalidation, invalidate};
    use std::{env, fs, path::PathBuf, process::Command, thread, time::{Duration, Instant}};

    const CHILD: &str = "DSC_TEST_LOCAL_ADAPTER_REFRESH_ROOT";
    let Some(root) = env::var_os(CHILD) else {
        let dir = tempfile::tempdir().unwrap();
        let gate = dir.path().join("gate.sh");
        fs::write(&gate, r#"
cd "$1" || exit 1
provider=$2
if [ "$provider" = network ] || [ -f local-block ]; then
    printf 'ready\n' > "$provider-ready"
    attempts=0
    while [ ! -f "$provider-release" ]; do
        [ "$attempts" -lt 300 ] || exit 1
        sleep 0.1
        attempts=$((attempts + 1))
    done
fi
if [ "$provider" = local ]; then cat local.result.json; fi
"#).unwrap();
        let manifests = dir.path().join("manifests");
        fs::create_dir(&manifests).unwrap();
        let adapter = manifests.join("adapter.dsc.resource.json");
        fs::write(&adapter, serde_json::json!({
            "$schema": "https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json",
            "type": "Test/LocalAdapter", "version": "1.0.0", "kind": "adapter",
            "get": { "executable": "unused" },
            "adapter": { "config": "full", "list": { "executable": "/bin/sh", "args": ["-c", "exit 0"] } },
            "schema": { "embedded": { "type": "object" } }
        }).to_string()).unwrap();
        fs::write(dir.path().join("local.result.json"), serde_json::json!({"manifestPath": adapter}).to_string()).unwrap();
        for (provider, network) in [("local", false), ("network", true)] {
            fs::write(dir.path().join(format!("{provider}.dsc.extension.json")), serde_json::json!({
                "$schema": "https://aka.ms/dsc/schemas/v3/bundled/extension/manifest.json",
                "type": format!("Test/{provider}"), "version": "1.0.0",
                "discover": { "executable": "/bin/sh", "args": [gate, dir.path(), provider],
                    "network": network }
            }).to_string()).unwrap();
        }
        let status = Command::new(env::current_exe().unwrap())
            .args(["--exact", "discovery::local_refresh_keeps_published_adapters_until_providers_finish", "--nocapture"])
            .env(CHILD, dir.path())
            .env("DSC_RESTRICTED_PATH", env::join_paths([dir.path(), std::path::Path::new("/bin")]).unwrap())
            .env("HOME", dir.path()).env("LOCALAPPDATA", dir.path()).env("ProgramData", dir.path())
            .status().unwrap();
        assert!(status.success());
        return;
    };
    let root = PathBuf::from(root);
    dsc_lib::settings::global::get_or_init().load();
    let lookup = thread::spawn(|| {
        let missing = "Test/Missing".parse().unwrap();
        let adapter = "Test/LocalAdapter".parse().unwrap();
        CommandDiscovery::new(ProgressFormat::None).find(&[DiscoveryFilter::new(&missing, None, Some(adapter))])
    });
    let wait_for_gate = |name: &str| {
        let ready = root.join(format!("{name}-ready"));
        let deadline = Instant::now() + Duration::from_secs(20);
        while !ready.exists() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }
        assert!(ready.exists(), "{name} provider did not reach the gate");
    };
    wait_for_gate("network");
    fs::write(root.join("local-block"), "block").unwrap();
    let refresh = thread::spawn(|| {
        let mut discovery = CommandDiscovery::new(ProgressFormat::None);
        discovery.set_discovery_mode(&ResourceDiscoveryMode::DuringDeployment);
        discovery.discover(&DiscoveryKind::Resource, &TypeNameFilter::default())
    });
    wait_for_gate("local");
    fs::write(root.join("network-release"), "release").unwrap();
    let found = lookup.join().unwrap();
    fs::remove_file(root.join("local.dsc.extension.json")).unwrap();
    let (done, updated) = std::sync::mpsc::channel();
    let invalidation = thread::spawn(move || {
        let result = invalidate(Invalidation::All).and_then(|()| {
            CommandDiscovery::new(ProgressFormat::None)
                .list_available(&DiscoveryKind::Extension, &TypeNameFilter::default(), None)
        });
        done.send(result).unwrap();
    });
    let updated_while_running = updated.recv_timeout(Duration::from_secs(5));
    fs::write(root.join("local-release"), "release").unwrap();
    invalidation.join().unwrap();
    refresh.join().unwrap().unwrap();
    // The adapter is known even though it doesn't provide the requested resource.
    assert!(found.unwrap().is_empty());
    let extensions = updated_while_running.expect("invalidation or listing waited for the local Discover command").unwrap();
    assert!(!extensions.contains_key(&"Test/Local".parse().unwrap()));
    assert!(extensions.contains_key(&"Test/Network".parse().unwrap()));

    let missing = "Test/Missing".parse().unwrap();
    let adapter = "Test/LocalAdapter".parse().unwrap();
    let result = CommandDiscovery::new(ProgressFormat::None).find(&[DiscoveryFilter::new(&missing, None, Some(adapter))]);
    assert!(matches!(result, Err(dsc_lib::dscerror::DscError::AdapterNotFound(_))), "the invalidated scan republished its adapter");
}

#[test]
fn invalidation_refreshes_existing_resource_and_extension_lookups() {
    use dsc_lib::{
        DscManager,
        configure::context::Context,
        discovery::{Discovery, cache::{Invalidation, invalidate}},
        dscresources::{command_resource, dscresource::DscResource},
        extensions::dscextension::Capability,
    };
    use std::{env, fs, path::PathBuf, process::Command};

    const CHILD: &str = "DSC_TEST_INVALIDATE_DISCOVERY_ROOT";
    let Some(root) = env::var_os(CHILD) else {
        let dir = tempfile::tempdir().unwrap();
        let status = Command::new(env::current_exe().unwrap())
            .args(["--exact", "discovery::invalidation_refreshes_existing_resource_and_extension_lookups", "--nocapture"])
            .env(CHILD, dir.path()).env("DSC_RESTRICTED_PATH", dir.path())
            .env("HOME", dir.path()).env("LOCALAPPDATA", dir.path()).env("ProgramData", dir.path())
            .status().unwrap();
        assert!(status.success());
        return;
    };
    let root = PathBuf::from(root);
    let resource_path = root.join("tracked.dsc.resource.json");
    let extension_path = root.join("tracked.dsc.extension.json");
    let write_resource = |version: &str, title: &str| {
        fs::write(&resource_path, serde_json::json!({
            "$schema": "https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json",
            "type": "Test/Tracked", "version": version, "get": { "executable": "unused" },
            "schema": { "embedded": { "type": "object", "title": title } }
        }).to_string()).unwrap();
    };
    write_resource("1.0.0", "original");
    fs::write(&extension_path, serde_json::json!({
        "$schema": "https://aka.ms/dsc/schemas/v3/bundled/extension/manifest.json",
        "type": "Test/Tracked", "version": "1.0.0", "discover": { "executable": "unused" }
    }).to_string()).unwrap();

    dsc_lib::settings::global::get_or_init().load();
    let mut discovery = Discovery {
        resources: Default::default(),
        extensions: Default::default(),
        refresh_cache: false,
        discovery_completed: false,
        execution_type: dsc_lib::configure::config_doc::ExecutionKind::Actual,
    };
    let mut command_discovery = CommandDiscovery::new(ProgressFormat::None);
    let resource = "Test/Tracked".parse().unwrap();
    assert!(command_discovery.extensions().unwrap().contains_key(&resource));
    assert_eq!(discovery.get_extensions(&Capability::Discover).len(), 1);

    let mut manager = DscManager::new();
    let filter = DiscoveryFilter::new(&resource, None, None);
    let version = |manager: &mut DscManager| manager.find_resource(&filter).unwrap().unwrap().version();
    assert_eq!(version(&mut manager), "1.0.0");

    let retained = manager.find_resource(&filter).unwrap().unwrap();
    let saved = serde_json::to_string(retained.as_dsc_resource().unwrap()).unwrap();
    write_resource("1.0.0", "updated");
    invalidate(Invalidation::Path(&resource_path)).unwrap();
    let context = Context::new();
    let schema = |resource: &dyn dsc_lib::resources::resource_invoke::ResourceInvoke| {
        serde_json::from_str::<serde_json::Value>(&resource.schema(&context).unwrap()).unwrap()
    };
    let restored: DscResource = serde_json::from_str(&saved).unwrap();
    let restored_schema = command_resource::get_schema(&restored, &context).unwrap();
    assert_eq!(serde_json::from_str::<serde_json::Value>(&restored_schema).unwrap()["title"], "original");
    assert_eq!(schema(retained.as_ref())["title"], "original");
    let refreshed = manager.find_resource(&filter).unwrap().unwrap();
    assert_eq!(schema(refreshed.as_ref())["title"], "updated");
    assert_eq!(schema(retained.as_ref())["title"], "original");

    write_resource("2.0.0", "second version");
    fs::remove_file(&extension_path).unwrap();
    invalidate(Invalidation::Path(&root)).unwrap();
    // An in-flight operation can still read the last published provider definitions.
    assert!(command_discovery.get_extensions().contains_key(&resource));
    assert!(command_discovery.extensions().unwrap().is_empty());
    discovery.clear_cache();
    assert!(discovery.get_extensions(&Capability::Discover).is_empty());
    assert_eq!(version(&mut manager), "2.0.0");

    let cache_parent = root.join(if cfg!(windows) { "dsc" } else { ".dsc" });
    fs::create_dir_all(&cache_parent).unwrap();
    fs::write(cache_parent.join("discovery-cache"), "not a directory").unwrap();
    write_resource("3.0.0", "third version");
    assert!(invalidate(Invalidation::All).is_err());
    assert_eq!(version(&mut manager), "3.0.0");
}

#[test]
fn full_invalidation_refreshes_search_paths() {
    use dsc_lib::discovery::cache::{Invalidation, invalidate};
    use std::{env, fs, path::PathBuf, process::Command};

    const CHILD: &str = "DSC_TEST_PATH_INVALIDATION_ROOT";
    let Some(root) = env::var_os(CHILD) else {
        let dir = tempfile::tempdir().unwrap();
        for (directory, version) in [("before", "1.0.0"), ("after", "2.0.0")] {
            let path = dir.path().join(directory);
            fs::create_dir(&path).unwrap();
            fs::write(path.join("tracked.dsc.resource.json"), serde_json::json!({
                "$schema": "https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json",
                "type": "Test/Tracked", "version": version, "get": { "executable": "unused" },
            }).to_string()).unwrap();
        }
        let status = Command::new(env::current_exe().unwrap())
            .args(["--exact", "discovery::full_invalidation_refreshes_search_paths", "--nocapture"])
            .env(CHILD, dir.path()).env("PATH", dir.path().join("before"))
            .env_remove("DSC_RESOURCE_PATH").env_remove("DSC_RESTRICTED_PATH")
            .env("HOME", dir.path()).env("LOCALAPPDATA", dir.path()).env("ProgramData", dir.path())
            .status().unwrap();
        assert!(status.success());
        return;
    };
    dsc_lib::settings::global::get_or_init().load();
    let mut discovery = CommandDiscovery::new(ProgressFormat::None);
    let resource = "Test/Tracked".parse().unwrap();
    let filter = DiscoveryFilter::new(&resource, None, None);
    let version = |discovery: &mut CommandDiscovery| {
        discovery.find(std::slice::from_ref(&filter)).unwrap()[&resource][0].version()
    };
    assert_eq!(version(&mut discovery), "1.0.0");
    // Only the isolated test process changes its environment.
    unsafe { env::set_var("PATH", PathBuf::from(root).join("after")); }
    invalidate(Invalidation::All).unwrap();
    assert_eq!(version(&mut discovery), "2.0.0");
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

        // A scoped invalidation still re-evaluates contributions from the remaining local providers.
        discovery.discover(&DiscoveryKind::Resource, &TypeNameFilter::default()).unwrap();
        std::fs::write(std::path::PathBuf::from(std::env::var_os(CHILD).unwrap()).join("B.results.json"), "").unwrap();
        dsc_lib::discovery::cache::invalidate(dsc_lib::discovery::cache::Invalidation::Extension(&"Test/A".parse().unwrap())).unwrap();
        let found = discovery.list_available(&DiscoveryKind::Resource, &filter, None).unwrap();
        assert_eq!(found[&"Test/Installed".parse().unwrap()].len(), 1);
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

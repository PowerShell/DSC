// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use crate::settings::{Authentication, Registry, Settings};
use rust_i18n::t;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::{BufRead, Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::time::Instant;

fn discovery_records(registry: &str, artifacts: Vec<crate::oci::Artifact>, complete: bool) -> Vec<Value> {
    let mut counts = BTreeMap::new();
    let identity = |artifact: &crate::oci::Artifact| (
        artifact.metadata["type"].as_str().unwrap_or_default().to_ascii_lowercase(),
        artifact.metadata["version"].as_str().unwrap_or_default().to_owned(),
    );
    if complete {
        for artifact in &artifacts {
            *counts.entry(identity(artifact)).or_insert(0usize) += 1;
        }
    }
    artifacts.into_iter().map(|artifact| {
        let context = (complete && counts[&identity(&artifact)] == 1).then(|| artifact.install_context());
        let mut record = json!({"resourceMetadata": artifact.metadata, "registry": registry,
            "installer": "Microsoft.Registry.OpenContainerInitiative/Installer"});
        if let Some(context) = context { record["installContext"] = json!(context); }
        record
    }).collect()
}

fn read(input: &mut impl BufRead) -> Result<Value, String> {
    let mut line = String::new();
    input
        .take(8 * 1024 * 1024 + 1)
        .read_line(&mut line)
        .map_err(|error| error.to_string())?;
    if line.len() > 8 * 1024 * 1024 {
        return Err(t!("oci.limit").to_string());
    }
    let value: Value = serde_json::from_str(&line).map_err(|_| t!("rpc.invalid").to_string())?;
    if value["jsonrpc"] != "2.0" || !value.is_object() {
        return Err(t!("rpc.invalid").to_string());
    }
    Ok(value)
}

fn write(output: &mut impl Write, message: &Value) -> Result<(), String> {
    serde_json::to_writer(&mut *output, message).map_err(|error| error.to_string())?;
    writeln!(output)
        .and_then(|()| output.flush())
        .map_err(|error| error.to_string())
}

pub fn secret(
    input: &mut impl BufRead,
    output: &mut impl Write,
    auth: &Authentication,
    id: u64,
) -> Result<String, String> {
    let mut params = json!({"name": auth.secret_name});
    if let Some(vault) = &auth.secret_vault {
        params["vault"] = json!(vault);
    }
    let callback_id = format!("oci-secret-{id}");
    write(
        output,
        &json!({"jsonrpc": "2.0", "id": callback_id, "method": "secret.get", "params": params}),
    )?;
    let response = read(input)?;
    if response["id"] != callback_id || response.get("error").is_some() {
        return Err(t!("rpc.secret").to_string());
    }
    response["result"]
        .as_object()
        .filter(|object| object.len() == 1)
        .and_then(|object| object.get("secureString"))
        .and_then(Value::as_str)
        .filter(|token| !token.trim().is_empty())
        .map(str::to_string)
        .ok_or_else(|| t!("rpc.secret").to_string())
}

pub async fn serve(input: &mut impl BufRead, output: &mut impl Write) -> Result<(), String> {
    serve_with_cache(
        input,
        output,
        &mut std::io::stderr(),
        crate::settings::effective,
        dsc_lib::extensions::install::cache_root().map(Some).map_err(|_| crate::discovery_cache::unavailable()),
        std::env::var("DSC_OCI_DISCOVERY_REFRESH").is_ok_and(|value| value == "1"),
    )
    .await
}

fn registry_token(
    input: &mut impl BufRead,
    output: &mut impl Write,
    authentication: Option<&Authentication>,
    secret_service: bool,
    callback_id: &mut u64,
) -> Result<Option<String>, String> {
    match authentication {
        Some(_) if !secret_service => Err(t!("rpc.secretUnavailable").to_string()),
        Some(auth) => {
            *callback_id += 1;
            secret(input, output, auth, *callback_id).map(Some)
        },
        None => Ok(None),
    }
}

async fn invoke_install(
    params: &Value,
    input: &mut impl BufRead,
    output: &mut impl Write,
    registries: BTreeMap<String, Registry>,
    secret_service: bool,
    callback_id: &mut u64,
    retry_deadline: Instant,
) -> Result<Value, String> {
    let install: crate::install::Request = serde_json::from_value(params["input"].clone())
        .map_err(|_| t!("rpc.invalid").to_string())?;
    let cache: std::path::PathBuf = serde_json::from_value(params["cache"].clone())
        .map_err(|_| t!("rpc.invalid").to_string())?;
    let registry = registries.get(&install.registry)
        .ok_or_else(|| t!("install.registry").to_string())?;
    let token = registry_token(input, output, registry.authentication.as_ref(), secret_service, callback_id)?;
    let result = crate::install::install(&registry.location, token.as_deref(), registry.retries(), retry_deadline, &install, &cache).await
        .map_err(|error| token.as_deref().filter(|token| !token.is_empty())
            .map_or_else(|| error.clone(), |token| error.replace(token, "[redacted]")))?;
    serde_json::to_value(result).map_err(|error| error.to_string())
}

#[cfg(test)]
async fn serve_with_settings(
    input: &mut impl BufRead,
    output: &mut impl Write,
    diagnostics: &mut impl Write,
    read_settings: impl Fn() -> Result<Settings, String>,
) -> Result<(), String> {
    serve_with_cache(input, output, diagnostics, read_settings, Ok(None), false).await
}

fn discovery_root<'a>(cache: &'a Result<Option<PathBuf>, String>, diagnostics: &mut impl Write) -> Result<Option<&'a Path>, String> {
    match cache {
        Ok(root) => Ok(root.as_deref()),
        Err(error) => {
            writeln!(diagnostics, "{}", json!({"warn": error})).map_err(|error| error.to_string())?;
            Ok(None)
        }
    }
}

async fn serve_with_cache(
    input: &mut impl BufRead,
    output: &mut impl Write,
    diagnostics: &mut impl Write,
    read_settings: impl Fn() -> Result<Settings, String>,
    cache: Result<Option<PathBuf>, String>,
    refresh: bool,
) -> Result<(), String> {
    let mut initialized = false;
    let mut shutting_down = false;
    let mut secret_service = false;
    let mut callback_id = 0;
    loop {
        let request = read(input)?;
        let started = Instant::now();
        let method = request["method"]
            .as_str()
            .ok_or_else(|| t!("rpc.invalid").to_string())?;
        if method == "exit" && shutting_down && request.get("id").is_none() {
            return Ok(());
        }
        let id = request
            .get("id")
            .filter(|id| id.is_string() || id.is_i64() || id.is_u64())
            .ok_or_else(|| t!("rpc.invalid").to_string())?;
        let result = match method {
            "initialize" if !initialized => {
                initialized = true;
                secret_service = request["params"]["hostServices"]
                    .as_array()
                    .is_some_and(|services| services.iter().any(|service| service == "secret.get"));
                Ok(json!({"protocolVersion": 1, "operations": ["discover", "install"]}))
            }
            "dsc_invoke"
                if initialized
                    && !shutting_down
                    && request["params"]["operation"] == "discover" =>
            {
                let mut results = Vec::new();
                match read_settings() {
                    Err(error) => Err(error),
                    Ok(settings) => {
                        let root = discovery_root(&cache, diagnostics)?;
                        let retry_deadline = crate::oci::retry_deadline(
                            started, Duration::from_secs(settings.discover_retry_timeout_seconds().into()));
                        for (name, registry) in settings.registries {
                            let token = registry_token(input, output, registry.authentication.as_ref(),
                                secret_service, &mut callback_id);
                            let discovered = match token {
                                Ok(token) => {
                                    crate::oci::discover_with_pins(&registry.location, token.as_deref(), registry.retries(), retry_deadline, root, refresh, |repository, tag, error| {
                                        let reference = if tag.is_empty() {
                                            repository.to_string()
                                        } else {
                                            format!("{repository}:{tag}")
                                        };
                                        let reference = token.as_deref().filter(|token| !token.is_empty())
                                            .map_or_else(|| reference.clone(), |token| reference.replace(token, "[redacted]"));
                                        writeln!(diagnostics, "{}", json!({
                                            "warn": t!("oci.entry", registry = name, reference = reference, error = error).to_string()
                                        })).map_err(|error| error.to_string())
                                    }).await
                                }
                                Err(error) => Err(error),
                            };
                            match discovered {
                                Ok((artifacts, complete)) => results.extend(discovery_records(&name, artifacts, complete)),
                                Err(error) => {
                                    writeln!(diagnostics, "{}", json!({
                                        "warn": t!("rpc.operation", registry = name, error = error).to_string()
                                    })).map_err(|error| error.to_string())?;
                                },
                            }
                        }
                        Ok(Value::Array(results))
                    }
                }
            }
            "dsc_invoke"
                if initialized && !shutting_down && request["params"]["operation"] == "install" =>
            {
                match read_settings() {
                    Ok(settings) => invoke_install(&request["params"], input, output,
                        settings.registries, secret_service, &mut callback_id,
                        crate::oci::retry_deadline(started, crate::oci::EXTENSION_TIMEOUT)).await,
                    Err(error) => Err(error),
                }
            }
            "shutdown" if initialized && !shutting_down => {
                shutting_down = true;
                Ok(Value::Null)
            }
            _ => Err(t!("rpc.invalid").to_string()),
        };
        let response = match result {
            Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
            Err(error) => {
                json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32001, "message": error}})
            }
        };
        write(output, &response)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::oci::tests::{RETRY_DELAY, RegistryServer, routes};

    #[tokio::test]
    async fn duplicate_discovery_identities_do_not_get_pins() {
        let mut fixture = routes(false);
        let second: Vec<_> = fixture.iter().filter(|(path, _)| path.contains("/dsc/resource/test.oci/"))
            .map(|(path, response)| (path.replace("/dsc/resource/test.oci/", "/dsc/resource/second/"), response.clone()))
            .collect();
        fixture.extend(second);
        fixture.get_mut("/v2/_catalog?n=100").unwrap().1 =
            json!({"repositories":["dsc/resource/test.oci","dsc/resource/second"]}).to_string().into_bytes();
        let server = RegistryServer::new(fixture, None);
        let cache = tempfile::tempdir().unwrap();
        for _ in 0..2 {
            let (artifacts, complete) = crate::oci::discover_with_pins(&server.url, None, 0, Instant::now(),
                Some(cache.path()), false, |_, _, error| panic!("{error}")).await.unwrap();
            assert!(complete);
            let records = discovery_records("registry", artifacts, complete);
            assert_eq!(records.len(), 2);
            assert!(records.iter().all(|record| record.get("installContext").is_none()));
        }

        #[tokio::test]
        async fn partial_discovery_keeps_metadata_without_pinning_it() {
            let mut fixture = routes(false);
            fixture.get_mut("/v2/_catalog?n=100").unwrap().1 =
                json!({"repositories":["dsc/resource/test.oci","dsc/resource/unavailable"]}).to_string().into_bytes();
            let server = RegistryServer::new(fixture, None);
            for cache in [None, Some(tempfile::tempdir().unwrap())] {
                let (artifacts, complete) = crate::oci::discover_with_pins(&server.url, None, 0, Instant::now(),
                    cache.as_ref().map(|root| root.path()), false, |_, _, _| Ok(())).await.unwrap();
                assert!(!complete);
                let records = discovery_records("registry", artifacts, complete);
                assert_eq!(records.len(), 1);
                assert_eq!(records[0]["resourceMetadata"]["type"], "Test.Oci/Example");
                assert!(records[0].get("installContext").is_none());
            }
        }
    }
    use std::io::Cursor;

    fn settings(registries: BTreeMap<String, Registry>) -> Settings {
        Settings { registries, ..Settings::default() }
    }

    #[tokio::test]
    async fn install_uses_registered_registry_and_reverse_secret_authentication() {
        use crate::install::tests::{install_routes, test_archive};
        for authenticated in [false, true] {
            let token = "private-installer-token";
            let server = RegistryServer::new(install_routes(test_archive("implementation")),
                authenticated.then_some(token));
            let cache = tempfile::tempdir().unwrap();
            let registry = Registry {
                location: server.url.clone(),
                authentication: authenticated.then(|| Authentication {
                    secret_name: "access".into(), secret_vault: Some("registry-vault".into()),
                }),
                retries: None,
            };
            let mut requests = vec![
                json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"hostServices":["secret.get"]}}),
                json!({"jsonrpc":"2.0","id":2,"method":"dsc_invoke","params":{
                    "operation":"install", "cache":cache.path(),
                    "input":{"type":"Test.Oci/Example","version":"1.0.0","registry":"production"}
                }}),
            ];
            if authenticated {
                requests.push(json!({"jsonrpc":"2.0","id":"oci-secret-1","result":{"secureString":token}}));
            }
            requests.extend([
                json!({"jsonrpc":"2.0","id":3,"method":"shutdown"}),
                json!({"jsonrpc":"2.0","method":"exit"}),
            ]);
            let mut input = Cursor::new(requests.iter().map(|request| format!("{request}\n")).collect::<String>());
            let mut output = Vec::new();
            serve_with_settings(&mut input, &mut output, &mut Vec::new(),
                || Ok(settings(BTreeMap::from([("production".into(), registry.clone())])))).await.unwrap();
            let output = String::from_utf8(output).unwrap();
            assert!(!output.contains(token));
            let messages: Vec<Value> = output.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
            let result = messages.iter().find(|message| message["id"] == 2).unwrap();
            assert!(result.get("error").is_none(), "{result}");
            assert!(std::path::Path::new(result["result"]["manifestPath"].as_str().unwrap()).is_file());
            if authenticated {
                let callback = messages.iter().find(|message| message["method"] == "secret.get").unwrap();
                assert_eq!(callback["params"], json!({"name":"access","vault":"registry-vault"}));
            }
        }
    }

    #[tokio::test]
    async fn install_does_not_contact_unregistered_registries_or_bypass_missing_secret_service() {
        for registered in [false, true] {
            let server = RegistryServer::new(routes(false), None);
            let registry = Registry {
                location: server.url.clone(),
                authentication: Some(Authentication { secret_name: "access".into(), secret_vault: None }),
                retries: None,
            };
            let mut requests = Cursor::new([
                json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"hostServices":[]}}),
                json!({"jsonrpc":"2.0","id":2,"method":"dsc_invoke","params":{
                    "operation":"install", "cache":std::env::temp_dir(),
                    "input":{"type":"Test.Oci/Example","version":"1.0.0","registry":"production"}
                }}),
                json!({"jsonrpc":"2.0","id":3,"method":"shutdown"}),
                json!({"jsonrpc":"2.0","method":"exit"}),
            ].iter().map(|request| format!("{request}\n")).collect::<String>());
            let mut output = Vec::new();
            serve_with_settings(&mut requests, &mut output, &mut Vec::new(), || Ok(settings(if registered {
                BTreeMap::from([("production".into(), registry.clone())])
            } else { BTreeMap::new() }))).await.unwrap();
            let output = String::from_utf8(output).unwrap();
            let response = output.lines().map(|line| serde_json::from_str::<Value>(line).unwrap())
                .find(|response| response["id"] == 2).unwrap();
            assert_eq!(response["error"]["code"], -32001);
            assert!(server.requests.lock().unwrap().is_empty());
        }
    }

    #[tokio::test]
    async fn redacts_credentials_reflected_in_catalog_and_tag_warnings() {
        let token = "reflected$credential";
        for catalog in [true, false] {
            let mut registry_routes = routes(false);
            if catalog {
                registry_routes.get_mut("/v2/_catalog?n=100").unwrap().1 =
                    serde_json::to_vec(&json!({"repositories":[
                        "dsc/resource/test.oci", format!("dsc/resource/{token}")
                    ]})).unwrap();
            } else {
                registry_routes.get_mut("/v2/dsc/resource/test.oci/tags/list?n=100").unwrap().1 =
                    serde_json::to_vec(&json!({
                        "name":"dsc/resource/test.oci", "tags":[token, "example-1.0.0"]
                    })).unwrap();
            }
            let server = RegistryServer::new(registry_routes, Some(token));
            let registries = BTreeMap::from([("authenticated".into(), Registry {
                location: server.url.clone(),
                authentication: Some(Authentication { secret_name: "access".into(), secret_vault: None }),
                retries: None,
            })]);
            let requests = [
                json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"hostServices":["secret.get"]}}),
                json!({"jsonrpc":"2.0","id":2,"method":"dsc_invoke","params":{"operation":"discover"}}),
                json!({"jsonrpc":"2.0","id":"oci-secret-1","result":{"secureString":token}}),
                json!({"jsonrpc":"2.0","id":3,"method":"shutdown"}),
                json!({"jsonrpc":"2.0","method":"exit"}),
            ];
            let mut input = Cursor::new(requests.iter().map(|request| format!("{request}\n")).collect::<String>());
            let mut output = Vec::new();
            let mut diagnostics = Vec::new();
            serve_with_settings(&mut input, &mut output, &mut diagnostics, || Ok(settings(registries.clone()))).await.unwrap();
            let output = String::from_utf8(output).unwrap();
            let response: Value = output.lines().map(|line| serde_json::from_str::<Value>(line).unwrap())
                .find(|response| response["id"] == 2).unwrap();
            assert_eq!(response["result"].as_array().unwrap().len(), 1);
            let diagnostics = String::from_utf8(diagnostics).unwrap();
            assert!(diagnostics.contains("[redacted]"));
            assert!(diagnostics.contains("authenticated"));
            assert!(!diagnostics.contains(token));
            assert!(!output.contains(token));
        }
    }

    #[tokio::test]
    async fn discovery_applies_each_registry_retry_budget() {
        let catalog = "/v2/_catalog?n=100";
        let disabled = RegistryServer::new(routes(false), None);
        let enabled = RegistryServer::new(routes(false), None);
        for server in [&disabled, &enabled] {
            server.throttled.lock().unwrap().insert(catalog.into(), 1);
        }

        let registries = BTreeMap::from([
            ("disabled".into(), Registry { location: disabled.url.clone(), authentication: None, retries: Some(0) }),
            ("enabled".into(), Registry { location: enabled.url.clone(), authentication: None, retries: Some(1) }),
        ]);
        let requests = [
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"hostServices":[]}}),
            json!({"jsonrpc":"2.0","id":2,"method":"dsc_invoke","params":{"operation":"discover"}}),
            json!({"jsonrpc":"2.0","id":3,"method":"shutdown"}),
            json!({"jsonrpc":"2.0","method":"exit"}),
        ];
        let mut input = Cursor::new(requests.iter().map(|request| format!("{request}\n")).collect::<String>());
        let mut output = Vec::new();
        let mut diagnostics = Vec::new();
        serve_with_settings(&mut input, &mut output, &mut diagnostics, || Ok(settings(registries.clone()))).await.unwrap();
        let response: Value = String::from_utf8(output).unwrap().lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .find(|response| response["id"] == 2).unwrap();
        let results = response["result"].as_array().unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0]["registry"], "enabled");
        assert!(String::from_utf8(diagnostics).unwrap().contains(&t!("oci.rateLimited", retries = 0).to_string()));
        for (server, expected) in [(&disabled, 1), (&enabled, 2)] {
            assert_eq!(server.requests.lock().unwrap().iter().filter(|path| *path == catalog).count(), expected);
        }
    }

    #[tokio::test]
    async fn discovery_shares_retry_time_across_registries_and_resets_per_call() {
        let first = RegistryServer::new(routes(false), None);
        let throttled = RegistryServer::new(routes(false), None);
        let healthy = RegistryServer::new(routes(false), None);
        let catalog = "/v2/_catalog?n=100";
        first.throttled.lock().unwrap().insert(catalog.into(), 1);
        throttled.throttled.lock().unwrap().insert(catalog.into(), 4);
        let registries = [
            ("first", &first), ("throttled", &throttled), ("unthrottled", &healthy),
        ].into_iter().map(|(name, server)| (name.into(), Registry {
            location: server.url.clone(), authentication: None, retries: Some(2),
        })).collect::<BTreeMap<_, _>>();
        let messages = [
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"hostServices":[]}}),
            json!({"jsonrpc":"2.0","id":2,"method":"dsc_invoke","params":{"operation":"discover"}}),
            json!({"jsonrpc":"2.0","id":3,"method":"dsc_invoke","params":{"operation":"discover"}}),
            json!({"jsonrpc":"2.0","id":4,"method":"shutdown"}),
            json!({"jsonrpc":"2.0","method":"exit"}),
        ];
        let mut input = Cursor::new(messages.iter().map(|request| format!("{request}\n")).collect::<String>());
        let mut output = Vec::new();
        let mut diagnostics = Vec::new();
        RETRY_DELAY.scope(Duration::from_millis(500),
            serve_with_settings(&mut input, &mut output, &mut diagnostics, || Ok(Settings {
                registries: registries.clone(),
                discover_total_retry_timeout_seconds: Some(2),
            }))).await.unwrap();
        let responses: Vec<Value> = String::from_utf8(output).unwrap().lines()
            .map(|line| serde_json::from_str(line).unwrap()).collect();
        let registries_in = |index: usize| responses[index]["result"].as_array().unwrap().iter()
            .map(|result| result["registry"].as_str().unwrap()).collect::<Vec<_>>();
        assert_eq!(registries_in(1), ["first", "unthrottled"]);
        assert_eq!(registries_in(2), ["first", "throttled", "unthrottled"]);
        assert!(String::from_utf8(diagnostics).unwrap().contains(&t!("oci.retryDeadline").to_string()));
        let count = |server: &RegistryServer| server.requests.lock().unwrap().iter().filter(|path| *path == catalog).count();
        assert_eq!(count(&first), 3);
        assert_eq!(count(&throttled), 5);
        assert_eq!(count(&healthy), 2);
    }

    #[tokio::test]
    async fn install_applies_the_registry_retry_budget() {
        use crate::install::tests::{install_routes, test_archive};
        for retries in [0, 1] {
            let routes = install_routes(test_archive("implementation"));
            let child = routes.keys().find(|path| path.contains("/manifests/sha256:")).unwrap().clone();
            let server = RegistryServer::new(routes, None);
            server.throttled.lock().unwrap().insert(child.clone(), 1);
            let cache = tempfile::tempdir().unwrap();
            let registry = Registry { location: server.url.clone(), authentication: None, retries: Some(retries) };
            let requests = [
                json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"hostServices":[]}}),
                json!({"jsonrpc":"2.0","id":2,"method":"dsc_invoke","params":{
                    "operation":"install", "cache":cache.path(),
                    "input":{"type":"Test.Oci/Example","version":"1.0.0","registry":"production"}
                }}),
                json!({"jsonrpc":"2.0","id":3,"method":"shutdown"}),
                json!({"jsonrpc":"2.0","method":"exit"}),
            ];
            let mut input = Cursor::new(requests.iter().map(|request| format!("{request}\n")).collect::<String>());
            let mut output = Vec::new();
            serve_with_settings(&mut input, &mut output, &mut Vec::new(),
                || Ok(Settings {
                    registries: BTreeMap::from([("production".into(), registry.clone())]),
                    discover_total_retry_timeout_seconds: Some(0),
                })).await.unwrap();
            let response = String::from_utf8(output).unwrap().lines()
                .map(|line| serde_json::from_str::<Value>(line).unwrap())
                .find(|response| response["id"] == 2).unwrap();
            if retries == 0 {
                assert_eq!(response["error"]["message"], t!("oci.rateLimited", retries = 0).to_string());
            } else {
                assert!(response["result"]["manifestPath"].is_string(), "{response}");
            }
            assert_eq!(server.requests.lock().unwrap().iter().filter(|path| **path == child).count(), retries as usize + 1);
        }
    }

    #[tokio::test]
    async fn rejects_valid_annotations_that_reflect_credentials_before_publishing() {
        let token = "reflected$credential";
        for annotation in ["org.opencontainers.image.description", "com.microsoft.dsc.publisher"] {
            let mut registry_routes = routes(false);
            let body = &mut registry_routes.get_mut("/v2/dsc/resource/test.oci/manifests/example-1.0.0").unwrap().1;
            let mut index: Value = serde_json::from_slice(body).unwrap();
            index["annotations"][annotation] = json!(format!("Reflected value: {token}"));
            *body = serde_json::to_vec(&index).unwrap();
            let reflected = RegistryServer::new(registry_routes, Some(token));
            let healthy = RegistryServer::new(routes(false), None);
            let registries = BTreeMap::from([
                ("authenticated".into(), Registry {
                    location: reflected.url.clone(),
                    authentication: Some(Authentication { secret_name: "access".into(), secret_vault: None }),
                    retries: None,
                }),
                ("healthy".into(), Registry { location: healthy.url.clone(), authentication: None, retries: None }),
            ]);
            let requests = [
                json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"hostServices":["secret.get"]}}),
                json!({"jsonrpc":"2.0","id":2,"method":"dsc_invoke","params":{"operation":"discover"}}),
                json!({"jsonrpc":"2.0","id":"oci-secret-1","result":{"secureString":token}}),
                json!({"jsonrpc":"2.0","id":3,"method":"shutdown"}),
                json!({"jsonrpc":"2.0","method":"exit"}),
            ];
            let mut input = Cursor::new(requests.iter().map(|request| format!("{request}\n")).collect::<String>());
            let mut output = Vec::new();
            let mut diagnostics = Vec::new();
            serve_with_settings(&mut input, &mut output, &mut diagnostics, || Ok(settings(registries.clone()))).await.unwrap();
            let output = String::from_utf8(output).unwrap();
            let response: Value = output.lines().map(|line| serde_json::from_str::<Value>(line).unwrap())
                .find(|response| response["id"] == 2).unwrap();
            let resources = response["result"].as_array().unwrap();
            assert_eq!(resources.len(), 1);
            assert_eq!(resources[0]["registry"], "healthy");
            assert_eq!(resources[0]["resourceMetadata"]["description"], "Index annotation description");
            let diagnostics = String::from_utf8(diagnostics).unwrap();
            assert!(diagnostics.contains("authenticated"));
            assert!(diagnostics.contains("Registry metadata contains a resolved credential"));
            assert!(!diagnostics.contains(token));
            assert!(!output.contains(token));
        }
    }

    #[tokio::test]
    async fn retains_healthy_registries_before_and_after_catalog_metadata_and_secret_failures() {
        for secret_service in [false, true] {
            let healthy = RegistryServer::new(routes(false), None);
            let unavailable = RegistryServer::new(routes(false), Some("sensitive"));
            let malformed = RegistryServer::new(routes(true), None);
            let anonymous = Registry {
                location: healthy.url.clone(),
                authentication: None,
                retries: None,
            };
            let registries = BTreeMap::from([
                ("a-healthy".into(), anonymous.clone()),
                (
                    "b-unavailable".into(),
                    Registry {
                        location: unavailable.url.clone(),
                        ..anonymous.clone()
                    },
                ),
                (
                    "c-metadata".into(),
                    Registry {
                        location: malformed.url.clone(),
                        ..anonymous.clone()
                    },
                ),
                (
                    "d-secret".into(),
                    Registry {
                        authentication: Some(Authentication {
                            secret_name: "access".into(),
                            secret_vault: None,
                        }),
                        ..anonymous.clone()
                    },
                ),
                ("e-healthy".into(), anonymous),
            ]);
            let services = if secret_service {
                vec!["secret.get"]
            } else {
                Vec::new()
            };
            let mut requests = vec![
                json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"hostServices":services}}),
                json!({"jsonrpc":"2.0","id":2,"method":"dsc_invoke","params":{"operation":"discover"}}),
            ];
            if secret_service {
                requests.push(json!({
                    "jsonrpc":"2.0","id":"oci-secret-1",
                    "error":{"code":-1,"message":"sensitive"}
                }));
            }
            requests.extend([
                json!({"jsonrpc":"2.0","id":3,"method":"shutdown"}),
                json!({"jsonrpc":"2.0","method":"exit"}),
            ]);
            let mut input = Cursor::new(
                requests
                    .into_iter()
                    .map(|request| format!("{request}\n"))
                    .collect::<String>(),
            );
            let mut output = Vec::new();
            let mut diagnostics = Vec::new();
            serve_with_settings(&mut input, &mut output, &mut diagnostics, || {
                Ok(settings(registries.clone()))
            })
            .await
            .unwrap();

            let output = String::from_utf8(output).unwrap();
            let responses: Vec<Value> = output
                .lines()
                .map(|line| serde_json::from_str(line).unwrap())
                .collect();
            let discovered = responses
                .iter()
                .find(|response| response["id"] == 2)
                .unwrap()["result"]
                .as_array()
                .unwrap();
            let names: Vec<_> = discovered
                .iter()
                .map(|result| result["registry"].as_str().unwrap())
                .collect();
            assert_eq!(names, ["a-healthy", "e-healthy"]);
            assert_eq!(discovered[0]["resourceMetadata"]["capabilities"], json!(["get", "set", "test"]));
            assert!(discovered[0].get("manifestContent").is_none());
            assert_eq!(
                responses
                    .iter()
                    .filter(|response| response["method"] == "secret.get")
                    .count(),
                usize::from(secret_service)
            );
            let diagnostics = String::from_utf8(diagnostics).unwrap();
            let warnings: Vec<Value> = diagnostics
                .lines()
                .map(|line| serde_json::from_str(line).unwrap())
                .collect();
            assert_eq!(warnings.len(), 3);
            assert!(
                warnings[0]["warn"]
                    .as_str()
                    .unwrap()
                    .contains("b-unavailable")
            );
            assert!(warnings[1]["warn"].as_str().unwrap().contains("c-metadata"));
            assert!(
                warnings[1]["warn"]
                    .as_str()
                    .unwrap()
                    .contains("dsc/resource/test.oci:example-1.0.0")
            );
            assert!(warnings[2]["warn"].as_str().unwrap().contains("d-secret"));
            assert!(!output.contains("sensitive"));
            assert!(!diagnostics.contains("sensitive"));
        }
    }

    #[test]
    fn reverse_secret_preserves_name_and_optional_vault_without_echoing_value() {
        let auth = Authentication {
            secret_name: "access".into(),
            secret_vault: Some("vault".into()),
        };
        let mut input = Cursor::new(b"{\"jsonrpc\":\"2.0\",\"id\":\"oci-secret-1\",\"result\":{\"secureString\":\"token\"}}\n");
        let mut output = Vec::new();
        assert_eq!(secret(&mut input, &mut output, &auth, 1).unwrap(), "token");
        let request: Value = serde_json::from_slice(&output).unwrap();
        assert_eq!(request["params"], json!({"name":"access","vault":"vault"}));
        assert!(!String::from_utf8(output).unwrap().contains("token"));
    }

    #[test]
    fn rejects_secret_errors_wrong_ids_and_objects_without_leaking_diagnostics() {
        let auth = Authentication {
            secret_name: "access".into(),
            secret_vault: None,
        };
        for response in [
            json!({"id":"wrong","result":{"secureString":"sensitive"}}),
            json!({"id":"oci-secret-1","result":{"secureObject":{"password":"sensitive"}}}),
            json!({"id":"oci-secret-1","error":{"code":-1,"message":"sensitive"}}),
        ] {
            let mut response = response;
            response["jsonrpc"] = json!("2.0");
            let mut input = Cursor::new(format!("{response}\n"));
            let mut output = Vec::new();
            let error = secret(&mut input, &mut output, &auth, 1).unwrap_err();
            assert!(!error.contains("sensitive"));
            let request: Value = serde_json::from_slice(&output).unwrap();
            assert!(request["params"].get("vault").is_none());
        }
    }
}

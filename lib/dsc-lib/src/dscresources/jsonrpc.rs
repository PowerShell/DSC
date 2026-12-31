// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Write},
    num::NonZeroU64,
    path::Path,
    process::{Child, Command, Stdio},
    sync::{Arc, atomic::{AtomicBool, Ordering}, mpsc::{self, Receiver}},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use rust_i18n::t;
use serde_json::{Value, json};
use dsc_lib_jsonrpc::MAX_REQUEST_BYTES;

use crate::{
    DscError,
    configure::{config_doc::ExecutionKind, context::Context},
    discovery::{DiscoveryExtensionCache, command_discovery::current_extensions},
    progress::{ProgressBar, ResourceProgress, ResourceProgressScope},
    util::canonicalize_which,
    settings::{DscSettingsResolvedField, DscSettingsScope},
    types::{ExitCodesMap, FullyQualifiedTypeName},
    extensions::{dscextension::DscExtension, secret::resolve_secret},
};
use super::{
    command_resource::{TraceLevel, log_redacted_stderr_line, log_stderr_line, verify_executable_is_invokable},
    dscresource::{DscResource, redact},
    resource_manifest::{JsonRpc, ReturnKind},
};

#[derive(Debug, Default)]
pub(crate) struct ProcessPool {
    processes: HashMap<String, RpcProcess>,
    failed: bool,
}

fn protocol_error() -> DscError {
    DscError::Operation(t!("dscresources.jsonrpc.protocolError").to_string())
}

pub(crate) fn request_too_large(resource: &DscResource, operation: &str, context: &Context) -> DscError {
    let resource = context.target_resource.as_ref().unwrap_or(resource);
    DscError::Operation(t!("dscresources.jsonrpc.requestTooLarge",
        resource = resource.type_name, operation = operation, limit = MAX_REQUEST_BYTES).to_string())
}

const INITIAL_REQUEST_ID: u64 = 1;

struct SerializedRequest {
    id: u64,
    bytes: Vec<u8>,
}

fn serialize_request(id: u64, method: &str, params: Option<Value>) -> Result<SerializedRequest, DscError> {
    let mut request = json!({"jsonrpc": "2.0", "id": id, "method": method});
    if let Some(params) = params { request["params"] = params; }
    Ok(SerializedRequest { id, bytes: serde_json::to_vec(&request)? })
}

impl ProcessPool {
    pub(crate) fn finish(&mut self) -> Result<(), DscError> {
        let mut failure = None;
        for (_, mut process) in self.processes.drain() {
            if let Err(err) = process.shutdown() {
                if failure.is_none() {
                    failure = Some(err);
                } else {
                    tracing::warn!("{err}");
                }
            }
        }
        self.failed = false;
        failure.map_or(Ok(()), Err)
    }

    fn invoke(&mut self, resource: &DscResource, operation: &str, input: Option<&str>, schema_kind: Option<&str>, context: &Context, redact_diagnostics: bool) -> Result<Option<Value>, DscError> {
        if self.failed {
            return Err(DscError::Operation(t!("dscresources.jsonrpc.runFailed").to_string()));
        }
        let result = self.invoke_inner(resource, operation, input, schema_kind, context, redact_diagnostics);
        if result.is_err() {
            self.failed = true;
        }
        result
    }

    fn invoke_inner(&mut self, resource: &DscResource, operation: &str, input: Option<&str>, schema_kind: Option<&str>, context: &Context, redact_diagnostics: bool) -> Result<Option<Value>, DscError> {
        for process in self.processes.values_mut() {
            process.check_alive()?;
        }
        let manifest = resource.manifest.as_ref().ok_or_else(|| DscError::MissingManifest(resource.type_name.to_string()))?;
        let rpc = manifest.jsonrpc.as_ref().ok_or_else(protocol_error)?;
        manifest.validate_transport()?;
        let target = context.target_resource.as_ref();
        let resource_type = target.map_or(&resource.type_name, |target| &target.type_name);
        let target_descriptor = target.map(|target| json!({
            "type": target.type_name,
            "version": target.version,
            "path": target.path,
            "directory": target.directory,
            "manifest": target.manifest,
            "adaptedManifest": target.adapted_manifest,
            "adaptedContent": target.adapted_content,
            "schema": target.schema,
        }));
        let mut params = json!({
            "operation": operation,
            "executionType": if matches!(operation, "set" | "whatIf" | "delete")
                && context.execution_type == ExecutionKind::WhatIf { "whatIf" } else { "actual" },
            "resourceType": resource_type,
            "context": { "targetResource": target_descriptor },
        });
        if let Some(input) = input.filter(|input| !input.is_empty()) {
            let properties: Value = serde_json::from_str(input)?;
            if !properties.is_object() {
                return Err(protocol_error());
            }
            params["properties"] = properties;
        }
        if let Some(kind) = schema_kind {
            params["context"]["schemaKind"] = json!(kind);
        }
        let key = if context.reuse_resources && context.reuse_resource {
            Some(serde_json::to_string(&(
                &resource.type_name, &resource.version, &resource.path, &resource.directory,
                manifest, &context.security_context,
            ))?)
        } else {
            None
        };
        // A fresh process consumes one ID for initialize before the first invocation.
        let id = key.as_ref().and_then(|key| self.processes.get(key))
            .map_or(INITIAL_REQUEST_ID + 1, |process| process.next_id);
        let request = serialize_request(id, "dsc_invoke", Some(params))?;
        if request.bytes.len() > MAX_REQUEST_BYTES {
            return Ok(None);
        }

        let target_lease = crate::cache::protect_resource(target.and_then(|target| target.cache_path()))?;
        if let Some(key) = key {
            let process = match self.processes.entry(key) {
                std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::hash_map::Entry::Vacant(entry) => entry.insert(RpcProcess::start(resource, rpc, context, redact_diagnostics)?),
            };
            if redact_diagnostics {
                // A reused process may emit diagnostics for this request after it returns.
                process.redact_diagnostics.store(true, Ordering::Release);
            }
            if process._cache_lease.is_none() {
                process._cache_lease = target_lease;
            }
            process.request_serialized("dsc_invoke", request, process.request_timeout, Some(context)).map(Some)
        } else {
            let mut process = RpcProcess::start(resource, rpc, context, redact_diagnostics)?;
            let result = process.request_serialized("dsc_invoke", request, process.request_timeout, Some(context));
            let cleanup = process.shutdown();
            match (result, cleanup) {
                (Err(err), cleanup) => {
                    if let Err(cleanup) = cleanup { tracing::warn!("{cleanup}"); }
                    Err(err)
                },
                (Ok(_), Err(err)) => Err(err),
                (Ok(value), Ok(())) => Ok(Some(value)),
            }
        }
    }
}

impl Drop for ProcessPool {
    fn drop(&mut self) {
        if let Err(err) = self.finish() {
            tracing::warn!("{err}");
        }
    }
}

#[derive(Debug)]
struct RpcProcess {
    _cache_lease: Option<std::fs::File>,
    child: Child,
    writer: Option<mpsc::Sender<WriteRequest>>,
    stdout: Receiver<std::io::Result<Option<String>>>,
    readers: Vec<JoinHandle<()>>,
    next_id: u64,
    initialized: bool,
    terminated: bool,
    request_timeout: u64,
    shutdown_timeout: u64,
    type_name: FullyQualifiedTypeName,
    exit_codes: ExitCodesMap,
    deadline: Option<Instant>,
    reverse_requests: bool,
    redact_diagnostics: Arc<AtomicBool>,
}

type WriteRequest = (Vec<u8>, mpsc::SyncSender<std::io::Result<()>>);

fn lifecycle_timeout(setting: &DscSettingsResolvedField<NonZeroU64>, manifest: Option<u64>) -> u64 {
    if setting.scope == DscSettingsScope::Default {
        manifest.unwrap_or(setting.value.get())
    } else {
        setting.value.get()
    }
}

impl RpcProcess {
    fn start(resource: &DscResource, rpc: &JsonRpc, context: &Context, redact_diagnostics: bool) -> Result<Self, DscError> {
        let cache_lease = crate::cache::use_resource(resource.cache_path())?;
        let exit_codes = resource.manifest.as_ref().ok_or_else(protocol_error)?.exit_codes.clone();
        let mut process = Self::spawn(&resource.type_name, resource.directory.as_deref(), rpc, context, exit_codes, redact_diagnostics)?;
        process._cache_lease = cache_lease;
        process.reverse_requests = true;
        let result = process.initialize(rpc, context)?;
        if let Some(operations) = result.get("operations") {
            let Some(operations) = operations.as_array() else { return Err(protocol_error()); };
            if operations.iter().any(|operation| !operation.is_string()) { return Err(protocol_error()); }
            let manifest = serde_json::to_value(resource.manifest.as_ref())?;
            let declared: Vec<&str> = ["get", "set", "whatIf", "test", "delete", "export", "validate", "resolve"]
                .into_iter().filter(|name| manifest.get(*name).is_some_and(|value| !value.is_null())).collect();
            if declared.iter().any(|name| !operations.contains(&json!(name)))
                || operations.iter().any(|name| !declared.iter().any(|declared| name.as_str() == Some(declared))
                    && !(name == "schema" && manifest.pointer("/schema/command").is_some()))
            {
                tracing::warn!("{}", t!("dscresources.jsonrpc.operationsMismatch", resource = resource.type_name));
            }
        }
        Ok(process)
    }

    fn spawn(type_name: &FullyQualifiedTypeName, directory: Option<&Path>, rpc: &JsonRpc,
        context: &Context, exit_codes: ExitCodesMap, redact_diagnostics: bool) -> Result<Self, DscError>
    {
        let executable = canonicalize_which(&rpc.executable, directory)?;
        verify_executable_is_invokable(std::path::Path::new(&executable))?;
        let mut command = Command::new(&executable);
        command.envs(crate::settings::global::inherited_resource_environment()?);
        // Only the context of this invocation says whether the process runs in what-if mode
        command.env_remove(super::command_resource::DSC_CONFIG_WHAT_IF);
        if context.execution_type == ExecutionKind::WhatIf {
            command.env("DSC_RESOURCE_INSTALL_FORBIDDEN", "1");
            command.env(super::command_resource::DSC_CONFIG_WHAT_IF, "1");
        }
        command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        if let Some(args) = &rpc.args { command.args(args); }
        if let Some(directory) = directory { command.current_dir(directory); }
        if !context.reuse_resources { command.env("DSC_RESOURCE_REUSE_FORBIDDEN", "1"); }
        if let Some(root) = &context.config_root { command.env("DSC_CONFIG_ROOT", root); }
        if !context.config_resource_stack.is_empty() {
            command.env(super::config_resource::CONFIG_RESOURCE_STACK_ENV, json!(context.config_resource_stack).to_string());
        }
        command.env_remove("DEBUG_DSC");
        let mut child = command.spawn().map_err(|err| DscError::CommandOperation(err.to_string(), executable))?;
        let mut stdin = child.stdin.take().ok_or_else(protocol_error)?;
        let stdout = child.stdout.take().ok_or_else(protocol_error)?;
        let stderr = child.stderr.take().ok_or_else(protocol_error)?;
        let (sender, receiver) = mpsc::sync_channel(32);
        let (writer, writes) = mpsc::channel::<WriteRequest>();
        let stdin_writer = thread::spawn(move || {
            for (bytes, completion) in writes {
                let result = (|| {
                    stdin.write_all(&bytes)?;
                    stdin.write_all(b"\n")?;
                    stdin.flush()
                })();
                let failed = result.is_err();
                if completion.send(result).is_err() || failed { break; }
            }
        });
        let stdout_reader = thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                let mut line = String::new();
                let event = match reader.read_line(&mut line) {
                    Ok(0) => Ok(None),
                    Ok(_) if line.ends_with('\n') => Ok(Some(line)),
                    Ok(_) => Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof)),
                    Err(err) => Err(err),
                };
                let finished = !matches!(&event, Ok(Some(_)));
                if sender.send(event).is_err() || finished { break; }
            }
        });
        let pid = child.id();
        let dispatcher = tracing::dispatcher::get_default(Clone::clone);
        let redact_diagnostics = Arc::new(AtomicBool::new(redact_diagnostics));
        let redact_stderr = Arc::clone(&redact_diagnostics);
        let stderr_reader = thread::spawn(move || tracing::dispatcher::with_default(&dispatcher, || {
            for line in BufReader::new(stderr).lines() {
                match line {
                    Ok(line) => {
                        if redact_stderr.load(Ordering::Acquire) {
                            log_redacted_stderr_line(&line, &t!("dscresources.jsonrpc.redactedDiagnostic"), TraceLevel::Warn);
                            continue;
                        }
                        let diagnostic = log_stderr_line(&pid, &line);
                        if !diagnostic.is_empty() { tracing::warn!(pid, "{diagnostic}"); }
                    },
                    Err(err) => { tracing::warn!(pid, "{err}"); break; },
                }
            }
        }));
        let settings = crate::settings::global::get_or_init().resolved().resource_timeouts.clone();
        Ok(Self {
            _cache_lease: None,
            child, writer: Some(writer), stdout: receiver, readers: vec![stdin_writer, stdout_reader, stderr_reader],
            next_id: INITIAL_REQUEST_ID, initialized: false, terminated: false,
            request_timeout: if settings.request_timeout_ms.scope == DscSettingsScope::Default {
                rpc.request_timeout_ms.unwrap_or(0)
            } else { settings.request_timeout_ms.value },
            shutdown_timeout: lifecycle_timeout(&settings.shutdown_timeout_ms, rpc.shutdown_timeout_ms),
            type_name: type_name.clone(), exit_codes, deadline: None, reverse_requests: false, redact_diagnostics,
        })
    }

    fn initialize(&mut self, rpc: &JsonRpc, context: &Context) -> Result<Value, DscError> {
        let settings = crate::settings::global::get_or_init().resolved().resource_timeouts.clone();
        let tracing = crate::settings::global::get_or_init().resolved().tracing.clone();
        let mut params = json!({
            "dscVersion": context.dsc_version,
            "protocolVersions": [1],
            "traceLevel": tracing.level.value,
            "traceFormat": tracing.format.value,
            "securityContext": context.security_context,
            "hostServices": if self.reverse_requests { vec!["secret.get"] } else { vec![] },
        });
        if let Some(root) = &context.config_root {
            params["configRoot"] = json!(root);
        } else if let Ok(root) = std::env::var("DSC_CONFIG_ROOT") {
            params["configRoot"] = json!(root);
        }
        let initialize_timeout = lifecycle_timeout(&settings.initialize_timeout_ms, rpc.initialize_timeout_ms);
        let result = self.request("initialize", Some(params), initialize_timeout, Some(context))?;
        if result.get("protocolVersion").and_then(Value::as_u64) != Some(1) {
            self.terminate();
            return Err(protocol_error());
        }
        self.initialized = true;
        Ok(result)
    }

    fn check_alive(&mut self) -> Result<(), DscError> {
        if let Some(status) = self.child.try_wait()? {
            self.terminated = true;
            return Err(DscError::Operation(t!("dscresources.jsonrpc.unexpectedExit",
                resource = self.type_name, status = status).to_string()));
        }
        Ok(())
    }

    fn send(&mut self, bytes: Vec<u8>, deadline: Option<Instant>, method: &str, timeout_ms: u64) -> Result<(), DscError> {
        let (completion, result) = mpsc::sync_channel(1);
        self.writer.as_ref().ok_or_else(protocol_error)?.send((bytes, completion)).map_err(|_| protocol_error())?;
        let write = if let Some(deadline) = deadline {
            result.recv_timeout(deadline.saturating_duration_since(Instant::now())).map_err(|err| match err {
                mpsc::RecvTimeoutError::Timeout => DscError::Operation(t!("dscresources.jsonrpc.timeout",
                    resource = self.type_name, method = method, timeout = timeout_ms).to_string()),
                mpsc::RecvTimeoutError::Disconnected => protocol_error(),
            })?
        } else {
            result.recv().map_err(|_| protocol_error())?
        };
        write?;
        Ok(())
    }

    fn request(&mut self, method: &str, params: Option<Value>, timeout_ms: u64, context: Option<&Context>) -> Result<Value, DscError> {
        self.request_serialized(method, serialize_request(self.next_id, method, params)?, timeout_ms, context)
    }

    fn request_serialized(&mut self, method: &str, request: SerializedRequest, timeout_ms: u64, context: Option<&Context>) -> Result<Value, DscError> {
        let mut progress_scope = if method == "dsc_invoke" {
            context
                .and_then(|context| context.resource_progress.as_ref())
                .map(ProgressBar::begin_resource_request)
        } else {
            None
        };
        let result = self.request_inner(method, request, timeout_ms, context, progress_scope.as_mut());
        drop(progress_scope);
        if result.is_err() && !matches!(&result, Err(DscError::JsonRpc { .. })) {
            self.terminate();
        }
        result
    }

    fn request_inner(&mut self, method: &str, request: SerializedRequest, timeout_ms: u64, context: Option<&Context>,
        mut progress_scope: Option<&mut ResourceProgressScope<'_>>) -> Result<Value, DscError>
    {
        self.check_alive()?;
        match self.stdout.try_recv() {
            Err(mpsc::TryRecvError::Empty) => {},
            _ => return Err(protocol_error()),
        }
        let SerializedRequest { id, bytes } = request;
        if id != self.next_id {
            return Err(protocol_error());
        }
        let providers = if self.reverse_requests && method == "dsc_invoke"
            && context.is_some_and(|context| context.extensions.is_empty()) {
            Some(current_extensions()?)
        } else {
            None
        };
        self.next_id = id.checked_add(1).ok_or_else(protocol_error)?;
        let start = Instant::now();
        let deadline = if timeout_ms == 0 { self.deadline } else {
            Some(start.checked_add(Duration::from_millis(timeout_ms)).ok_or_else(|| DscError::Operation(
                t!("dscresources.jsonrpc.timeoutOutOfRange", timeout = timeout_ms).to_string()
            ))?).map(|deadline| self.deadline.map_or(deadline, |outer| outer.min(deadline)))
        };
        self.send(bytes, deadline, method, timeout_ms)?;
        let mut previous_completed = None;
        let mut previous_total = None;
        loop {
            if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
                return Err(DscError::Operation(t!("dscresources.jsonrpc.timeout",
                    resource = self.type_name, method = method, timeout = timeout_ms).to_string()));
            }
            let event = if let Some(deadline) = deadline {
                let remaining = deadline.saturating_duration_since(Instant::now());
                self.stdout.recv_timeout(remaining).map_err(|err| match err {
                    mpsc::RecvTimeoutError::Timeout => DscError::Operation(t!("dscresources.jsonrpc.timeout",
                        resource = self.type_name, method = method, timeout = timeout_ms).to_string()),
                    mpsc::RecvTimeoutError::Disconnected => protocol_error(),
                })?
            } else {
                self.stdout.recv().map_err(|_| protocol_error())?
            };
            let Some(line) = event.map_err(|_| protocol_error())? else {
                self.check_alive()?;
                return Err(protocol_error());
            };
            let value: Value = serde_json::from_str(&line).map_err(|_| protocol_error())?;
            if !value.is_object() || value["jsonrpc"] != "2.0" { return Err(protocol_error()); }
            if value.get("method").is_some() {
                if value.get("id").is_some() {
                    self.reverse_request(&value, method, context, providers.as_deref(), deadline, timeout_ms)?;
                    continue;
                }
                if method != "dsc_invoke" || value.get("id").is_some()
                    || value.get("result").is_some() || value.get("error").is_some()
                    || !value["params"].is_object() || value["params"]["requestId"].as_u64() != Some(id)
                {
                    return Err(protocol_error());
                }
                let params = &value["params"];
                let message = params["message"].as_str().ok_or_else(protocol_error)?;
                let redacted_message = t!("dscresources.jsonrpc.redactedDiagnostic");
                let message = if self.redact_diagnostics.load(Ordering::Acquire) { redacted_message.as_ref() } else { message };
                match value["method"].as_str() {
                    Some("dsc_trace") => {
                        let pid = self.child.id();
                        match params["level"].as_str() {
                            Some("error") => tracing::error!(pid, "{message}"),
                            Some("warn") => tracing::warn!(pid, "{message}"),
                            Some("info") => tracing::info!(pid, "{message}"),
                            Some("debug") => tracing::debug!(pid, "{message}"),
                            Some("trace") => tracing::trace!(pid, "{message}"),
                            _ => return Err(protocol_error()),
                        }
                    },
                    Some("dsc_progress") => {
                        let number = |name| -> Result<Option<f64>, DscError> {
                            params.get(name).map(|value| value.as_f64()
                                .filter(|number| number.is_finite()).ok_or_else(protocol_error)).transpose()
                        };
                        let completed = number("completed")?;
                        let total = number("total")?;
                        if completed.is_some_and(|value| value < 0.0 || previous_completed.is_some_and(|previous| value < previous))
                            || completed.is_some_and(|value| previous_total.is_some_and(|total| value > total))
                            || total.is_some_and(|value| value <= 0.0 || completed.is_none_or(|completed| completed > value)
                                || previous_total.is_some_and(|previous| value != previous))
                        {
                            return Err(protocol_error());
                        }
                        if completed.is_some() { previous_completed = completed; }
                        if total.is_some() { previous_total = total; }
                        if let Some(progress) = context.and_then(|context| context.resource_progress.as_ref()) {
                            let numbers = (completed.is_some() || total.is_some()).then_some(ResourceProgress {
                                completed: completed.or(previous_completed),
                                total: total.or(previous_total),
                            });
                            if let Some(scope) = progress_scope.as_deref_mut() {
                                scope.mark_emitted();
                            }
                            progress.write_resource_progress(Some(message), numbers);
                        }
                    },
                    _ => return Err(protocol_error()),
                }
                continue;
            }
            if value.get("id").is_none() || value.get("result").is_some() == value.get("error").is_some()
                || (value["id"].as_u64() != Some(id) && !(value["id"].is_null() && value.get("error").is_some()))
            {
                return Err(protocol_error());
            }
            if let Some(error) = value.get("error") {
                let code = error["code"].as_i64().and_then(|code| i32::try_from(code).ok()).ok_or_else(protocol_error)?;
                if value["id"].is_null() && !matches!(code, -32700 | -32600) { return Err(protocol_error()); }
                let message = error["message"].as_str().ok_or_else(protocol_error)?;
                let redact_diagnostics = self.redact_diagnostics.load(Ordering::Acquire);
                let mut message = if redact_diagnostics {
                    t!("dscresources.jsonrpc.redactedDiagnostic").to_string()
                } else { message.to_string() };
                if !redact_diagnostics && code != 0 && !(-32768..=-32000).contains(&code)
                    && let Some(description) = self.exit_codes.get_code(code) {
                        message.push_str(": ");
                        message.push_str(description);
                }
                return Err(DscError::JsonRpc { resource: self.type_name.to_string(), code,
                    message, data: if redact_diagnostics { None } else {
                        error.get("data").map(|data| Box::new(redact(data)))
                    } });
            }
            if value["id"].as_u64() != Some(id) { return Err(protocol_error()); }
            return Ok(value["result"].clone());
        }
    }

    fn reverse_request(&mut self, value: &Value, method: &str, context: Option<&Context>,
        providers: Option<&DiscoveryExtensionCache>, deadline: Option<Instant>, timeout_ms: u64) -> Result<(), DscError>
    {
        let id = &value["id"];
        if !(id.is_string() || id.is_i64() || id.is_u64())
            || !value["method"].is_string() || value.get("result").is_some() || value.get("error").is_some()
        {
            return Err(protocol_error());
        }
        let error = |code, message: String| json!({
            "jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}
        });
        let response = if !self.reverse_requests || method != "dsc_invoke" || value["method"] != "secret.get" {
            error(-32601, t!("extensions.jsonrpc.methodNotFound").to_string())
        } else {
            #[derive(serde::Deserialize)]
            #[serde(deny_unknown_fields)]
            struct SecretRequest {
                name: String,
                vault: Option<String>,
            }
            match serde_json::from_value::<SecretRequest>(value["params"].clone()) {
                Ok(params) if !params.name.is_empty() => {
                    let context = context.ok_or_else(protocol_error)?;
                    let extensions = providers.into_iter().flat_map(|providers| providers.values()).chain(&context.extensions);
                    match resolve_secret(extensions, &params.name, params.vault.as_deref(), context, deadline, true) {
                        Ok(secret) => json!({"jsonrpc": "2.0", "id": id, "result": secret}),
                        Err(_) => {
                            // Provider diagnostics can contain plaintext; don't forward them to the wire.
                            tracing::warn!("{}", t!("extensions.jsonrpc.secretFailed"));
                            error(-32001, t!("extensions.jsonrpc.secretFailed").to_string())
                        },
                    }
                },
                _ => error(-32602, t!("extensions.jsonrpc.invalidParams").to_string()),
            }
        };
        self.send(serde_json::to_vec(&response)?, deadline, method, timeout_ms)
    }

    fn shutdown(&mut self) -> Result<(), DscError> {
        if self.terminated { return Ok(()); }
        self.check_alive()?;
        if !self.initialized { self.terminate(); return Ok(()); }
        let result = self.request("shutdown", None, self.shutdown_timeout, None)?;
        if !result.is_null() { self.terminate(); return Err(protocol_error()); }
        let deadline = Instant::now().checked_add(Duration::from_millis(self.shutdown_timeout)).ok_or_else(|| DscError::Operation(
            t!("dscresources.jsonrpc.timeoutOutOfRange", timeout = self.shutdown_timeout).to_string()
        ))?;
        let deadline = self.deadline.map_or(deadline, |outer| outer.min(deadline));
        self.send(serde_json::to_vec(&json!({"jsonrpc": "2.0", "method": "exit"}))?, Some(deadline), "exit", self.shutdown_timeout)?;
        loop {
            if let Some(status) = self.child.try_wait()? {
                self.terminated = true;
                if !status.success() { return Err(protocol_error()); }
                // Wait for the reader's EOF so scheduling cannot hide trailing output.
                return match self.stdout.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                    Ok(Ok(None)) => Ok(()),
                    Err(mpsc::RecvTimeoutError::Timeout) => Err(DscError::Operation(t!("dscresources.jsonrpc.timeout",
                        resource = self.type_name, method = "exit", timeout = self.shutdown_timeout).to_string())),
                    _ => Err(protocol_error()),
                };
            }
            if Instant::now() >= deadline {
                self.terminate();
                return Err(DscError::Operation(t!("dscresources.jsonrpc.timeout",
                    resource = self.type_name, method = "exit", timeout = self.shutdown_timeout).to_string()));
            }
            thread::sleep(Duration::from_millis(1));
        }
    }

    /// Invoke an extension on a private stdio connection. Secret providers can't call back into
    /// secret resolution, preventing cycles and re-entrant discovery.
    fn invoke_extension(extension: &DscExtension, rpc: &JsonRpc, operation: &str, params: Value,
        context: &Context, deadline: Option<Instant>) -> Result<Value, DscError>
    {
        let manifest = serde_json::from_value::<crate::extensions::extension_manifest::ExtensionManifest>(
            extension.manifest.clone()
        )?;
        let mut process = RpcProcess::spawn(&extension.type_name, Some(&extension.directory), rpc, context, manifest.exit_codes, operation == "secret")?;
        process.deadline = deadline;
        process.reverse_requests = matches!(operation, "discover" | "install");
        process.initialize(rpc, context)?;
        let result = process.request("dsc_invoke", Some(params), process.request_timeout, Some(context));
        let cleanup = process.shutdown();
        match (result, cleanup) {
            (Err(err), cleanup) => {
                if let Err(cleanup) = cleanup {
                    if operation == "secret" {
                        tracing::warn!("{}", t!("extensions.jsonrpc.secretFailed"));
                    } else {
                        tracing::warn!("{cleanup}");
                    }
                }
                Err(err)
            },
            (Ok(_), Err(err)) => Err(err),
            (Ok(value), Ok(())) => Ok(value),
        }
    }

    fn terminate(&mut self) {
        if !self.terminated {
            if let Err(err) = self.child.kill() {
                tracing::warn!("{err}");
            }
            if let Err(err) = self.child.wait() {
                tracing::warn!("{err}");
            }
            self.terminated = true;
        }
    }
}

impl Drop for RpcProcess {
    fn drop(&mut self) {
        self.terminate();
        self.writer.take();
        for reader in self.readers.drain(..) {
            // Descendants may inherit a pipe; never wait indefinitely for its EOF.
            if reader.is_finished() && reader.join().is_err() {
                tracing::warn!("{}", t!("dscresources.jsonrpc.readerFailed"));
            }
        }
    }
}

pub(crate) fn invoke_extension(extension: &DscExtension, rpc: &JsonRpc, operation: &str, params: Value,
    context: &Context, deadline: Option<Instant>) -> Result<Value, DscError>
{
    RpcProcess::invoke_extension(extension, rpc, operation, params, context, deadline)
}

/// Normalize the wire result, or return `None` if the request exceeds the frame limit.
pub(crate) fn invoke(resource: &DscResource, operation: &str, input: Option<&str>, schema_kind: Option<&str>,
    returns: Option<&ReturnKind>, context: &Context, redact_diagnostics: bool) -> Result<Option<(i32, String, String)>, DscError>
{
    let mut pool = context.resource_processes.lock().unwrap();
    let Some(value) = pool.invoke(resource, operation, input, schema_kind, context, redact_diagnostics)? else { return Ok(None); };
    let result = normalize_result(resource, operation, returns, context, value);
    if result.is_err() { pool.failed = true; }
    result.map(Some)
}

fn normalize_result(resource: &DscResource, operation: &str, returns: Option<&ReturnKind>, context: &Context,
    value: Value) -> Result<(i32, String, String), DscError>
{
    let group = match operation {
        "set" | "whatIf" => serde_json::from_value::<Vec<crate::configure::config_result::ResourceSetResult>>(value.clone()).is_ok(),
        "test" => serde_json::from_value::<Vec<crate::configure::config_result::ResourceTestResult>>(value.clone()).is_ok(),
        _ => false,
    };
    if group { return Ok((0, serde_json::to_string(&value)?, String::new())); }
    let stdout = match operation {
        "get" => {
            if !value.is_object() {
                let _: Vec<crate::configure::config_result::ResourceGetResult> =
                    serde_json::from_value(value.clone()).map_err(|_| protocol_error())?;
            }
            serde_json::to_string(&value)?
        },
        "export" => {
            let instances = value.as_array().ok_or_else(protocol_error)?;
            if instances.iter().any(|value| !value.is_object()) { return Err(protocol_error()); }
            let lines: Result<Vec<_>, _> = instances.iter().map(serde_json::to_string).collect();
            lines?.join("\n")
        },
        "set" | "whatIf" | "test" if returns == Some(&ReturnKind::StateAndDiff) => {
            let state = value.get("actualState").ok_or_else(protocol_error)?;
            if !state.is_object() && resource.kind == super::resource_manifest::Kind::Resource { return Err(protocol_error()); }
            let diff = value.get("diff").ok_or_else(protocol_error)?;
            let _: Vec<String> = serde_json::from_value(diff.clone()).map_err(|_| protocol_error())?;
            format!("{}\n{}", serde_json::to_string(state)?, serde_json::to_string(diff)?)
        },
        "set" | "whatIf" | "test" if returns.is_none() && resource.kind == super::resource_manifest::Kind::Resource => {
            if !value.is_null() { return Err(protocol_error()); }
            String::new()
        },
        "delete" if context.execution_type == ExecutionKind::Actual => {
            if !value.is_null() { return Err(protocol_error()); }
            String::new()
        },
        "schema" => {
            if !value.is_object() && !value.is_boolean() { return Err(protocol_error()); }
            serde_json::to_string(&value)?
        },
        "validate" => {
            let _: crate::resources::invoke_result::ValidateResult =
                serde_json::from_value(value.clone()).map_err(|_| protocol_error())?;
            serde_json::to_string(&value)?
        },
        "resolve" => {
            let _: crate::resources::invoke_result::ResolveResult =
                serde_json::from_value(value.clone()).map_err(|_| protocol_error())?;
            serde_json::to_string(&value)?
        },
        "set" | "whatIf" | "test" | "delete" => {
            if !value.is_object() && resource.kind == super::resource_manifest::Kind::Resource { return Err(protocol_error()); }
            serde_json::to_string(&value)?
        },
        _ => serde_json::to_string(&value)?,
    };
    Ok((0, stdout, String::new()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{DscSettings, sources::DSC_SETTINGS_CODE_DEFAULTS};

    #[test]
    fn jsonrpc_lifecycle_timeout_precedence() {
        let mut settings = DscSettings::default();
        let defaults = &settings.resolved().resource_timeouts;
        let raw_defaults = DSC_SETTINGS_CODE_DEFAULTS.resource_timeouts;
        let rpc: JsonRpc = serde_json::from_value(json!({"executable": "dsctest"})).unwrap();
        assert_eq!(raw_defaults.initialize_timeout_ms.map(NonZeroU64::get), Some(1000));
        assert_eq!(raw_defaults.shutdown_timeout_ms.map(NonZeroU64::get), Some(1000));
        assert_eq!(lifecycle_timeout(&defaults.initialize_timeout_ms, rpc.initialize_timeout_ms), 1000);
        assert_eq!(lifecycle_timeout(&defaults.shutdown_timeout_ms, rpc.shutdown_timeout_ms), 1000);

        let rpc: JsonRpc = serde_json::from_value(json!({
            "executable": "dsctest", "initializeTimeoutMS": 300, "shutdownTimeoutMS": 900
        })).unwrap();
        assert_eq!(lifecycle_timeout(&defaults.initialize_timeout_ms, rpc.initialize_timeout_ms), 300);
        assert_eq!(lifecycle_timeout(&defaults.shutdown_timeout_ms, rpc.shutdown_timeout_ms), 900);

        settings.workspace = Some(serde_json::from_value(json!({
            "resourceTimeouts": {"initializeTimeoutMS": 5000, "shutdownTimeoutMS": 5000}
        })).unwrap());
        settings.resolve_all();
        let workspace = &settings.resolved().resource_timeouts;
        assert_eq!(lifecycle_timeout(&workspace.initialize_timeout_ms, rpc.initialize_timeout_ms), 5000);
        assert_eq!(lifecycle_timeout(&workspace.shutdown_timeout_ms, rpc.shutdown_timeout_ms), 5000);
    }
}

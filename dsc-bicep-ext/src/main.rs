// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use clap::Parser;
use dsc_lib::{
    DscManager, configure::{config_doc::ExecutionKind, context::Context}, discovery::discovery_trait::DiscoveryFilter, resources::invoke_result::{GetResult, SetResult}, types::{FullyQualifiedTypeName, ResourceVersionReq},
};
use rust_i18n::{i18n, t};
use std::{env, io, process};
use tonic::{transport::Server, Request, Response, Status};

// Include the generated protobuf code
pub mod proto {
    tonic::include_proto!("extension");
    pub(crate) const FILE_DESCRIPTOR_SET: &[u8] = tonic::include_file_descriptor_set!("bicep");
}

use proto::bicep_extension_server::{BicepExtension, BicepExtensionServer};
use proto::{
    Empty, LocalExtensibilityOperationResponse, ResourceReference, ResourceSpecification,
    TypeFilesResponse,
};

i18n!("locales", fallback = "en-us");

#[derive(Debug, Default)]
pub struct BicepExtensionService;

#[tonic::async_trait]
impl BicepExtension for BicepExtensionService {
    async fn create_or_update(
        &self,
        request: Request<ResourceSpecification>,
    ) -> Result<Response<LocalExtensibilityOperationResponse>, Status> {
        let spec = request.into_inner();
        let resource_type = spec.r#type;
        let version = spec.api_version;
        let properties = spec.properties;

        tracing::debug!(
            "{}",
            t!(
                "bicep.functionCalled",
                function = "CreateOrUpdate",
                resourceType = resource_type,
                version = format!("{version:?}"),
                properties = properties
            )
        );

        let type_name = FullyQualifiedTypeName::parse(&resource_type)
            .map_err(|e| Status::invalid_argument(e.to_string()))?;
        let version_req = version.as_deref()
            .map(|v| ResourceVersionReq::parse(&format!("={v}")))
            .transpose()
            .map_err(|e| Status::invalid_argument(e.to_string()))?;

        let mut dsc = DscManager::new();
        let Some(resource) = dsc
            .find_resource(&DiscoveryFilter::new(
                &type_name,
                version_req,
                None,
            ))
            .unwrap_or(None)
        else {
            return Err(Status::not_found(
                t!("dscerror.resourceNotFound").to_string(),
            ));
        };

        let context = Context::new();
        let SetResult::Resource(result) = resource
            .set(&properties, false, &context)
            .map_err(|e| Status::aborted(e.to_string()))?
        else {
            return Err(Status::unimplemented(
                t!("dscerror.notSupported").to_string(),
            ));
        };

        Ok(Response::new(LocalExtensibilityOperationResponse {
            resource: Some(proto::Resource {
                r#type: resource_type,
                api_version: version,
                identifiers: properties,
                properties: result.after_state.to_string(),
                status: None,
            }),
            error_data: None,
        }))
    }

    async fn preview(
        &self,
        request: Request<ResourceSpecification>,
    ) -> Result<Response<LocalExtensibilityOperationResponse>, Status> {
        let spec = request.into_inner();
        let resource_type = spec.r#type;
        let version = spec.api_version;
        let properties = spec.properties;

        tracing::debug!(
            "{}",
            t!(
                "bicep.functionCalled",
                function = "Preview",
                resourceType = resource_type,
                version = format!("{version:?}"),
                properties = properties
            )
        );

        let type_name = FullyQualifiedTypeName::parse(&resource_type)
            .map_err(|e| Status::invalid_argument(e.to_string()))?;
        let version_req = version.as_deref()
            .map(|v| ResourceVersionReq::parse(&format!("={v}")))
            .transpose()
            .map_err(|e| Status::invalid_argument(e.to_string()))?;

        let mut dsc = DscManager::new();
        dsc.set_execution_type(ExecutionKind::WhatIf);
        let Some(resource) = dsc
            .find_resource(&DiscoveryFilter::new(
                &type_name,
                version_req,
                None,
            ))
            .map_err(|error| Status::aborted(error.to_string()))?
        else {
            return Err(Status::not_found(
                t!("dscerror.resourceNotFound").to_string(),
            ));
        };

        let mut context = Context::new();
        context.execution_type = ExecutionKind::WhatIf;
        let SetResult::Resource(result) = resource
            .set(&properties, false, &context)
            .map_err(|e| Status::aborted(e.to_string()))?
        else {
            return Err(Status::unimplemented(
                t!("dscerror.notSupported").to_string(),
            ));
        };

        Ok(Response::new(LocalExtensibilityOperationResponse {
            resource: Some(proto::Resource {
                r#type: resource_type,
                api_version: version,
                identifiers: properties,
                properties: result.after_state.to_string(),
                status: None,
            }),
            error_data: None,
        }))
    }

    async fn get(
        &self,
        request: Request<ResourceReference>,
    ) -> Result<Response<LocalExtensibilityOperationResponse>, Status> {
        let reference = request.into_inner();
        let resource_type = reference.r#type.clone();
        let version = reference.api_version.clone();
        let identifiers = reference.identifiers.clone();

        tracing::debug!(
            "{}",
            t!(
                "bicep.functionCalled",
                function = "Get",
                resourceType = resource_type,
                version = format!("{version:?}"),
                properties = identifiers
            )
        );

        let type_name = FullyQualifiedTypeName::parse(&resource_type)
            .map_err(|e| Status::invalid_argument(e.to_string()))?;
        let version_req = version.as_deref()
            .map(|v| ResourceVersionReq::parse(&format!("={v}")))
            .transpose()
            .map_err(|e| Status::invalid_argument(e.to_string()))?;

        let mut dsc = DscManager::new();
        let Some(resource) = dsc
            .find_resource(&DiscoveryFilter::new(
                &type_name,
                version_req,
                None,
            ))
            .unwrap_or(None)
        else {
            return Err(Status::not_found(
                t!("dscerror.resourceNotFound").to_string(),
            ));
        };

        let context = Context::new();
        let GetResult::Resource(result) = resource
            .get(&identifiers, &context)
            .map_err(|e| Status::aborted(e.to_string()))?
        else {
            return Err(Status::unimplemented(
                t!("dscerror.notSupported").to_string(),
            ));
        };

        Ok(Response::new(LocalExtensibilityOperationResponse {
            resource: Some(proto::Resource {
                r#type: resource_type,
                api_version: version,
                identifiers,
                properties: result.actual_state.to_string(),
                status: None,
            }),
            error_data: None,
        }))
    }

    async fn delete(
        &self,
        request: Request<ResourceReference>,
    ) -> Result<Response<LocalExtensibilityOperationResponse>, Status> {
        let reference = request.into_inner();
        let resource_type = reference.r#type.clone();
        let version = reference.api_version.clone();
        let identifiers = reference.identifiers.clone();

        tracing::debug!(
            "{}",
            t!(
                "bicep.functionCalled",
                function = "Delete",
                resourceType = resource_type,
                version = format!("{version:?}"),
                properties = identifiers
            )
        );

        let type_name = FullyQualifiedTypeName::parse(&resource_type)
            .map_err(|e| Status::invalid_argument(e.to_string()))?;
        let version_req = version.as_deref()
            .map(|v| ResourceVersionReq::parse(&format!("={v}")))
            .transpose()
            .map_err(|e| Status::invalid_argument(e.to_string()))?;

        let mut dsc = DscManager::new();
        let Some(resource) = dsc
            .find_resource(&DiscoveryFilter::new(
                &type_name,
                version_req,
                None,
            ))
            .unwrap_or(None)
        else {
            return Err(Status::not_found(
                t!("dscerror.resourceNotFound").to_string(),
            ));
        };

        let context = Context::new();
        resource
            .delete(&identifiers, &context)
            .map_err(|e| Status::aborted(e.to_string()))?;

        Ok(Response::new(LocalExtensibilityOperationResponse {
            resource: Some(proto::Resource {
                r#type: resource_type,
                api_version: version,
                identifiers,
                properties: "{}".to_string(),
                status: None,
            }),
            error_data: None,
        }))
    }

    async fn get_type_files(
        &self,
        _request: Request<Empty>,
    ) -> Result<Response<TypeFilesResponse>, Status> {
        // TODO: Dynamically return type definitions for DSC resources found on the system.
        Err(Status::unimplemented(
            t!("dscerror.notImplemented").to_string(),
        ))
    }

    async fn ping(&self, _request: Request<Empty>) -> Result<Response<Empty>, Status> {
        Ok(Response::new(Empty {}))
    }
}

#[derive(Parser, Debug)]
#[command(name = "dsc-bicep-ext")]
#[command(about = "DSC Bicep Local Deploy Extension", long_about = None)]
struct Args {
    /// The path to the domain socket to connect on (Unix-like systems)
    #[arg(long)]
    socket: Option<String>,

    /// The named pipe to connect on (Windows)
    #[arg(long)]
    pipe: Option<String>,

    /// The HTTP address to listen on (e.g., 127.0.0.1:50051)
    #[arg(long)]
    http: Option<String>,

    /// Wait for debugger to attach before starting
    #[arg(long)]
    wait_for_debugger: bool,
}

#[allow(unused_variables)]
async fn run_server(
    socket: Option<String>,
    pipe: Option<String>,
    http: Option<String>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let service = BicepExtensionService;

    #[cfg(unix)]
    if let Some(socket_path) = socket {
        use tokio::net::UnixListener;
        use tokio_stream::wrappers::UnixListenerStream;

        tracing::info!(
            "{}",
            t!(
                "bicep.serverStarting",
                transport = "socket",
                address = socket_path
            )
        );

        // Remove the socket file if it exists
        let _ = std::fs::remove_file(&socket_path);

        let uds = UnixListener::bind(&socket_path)?;
        let uds_stream = UnixListenerStream::new(uds);

        Server::builder()
            .add_service(BicepExtensionServer::new(service))
            .serve_with_incoming(uds_stream)
            .await?;

        return Ok(());
    }

    #[cfg(windows)]
    if let Some(pipe_name) = pipe {
        // TODO: This named pipe code is messy and honestly mostly generated. It
        // does work, but most of the problem lies in minimal Windows support
        // inside the Tokio library (and no support for UDS).
        use std::pin::Pin;
        use std::task::{Context, Poll};
        use tokio::io::{AsyncRead, AsyncWrite};
        use tokio::net::windows::named_pipe::ServerOptions;
        use tonic::transport::server::Connected;

        // Wrapper to implement Connected trait for NamedPipeServer
        struct NamedPipeConnection(tokio::net::windows::named_pipe::NamedPipeServer);

        impl Connected for NamedPipeConnection {
            type ConnectInfo = ();

            fn connect_info(&self) -> Self::ConnectInfo {}
        }

        impl AsyncRead for NamedPipeConnection {
            fn poll_read(
                mut self: Pin<&mut Self>,
                cx: &mut Context<'_>,
                buf: &mut tokio::io::ReadBuf<'_>,
            ) -> Poll<std::io::Result<()>> {
                Pin::new(&mut self.0).poll_read(cx, buf)
            }
        }

        impl AsyncWrite for NamedPipeConnection {
            fn poll_write(
                mut self: Pin<&mut Self>,
                cx: &mut Context<'_>,
                buf: &[u8],
            ) -> Poll<std::io::Result<usize>> {
                Pin::new(&mut self.0).poll_write(cx, buf)
            }

            fn poll_flush(
                mut self: Pin<&mut Self>,
                cx: &mut Context<'_>,
            ) -> Poll<std::io::Result<()>> {
                Pin::new(&mut self.0).poll_flush(cx)
            }

            fn poll_shutdown(
                mut self: Pin<&mut Self>,
                cx: &mut Context<'_>,
            ) -> Poll<std::io::Result<()>> {
                Pin::new(&mut self.0).poll_shutdown(cx)
            }
        }

        // Windows named pipes must be in the format \\.\pipe\{name}
        let full_pipe_path = format!(r"\\.\pipe\{}", pipe_name);
        tracing::info!(
            "{}",
            t!(
                "bicep.serverStarting",
                transport = "named pipe",
                address = full_pipe_path
            )
        );

        // Create a stream that accepts connections on the named pipe
        let incoming = async_stream::stream! {
            // Track whether this is the first instance
            let mut is_first = true;

            loop {
                let pipe = if is_first {
                    ServerOptions::new()
                        .first_pipe_instance(true)
                        .create(&full_pipe_path)
                } else {
                    ServerOptions::new()
                        .create(&full_pipe_path)
                };

                let server = match pipe {
                    Ok(server) => server,
                    Err(e) => {
                        tracing::error!("{}", t!("bicep.serverError", error = e.to_string()));
                        break;
                    }
                };

                is_first = false;

                match server.connect().await {
                    Ok(()) => {
                        yield Ok::<_, std::io::Error>(NamedPipeConnection(server));
                    }
                    Err(e) => {
                        tracing::error!("{}", t!("bicep.serverError", error = e.to_string()));
                        break;
                    }
                }
            }
        };

        Server::builder()
            .add_service(BicepExtensionServer::new(service))
            .serve_with_incoming(incoming)
            .await?;

        return Ok(());
    }

    let Some(addr) = http else {
        return Err(Box::new(std::io::Error::other(t!("bicep.transportNotSpecified").to_string())));
    };
    tracing::info!(
        "{}",
        t!(
            "bicep.serverStarting",
            transport = "HTTP",
            address = addr.to_string()
        )
    );

    let reflection_service = tonic_reflection::server::Builder::configure()
        .register_encoded_file_descriptor_set(proto::FILE_DESCRIPTOR_SET)
        .build_v1()
        .unwrap();

    Server::builder()
        .add_service(reflection_service)
        .add_service(BicepExtensionServer::new(service))
        .serve(addr.parse()?)
        .await?;

    Ok(())
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let trace_level = env::var("DSC_TRACE_LEVEL")
        .ok()
        .and_then(|level| match level.to_uppercase().as_str() {
            "TRACE" => Some(tracing::Level::TRACE),
            "DEBUG" => Some(tracing::Level::DEBUG),
            "INFO" => Some(tracing::Level::INFO),
            "WARN" => Some(tracing::Level::WARN),
            "ERROR" => Some(tracing::Level::ERROR),
            _ => None,
        })
        .unwrap_or(tracing::Level::WARN);

    tracing_subscriber::fmt()
        .with_target(false)
        .with_level(true)
        .with_max_level(trace_level)
        .init();

    let args = Args::parse();

    if args.wait_for_debugger
        || env::var_os("DSC_GRPC_DEBUG").is_some_and(|v| v.eq_ignore_ascii_case("true"))
    {
        tracing::warn!("{}", t!("bicep.waitForDebugger", pid = process::id()));
        let mut input = String::new();
        io::stdin().read_line(&mut input)?;
    }

    // Set up graceful shutdown on SIGTERM/SIGINT
    let shutdown_signal = async {
        tokio::signal::ctrl_c().await.unwrap();
    };

    tokio::select! {
        result = run_server(args.socket, args.pipe, args.http) => {
            if let Err(e) = result {
                tracing::error!("{}", t!("bicep.serverError", error = e.to_string()));
                return Err(e);
            }
        }
        _ = shutdown_signal => {
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(flavor = "multi_thread")]
    async fn preview_does_not_install_advertised_remote_resources() {
        const CHILD: &str = "DSC_BICEP_PREVIEW_INSTALL_TEST";
        const LOG: &str = "DSC_BICEP_PREVIEW_INSTALL_LOG";
        if env::var_os(CHILD).is_none() {
            let root = tempfile::tempdir().unwrap();
            std::fs::write(root.path().join("remote.dsc.extension.json"), r#"{
                "$schema":"https://aka.ms/dsc/schemas/v3/bundled/extension/manifest.json",
                "type":"Test/Remote","version":"1.0.0",
                "discover":{"network":true,"executable":"pwsh","args":["-NoProfile","-NonInteractive","-Command",
                    "'{\"resourceMetadata\":{\"type\":\"Test.Preview/Example\",\"version\":\"1.0.0\",\"kind\":\"resource\",\"capabilities\":[\"get\"]},\"registry\":\"test\",\"installer\":\"Test/Installer\"}'"]}
            }"#).unwrap();
            std::fs::write(root.path().join("install.ps1"), r#"
                param([string]$InputJson, [string]$CacheRoot)
                [IO.File]::WriteAllText($env:DSC_BICEP_PREVIEW_INSTALL_LOG, 'ran')
                exit 7
            "#).unwrap();
            std::fs::write(root.path().join("installer.dsc.extension.json"), r#"{
                "$schema":"https://aka.ms/dsc/schemas/v3/bundled/extension/manifest.json",
                "type":"Test/Installer","version":"1.0.0",
                "install":{"executable":"pwsh","args":["-NoProfile","-NonInteractive","-File","install.ps1",
                    {"inputArg":"-InputJson"},{"cacheArg":"-CacheRoot"}]}
            }"#).unwrap();
            let log = root.path().join("install.log");
            let status = process::Command::new(env::current_exe().unwrap())
                .args(["--exact", "tests::preview_does_not_install_advertised_remote_resources", "--nocapture"])
                .env(CHILD, "1").env(LOG, &log)
                .env("APPDATA", root.path()).env("HOME", root.path())
                .env("LOCALAPPDATA", root.path()).env("PSModulePath", root.path())
                .env("DSC_RESOURCE_PATH", root.path())
                .env_remove("DSC_RESTRICTED_PATH").env_remove("DSC_RESOURCE_INSTALL_FORBIDDEN")
                .status().unwrap();
            assert!(status.success());
            assert_eq!(std::fs::read_to_string(log).unwrap(), "ran");
            return;
        }
        dsc_lib::settings::global::get_or_init().load();
        let error = BicepExtensionService.preview(Request::new(ResourceSpecification {
            r#type: "Test.Preview/Example".to_string(),
            api_version: Some("1.0.0".to_string()),
            properties: "{}".to_string(),
            ..Default::default()
        })).await.unwrap_err();
        assert_eq!(error.code(), tonic::Code::Aborted, "{error}");
        assert!(error.message().contains("Test.Preview/Example"), "{error}");
        let log = std::path::PathBuf::from(env::var_os(LOG).unwrap());
        assert!(!log.exists());
        let mut dsc = DscManager::new();
        let type_name = FullyQualifiedTypeName::parse("Test.Preview/Example").unwrap();
        assert!(dsc.find_resource(&DiscoveryFilter::new(&type_name, None, None)).is_err());
        assert_eq!(std::fs::read_to_string(log).unwrap(), "ran");
    }
}

// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

mod args;

use args::{Args, SubCommand};
use clap::Parser;
use dsc_lib::dscresources::dscresource::{DscResource, ImplementedAs, ResourceCapability};
use dsc_lib::dscresources::resource_manifest::{GetMethod, Kind, ResourceManifest};
use dsc_lib::schemas::dsc_repo::DscRepoSchema;
use std::path::PathBuf;

fn main() {
    let args = Args::parse();
    match args.subcommand {
        SubCommand::List => {
            let resource1 = DscResource {
                type_name: "Test/TestResource1".parse().unwrap(),
                kind: Kind::Resource,
                version: "1.0.0".parse().unwrap(),
                capabilities: vec![ResourceCapability::Get, ResourceCapability::Set],
                deprecation_message: None,
                description: Some("This is a test resource.".to_string()),
                implemented_as: Some(ImplementedAs::Custom("TestResource".to_string())),
                path: Some(PathBuf::from("test_resource1")),
                directory: Some(PathBuf::from("test_directory")),
                author: Some("Microsoft".to_string()),
                registry: Some("local".to_string()),
                installer: None,
                cache_manifest: None,
                cache_lease: None,
                properties: Some(vec!["Property1".to_string(), "Property2".to_string()]),
                require_adapter: Some("Test/TestGroup".parse().unwrap()),
                adapted_content: None,
                schema: None,
                manifest: Some(ResourceManifest {
                    description: Some("This is a test resource.".to_string()),
                    schema_version: dsc_lib::dscresources::resource_manifest::ResourceManifest::default_schema_id_uri(),
                    resource_type: "Test/TestResource1".parse().unwrap(),
                    kind: Some(Kind::Resource),
                    version: "1.0.0".parse().unwrap(),
                    get: Some(GetMethod {
                        executable: String::new(),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                adapted_manifest: None,
                config_resource: None,
            };
            let resource2 = DscResource {
                type_name: "Test/TestResource2".parse().unwrap(),
                kind: Kind::Resource,
                version: "1.0.1".parse().unwrap(),
                capabilities: vec![ResourceCapability::Get, ResourceCapability::Set],
                deprecation_message: None,
                description: Some("This is a test resource.".to_string()),
                implemented_as: Some(ImplementedAs::Custom("TestResource".to_string())),
                path: Some(PathBuf::from("test_resource2")),
                directory: Some(PathBuf::from("test_directory")),
                author: Some("Microsoft".to_string()),
                registry: Some("local".to_string()),
                installer: None,
                cache_manifest: None,
                cache_lease: None,
                properties: Some(vec!["Property1".to_string(), "Property2".to_string()]),
                require_adapter: Some("Test/TestGroup".parse().unwrap()),
                adapted_content: None,
                schema: None,
                manifest: Some(ResourceManifest {
                    description: Some("This is a test resource.".to_string()),
                    schema_version: dsc_lib::dscresources::resource_manifest::ResourceManifest::default_schema_id_uri(),
                    resource_type: "Test/TestResource2".parse().unwrap(),
                    kind: Some(Kind::Resource),
                    version: "1.0.1".parse().unwrap(),
                    get: Some(GetMethod {
                        executable: String::new(),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                adapted_manifest: None,
                config_resource: None,
            };
            println!("{}", serde_json::to_string(&resource1).unwrap());
            println!("{}", serde_json::to_string(&resource2).unwrap());
        },
        SubCommand::ListMissingRequires => {
            let resource1 = DscResource {
                type_name: "Test/InvalidResource".parse().unwrap(),
                kind: Kind::Resource,
                version: "1.0.0".parse().unwrap(),
                capabilities: vec![ResourceCapability::Get],
                deprecation_message: None,
                description: Some("This is a test resource.".to_string()),
                implemented_as: Some(ImplementedAs::Custom("TestResource".to_string())),
                path: Some(PathBuf::from("test_resource1")),
                directory: Some(PathBuf::from("test_directory")),
                author: Some("Microsoft".to_string()),
                registry: Some("local".to_string()),
                installer: None,
                cache_manifest: None,
                cache_lease: None,
                properties: Some(vec!["Property1".to_string(), "Property2".to_string()]),
                require_adapter: None,
                adapted_content: None,
                manifest: None,
                adapted_manifest: None,
                config_resource: None,
                schema: None,
            };
            println!("{}", serde_json::to_string(&resource1).unwrap());
        }
    }
}

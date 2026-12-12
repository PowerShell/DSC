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
            for (name, version, path) in [
                ("Test/TestResource1", "1.0.0", "test_resource1"),
                ("Test/TestResource2", "1.0.1", "test_resource2"),
            ] {
                let mut resource = DscResource::new();
                resource.type_name = name.parse().unwrap();
                resource.kind = Kind::Resource;
                resource.version = version.parse().unwrap();
                resource.capabilities = vec![ResourceCapability::Get, ResourceCapability::Set];
                resource.description = Some("This is a test resource.".to_string());
                resource.implemented_as = Some(ImplementedAs::Custom("TestResource".to_string()));
                resource.path = Some(PathBuf::from(path));
                resource.directory = Some(PathBuf::from("test_directory"));
                resource.author = Some("Microsoft".to_string());
                resource.properties = Some(vec!["Property1".to_string(), "Property2".to_string()]);
                resource.require_adapter = Some("Test/TestGroup".parse().unwrap());
                resource.manifest = Some(ResourceManifest {
                    description: Some("This is a test resource.".to_string()),
                    schema_version: dsc_lib::dscresources::resource_manifest::ResourceManifest::default_schema_id_uri(),
                    resource_type: name.parse().unwrap(),
                    kind: Some(Kind::Resource),
                    version: version.parse().unwrap(),
                    get: Some(GetMethod {
                        executable: String::new(),
                        ..Default::default()
                    }),
                    ..Default::default()
                });
                println!("{}", serde_json::to_string(&resource).unwrap());
            }
        },
        SubCommand::ListMissingRequires => {
            let mut resource1 = DscResource::new();
            resource1.type_name = "Test/InvalidResource".parse().unwrap();
            resource1.kind = Kind::Resource;
            resource1.version = "1.0.0".parse().unwrap();
            resource1.capabilities = vec![ResourceCapability::Get];
            resource1.description = Some("This is a test resource.".to_string());
            resource1.implemented_as = Some(ImplementedAs::Custom("TestResource".to_string()));
            resource1.path = Some(PathBuf::from("test_resource1"));
            resource1.directory = Some(PathBuf::from("test_directory"));
            resource1.author = Some("Microsoft".to_string());
            resource1.properties = Some(vec!["Property1".to_string(), "Property2".to_string()]);
            println!("{}", serde_json::to_string(&resource1).unwrap());
        }
    }
}

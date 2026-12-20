// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

mod action;
mod args;
mod copy_resource;
mod delete;
mod exist;
mod exit_code;
mod export;
mod export_schema;
mod exporter;
mod expression_arg;
mod get;
mod in_desired_state;
mod jsonrpc;
mod metadata;
mod operation;
mod adapter;
mod refresh_env;
mod restart_required;
mod schema_default;
mod set;
mod sleep;
mod state_and_diff;
mod trace;
mod version;
mod whatif;
mod whatif_delete;

use args::{Args, RefreshEnvOperation, Schemas, SubCommand};
use clap::Parser;
use schemars::schema_for;
use serde_json::Map;
use crate::action::{ActionInput, ActionOutput};
use crate::copy_resource::{CopyResource, copy_the_resource};
use crate::delete::Delete;
use crate::exist::{Exist, State};
use crate::exit_code::ExitCode;
use crate::export::Export;
use crate::export_schema::{ExportSchema, invoke_export_schema};
use crate::exporter::{Exporter, Resource};
use crate::expression_arg::ExpressionArg;
use crate::get::Get;
use crate::in_desired_state::InDesiredState;
use crate::metadata::Metadata;
use crate::operation::Operation;
use crate::refresh_env::RefreshEnv;
use crate::restart_required::RestartRequired;
use crate::schema_default::SchemaDefault;
use crate::set::{Set, invoke_set};
use crate::sleep::Sleep;
use crate::state_and_diff::StateAndDiff;
use crate::trace::Trace;
use crate::version::Version;
use crate::whatif::WhatIf;
use crate::whatif_delete::WhatIfDelete;
use std::process::ExitCode as ProcessExitCode;
use std::{thread, time::Duration};

#[allow(clippy::too_many_lines)]
fn main() -> ProcessExitCode {
    match run() {
        Ok(()) => ProcessExitCode::SUCCESS,
        Err(code) => ProcessExitCode::from(code),
    }
}

#[allow(clippy::too_many_lines)]
fn run() -> Result<(), u8> {
    let args = Args::parse();
    let json = match args.subcommand {
        SubCommand::Jsonrpc { operation, input } => {
            let result = if let Some(operation) = operation {
                jsonrpc::fallback(&operation, input.as_deref())
            } else {
                jsonrpc::serve()
            };
            return result.map_err(|err| { eprintln!("JSON-RPC test resource: {err}"); 1 });
        },
        SubCommand::Action { input, expression } => {
            match action::invoke_action(&input, expression.as_deref()) {
                Ok(result) => result,
                Err(err) => {
                    eprintln!("Error invoking action: {err}");
                    std::process::exit(1);
                }
            }
        },
        SubCommand::Adapter { input , resource_type, resource_path, resource_version, operation, what_if } => {
            match adapter::adapt(&resource_type, &input, &operation, &resource_path, &resource_version, what_if) {
                Ok(result) => result,
                Err(err) => {
                    eprintln!("Error adapting resource: {err}");
                    return Err(1);
                }
            }
        },
        SubCommand::CopyResource { input } => {
            let copy_resource = match serde_json::from_str::<CopyResource>(&input) {
                Ok(copy_resource) => copy_resource,
                Err(err) => {
                    eprintln!("Error JSON does not match schema: {err}");
                    return Err(1);
                }
            };
            if let Err(err) = copy_the_resource(&copy_resource.source_file, &copy_resource.type_name) {
                eprintln!("Error copying resource: {err}");
                return Err(1);
            }
            input
        },
        SubCommand::Delete { input } => {
            let mut delete = match serde_json::from_str::<Delete>(&input) {
                Ok(delete) => delete,
                Err(err) => {
                    eprintln!("Error JSON does not match schema: {err}");
                    return Err(1);
                }
            };
            delete.delete_called = Some(true);
            serde_json::to_string(&delete).unwrap()
        },
        SubCommand::Exist { input } => {
            let mut exist = match serde_json::from_str::<Exist>(&input) {
                Ok(exist) => exist,
                Err(err) => {
                    eprintln!("Error JSON does not match schema: {err}");
                    return Err(1);
                }
            };
            if exist.exist {
                exist.state = Some(State::Present);
            } else {
                exist.state = Some(State::Absent);
            }

            serde_json::to_string(&exist).unwrap()
        },
        SubCommand::ExitCode { input } => {
            let exit_code = match serde_json::from_str::<ExitCode>(&input) {
                Ok(exit_code) => exit_code,
                Err(err) => {
                    eprintln!("Error JSON does not match schema: {err}");
                    return Err(1);
                }
            };
            if exit_code.exit_code != 0 {
                eprintln!("Exiting with code: {}", exit_code.exit_code);
                return Err(exit_code.exit_code);
            }
            input
        },
        SubCommand::Export { input } => {
            let export = match serde_json::from_str::<Export>(&input) {
                Ok(export) => export,
                Err(err) => {
                    eprintln!("Error JSON does not match schema: {err}");
                    return Err(1);
                }
            };
            for i in 0..export.count {
                let instance = Export {
                    count: i,
                    name: Some(format!("Instance{i}")),
                    _name: Some("TestName".to_string()),
                    _security_context: Some("elevated".to_string()),
                };
                println!("{}", serde_json::to_string(&instance).unwrap());
            }
            String::new()
        },
        SubCommand::ExportSchema { input } => {
            match invoke_export_schema(&input) {
                Ok(output) => output,
                Err(err) => {
                    eprintln!("{err}");
                    return Err(1);
                }
            }
        },
        SubCommand::Exporter { input } => {
            let exporter = match serde_json::from_str::<Exporter>(&input) {
                Ok(exporter) => exporter,
                Err(err) => {
                    eprintln!("Error JSON does not match schema: {err}");
                    return Err(1);
                }
            };
            for type_name in exporter.type_names {
                let mut resource = Resource {
                    name: "test".to_string(),
                    r#type: type_name,
                    properties: Map::new(),
                };
                resource.properties.insert("foo".to_string(), serde_json::Value::String("bar".to_string()));
                resource.properties.insert("hello".to_string(), serde_json::Value::String("world".to_string()));
                println!("{}", serde_json::to_string(&resource).unwrap());
            }
            String::new()
        },
        SubCommand::ExpressionArg { arg1, arg2, arg3 } => {
            let expression_arg = ExpressionArg {
                first: arg1,
                second: arg2,
                third: arg3,
            };
            println!("{}", serde_json::to_string(&expression_arg).unwrap());
            String::new()
        },
        SubCommand::Get { input } => {
            let instances = vec![
                Get {
                    name : Some("one".to_string()),
                    id: Some(1),
                },
                Get {
                    name : Some("two".to_string()),
                    id: Some(2),
                },
                Get {
                    name : Some("three".to_string()),
                    id: Some(3),
                },
            ];

            let resource = if input.is_empty() {
                // If neither name nor id is provided, return the first instance
                let Some(resource) = instances.into_iter().next() else {
                    eprintln!("No instances found");
                    return Err(1);
                };
                resource
            } else {
                let get = match serde_json::from_str::<Get>(&input) {
                    Ok(get) => get,
                    Err(err) => {
                        eprintln!("Error JSON does not match schema: {err}");
                        return Err(1);
                    }
                };
                // depending on the input, return the appropriate instance whether it is name or id or both
                if let Some(name) = get.name {
                    let Some(resource) = instances.into_iter().find(|i| i.name.as_ref() == Some(&name)) else {
                        eprintln!("No instance found with name: {name}");
                        return Err(1);
                    };
                    resource
                } else if let Some(id) = get.id {
                    let Some(resource) = instances.into_iter().find(|i| i.id == Some(id)) else {
                        eprintln!("No instance found with id: {id}");
                        return Err(1);
                    };
                    resource
                } else {
                    let Some(resource) = instances.into_iter().next() else {
                        eprintln!("No instances found");
                        return Err(1);
                    };
                    resource
                }
            };
            serde_json::to_string(&resource).unwrap()
        },
        SubCommand::InDesiredState { input } => {
            let mut in_desired_state = match serde_json::from_str::<in_desired_state::InDesiredState>(&input) {
                Ok(in_desired_state) => in_desired_state,
                Err(err) => {
                    eprintln!("Error JSON does not match schema: {err}");
                    return Err(1);
                }
            };
            in_desired_state.value_one = 1;
            in_desired_state.value_two = 2;
            serde_json::to_string(&in_desired_state).unwrap()
        },
        SubCommand::Metadata { input, export } => {
            let count = if export {
                3
            } else {
                1
            };
            for i in 0..count {
                let mut metadata = match serde_json::from_str::<Metadata>(&input) {
                    Ok(metadata) => metadata,
                    Err(err) => {
                        eprintln!("Error JSON does not match schema: {err}");
                        return Err(1);
                    }
                };
                metadata.name = Some(format!("Metadata example {}", i+1));
                metadata.count = Some(i + 1);
                println!("{}", serde_json::to_string(&metadata).unwrap());
            }
            String::new()
        },
        SubCommand::NoOp { args: _args } => {
            // do nothing and just return success, any arguments are ignored
            String::new()
        },
        SubCommand::Operation { operation, input } => {
            let mut operation_result = match serde_json::from_str::<Operation>(&input) {
                Ok(op) => op,
                Err(err) => {
                    eprintln!("Error JSON does not match schema: {err}");
                    return Err(1);
                }
            };
            operation_result.operation = Some(operation.to_lowercase());
            serde_json::to_string(&operation_result).unwrap()
        },
        SubCommand::RefreshEnv { operation, input } => {
            let mut refresh_env = match serde_json::from_str::<refresh_env::RefreshEnv>(&input) {
                Ok(re) => re,
                Err(err) => {
                    eprintln!("Error JSON does not match schema: {err}");
                    return Err(1);
                }
            };
            match operation {
                RefreshEnvOperation::Get => {
                    let mut result = refresh_env.get();
                    result.metadata.get_or_insert(Map::new()).insert("_refreshEnv".to_string(), serde_json::Value::Bool(true));
                    serde_json::to_string(&result).unwrap()
                },
                RefreshEnvOperation::Set => {
                    refresh_env.set();
                    refresh_env.metadata.get_or_insert(Map::new()).insert("_refreshEnv".to_string(), serde_json::Value::Bool(true));
                    serde_json::to_string(&refresh_env).unwrap()
                }
            }
        },
        SubCommand::RestartRequired { input } => {
            let restart_required = match serde_json::from_str::<RestartRequired>(&input) {
                Ok(rr) => rr,
                Err(err) => {
                    eprintln!("Error JSON does not match schema: {err}");
                    return Err(1);
                }
            };
            serde_json::to_string(&restart_required).unwrap()
        },
        SubCommand::SchemaDefault { input } => {
            let schema_default = match serde_json::from_str::<SchemaDefault>(&input) {
                Ok(sd) => sd,
                Err(err) => {
                    eprintln!("Error JSON does not match schema: {err}");
                    return Err(1);
                }
            };
            let mut actual = serde_json::json!({"name": schema_default.name});
            if schema_default.nested.is_some() {
                actual["nested"] = serde_json::json!({"value": "actual"});
            }
            if schema_default.referenced_nested.is_some() {
                actual["referencedNested"] = serde_json::json!({"value": "actual"});
            }
            actual.to_string()
        },
        SubCommand::Schema { subcommand } => {
            let schema = match subcommand {
                Schemas::ActionInput => {
                    schema_for!(ActionInput)
                },
                Schemas::ActionOutput => {
                    schema_for!(ActionOutput)
                },
                Schemas::Adapter => {
                    schema_for!(adapter::DscResource)
                },
                Schemas::CopyResource => {
                    schema_for!(CopyResource)
                },
                Schemas::Delete => {
                    schema_for!(Delete)
                },
                Schemas::Exist => {
                    schema_for!(Exist)
                },
                Schemas::ExitCode => {
                    schema_for!(ExitCode)
                },
                Schemas::Export => {
                    schema_for!(Export)
                },
                Schemas::ExportGetSchema => {
                    schema_for!(export_schema::Schema)
                },
                Schemas::ExportSchema => {
                    schema_for!(ExportSchema)
                },
                Schemas::Exporter => {
                    schema_for!(Exporter)
                },
                Schemas::ExpressionArg => {
                    schema_for!(ExpressionArg)
                },
                Schemas::Get => {
                    schema_for!(Get)
                },
                Schemas::InDesiredState => {
                    schema_for!(InDesiredState)
                },
                Schemas::Metadata => {
                    schema_for!(Metadata)
                },
                Schemas::Operation => {
                    schema_for!(Operation)
                },
                Schemas::RefreshEnv => {
                    schema_for!(RefreshEnv)
                },
                Schemas::RestartRequired => {
                    schema_for!(RestartRequired)
                },
                Schemas::SchemaDefault => {
                    schema_for!(SchemaDefault)
                },
                Schemas::Set => {
                    schema_for!(Set)
                },
                Schemas::Sleep => {
                    schema_for!(Sleep)
                },
                Schemas::StateAndDiff => {
                    schema_for!(StateAndDiff)
                },
                Schemas::Trace => {
                    schema_for!(Trace)
                },
                Schemas::Version => {
                    schema_for!(Version)
                },
                Schemas::WhatIf => {
                    schema_for!(WhatIf)
                },
                Schemas::WhatIfDelete => {
                    schema_for!(WhatIfDelete)
                }
            };
            serde_json::to_string(&schema).unwrap()
        },
        SubCommand::Set { get, input } => {
            invoke_set( get, input )
        },
        SubCommand::Sleep { input } => {
            let sleep = match serde_json::from_str::<Sleep>(&input) {
                Ok(sleep) => sleep,
                Err(err) => {
                    eprintln!("Error JSON does not match schema: {err}");
                    return Err(1);
                }
            };
            thread::sleep(Duration::from_secs(sleep.seconds));
            serde_json::to_string(&sleep).unwrap()
        },
        SubCommand::StateAndDiff { input, state_only } => {
            let mut state_and_diff = match serde_json::from_str::<StateAndDiff>(&input) {
                Ok(s) => s,
                Err(err) => {
                    eprintln!("Error JSON does not match schema: {err}");
                    return Err(1);
                }
            };
            // Actual state always returns valueOne=1, valueTwo=2
            let desired_one = state_and_diff.value_one;
            let desired_two = state_and_diff.value_two;
            state_and_diff.value_one = 1;
            state_and_diff.value_two = 2;
            // Compute diff properties
            let mut diff: Vec<String> = Vec::new();
            if desired_one != 1 {
                diff.push("valueOne".to_string());
            }
            if desired_two != 2 {
                diff.push("valueTwo".to_string());
            }
            state_and_diff.in_desired_state = Some(diff.is_empty());
            let state_json = serde_json::to_string(&state_and_diff).unwrap();
            if state_only {
                // For get operations: output only the state JSON
                println!("{state_json}");
            } else {
                // For set/test operations: output state JSON line, then diff array JSON line
                let diff_json = serde_json::to_string(&diff).unwrap();
                println!("{state_json}");
                println!("{diff_json}");
            }
            String::new()
        },
        SubCommand::Trace => {
            // get level from DSC_TRACE_LEVEL env var
            let level = match std::env::var("DSC_TRACE_LEVEL") {
                Ok(level) => level,
                Err(_) => "warn".to_string(),
            };
            let trace = trace::Trace {
                level,
            };
            serde_json::to_string(&trace).unwrap()
        },
        SubCommand::Version { version } => {
            let version = Version {
                version,
            };
            serde_json::to_string(&version).unwrap()
        },
        SubCommand::WhatIf { what_if, state_and_diff } => {
            let result: WhatIf = if what_if {
                if state_and_diff {
                    WhatIf {
                        execution_type: "WhatIf".to_string(),
                        exist: None,
                        from_resource: Some("ResourceProvidedDiff".to_string())
                    }
                } else {
                    WhatIf {
                        execution_type: "WhatIf".to_string(),
                        exist: None,
                        from_resource: None
                    }
                }
            } else {
                WhatIf {
                    execution_type: "Actual".to_string(),
                    exist: None,
                    from_resource: None
                }
            };

            // Output state as first line
            let state_json = serde_json::to_string(&result).unwrap();
            println!("{state_json}");

            // If state_and_diff is requested and it's a what-if operation, output diff on second line
            if state_and_diff && what_if {
                let diff = vec!["fromResource"];
                let diff_json = serde_json::to_string(&diff).unwrap();
                println!("{diff_json}");
            }

            // Return empty string since we already printed
            String::new()
        },
        SubCommand::WhatIfDelete { what_if } => {
            let result = if what_if {
                let mut map = Map::<String, serde_json::Value>::new();
                map.insert("whatIf".to_string(), serde_json::Value::Array(vec![
                    serde_json::Value::String("Delete what-if message 1".to_string()),
                    serde_json::Value::String("Delete what-if message 2".to_string()),
                ]));
                WhatIfDelete { exist: None, metadata: Some(map) }
            } else {
                WhatIfDelete { exist: Some(false), metadata: None }
            };
            serde_json::to_string(&result).unwrap()
        }
    };

    if !json.is_empty() {
        println!("{json}");
    }
    Ok(())
}

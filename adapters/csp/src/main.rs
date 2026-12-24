// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

#[cfg(windows)]
mod bridge;
#[cfg(windows)]
mod jsonrpc;
mod model;

use clap::{Parser, Subcommand};
use rust_i18n::t;
use serde_json::json;
#[cfg(windows)]
use serde_json::{Map, Value};
use std::process::ExitCode;

rust_i18n::i18n!("locales", fallback = "en-us");

const EXIT_SUCCESS: u8 = 0;
const EXIT_INVALID_ARGS: u8 = 1;
const EXIT_INVALID_INPUT: u8 = 2;
const EXIT_RESOURCE_ERROR: u8 = 3;

#[derive(Parser)]
#[command(about = t!("main.about").to_string(), version)]
struct Args {
    #[command(subcommand)]
    operation: Operation,
}

#[derive(Subcommand)]
enum Operation {
    #[command(about = t!("main.list").to_string())]
    List,
    #[command(about = t!("main.get").to_string())]
    Get(ResourceArgs),
    #[command(about = t!("main.set").to_string())]
    Set(ResourceArgs),
    #[command(about = t!("main.test").to_string())]
    Test(ResourceArgs),
    #[command(about = t!("main.export").to_string())]
    Export {
        #[arg(long, help = t!("main.resourceType").to_string())]
        resource_type: String,
        #[arg(long, help = t!("main.input").to_string())]
        input: Option<String>,
    },
    #[command(about = t!("main.jsonrpc").to_string())]
    Jsonrpc,
}

#[derive(clap::Args)]
struct ResourceArgs {
    #[arg(long, help = t!("main.resourceType").to_string())]
    resource_type: String,
    #[arg(long, help = t!("main.input").to_string())]
    input: String,
}

fn write_error(message: &str) {
    eprintln!("{}", json!({"error": message}));
}

#[cfg(windows)]
fn print_json(value: &Value) -> Result<(), model::AdapterError> {
    use std::io::Write;
    let stdout = std::io::stdout();
    let mut output = stdout.lock();
    serde_json::to_writer(&mut output, value)
        .map_err(|error| model::AdapterError::Resource(error.to_string()))?;
    writeln!(output).map_err(|error| model::AdapterError::Resource(error.to_string()))
}

#[cfg(windows)]
fn read_input(input: &str) -> Result<String, model::AdapterError> {
    use std::io::Read;
    if input != "-" {
        return Ok(input.to_string());
    }
    let mut input = String::new();
    std::io::stdin()
        .read_to_string(&mut input)
        .map_err(|error| {
            model::AdapterError::Input(t!("adapter.readInput", error = error).to_string())
        })?;
    Ok(input)
}

fn main() -> ExitCode {
    let args = match Args::try_parse() {
        Ok(args) => args,
        Err(error) if error.use_stderr() => {
            write_error(&error.to_string());
            return ExitCode::from(EXIT_INVALID_ARGS);
        }
        Err(error) => {
            print!("{error}");
            return ExitCode::from(EXIT_SUCCESS);
        }
    };
    match run(args.operation) {
        Ok(()) => ExitCode::from(EXIT_SUCCESS),
        Err(error) => {
            write_error(&error.to_string());
            ExitCode::from(match error {
                model::AdapterError::Input(_) => EXIT_INVALID_INPUT,
                model::AdapterError::Resource(_) => EXIT_RESOURCE_ERROR,
            })
        }
    }
}

#[cfg(not(windows))]
fn run(_operation: Operation) -> Result<(), model::AdapterError> {
    Err(model::AdapterError::Resource(
        t!("main.windowsOnly").to_string(),
    ))
}

#[cfg(windows)]
fn run(operation: Operation) -> Result<(), model::AdapterError> {
    match operation {
        Operation::Jsonrpc => {
            jsonrpc::serve(std::io::stdin().lock(), &mut std::io::stdout().lock()).map_err(
                |error| model::AdapterError::Resource(t!("jsonrpc.io", error = error).to_string()),
            )?;
        }
        Operation::List => {
            for resource in bridge::Bridge::new()?.list()? {
                print_json(&resource)?;
            }
        }
        Operation::Get(args) => print_instance(InstanceOperation::Get, &args)?,
        Operation::Set(args) => print_instance(InstanceOperation::Set, &args)?,
        Operation::Test(args) => print_instance(InstanceOperation::Test, &args)?,
        Operation::Export {
            resource_type,
            input,
        } => {
            let bridge = bridge::Bridge::new()?;
            let class = bridge.class(&resource_type)?;
            let mut json = read_input(input.as_deref().unwrap_or("{}"))?;
            if input.as_deref() == Some("-") && json.is_empty() {
                json = "{}".to_string();
            }
            let input = class.parse_input(&json, true)?;
            bridge::Bridge::check_context(&class)?;
            for state in bridge.export(&class, &input)? {
                print_json(&Value::Object(state))?;
            }
        }
    }
    Ok(())
}

#[cfg(windows)]
fn print_instance(
    operation: InstanceOperation,
    args: &ResourceArgs,
) -> Result<(), model::AdapterError> {
    let bridge = bridge::Bridge::new()?;
    let class = bridge.class(&args.resource_type)?;
    let input = class.parse_input(&read_input(&args.input)?, false)?;
    match invoke_instance(&bridge, operation, &class, &input)? {
        InstanceResult::State(actual) => print_json(&actual),
        InstanceResult::StateAndDiff(actual, diff) => {
            print_json(&actual)?;
            print_json(&json!(diff))
        }
    }
}

#[cfg(windows)]
#[derive(Clone, Copy)]
enum InstanceOperation {
    Get,
    Set,
    Test,
}

#[cfg(windows)]
enum InstanceResult {
    State(Value),
    StateAndDiff(Value, Vec<String>),
}

#[cfg(windows)]
fn invoke_instance(
    bridge: &bridge::Bridge,
    operation: InstanceOperation,
    class: &model::Class,
    input: &Map<String, Value>,
) -> Result<InstanceResult, model::AdapterError> {
    class.require_keys(input)?;
    bridge::Bridge::check_context(class)?;
    match operation {
        InstanceOperation::Get => Ok(InstanceResult::State(Value::Object(
            bridge.get(class, input)?,
        ))),
        InstanceOperation::Set => Ok(InstanceResult::State(Value::Object(
            bridge.set(class, input)?,
        ))),
        InstanceOperation::Test => {
            let mut actual = bridge.get(class, input)?;
            let desired = bridge::normalize_input(class, input)?;
            let diff = model::diff(&desired, &actual);
            actual.insert("_inDesiredState".to_string(), Value::Bool(diff.is_empty()));
            Ok(InstanceResult::StateAndDiff(Value::Object(actual), diff))
        }
    }
}

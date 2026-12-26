// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use clap::Parser;
use rust_i18n::{i18n, t};
use schemars::{Schema, schema_for};
use serde_json::Map;
use std::process::ExitCode;
use tracing::{debug, error};

use args::{Args, Command, DefaultShell, Setting};
use export::{invoke_export, invoke_export_instances};
use get::{get_sshd_settings, invoke_get};
use parser::SshdConfigParser;
use repeat_keyword::{RepeatInput, RepeatListInput};
use set::invoke_set;
use util::{build_command_info, enable_tracing};

mod args;
mod canonical_properties;
mod error;
mod export;
mod formatter;
mod get;
mod inputs;
mod jsonrpc;
mod metadata;
mod parser;
mod repeat_keyword;
mod set;
mod util;

i18n!("locales", fallback = "en-us");

const EXIT_SUCCESS: u8 = 0;
const EXIT_FAILURE: u8 = 1;

pub fn get_schema(setting: &Setting) -> Schema {
    match setting {
        Setting::SshdConfig => schema_for!(SshdConfigParser),
        Setting::SshdConfigRepeat => schema_for!(RepeatInput),
        Setting::SshdConfigRepeatList => schema_for!(RepeatListInput),
        Setting::WindowsGlobal => schema_for!(DefaultShell),
    }
}

fn main() -> ExitCode {
    let args = Args::parse();

    enable_tracing(args.trace_level.as_ref(), &args.trace_format);

    let result = match &args.command {
        Command::Export { input, compare, setting } => {
            debug!("{}: {:?}", t!("main.export").to_string(), input);
            match setting {
                Some(setting) if *setting != Setting::SshdConfig => {
                    // DSC expects one JSON line per exported instance.
                    invoke_export_instances(input.as_ref(), setting).and_then(|instances| {
                        for instance in instances {
                            println!("{}", serde_json::to_string(&instance)?);
                        }
                        Ok(Map::new())
                    })
                }
                _ => invoke_export(input.as_ref(), *compare),
            }
        }
        Command::Get { input, setting } => {
            let result = invoke_get(input.as_ref(), setting);
            // The default shell state is always emitted, even when no values are configured.
            if *setting == Setting::WindowsGlobal && result.as_ref().is_ok_and(Map::is_empty) {
                println!("{{}}");
            }
            result
        }
        Command::JsonRpc => {
            let result = dsc_lib_jsonrpc::serve(
                std::io::stdin().lock(),
                &mut std::io::stdout().lock(),
                |params, _| jsonrpc::invoke(params),
            );
            if let Err(err) = result {
                error!("{err}");
                return ExitCode::from(EXIT_FAILURE);
            }
            Ok(Map::new())
        }
        Command::Schema { setting } => {
            debug!("{}; {:?}", t!("main.schema").to_string(), setting);
            println!("{}", serde_json::to_string(&get_schema(setting)).unwrap());
            Ok(Map::new())
        }
        Command::Set {
            input,
            setting,
            what_if,
        } => {
            debug!("{}", t!("main.set", input = input).to_string());
            invoke_set(input, setting, *what_if)
        }
    };

    match result {
        Ok(output) => {
            if !output.is_empty() {
                match serde_json::to_string(&output) {
                    Ok(json) => println!("{json}"),
                    Err(e) => {
                        error!("{}", e);
                        return ExitCode::from(EXIT_FAILURE);
                    }
                }
            }
            ExitCode::from(EXIT_SUCCESS)
        }
        Err(e) => {
            error!("{}", e);
            ExitCode::from(EXIT_FAILURE)
        }
    }
}

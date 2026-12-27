// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use clap::{Parser, Subcommand};
use dsc_lib::cache::{self, CacheSettings};
use rust_i18n::t;
use serde_json::json;
use std::{io::{self, Write}, process::ExitCode};

rust_i18n::i18n!("locales", fallback = "en-us");

mod jsonrpc;

const EXIT_INVALID_ARGS: u8 = 1;
const EXIT_INVALID_INPUT: u8 = 2;
const EXIT_RESOURCE_ERROR: u8 = 3;

#[derive(Parser)]
#[command(about = t!("main.about").to_string())]
struct Args {
    #[command(subcommand)]
    operation: Operation,
}

#[derive(Subcommand)]
enum Operation {
    Discover,
    #[command(name = "jsonrpc", about = t!("main.jsonrpc").to_string())]
    JsonRpc,
    Schema,
    Get {
        #[arg(long, help = t!("main.input").to_string())]
        input: Option<String>,
    },
    Set {
        #[arg(long, help = t!("main.input").to_string())]
        input: String,
    },
    Test {
        #[arg(long, help = t!("main.input").to_string())]
        input: String,
    },
}

fn print_json(value: &impl serde::Serialize) -> Result<(), String> {
    let mut output = io::stdout().lock();
    serde_json::to_writer(&mut output, value).map_err(|error| error.to_string())?;
    writeln!(output).map_err(|error| error.to_string())
}

fn differences(input: &CacheSettings, settings: &CacheSettings) -> Vec<&'static str> {
    let mut differences = Vec::new();
    if input.remove_after_days_last_used.is_some()
        && input.remove_after_days_last_used != settings.remove_after_days_last_used {
        differences.push("removeAfterDaysLastUsed");
    }
    if input.max_cache_size_mb.is_some() && input.max_cache_size_mb != settings.max_cache_size_mb {
        differences.push("maxCacheSizeMB");
    }
    differences
}

fn write_error(message: &str) {
    eprintln!("{}", json!({"error": message}));
}

fn main() -> ExitCode {
    dsc_lib::settings::global::get_or_init().load();
    let args = match Args::try_parse() {
        Ok(args) => args,
        Err(error) => {
            let code = if error.use_stderr() { EXIT_INVALID_ARGS } else { 0 };
            let _ = error.print();
            return ExitCode::from(code);
        },
    };
    let result = match args.operation {
        Operation::JsonRpc => dsc_lib_jsonrpc::serve(io::stdin().lock(), &mut io::stdout().lock(), |params, _| jsonrpc::invoke(params))
            .map_err(|error| error.to_string()),
        Operation::Schema => print_json(&schemars::schema_for!(CacheSettings)),
        Operation::Discover => (if dsc_lib::settings::global::get_or_init().resolved().resource_path.restricted.value {
            Ok(Vec::new())
        } else {
            cache::discover(|message| eprintln!("{}", json!({"warn": message})))
        })
            .map_err(|error| error.to_string()).and_then(|manifests| {
            for path in manifests {
                print_json(&json!({"manifestPath": path}))?;
            }
            Ok(())
        }),
        operation => {
            let (input, set, test) = match operation {
                Operation::Get { input } => (input, false, false),
                Operation::Set { input } => (Some(input), true, false),
                Operation::Test { input } => (Some(input), false, true),
                _ => unreachable!(),
            };
            let input: CacheSettings = match serde_json::from_str(input.as_deref().unwrap_or("{}")) {
                Ok(input) => input,
                Err(error) => {
                    write_error(&t!("main.invalidInput", error = error));
                    return ExitCode::from(EXIT_INVALID_INPUT);
                },
            };
            let result = if set { cache::set_settings(&input) } else { cache::get_settings() };
            result.map_err(|error| error.to_string()).and_then(|settings| {
                if test {
                    print_json(&settings)?;
                    print_json(&differences(&input, &settings))
                } else {
                    print_json(&settings)
                }
            })
        },
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            write_error(&error);
            ExitCode::from(EXIT_RESOURCE_ERROR)
        },
    }
}

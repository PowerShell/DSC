// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use clap::Parser;
use rust_i18n::{i18n, t};
use std::{io::{self, Read, IsTerminal}, process::ExitCode};
use tracing::{error, warn, debug};

use args::{Arguments, SubCommand, TraceLevel};
use runcommand::RunCommand;
use utils::{enable_tracing, parse_input, run_command, EXIT_DSC_ERROR, EXIT_INVALID_ARGS};

pub mod args;
mod jsonrpc;
pub mod runcommand;
pub mod utils;

i18n!("locales", fallback = "en-us");

fn main() -> ExitCode {
    let args = Arguments::parse();
    let trace_level = match args.trace_level {
        Some(trace_level) => trace_level,
        None => {
            // get from DSC_TRACE_LEVEL env var
            if let Ok(trace_level) = std::env::var("DSC_TRACE_LEVEL") {
                match trace_level.to_lowercase().as_str() {
                    "error" => TraceLevel::Error,
                    "warn" => TraceLevel::Warn,
                    "info" => TraceLevel::Info,
                    "debug" => TraceLevel::Debug,
                    "trace" => TraceLevel::Trace,
                    _ => {
                        warn!("{}: {trace_level}", t!("main.invalidTraceLevel"));
                        TraceLevel::Info
                    }
                }
            } else {
                // default to info
                TraceLevel::Info
            }
        }
    };
    enable_tracing(&trace_level, &args.trace_format);
    warn!("{}", t!("main.notIdempotent"));

    if args.subcommand == SubCommand::JsonRpc {
        if let Err(err) = dsc_lib_jsonrpc::serve(io::stdin().lock(), &mut io::stdout().lock(), |params, _| jsonrpc::invoke(params)) {
            error!("{err}");
            return ExitCode::from(EXIT_DSC_ERROR);
        }
        return ExitCode::SUCCESS;
    }

    let stdin = if std::io::stdin().is_terminal() {
        None
    } else {
        debug!("{}", t!("main.readStdin"));
        let mut buffer: Vec<u8> = Vec::new();
        io::stdin().read_to_end(&mut buffer).unwrap();
        let stdin = match String::from_utf8(buffer) {
            Ok(stdin) => stdin,
            Err(e) => {
                error!("{}: {e}", t!("main.invalidUtf8"));
                return ExitCode::from(EXIT_INVALID_ARGS);
            },
        };
        // parse_input expects at most 1 input, so wrapping Some(empty input) would throw it off
        if stdin.is_empty() {
            debug!("{}", t!("main.emptyStdin"));
            None
        }
        else {
            Some(stdin)
        }
    };

    let mut command: RunCommand;

    match args.subcommand {
        SubCommand::Get { arguments, executable, exit_code } => {
            command = match parse_input(arguments, executable, exit_code, stdin) {
                Ok(command) => command,
                Err(code) => return ExitCode::from(code),
            };
        }
        SubCommand::Set { arguments, executable, exit_code } => {
            command = match parse_input(arguments, executable, exit_code, stdin) {
                Ok(command) => command,
                Err(code) => return ExitCode::from(code),
            };
            if let Err(err) = run_command(&mut command, true) {
                error!("{err}");
                return ExitCode::from(EXIT_DSC_ERROR);
            }
        }
        SubCommand::JsonRpc => unreachable!(),
    }

    println!("{}", command.to_json());
    ExitCode::SUCCESS
}

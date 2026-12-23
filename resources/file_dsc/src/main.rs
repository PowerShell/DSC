// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

#[cfg(windows)]
mod acl;
mod file;
mod jsonrpc;
mod types;

use crate::file::{get, set, test};
use crate::types::{FileAccessControlList, FileContent};
use rust_i18n::t;
use serde::Serialize;
use serde_json::json;
use std::env;
use std::process::ExitCode;

rust_i18n::i18n!("locales", fallback = "en-us");

const EXIT_SUCCESS: u8 = 0;
const EXIT_INVALID_ARGS: u8 = 1;
const EXIT_INVALID_INPUT: u8 = 2;
const EXIT_RESOURCE_ERROR: u8 = 3;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let Some(operation) = args.first() else {
        return fail(EXIT_INVALID_ARGS, &t!("main.missingOperation"));
    };

    if operation == "acl" {
        return handle_acl(&args[1..]);
    }

    if operation == "jsonrpc" {
        return match dsc_lib_jsonrpc::serve(
            std::io::stdin().lock(),
            &mut std::io::stdout().lock(),
            jsonrpc::invoke,
        ) {
            Ok(()) => ExitCode::from(EXIT_SUCCESS),
            Err(error) => fail(EXIT_RESOURCE_ERROR, &error.to_string()),
        };
    }

    let input = match parse_input_arg(&args[1..]) {
        Ok(input) => input,
        Err(code) => return code,
    };
    match operation.as_str() {
        "get" | "set" | "test" => {
            let input = match require_input(input) {
                Ok(input) => input,
                Err(code) => return code,
            };
            match operation.as_str() {
                "get" => handle_result(get(&input)),
                "set" => handle_result(set(&input, &mut |message| {
                    eprintln!("{}", json!({ "info": message }));
                })),
                "test" => handle_result(test(&input)),
                _ => unreachable!(),
            }
        }
        _ => fail(
            EXIT_INVALID_ARGS,
            &t!("main.unknownOperation", operation = operation),
        ),
    }
}

fn handle_acl(args: &[String]) -> ExitCode {
    let Some(operation) = args.first() else {
        return fail(EXIT_INVALID_ARGS, &t!("acl.missingOperation"));
    };
    if !matches!(operation.as_str(), "get" | "set" | "test") {
        return fail(
            EXIT_INVALID_ARGS,
            &t!("acl.unknownOperation", operation = operation),
        );
    }
    let input = match parse_input_arg(&args[1..]) {
        Ok(input) => input,
        Err(code) => return code,
    };
    let input = match require_acl_input(input) {
        Ok(input) => input,
        Err(code) => return code,
    };
    let what_if = args.iter().any(|arg| arg == "--what-if" || arg == "-w");

    #[cfg(windows)]
    {
        match operation.as_str() {
            "get" => handle_result(acl::get(&input)),
            "set" => handle_result(acl::set(&input, what_if)),
            "test" => handle_result(acl::test(&input)),
            _ => unreachable!(),
        }
    }

    #[cfg(not(windows))]
    {
        let _ = (operation, input, what_if);
        fail(EXIT_RESOURCE_ERROR, &t!("acl.windowsOnly"))
    }
}

fn parse_input_arg(args: &[String]) -> Result<Option<&str>, ExitCode> {
    let mut index = 0;
    while index < args.len() {
        if args[index] == "--input" || args[index] == "-i" {
            let Some(input) = args.get(index + 1) else {
                return Err(fail(EXIT_INVALID_ARGS, &t!("main.missingInputValue")));
            };
            return Ok(Some(input));
        }
        index += 1;
    }
    Ok(None)
}

fn require_input(input: Option<&str>) -> Result<FileContent, ExitCode> {
    let Some(input) = input else {
        return Err(fail(EXIT_INVALID_ARGS, &t!("main.missingInput")));
    };

    serde_json::from_str(input).map_err(|error| {
        fail(
            EXIT_INVALID_INPUT,
            &t!("main.invalidJson", error = error.to_string()),
        )
    })
}

fn require_acl_input(input: Option<&str>) -> Result<FileAccessControlList, ExitCode> {
    let Some(input) = input else {
        return Err(fail(EXIT_INVALID_ARGS, &t!("main.missingInput")));
    };

    serde_json::from_str(input).map_err(|error| {
        fail(
            EXIT_INVALID_INPUT,
            &t!("main.invalidJson", error = error.to_string()),
        )
    })
}

fn handle_result<T: Serialize>(result: Result<T, String>) -> ExitCode {
    let value = match result {
        Ok(value) => value,
        Err(error) => return fail(EXIT_RESOURCE_ERROR, &error),
    };

    match serde_json::to_string(&value) {
        Ok(json) => {
            println!("{json}");
            ExitCode::from(EXIT_SUCCESS)
        }
        Err(error) => fail(
            EXIT_RESOURCE_ERROR,
            &t!("main.serializeError", error = error.to_string()),
        ),
    }
}

fn fail(exit_code: u8, message: &str) -> ExitCode {
    eprintln!("{}", json!({ "error": message }));
    ExitCode::from(exit_code)
}

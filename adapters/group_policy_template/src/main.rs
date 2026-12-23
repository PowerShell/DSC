// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

#[cfg(windows)]
mod admx;
#[cfg(any(windows, test))]
mod jsonrpc;
#[cfg(windows)]
mod registry;

use rust_i18n::t;
use serde_json::json;
use std::process::ExitCode;

rust_i18n::i18n!("locales", fallback = "en-us");

const EXIT_SUCCESS: u8 = 0;
const EXIT_INVALID_ARGS: u8 = 1;
const EXIT_INVALID_INPUT: u8 = 2;
const EXIT_RESOURCE_ERROR: u8 = 3;

fn write_error(message: &str) {
    eprintln!("{}", json!({ "error": message }));
}

#[cfg(not(windows))]
fn main() -> ExitCode {
    write_error(&t!("main.windowsOnly"));
    ExitCode::from(EXIT_RESOURCE_ERROR)
}

#[cfg(windows)]
fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(operation) = args.first().map(String::as_str) else {
        write_error(&t!("main.missingOperation"));
        return ExitCode::from(EXIT_INVALID_ARGS);
    };

    let result = match operation {
        "jsonrpc" => {
            let mut stdout = std::io::stdout().lock();
            return match dsc_lib_jsonrpc::serve(std::io::stdin().lock(), &mut stdout, |params, _| jsonrpc::invoke(params)) {
                Ok(()) => ExitCode::from(EXIT_SUCCESS),
                Err(error) => {
                    write_error(&error.to_string());
                    ExitCode::from(EXIT_RESOURCE_ERROR)
                }
            };
        }
        "list" => admx::list_resources(),
        "get" | "set" => {
            let Some(resource_type) = argument_value(&args, "--resource-type") else {
                write_error(&t!("main.missingArgument", argument = "--resource-type"));
                return ExitCode::from(EXIT_INVALID_ARGS);
            };
            let Some(resource_path) = argument_value(&args, "--resource-path") else {
                write_error(&t!("main.missingArgument", argument = "--resource-path"));
                return ExitCode::from(EXIT_INVALID_ARGS);
            };
            if operation == "get" {
                let input = argument_value(&args, "--input").unwrap_or_default();
                registry::get(input, resource_type, resource_path)
            } else {
                let Some(input) = argument_value(&args, "--input") else {
                    write_error(&t!("main.missingArgument", argument = "--input"));
                    return ExitCode::from(EXIT_INVALID_ARGS);
                };
                registry::set(input, resource_type, resource_path)
            }
        }
        unknown => {
            write_error(&t!("main.unknownOperation", operation = unknown));
            return ExitCode::from(EXIT_INVALID_ARGS);
        }
    };

    match result {
        Ok(lines) => {
            for line in lines {
                println!("{line}");
            }
            ExitCode::from(EXIT_SUCCESS)
        }
        Err(error) => {
            write_error(&error.to_string());
            let code = if error.is_input_error() {
                EXIT_INVALID_INPUT
            } else {
                EXIT_RESOURCE_ERROR
            };
            ExitCode::from(code)
        }
    }
}

#[cfg(windows)]
fn argument_value<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.windows(2)
        .find(|pair| pair[0] == name)
        .map(|pair| pair[1].as_str())
}

#[cfg(all(test, windows))]
mod tests {
    use super::argument_value;

    #[test]
    fn finds_named_argument_values() {
        let args = vec![
            "get".to_string(),
            "--input".to_string(),
            "{}".to_string(),
            "--resource-type".to_string(),
            "GPO.Parent/Category".to_string(),
        ];
        assert_eq!(argument_value(&args, "--input"), Some("{}"));
        assert_eq!(
            argument_value(&args, "--resource-type"),
            Some("GPO.Parent/Category")
        );
        assert_eq!(argument_value(&args, "--missing"), None);
    }
}

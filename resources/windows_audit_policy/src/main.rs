// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

#[cfg_attr(not(windows), allow(dead_code))]
mod subcategories;
#[cfg_attr(not(windows), allow(dead_code))]
mod types;

#[cfg_attr(not(windows), allow(dead_code))]
mod jsonrpc;

#[cfg(windows)]
mod audit;
#[cfg(windows)]
mod options;

use rust_i18n::t;
use std::process::ExitCode;

rust_i18n::i18n!("locales", fallback = "en-us");

const EXIT_SUCCESS: u8 = 0;
const EXIT_INVALID_ARGS: u8 = 1;
const EXIT_INVALID_INPUT: u8 = 2;
const EXIT_AUDIT_ERROR: u8 = 3;
const EXIT_ELEVATION_REQUIRED: u8 = 4;

/// Write a JSON error object to stderr: `{"error":"<message>"}`
fn write_error(message: &str) {
    eprintln!("{}", serde_json::json!({"error": message}));
}

#[cfg(not(windows))]
fn main() -> ExitCode {
    write_error(&t!("main.windowsOnly"));
    ExitCode::from(EXIT_AUDIT_ERROR)
}

#[cfg(windows)]
fn main() -> ExitCode {
    use types::{AuditPolicy, AuditPolicyList, AuditPolicyOption};

    let args: Vec<String> = std::env::args().collect();

    if args.len() < 2 {
        write_error(&t!("main.missingOperation"));
        return ExitCode::from(EXIT_INVALID_ARGS);
    }

    let operation = args[1].as_str();
    if operation == "jsonrpc" {
        if let Some(argument) = args.get(2) {
            write_error(&t!("jsonrpc.unexpectedArgument", argument = argument));
            return ExitCode::from(EXIT_INVALID_ARGS);
        }
        return match dsc_lib_jsonrpc::serve(
            std::io::stdin().lock(),
            &mut std::io::stdout().lock(),
            |params, _| jsonrpc::invoke(params),
        ) {
            Ok(()) => ExitCode::from(EXIT_SUCCESS),
            Err(error) => {
                write_error(&error.to_string());
                ExitCode::from(EXIT_AUDIT_ERROR)
            }
        };
    }
    if !matches!(operation, "get" | "set" | "export") {
        write_error(&t!("main.unknownOperation", operation = operation));
        return ExitCode::from(EXIT_INVALID_ARGS);
    }

    let Some(target) = args.get(2) else {
        write_error(&t!("main.missingTarget"));
        return ExitCode::from(EXIT_INVALID_ARGS);
    };

    let Arguments { input: input_json, what_if } = match parse_arguments(operation, &args) {
        Ok(arguments) => arguments,
        Err(code) => return code,
    };

    match (operation, target.as_str()) {
        ("get", "subcategory") => match require_input::<AuditPolicy>(input_json) {
            Ok(input) => finish(audit::get_audit_policy(&input)),
            Err(code) => code,
        },
        ("set", "subcategory") => match require_input::<AuditPolicy>(input_json) {
            Ok(input) => finish(audit::set_audit_policy(&input, what_if)),
            Err(code) => code,
        },
        ("export", "subcategory") => finish_many(audit::export_audit_policies()),
        ("get", "subcategory-list") => match require_input::<AuditPolicyList>(input_json) {
            Ok(input) => finish(audit::get_audit_policy_list(&input)),
            Err(code) => code,
        },
        ("set", "subcategory-list") => match require_input::<AuditPolicyList>(input_json) {
            Ok(input) => finish(audit::set_audit_policy_list(&input, what_if)),
            Err(code) => code,
        },
        ("export", "subcategory-list") => finish(audit::export_audit_policy_list()),
        ("get", "option") => match require_input::<AuditPolicyOption>(input_json) {
            Ok(input) => finish(options::get_option(&input)),
            Err(code) => code,
        },
        ("set", "option") => match require_input::<AuditPolicyOption>(input_json) {
            Ok(input) => finish(options::set_option(&input, what_if)),
            Err(code) => code,
        },
        ("export", "option") => finish_many(options::export_options()),
        (_, target) => {
            write_error(&t!("main.unknownTarget", target = target));
            ExitCode::from(EXIT_INVALID_ARGS)
        }
    }
}

/// Deserialize the required JSON input, or return the exit code to use.
#[cfg(windows)]
fn require_input<T: serde::de::DeserializeOwned>(input_json: Option<String>) -> Result<T, ExitCode> {
    let Some(json) = input_json else {
        write_error(&t!("main.missingInput"));
        return Err(ExitCode::from(EXIT_INVALID_ARGS));
    };
    serde_json::from_str(&json).map_err(|error| {
        write_error(&t!("main.invalidJson", error = error.to_string()));
        ExitCode::from(EXIT_INVALID_INPUT)
    })
}

/// Serialize a value to JSON and print it to stdout, or return the exit code to use.
#[cfg(windows)]
fn print_json(value: &impl serde::Serialize) -> Result<(), ExitCode> {
    match serde_json::to_string(value) {
        Ok(json) => {
            println!("{json}");
            Ok(())
        }
        Err(error) => {
            write_error(&t!("main.serializeFailed", error = error.to_string()));
            Err(ExitCode::from(EXIT_AUDIT_ERROR))
        }
    }
}

/// Map a resource error to its documented exit code.
#[cfg(windows)]
fn exit_code_for(error: &types::AuditError) -> ExitCode {
    use types::AuditError;

    ExitCode::from(match error {
        AuditError::ElevationRequired => EXIT_ELEVATION_REQUIRED,
        AuditError::InvalidInput(_) => EXIT_INVALID_INPUT,
        AuditError::Audit(_) => EXIT_AUDIT_ERROR,
    })
}

/// Print a single result as JSON, or write the error and return its exit code.
#[cfg(windows)]
fn finish<T: serde::Serialize>(result: Result<T, types::AuditError>) -> ExitCode {
    match result {
        Ok(value) => match print_json(&value) {
            Ok(()) => ExitCode::from(EXIT_SUCCESS),
            Err(code) => code,
        },
        Err(error) => {
            write_error(&error.to_string());
            exit_code_for(&error)
        }
    }
}

/// Print each exported instance on its own line, or write the error and return its exit code.
#[cfg(windows)]
fn finish_many<T: serde::Serialize>(result: Result<Vec<T>, types::AuditError>) -> ExitCode {
    match result {
        Ok(values) => {
            for value in &values {
                if let Err(code) = print_json(value) {
                    return code;
                }
            }
            ExitCode::from(EXIT_SUCCESS)
        }
        Err(error) => {
            write_error(&error.to_string());
            exit_code_for(&error)
        }
    }
}

/// The options that may follow the operation and the target.
#[cfg(windows)]
#[derive(Debug, Default, PartialEq, Eq)]
struct Arguments {
    /// The JSON given with `--input` / `-i`.
    input: Option<String>,
    /// Whether `--what-if` / `-w` was given.
    what_if: bool,
}

/// Parse every argument after the operation and the target (arguments 1 and 2). Only
/// `--input <json>` and `--what-if` are accepted, and `--what-if` only with `set`; anything else
/// is rejected before any operation is dispatched, so a misspelled or misplaced preview flag can
/// never turn into a real change or be silently ignored.
///
/// The value of `--input` can't start with `-`, so a missing value never swallows the next flag
/// (`--input --what-if`), and `--input` can only be given once, so a later `--input` can't
/// replace the value that an earlier one was meant to have.
///
/// # Arguments
///
/// * `operation` - The operation given as argument 1, already known to be valid.
/// * `args` - The full command line, including the executable, the operation and the target.
///
/// # Errors
///
/// Returns the exit code to use when `--input` has no value, is repeated, `--what-if` is given
/// with an operation other than `set`, or an argument is unknown.
#[cfg(windows)]
fn parse_arguments(operation: &str, args: &[String]) -> Result<Arguments, ExitCode> {
    let mut arguments = Arguments::default();
    let mut index = 3;
    while index < args.len() {
        match args[index].as_str() {
            "--input" | "-i" => {
                let Some(value) = args.get(index + 1).filter(|value| !value.starts_with('-')) else {
                    write_error(&t!("main.missingInputValue"));
                    return Err(ExitCode::from(EXIT_INVALID_ARGS));
                };
                if arguments.input.is_some() {
                    write_error(&t!("main.duplicateInput"));
                    return Err(ExitCode::from(EXIT_INVALID_ARGS));
                }
                arguments.input = Some(value.clone());
                index += 2;
            }
            argument @ ("--what-if" | "-w") => {
                if operation != "set" {
                    write_error(&t!("main.whatIfNotSupported", argument = argument, operation = operation));
                    return Err(ExitCode::from(EXIT_INVALID_ARGS));
                }
                arguments.what_if = true;
                index += 1;
            }
            unknown => {
                write_error(&t!("main.unknownArgument", argument = unknown));
                return Err(ExitCode::from(EXIT_INVALID_ARGS));
            }
        }
    }
    Ok(arguments)
}

#[cfg(all(test, windows))]
mod tests {
    use super::{Arguments, EXIT_INVALID_ARGS, parse_arguments};
    use std::process::ExitCode;

    /// Parse `list` as the command line, taking the operation from its second element.
    fn parse(list: &[&str]) -> Result<Arguments, ExitCode> {
        let args: Vec<String> = list.iter().map(ToString::to_string).collect();
        parse_arguments(list[1], &args)
    }

    fn parsed(input: Option<&str>, what_if: bool) -> Arguments {
        Arguments {
            input: input.map(ToString::to_string),
            what_if,
        }
    }

    #[test]
    fn finds_long_and_short_input_arguments_after_the_target() {
        assert_eq!(parse(&["exe", "get", "subcategory", "--input", "{}"]), Ok(parsed(Some("{}"), false)));
        assert_eq!(parse(&["exe", "set", "option", "-w", "-i", "[]"]), Ok(parsed(Some("[]"), true)));
        assert_eq!(parse(&["exe", "export", "subcategory"]), Ok(parsed(None, false)));
        assert_eq!(parse(&["exe", "get", "subcategory", "--input"]), Err(ExitCode::from(EXIT_INVALID_ARGS)));
    }

    #[test]
    fn finds_what_if_flag_after_the_target() {
        assert_eq!(parse(&["exe", "set", "subcategory", "--what-if", "--input", "{}"]), Ok(parsed(Some("{}"), true)));
        assert_eq!(parse(&["exe", "set", "option", "--input", "{}", "-w"]), Ok(parsed(Some("{}"), true)));
        assert_eq!(parse(&["exe", "set", "subcategory", "--input", "{}"]), Ok(parsed(Some("{}"), false)));
        // The operation and target positions are never read as flags.
        assert_eq!(parse(&["exe", "-w", "subcategory"]), Ok(parsed(None, false)));
    }

    #[test]
    fn rejects_what_if_for_every_operation_but_set() {
        let invalid = Err(ExitCode::from(EXIT_INVALID_ARGS));
        for flag in ["--what-if", "-w"] {
            assert_eq!(parse(&["exe", "get", "subcategory", "--input", "{}", flag]), invalid, "{flag}");
            assert_eq!(parse(&["exe", "get", "option", flag, "--input", "{}"]), invalid, "{flag}");
            assert_eq!(parse(&["exe", "export", "subcategory", flag]), invalid, "{flag}");
            assert_eq!(parse(&["exe", "export", "subcategory-list", flag]), invalid, "{flag}");
        }
    }

    #[test]
    fn input_never_consumes_a_flag_as_its_value() {
        let invalid = Err(ExitCode::from(EXIT_INVALID_ARGS));
        let json = r#"{"name":"CrashOnAuditFail","enabled":true}"#;
        for flag in ["--what-if", "-w", "--input", "-i", "--whatif"] {
            assert_eq!(parse(&["exe", "set", "option", "--input", flag, "--input", json]), invalid, "{flag}");
            assert_eq!(parse(&["exe", "set", "option", "-i", flag]), invalid, "{flag}");
        }
    }

    #[test]
    fn rejects_input_given_more_than_once() {
        let invalid = Err(ExitCode::from(EXIT_INVALID_ARGS));
        assert_eq!(parse(&["exe", "set", "subcategory", "--input", "{}", "--input", "{}"]), invalid);
        assert_eq!(parse(&["exe", "set", "subcategory", "-i", "{}", "-w", "-i", "{}"]), invalid);
    }

    #[test]
    fn rejects_unknown_arguments_before_and_after_input() {
        let invalid = Err(ExitCode::from(EXIT_INVALID_ARGS));
        assert_eq!(parse(&["exe", "set", "option", "--whatif", "--input", "{}"]), invalid);
        assert_eq!(parse(&["exe", "set", "option", "--input", "{}", "--whatif"]), invalid);
        assert_eq!(parse(&["exe", "set", "subcategory", "--input", "{}", "extra"]), invalid);
        assert_eq!(parse(&["exe", "get", "subcategory", "-x"]), invalid);
    }
}

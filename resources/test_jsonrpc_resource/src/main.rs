// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use std::{io, process::ExitCode};

use dsc_lib_jsonrpc::{ExecutionType, Operation, RpcError, TraceLevel, serve};
use rust_i18n::t;
use serde_json::{Value, json};

rust_i18n::i18n!("locales", fallback = "en-us");

fn main() -> ExitCode {
    let mut get_count = 0;
    let result = serve(
        io::stdin().lock(),
        &mut io::stdout().lock(),
        |params, notifications| {
            let unsupported = || RpcError::invalid_params(t!("fixture.unsupportedInvocation"));
            if !params
                .resource_type
                .eq_ignore_ascii_case("Test/JsonRpcResource")
                || params.execution_type != ExecutionType::Actual
            {
                return Err(unsupported());
            }
            match params.operation {
                Operation::Get => {
                    let value = params
                        .properties
                        .as_ref()
                        .and_then(|properties| properties.get("value"))
                        .and_then(Value::as_str)
                        .ok_or_else(|| RpcError::invalid_params(t!("fixture.missingValue")))?;
                    get_count += 1;
                    notifications.trace(TraceLevel::Debug, &t!("fixture.getTrace"));
                    Ok(json!({"value": value, "getCount": get_count}))
                }
                Operation::Export => Ok(json!([{"value": "exported"}])),
                _ => Err(unsupported()),
            }
        },
    );
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{}", json!({"error": error.to_string()}));
            ExitCode::FAILURE
        }
    }
}

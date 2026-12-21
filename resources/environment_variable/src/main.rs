// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

mod types;

#[cfg(windows)]
mod environment;

use rust_i18n::t;
use std::process::ExitCode;
use types::{
    EnvironmentPathVariable, EnvironmentPathVariableFilter, EnvironmentVariable,
    EnvironmentVariableFilter, EnvironmentVariableFilterItem, EnvironmentVariableFilterList,
    EnvironmentVariableItem, EnvironmentVariableList, Operation,
};

rust_i18n::i18n!("locales", fallback = "en-us");

const EXIT_SUCCESS: u8 = 0;
const EXIT_INVALID_ARGS: u8 = 1;
const EXIT_INVALID_INPUT: u8 = 2;
const EXIT_RESOURCE_ERROR: u8 = 3;
const EXIT_ELEVATION_REQUIRED: u8 = 4;

#[derive(Clone, Copy)]
enum InputKind {
    Scalar,
    Path,
    List,
}

fn write_error(message: &str) {
    eprintln!("{}", serde_json::json!({ "error": message }));
}

fn print_json(value: &impl serde::Serialize) -> Result<(), ExitCode> {
    match serde_json::to_string(value) {
        Ok(json) => {
            println!("{json}");
            Ok(())
        }
        Err(error) => {
            write_error(&t!("main.serializeError", error = error.to_string()));
            Err(ExitCode::from(EXIT_RESOURCE_ERROR))
        }
    }
}

fn parse_list(
    input_json: Option<String>,
    operation: Operation,
    kind: InputKind,
) -> Result<EnvironmentVariableList, (String, u8)> {
    let json =
        input_json.ok_or_else(|| (t!("main.missingInput").to_string(), EXIT_INVALID_ARGS))?;

    let input = match kind {
        InputKind::List => serde_json::from_str::<EnvironmentVariableList>(&json),
        InputKind::Scalar => {
            serde_json::from_str::<EnvironmentVariable>(&json).map(EnvironmentVariableList::from)
        }
        InputKind::Path => serde_json::from_str::<EnvironmentPathVariable>(&json)
            .map(EnvironmentVariableList::from),
    }
    .map_err(|error| {
        (
            t!("main.invalidJson", error = error.to_string()).to_string(),
            EXIT_INVALID_INPUT,
        )
    })?;

    input
        .validate(operation)
        .map_err(|error| (error, EXIT_INVALID_INPUT))?;
    Ok(input)
}

/// Parses the optional export filter for the resource selected by `kind`.
///
/// The list resource takes a list of filters. The scalar and path resources take a
/// single filter shaped like their own instances, so every exported instance has that
/// shape. Without input, the list resource exports every variable as a scalar item and
/// the single resources export every variable in their own shape.
fn parse_export_filters(
    input_json: Option<&str>,
    kind: InputKind,
) -> Result<EnvironmentVariableFilterList, (String, u8)> {
    let input = match kind {
        InputKind::List => {
            from_json::<EnvironmentVariableFilterList>(input_json)?.unwrap_or_default()
        }
        InputKind::Scalar => EnvironmentVariableFilterItem::Scalar(
            from_json::<EnvironmentVariableFilter>(input_json)?.unwrap_or_default(),
        )
        .into(),
        InputKind::Path => EnvironmentVariableFilterItem::Path(
            from_json::<EnvironmentPathVariableFilter>(input_json)?.unwrap_or_default(),
        )
        .into(),
    };
    input
        .validate()
        .map_err(|error| (error, EXIT_INVALID_INPUT))?;
    Ok(input)
}

/// Deserializes optional JSON input, mapping parse failures to the invalid input exit code.
fn from_json<T: serde::de::DeserializeOwned>(json: Option<&str>) -> Result<Option<T>, (String, u8)> {
    json.map(|json| {
        serde_json::from_str::<T>(json).map_err(|error| {
            (
                t!("main.invalidJson", error = error.to_string()).to_string(),
                EXIT_INVALID_INPUT,
            )
        })
    })
    .transpose()
}

/// Prints exported state: the list resource as one instance, the scalar and path
/// resources as one instance per line for each exported variable. Path variables keep a
/// custom delimiter so the exported instances can be applied again.
fn print_export(value: &EnvironmentVariableList, kind: InputKind) -> Result<(), ExitCode> {
    let instances = if matches!(kind, InputKind::List) {
        value.to_export_value().map(|instance| vec![instance])
    } else {
        value
            .environment_variables
            .iter()
            .map(EnvironmentVariableItem::to_export_value)
            .collect()
    };
    match instances {
        Ok(instances) => instances.iter().try_for_each(print_json),
        Err(error) => {
            write_error(&t!("main.serializeError", error = error.to_string()));
            Err(ExitCode::from(EXIT_RESOURCE_ERROR))
        }
    }
}

/// The result of an operation, which determines how it's printed.
#[cfg(windows)]
enum Output {
    /// The state returned by the get and set operations.
    State(EnvironmentVariableList),
    /// The state and differing properties returned by the test operation.
    Test(environment::TestResult),
    /// The instances returned by the export operation.
    Export(EnvironmentVariableList),
}

/// Lists the properties that aren't in the desired state, in the shape of the resource:
/// `_exist` or `value` for the scalar and path resources, and `environmentVariables`
/// for the list resource when any variable isn't in the desired state.
#[cfg(windows)]
fn differing_properties(
    differing: &[Option<environment::DifferingProperty>],
    kind: InputKind,
) -> Vec<&'static str> {
    if matches!(kind, InputKind::List) {
        return if differing.iter().any(Option::is_some) {
            vec!["environmentVariables"]
        } else {
            Vec::new()
        };
    }
    differing
        .iter()
        .flatten()
        .flat_map(|property| property.names().iter().copied())
        .collect()
}

/// Prints the test result for the `stateAndDiff` return kind: the actual state on the
/// first line and the properties that aren't in the desired state on the second.
#[cfg(windows)]
fn print_test(result: environment::TestResult, kind: InputKind) -> Result<(), ExitCode> {
    let differing = differing_properties(&result.differing, kind);
    print_result(result.state, kind)?;
    print_json(&differing)
}

fn serialize_result(
    mut value: EnvironmentVariableList,
    kind: InputKind,
) -> Result<serde_json::Value, String> {
    if matches!(kind, InputKind::List) {
        return serde_json::to_value(value)
            .map_err(|error| t!("main.serializeError", error = error.to_string()).to_string());
    }

    let variable = value
        .environment_variables
        .pop()
        .ok_or_else(|| t!("main.missingState").to_string())?;
    let mut output = serde_json::to_value(variable)
        .map_err(|error| t!("main.serializeError", error = error.to_string()).to_string())?;
    if let Some(in_desired_state) = value.in_desired_state {
        output["_inDesiredState"] = serde_json::Value::Bool(in_desired_state);
    }
    Ok(output)
}

fn print_result(value: EnvironmentVariableList, kind: InputKind) -> Result<(), ExitCode> {
    match serialize_result(value, kind) {
        Ok(output) => print_json(&output),
        Err(error) => {
            write_error(&error);
            Err(ExitCode::from(EXIT_RESOURCE_ERROR))
        }
    }
}

#[cfg(not(windows))]
fn main() -> ExitCode {
    write_error(&t!("main.windowsOnly"));
    ExitCode::from(EXIT_RESOURCE_ERROR)
}

#[cfg(windows)]
fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 2 {
        write_error(&t!("main.missingOperation"));
        return ExitCode::from(EXIT_INVALID_ARGS);
    }

    let operation = args[1].as_str();
    let input_json = match parse_input_arg(&args) {
        Ok(input) => input,
        Err(code) => return code,
    };
    let kind = if args.iter().any(|arg| arg == "--list") {
        InputKind::List
    } else if args.iter().any(|arg| arg == "--path") {
        InputKind::Path
    } else {
        InputKind::Scalar
    };

    let input = match operation {
        "get" => parse_list(input_json, Operation::Get, kind)
            .map(|input| environment::get_variables(&input).map(Output::State)),
        "set" => parse_list(input_json, Operation::Set, kind)
            .map(|input| environment::set_variables(&input).map(Output::State)),
        "test" => parse_list(input_json, Operation::Test, kind)
            .map(|input| environment::test_variables(&input).map(Output::Test)),
        "export" => parse_export_filters(input_json.as_deref(), kind)
            .map(|input| environment::export_variables(&input).map(Output::Export)),
        _ => {
            write_error(&t!("main.unknownOperation", operation = operation));
            return ExitCode::from(EXIT_INVALID_ARGS);
        }
    };
    let result = match input {
        Ok(result) => result,
        Err((error, exit_code)) => {
            write_error(&error);
            return ExitCode::from(exit_code);
        }
    };

    match result {
        Ok(output) => {
            let printed = match output {
                Output::State(value) => print_result(value, kind),
                Output::Test(result) => print_test(result, kind),
                Output::Export(value) => print_export(&value, kind),
            };
            if let Err(code) = printed {
                return code;
            }
            ExitCode::from(EXIT_SUCCESS)
        }
        Err(error) => {
            write_error(&error.to_string());
            ExitCode::from(if error.is_elevation_required() {
                EXIT_ELEVATION_REQUIRED
            } else {
                EXIT_RESOURCE_ERROR
            })
        }
    }
}

fn parse_input_arg(args: &[String]) -> Result<Option<String>, ExitCode> {
    let mut index = 2;
    while index < args.len() {
        if args[index] == "--input" || args[index] == "-i" {
            if index + 1 < args.len() {
                return Ok(Some(args[index + 1].clone()));
            }
            write_error(&t!("main.missingInputValue"));
            return Err(ExitCode::from(EXIT_INVALID_ARGS));
        }
        index += 1;
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::{InputKind, parse_export_filters, parse_input_arg, parse_list, serialize_result};
    use crate::types::{EnvironmentVariableFilterItem, EnvironmentVariableItem, Operation};

    #[test]
    fn parses_each_input_kind() {
        let scalar = parse_list(
            Some(r#"{"name":"Scalar","value":"text"}"#.to_string()),
            Operation::Set,
            InputKind::Scalar,
        )
        .unwrap();
        assert!(matches!(
            scalar.environment_variables[0],
            EnvironmentVariableItem::Scalar(_)
        ));

        let path = parse_list(
            Some(r#"{"name":"Path","value":["one"],"delimiter":"::"}"#.to_string()),
            Operation::Set,
            InputKind::Path,
        )
        .unwrap();
        assert!(matches!(
            path.environment_variables[0],
            EnvironmentVariableItem::Path(_)
        ));

        let list = parse_list(
            Some(
                r#"{"environmentVariables":[{"name":"Scalar","value":"text"},{"name":"Path","value":["one"]}]}"#
                    .to_string(),
            ),
            Operation::Test,
            InputKind::List,
        )
        .unwrap();
        assert_eq!(list.environment_variables.len(), 2);
    }

    #[test]
    fn reports_missing_invalid_and_failed_validation() {
        assert_eq!(
            parse_list(None, Operation::Get, InputKind::Scalar)
                .unwrap_err()
                .1,
            super::EXIT_INVALID_ARGS
        );
        assert_eq!(
            parse_list(
                Some("{invalid".to_string()),
                Operation::Get,
                InputKind::Scalar
            )
            .unwrap_err()
            .1,
            super::EXIT_INVALID_INPUT
        );
        assert_eq!(
            parse_list(
                Some(r#"{"name":"MissingValue"}"#.to_string()),
                Operation::Set,
                InputKind::Scalar
            )
            .unwrap_err()
            .1,
            super::EXIT_INVALID_INPUT
        );
    }

    #[test]
    fn parses_and_validates_export_filters() {
        assert!(
            parse_export_filters(None, InputKind::List)
                .unwrap()
                .environment_variables
                .is_empty()
        );
        assert_eq!(
            parse_export_filters(Some("{invalid"), InputKind::List)
                .unwrap_err()
                .1,
            super::EXIT_INVALID_INPUT
        );
        assert!(
            parse_export_filters(
                Some(r#"{"environmentVariables":[{"name":"*Path","value":[]}]}"#),
                InputKind::List
            )
            .is_ok()
        );
        assert_eq!(
            parse_export_filters(
                Some(r#"{"environmentVariables":[{"name":"Path","delimiter":""}]}"#),
                InputKind::List
            )
            .unwrap_err()
            .1,
            super::EXIT_INVALID_INPUT
        );
    }

    #[test]
    fn single_resource_export_filters_match_resource_shape() {
        let scalar = parse_export_filters(None, InputKind::Scalar).unwrap();
        assert!(matches!(
            scalar.environment_variables.as_slice(),
            [EnvironmentVariableFilterItem::Scalar(filter)] if filter.name.is_none()
        ));

        let path = parse_export_filters(None, InputKind::Path).unwrap();
        assert!(matches!(
            path.environment_variables.as_slice(),
            [EnvironmentVariableFilterItem::Path(filter)] if filter.name.is_none()
        ));

        let path = parse_export_filters(Some(r#"{"name":"*Path"}"#), InputKind::Path)
            .unwrap();
        assert!(matches!(
            path.environment_variables.as_slice(),
            [EnvironmentVariableFilterItem::Path(filter)] if filter.name.as_deref() == Some("*Path")
        ));

        assert_eq!(
            parse_export_filters(
                Some(r#"{"name":"Path","delimiter":";"}"#),
                InputKind::Scalar
            )
            .unwrap_err()
            .1,
            super::EXIT_INVALID_INPUT
        );
        assert_eq!(
            parse_export_filters(
                Some(r#"{"name":"Path","delimiter":""}"#),
                InputKind::Path
            )
            .unwrap_err()
            .1,
            super::EXIT_INVALID_INPUT
        );
    }

    #[test]
    fn serializes_single_and_list_results() {
        let mut scalar = parse_list(
            Some(r#"{"name":"Scalar","value":"text"}"#.to_string()),
            Operation::Get,
            InputKind::Scalar,
        )
        .unwrap();
        scalar.in_desired_state = Some(true);
        let output = serialize_result(scalar, InputKind::Scalar).unwrap();
        assert_eq!(output["_inDesiredState"], true);
        assert_eq!(output["value"], "text");

        let list = parse_list(
            Some(r#"{"environmentVariables":[{"name":"Scalar"}]}"#.to_string()),
            Operation::Get,
            InputKind::List,
        )
        .unwrap();
        assert!(
            serialize_result(list, InputKind::List)
                .unwrap()
                .get("environmentVariables")
                .is_some()
        );

        assert!(
            serialize_result(
                crate::types::EnvironmentVariableList {
                    environment_variables: Vec::new(),
                    in_desired_state: None,
                },
                InputKind::Path,
            )
            .is_err()
        );
    }

    #[cfg(windows)]
    #[test]
    fn differing_properties_match_resource_shape() {
        use crate::environment::DifferingProperty;
        use super::differing_properties;

        let differing = [None, Some(DifferingProperty::Value)];
        assert_eq!(differing_properties(&differing, InputKind::Path), vec!["value"]);
        assert_eq!(
            differing_properties(&[Some(DifferingProperty::Missing)], InputKind::Scalar),
            vec!["_exist", "value"]
        );
        assert_eq!(
            differing_properties(&[Some(DifferingProperty::Present)], InputKind::Path),
            vec!["_exist"]
        );
        assert_eq!(
            differing_properties(&differing, InputKind::List),
            vec!["environmentVariables"]
        );
        assert!(differing_properties(&[None, None], InputKind::List).is_empty());
    }

    #[test]
    fn finds_long_and_short_input_arguments() {
        assert_eq!(
            parse_input_arg(&["exe".into(), "get".into(), "--input".into(), "{}".into()]),
            Ok(Some("{}".to_string()))
        );
        assert_eq!(
            parse_input_arg(&["exe".into(), "get".into(), "-i".into(), "[]".into()]),
            Ok(Some("[]".to_string()))
        );
        assert_eq!(parse_input_arg(&["exe".into(), "get".into()]), Ok(None));
        assert!(parse_input_arg(&["exe".into(), "get".into(), "--input".into()]).is_err());
    }
}

// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use crate::DscError;
use crate::configure::context::{Context, ProcessMode};
use crate::functions::{FunctionArgKind, FunctionCategory, FunctionMetadata};
use rust_i18n::t;
use serde_json::Value;
use super::Function;
use time::{OffsetDateTime, format_description::BorrowedFormatItem, macros::format_description};
use tracing::debug;

#[derive(Debug, Default)]
pub struct UtcNow {}

impl Function for UtcNow {
    fn requires_runtime(&self) -> bool { true }

    fn get_metadata(&self) -> FunctionMetadata {
        FunctionMetadata {
            name: "utcNow".to_string(),
            description: t!("functions.utcNow.description").to_string(),
            syntax: t!("functions.utcNow.syntax").to_string(),
            constraints: None,
            category: vec![FunctionCategory::Date],
            min_args: 0,
            max_args: 1,
            accepted_arg_ordered_types: vec![
                vec![FunctionArgKind::String],
            ],
            remaining_arg_accepted_types: None,
            return_types: vec![FunctionArgKind::String],
        }
    }

    fn invoke(&self, args: &[Value], context: &Context) -> Result<Value, DscError> {
        debug!("{}", t!("functions.utcNow.invoked"));

        if context.process_mode != ProcessMode::ParametersDefault {
            return Err(DscError::Parser(t!("functions.utcNow.onlyUsedAsParameterDefault").to_string()));
        }

        if args.is_empty() {
            // If no format is provided, return the current UTC time in ISO 8601 format
            let utc_now = format_utc_now(OffsetDateTime::now_utc(), None);
            return Ok(Value::String(utc_now));
        }

        if let Some(format) = args[0].as_str() {
            Ok(Value::String(format_utc_now(OffsetDateTime::now_utc(), Some(format))))
        } else {
            Err(DscError::Parser(t!("functions.invalidArguments").to_string()))
        }
    }
}

fn format_utc_now(now: OffsetDateTime, format: Option<&str>) -> String {
    match format {
        None => now.format(format_description!(
            "[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond digits:6]Z"
        )),
        Some(format) => now.format(&convert_dotnet_format_to_time(format)),
    }.expect("UTC datetime supports all format components")
}

fn convert_dotnet_format_to_time(format: &str) -> Vec<BorrowedFormatItem<'_>> {
    const DOTNET_TO_TIME: &[(&str, &[BorrowedFormatItem<'static>])] = &[
        ("yyyy", format_description!("[year]")),
        ("yy", format_description!("[year repr:last_two]")),
        ("y", format_description!("[year padding:none]")),
        ("dddd", format_description!("[weekday repr:long]")),
        ("ddd", format_description!("[weekday repr:short]")),
        ("dd", format_description!("[day]")),
        ("d", format_description!("[day padding:none]")),
        ("HH", format_description!("[hour]")),
        ("H", format_description!("[hour padding:none]")),
        ("mm", format_description!("[minute]")),
        ("m", format_description!("[minute padding:none]")),
        ("ss", format_description!("[second]")),
        ("s", format_description!("[second padding:none]")),
        // Preserve the existing nine-digit fractional output for this token.
        ("fff", format_description!("[subsecond digits:9]")),
        ("MMMM", format_description!("[month repr:long]")),
        ("MMM", format_description!("[month repr:short]")),
        ("MM", format_description!("[month]")),
        ("zzz", format_description!("[offset_hour sign:mandatory]:[offset_minute]")),
        ("tt", format_description!("[period case:upper]")),
    ];

    let mut converted_format = Vec::new();
    let mut remaining = format;
    while !remaining.is_empty() {
        if let Some((dotnet, items)) = DOTNET_TO_TIME.iter()
            .find(|(dotnet, _)| remaining.starts_with(dotnet))
        {
            converted_format.extend_from_slice(items);
            remaining = &remaining[dotnet.len()..];
        } else {
            let len = remaining.chars().next().expect("remaining format is not empty").len_utf8();
            converted_format.push(BorrowedFormatItem::StringLiteral(&remaining[..len]));
            remaining = &remaining[len..];
        }
    }

    converted_format
}

#[cfg(test)]
mod tests {
    use super::format_utc_now;
    use test_case::test_case;
    use time::macros::datetime;

    #[test_case(None, "2026-02-03T04:05:06.012345Z"; "default microsecond precision")]
    #[test_case(Some("yyyy yy y MM MMM MMMM"), "2026 26 2026 02 Feb February"; "year and month formats")]
    #[test_case(Some("dddd ddd dd d HH H mm m ss s tt zzz fff"), "Tuesday Tue 03 3 04 4 05 5 06 6 AM +00:00 012345678"; "day time and offset formats")]
    #[test_case(Some("[yyyy] % \u{2603}"), "[2026] % \u{2603}"; "literal brackets percent and unicode")]
    #[test_case(Some(""), ""; "empty custom format")]
    fn formats(format: Option<&str>, expected: &str) {
        assert_eq!(
            format_utc_now(datetime!(2026-02-03 04:05:06.012345678 UTC), format),
            expected,
        );
    }

    #[test]
    fn default_keeps_zero_microseconds() {
        assert_eq!(
            format_utc_now(datetime!(2026-02-03 04:05:06 UTC), None),
            "2026-02-03T04:05:06.000000Z",
        );
    }
}

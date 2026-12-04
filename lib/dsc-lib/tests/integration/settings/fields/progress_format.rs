// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

crate::macros::test_dsc_repo_schema! {
    define_statics: {
        dsc_lib::settings::fields::ProgressFormatField
    },
    test_meta_schema: {},
    test_docs: {
        title => "title",
        description => "description",
        markdown_description => "markdownDescription",
    },
    test_validation: {
        default_is_valid => {
            input_json: json!("default"),
            expected_valid: true,
        },
        none_is_valid => {
            input_json: json!("none"),
            expected_valid: true,
        },
        json_is_valid => {
            input_json: json!("json"),
            expected_valid: true,
        },
        osc94_is_valid => {
            input_json: json!("osc94"),
            expected_valid: true,
        },
        unknown_is_invalid => {
            input_json: json!("unknown"),
            expected_valid: false,
        },
    }
}

#[cfg(test)]
mod serde {
    use dsc_lib::settings::fields::ProgressFormatField;
    use serde_json::{Value, json};
    use test_case::test_case;

    #[test_case(ProgressFormatField::Default => json!("default"); "default")]
    #[test_case(ProgressFormatField::None => json!("none"); "none")]
    #[test_case(ProgressFormatField::Json => json!("json"); "json")]
    #[test_case(ProgressFormatField::Osc94 => json!("osc94"); "osc94")]
    fn serializing(field: ProgressFormatField) -> Value {
        serde_json::to_value(field).expect("serialization should never fail")
    }

    #[test_case(json!("default") => matches Ok(ProgressFormatField::Default); "default")]
    #[test_case(json!("OSC94") => matches Ok(ProgressFormatField::Osc94); "osc94 case insensitive")]
    #[test_case(json!("invalid") => matches Err(_); "invalid")]
    fn deserializing(input: Value) -> Result<ProgressFormatField, serde_json::Error> {
        serde_json::from_value::<ProgressFormatField>(input)
    }
}

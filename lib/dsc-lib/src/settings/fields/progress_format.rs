// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use super::macros::*;

use crate::progress::ProgressFormat;
use crate::schemas::dsc_repo::DscRepoSchema;

define_string_enum_field! {
    base_name: "progressFormat",
    folder_path: "settings/fields",
    parse_error_variant: InvalidProgressFormat,
    field_definition: {
        /// Indicates how DSC should emit progress updates to `stderr`.
        ///
        /// The available progress formats are:
        ///
        /// - [`Default`] - Shows an interactive progress bar and OSC 9;4
        ///   terminal progress when `stderr` is a terminal; suppresses
        ///   progress otherwise.
        /// - [`None`] - Suppresses all progress output.
        /// - [`Json`] - Emits progress updates as compressed JSON lines.
        /// - [`Osc94`] - Emits OSC 9;4 terminal progress escape sequences.
        ///
        /// [`Default`]: Self::Default
        /// [`None`]: Self::None
        /// [`Json`]: Self::Json
        /// [`Osc94`]: Self::Osc94
        enum ProgressFormatField {
            /// Show interactive progress bar and OSC 9;4 progress on terminals.
            Default { display: "default", lowercase: "default" },
            /// Do not show any progress output.
            None { display: "none", lowercase: "none" },
            /// Emit progress updates as compressed JSON objects on stderr.
            Json { display: "json", lowercase: "json" },
            /// Emit OSC 9;4 terminal progress escape sequences on stderr.
            Osc94 { display: "osc94", lowercase: "osc94" },
        }
    },
    code_default_const: {
        /// Defines the code default value for the `progress_format` field.
        CODE_DEFAULT_PROGRESS_FORMAT = Default;
    },
}

impl From<ProgressFormat> for ProgressFormatField {
    fn from(format: ProgressFormat) -> Self {
        match format {
            ProgressFormat::Default => Self::Default,
            ProgressFormat::None => Self::None,
            ProgressFormat::Json => Self::Json,
            ProgressFormat::Osc94 => Self::Osc94,
        }
    }
}

impl From<ProgressFormatField> for ProgressFormat {
    fn from(format: ProgressFormatField) -> Self {
        match format {
            ProgressFormatField::Default => Self::Default,
            ProgressFormatField::None => Self::None,
            ProgressFormatField::Json => Self::Json,
            ProgressFormatField::Osc94 => Self::Osc94,
        }
    }
}

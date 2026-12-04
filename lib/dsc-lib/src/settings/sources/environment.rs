// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! Defines the [`EnvironmentData`] struct, which represents the DSC settings that can be
//! configured via environment variables.

use std::{path::PathBuf, str::FromStr};

#[cfg(not(test))]
use std::env::var as get_env_var;

#[cfg(test)]
use crate::tests::stubs::env::var as get_env_var;

use rust_i18n::t;
use schemars::JsonSchema;
use serde::Serialize;
use tracing::{debug, warn};

use crate::settings::{DscSettingsError, fields::*};
use crate::schemas::dsc_repo::{DscRepoSchema, schema_i18n};

#[cfg(doc)]
pub(in crate::settings) mod _implementation_guidance {
    //! When defining a new environment variable for a DSC setting, follow these guidelines:
    //!
    //! 1. Ensure that the field is defined in the [`fields`] module following that
    //!    [module guidance](crate::settings::fields::_implementation_guidance).
    //! 1. Ensure that the field is defined in the [`DscSettingsResolved`] struct, following the
    //!    [module guidance](crate::settings::resolved::_implementation_guidance).
    //! 1. If the field is defined as a new type in the [`fields`] module, ensure that the type
    //!    implements the [`FromStr`] trait to enable parsing from a string.
    //! 1. Determine the appropriate name for the environment variable:
    //!
    //!    - Always prefix the name with `DSC_` and use `SCREAMING_SNAKE_CASE`.
    //!    - If the field is defined as a command line argument, use the long name of the argument,
    //!      like `DSC_TRACE_LEVEL` for the `--trace-level` argument.
    //!    - If the field isn't defined as a command line argument, choose a semantically
    //!      meaningful name that clearly indicates the purpose of the environment variable. If
    //!      you're not sure, default to using the field name for top-level fields. For nested
    //!      fields, like `my_new_area.foo.bar`, use the field name with underscores, like
    //!      `DSC_MY_NEW_AREA_FOO_BAR`.
    //!
    //! 1. Add a field to the [`EnvironmentData`] struct in this module:
    //!
    //!    - Name the field the same as the environment variable, using snake case. For example,
    //!      the `DSC_TRACE_LEVEL` environment variable would correspond to a field named
    //!      `dsc_trace_level`.
    //!   - Define the field's type as `Option<T>`, where `T` is the type of the field defined in
    //!     the [`fields`] module (or the externally defined type if the field doesn't require a
    //!     new type).
    //!
    //! 1. Implement a method to retrieve the value of the environment variable and parse it into
    //!    the appropriate type:
    //!    - Name the method `get_env_<field_name>`, like `get_env_trace_level` for the
    //!      `dsc_trace_level` field.
    //!    - If the parsing for the field is infallible, define the return type as [`Option<T>`] to
    //!      handle the case where the environment variable is not set.
    //!    - If the parsing for the field is fallible, define the return type as
    //!      [`Result<Option<T>, DscSettingsError>`] to surface parsing errors.
    //! 1. Update the [`from_env()`] method to call the new `get_env_<field_name>` method and set
    //!    the corresponding field in the [`EnvironmentData`] struct.
    //!
    //!    If the method is infallible, you can just set the field to the return value of the
    //!    method. For example, if the new variable is `DSC_NEW_FIELD`, you would add the following
    //!    snippet:
    //!
    //!    ```ignore
    //!    dsc_new_field: Self::get_env_new_field(),
    //!    ```
    //!
    //!    If the method is fallible, set the field to a match statement that handles the [`Ok`]
    //!    and [`Err`] cases, emitting a warning for the invalid value and setting the field to
    //!    [`None`] in the [`Err`] case. For example, if the new variable is `DSC_NEW_FIELD`, you
    //!    would add the following snippet:
    //!
    //!    ```ignore
    //!    dsc_new_field: match Self::get_env_new_field() {
    //!       Ok(value) => value,
    //!      Err(err) => {
    //!         warn!("ignoring invalid DSC_NEW_FIELD environment variable: {}", err);
    //!         None
    //!       }
    //!    },
    //!    ```
    //!
    //! 1. Update the [`try_from_env()`] method to call the new `get_env_<field_name>` method and
    //!    set the corresponding field in the [`EnvironmentData`] struct.
    //!
    //!    If the method is infallible, you can just set the field to the return value of the
    //!    method. For example, if the new variable is `DSC_NEW_FIELD`, you would add the following
    //!    snippet:
    //!
    //!    ```ignore
    //!    data.dsc_new_field = Self::get_env_new_field();
    //!    ```
    //!
    //!    If the method is fallible, use a match statement to handle the [`Ok`] and [`Err`] cases,
    //!    pushing any errors to the `errors` vector. For example, if the new variable is
    //!    `DSC_NEW_FIELD`, you would add the following snippet:
    //!
    //!    ```ignore
    //!    match Self::get_env_new_field() {
    //!        Ok(value) => data.dsc_new_field = value,
    //!        Err(err) => errors.push(err),
    //!    };
    //!    ```
    //!
    //! [`fields`]: crate::settings::fields
    //! [`FromStr`]: std::str::FromStr
    //! [`EnvironmentData`]: super::EnvironmentData
    //! [`from_env()`]: super::EnvironmentData::from_env
    //! [`try_from_env()`]: super::EnvironmentData::try_from_env
    //! [`DscSettingsResolved`]: crate::settings::DscSettingsResolved
}

#[derive(Default, Clone, Debug, PartialEq, Eq, Serialize, JsonSchema, DscRepoSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[dsc_repo_schema(base_name = "environment", folder_path = "settings/sources")]
#[schemars(
    title = schema_i18n!("title"),
    description = schema_i18n!("description"),
    extend(
        "$id" = EnvironmentData::default_export_schema_id_uri(),
        "markdownDescription" = schema_i18n!("markdownDescription")
    )
)]
pub struct EnvironmentData {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dsc_resource_reuse: Option<bool>,
    /// `DSC_TRACE_LEVEL` - Defines the trace level to use.
    ///
    /// This environment variable can be set to one of the following values
    /// (case insensitive):
    ///
    /// - [`error`] - Only emit error messages.
    /// - [`warn`] - Only emit warning and error messages.
    /// - [`info`] - Only emit informational, warning, and error messages.
    /// - [`debug`] - Emit all messages except for trace messages.
    /// - [`trace`] - Emit all messages, including trace messages.
    ///
    /// Setting this environment variable to an invalid value will raise a
    /// [`LoadEnvironmentError`] error when initializing the settings. DSC will
    /// raise a warning and ignore the environment variable when loading the
    /// environment settings data.
    ///
    /// [`error`]: TracingLevelField::Error
    /// [`warn`]: TracingLevelField::Warn
    /// [`info`]: TracingLevelField::Info
    /// [`debug`]: TracingLevelField::Debug
    /// [`trace`]: TracingLevelField::Trace
    /// [`LoadEnvironmentError`]: crate::settings::DscSettingsError::LoadEnvironmentError
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        title = schema_i18n!("dsc_trace_level.title"),
        description = schema_i18n!("dsc_trace_level.description"),
        extend(
            "markdownDescription" = schema_i18n!("dsc_trace_level.markdownDescription")
        )
    )]
    pub dsc_trace_level: Option<TracingLevelField>,
    /// `DSC_TRACE_FORMAT` - Defines the trace format to use.
    ///
    /// This environment variable can be set to one of the following values
    /// (case insensitive):
    ///
    /// - [`default`] - Emit trace messages in the default format, which is a
    ///   human-readable format that includes the timestamp, log level, and
    ///   message.
    /// - [`json`] - Emit trace messages in JSON format.
    /// - [`plaintext`] - Emit trace messages in plain text format.
    ///
    /// Setting this environment variable to an invalid value will result in a
    /// [`DscSettingsError::LoadEnvironmentError`] error when initializing the
    /// settings. DSC will raise a warning and ignore the environment variable
    /// when loading the environment settings data.
    ///
    /// [`default`]: TracingFormatField::Default
    /// [`json`]: TracingFormatField::Json
    /// [`plaintext`]: TracingFormatField::Plaintext
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        title = schema_i18n!("dsc_trace_format.title"),
        description = schema_i18n!("dsc_trace_format.description"),
        extend(
            "markdownDescription" = schema_i18n!("dsc_trace_format.markdownDescription")
        )
    )]
    pub dsc_trace_format: Option<TracingFormatField>,
    /// `DSC_PROGRESS_FORMAT` - Defines the progress format to use.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        title = schema_i18n!("dsc_progress_format.title"),
        description = schema_i18n!("dsc_progress_format.description"),
        extend(
            "markdownDescription" = schema_i18n!("dsc_progress_format.markdownDescription")
        )
    )]
    pub dsc_progress_format: Option<ProgressFormatField>,
    /// `DSC_RESOURCE_PATH` - Defines a list of paths to use when searching for
    /// DSC resource, extension, and other manifests.
    ///
    /// When defined, DSC will search for resources, extensions, and other
    /// manifests in the specified paths. Effectively, this environment maps to
    /// the following settings in the [`PreferenceFileData`] struct:
    ///
    /// ```ignore
    /// directories: dsc_resource_path
    /// ```
    ///
    /// If either the [`restricted`] or [`append_env_path`] settings are
    /// defined in the [`Policy`], [`Machine`], [`User`], or [`Workspace`]
    /// scopes, the behavior of this environment variable may be affected. See
    /// the documentation for those settings for more information.
    ///
    /// If this environment variable is defined with the [`DSC_RESTRICTED_PATH`]
    /// environment variable, the value of that variable takes precedence.
    ///
    /// [`restricted`]: crate::settings::fields::ResourcePathFileData::restricted
    /// [`append_env_path`]: crate::settings::fields::ResourcePathFileData::append_env_path
    /// [`Policy`]: crate::settings::DscSettingsScope::Policy
    /// [`Machine`]: crate::settings::DscSettingsScope::Machine
    /// [`User`]: crate::settings::DscSettingsScope::User
    /// [`Workspace`]: crate::settings::DscSettingsScope::Workspace
    /// [`DSC_RESTRICTED_PATH`]: Self::dsc_restricted_path
    /// [`PreferenceFileData`]: crate::settings::sources::PreferenceFileData
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        title = schema_i18n!("dsc_resource_path.title"),
        description = schema_i18n!("dsc_resource_path.description"),
        extend(
            "markdownDescription" = schema_i18n!("dsc_resource_path.markdownDescription")
        )
    )]
    pub dsc_resource_path: Option<Vec<PathBuf>>,
    /// `DSC_RESTRICTED_PATH` - Defines a list of paths to use when searching
    /// for and invoking resources, extensions, and other executables.
    ///
    /// When defined, DSC will only search for resources, extensions, and other
    /// executables in the specified paths. DSC will _not_ allow invoking any
    /// executables outside of the specified paths. Effectively, this
    /// environment maps to the following settings in the [`PreferenceFileData`]
    /// struct:
    ///
    /// ```ignore
    /// directories: dsc_restricted_path
    /// restricted: true
    /// ```
    ///
    /// This environment variable should be defined as a list of paths
    /// separated by the platform-specific path separator (`;` on Windows,
    /// `:` on Unix-like systems).
    ///
    /// If this environment variable is defined with the [`DSC_RESOURCE_PATH`]
    /// environment variable, the value of this variable takes precedence.
    ///
    /// [`DSC_RESOURCE_PATH`]: Self::dsc_resource_path
    /// [`PreferenceFileData`]: crate::settings::sources::PreferenceFileData
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        title = schema_i18n!("dsc_restricted_path.title"),
        description = schema_i18n!("dsc_restricted_path.description"),
        extend(
            "markdownDescription" = schema_i18n!("dsc_restricted_path.markdownDescription")
        )
    )]
    pub dsc_restricted_path: Option<Vec<PathBuf>>,
    /// `DSC_IGNORE_SETTINGS_FILE` - Indicates whether to ignore settings files.
    ///
    /// When this environment variable is set to `true` or `1`, DSC will not
    /// automatically load settings files. When resolving settings, DSC will
    /// ignore the settings files even if they were manually loaded. This
    /// effectively skips processing the [`Machine`], [`User`], and
    /// [`Workspace`] settings scopes.
    ///
    /// When this environment variable is set to `false` or `0`, DSC will load
    /// and resolve settings files as normal. This is the default behavior when
    /// the environment variable is not set.
    ///
    /// The [`Policy`] scope is always processed regardless of this setting.
    ///
    /// This environment variable can be overridden by the
    /// [`--ignore-settings-file`] CLI argument, which has a higher precedence.
    ///
    /// [`Machine`]: crate::settings::DscSettingsScope::Machine
    /// [`User`]: crate::settings::DscSettingsScope::User
    /// [`Workspace`]: crate::settings::DscSettingsScope::Workspace
    /// [`Policy`]: crate::settings::DscSettingsScope::Policy
    /// [`--ignore-settings-file`]: crate::settings::sources::CommandLineData::ignore_settings_file
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(
        title = schema_i18n!("dsc_ignore_settings_file.title"),
        description = schema_i18n!("dsc_ignore_settings_file.description"),
        extend(
            "markdownDescription" = schema_i18n!("dsc_ignore_settings_file.markdownDescription")
        )
    )]
    pub dsc_ignore_settings_file: Option<IgnoreSettingsFileField>,
}

impl EnvironmentData {
    pub fn get_env_resource_reuse() -> Result<Option<bool>, DscSettingsError> {
        let Ok(value) = get_env_var("DSC_RESOURCE_REUSE") else { return Ok(None); };
        Self::parse_boolean_env_var(&value).map(Some).map_err(|source| DscSettingsError::LoadEnvironmentError {
            env_var: "DSC_RESOURCE_REUSE",
            source: Box::new(source),
        })
    }

    /// The name of the environment variable for the `DSC_TRACE_LEVEL` setting.
    pub const DSC_TRACE_LEVEL_ENV_VAR: &str = "DSC_TRACE_LEVEL";
    /// The name of the environment variable for the `DSC_TRACE_FORMAT` setting.
    pub const DSC_TRACE_FORMAT_ENV_VAR: &str = "DSC_TRACE_FORMAT";
    /// The name of the environment variable for the `DSC_PROGRESS_FORMAT` setting.
    pub const DSC_PROGRESS_FORMAT_ENV_VAR: &str = "DSC_PROGRESS_FORMAT";
    /// The name of the environment variable for the `DSC_RESOURCE_PATH` setting.
    pub const DSC_RESOURCE_PATH_ENV_VAR: &str = "DSC_RESOURCE_PATH";
    /// The name of the environment variable for the `DSC_RESTRICTED_PATH` setting.
    pub const DSC_RESTRICTED_PATH_ENV_VAR: &str = "DSC_RESTRICTED_PATH";
    /// The name of the environment variable for the `DSC_IGNORE_SETTINGS_FILE` setting.
    pub const DSC_IGNORE_SETTINGS_FILE_ENV_VAR: &str = "DSC_IGNORE_SETTINGS_FILE";

    /// Retrieves the value of the `DSC_TRACE_LEVEL` environment variable and
    /// parses it into a [`TracingLevelField`].
    ///
    /// # Returns
    ///
    /// - [`Some`] [`TracingLevelField`] if the environment variable is set and
    ///   valid.
    /// - [`None`] if the environment variable is not set.
    ///
    /// # Errors
    ///
    /// If the environment variable is set but contains an invalid value, this
    /// function returns a [`DscSettingsError::LoadEnvironmentError`] error.
    pub fn get_env_trace_level() -> Result<Option<TracingLevelField>, DscSettingsError> {
        debug!("{}", t!(
            "settings.sources.environment.debugLoadingVar",
            env_var = Self::DSC_TRACE_LEVEL_ENV_VAR
        ));
        let Ok(level) = get_env_var(Self::DSC_TRACE_LEVEL_ENV_VAR) else {
            debug!("{}", t!(
                "settings.sources.environment.debugUndefinedVar",
                env_var = Self::DSC_TRACE_LEVEL_ENV_VAR
            ));
            return Ok(None)
        };

        match TracingLevelField::from_str(&level) {
            Ok(trace_level) => {
                debug!("{}", t!(
                    "settings.sources.environment.debugLoadedVar",
                    env_var = Self::DSC_TRACE_LEVEL_ENV_VAR,
                    value = trace_level.to_string()
                ));
                Ok(Some(trace_level))
            },
            Err(source ) => {
                Err(DscSettingsError::LoadEnvironmentError {
                    env_var: Self::DSC_TRACE_LEVEL_ENV_VAR,
                    source: Box::new(source),
                })
            }
        }
    }

    /// Retrieves the value of the `DSC_TRACE_FORMAT` environment variable and
    /// parses it into a [`TracingFormatField`].
    ///
    /// # Returns
    ///
    /// - [`Some`] [`TracingFormatField`] if the environment variable is set
    ///   and valid.
    /// - [`None`] if the environment variable is not set.
    ///
    /// # Errors
    ///
    /// If the environment variable is set but contains an invalid value, this
    /// function returns a [`DscSettingsError::LoadEnvironmentError`] error.
    pub fn get_env_trace_format() -> Result<Option<TracingFormatField>, DscSettingsError> {
        debug!("{}", t!(
            "settings.sources.environment.debugLoadingVar",
            env_var = Self::DSC_TRACE_FORMAT_ENV_VAR
        ));
        let Ok(format) = get_env_var(Self::DSC_TRACE_FORMAT_ENV_VAR) else {
            debug!("{}", t!(
                "settings.sources.environment.debugUndefinedVar",
                env_var = Self::DSC_TRACE_FORMAT_ENV_VAR
            ));
            return Ok(None)
        };

        match TracingFormatField::from_str(&format) {
            Ok(trace_format) => {
                debug!("{}", t!(
                    "settings.sources.environment.debugLoadedVar",
                    env_var = Self::DSC_TRACE_FORMAT_ENV_VAR,
                    value = trace_format.to_string()
                ));
                Ok(Some(trace_format))
            },
            Err(source) => Err(DscSettingsError::LoadEnvironmentError {
                env_var: Self::DSC_TRACE_FORMAT_ENV_VAR,
                source: Box::new(source),
            }),
        }
    }

    /// Retrieves the value of the `DSC_PROGRESS_FORMAT` environment variable
    /// and parses it into a [`ProgressFormatField`].
    ///
    /// # Returns
    ///
    /// - [`Some`] [`ProgressFormatField`] if the environment variable is set
    ///   and valid.
    /// - [`None`] if the environment variable is not set.
    ///
    /// # Errors
    ///
    /// If the environment variable is set but contains an invalid value, this
    /// function returns a [`DscSettingsError::LoadEnvironmentError`] error.
    pub fn get_env_progress_format() -> Result<Option<ProgressFormatField>, DscSettingsError> {
        debug!("{}", t!(
            "settings.sources.environment.debugLoadingVar",
            env_var = Self::DSC_PROGRESS_FORMAT_ENV_VAR
        ));
        let Ok(format) = get_env_var(Self::DSC_PROGRESS_FORMAT_ENV_VAR) else {
            debug!("{}", t!(
                "settings.sources.environment.debugUndefinedVar",
                env_var = Self::DSC_PROGRESS_FORMAT_ENV_VAR
            ));
            return Ok(None)
        };

        match ProgressFormatField::from_str(&format) {
            Ok(progress_format) => {
                debug!("{}", t!(
                    "settings.sources.environment.debugLoadedVar",
                    env_var = Self::DSC_PROGRESS_FORMAT_ENV_VAR,
                    value = progress_format.to_string()
                ));
                Ok(Some(progress_format))
            },
            Err(source) => Err(DscSettingsError::LoadEnvironmentError {
                env_var: Self::DSC_PROGRESS_FORMAT_ENV_VAR,
                source: Box::new(source),
            }),
        }
    }

    /// Retrieves the value of the `DSC_RESOURCE_PATH` environment variable and
    /// parses it into a vector of [`PathBuf`].
    ///
    /// # Returns
    ///
    /// - [`Some`] [`Vec<PathBuf>`] if the environment variable is set.
    /// - [`None`] if the environment variable is not set.
    pub fn get_env_resource_path() -> Option<Vec<PathBuf>> {
        debug!("{}", t!(
            "settings.sources.environment.debugLoadingVar",
            env_var = Self::DSC_RESOURCE_PATH_ENV_VAR
        ));

        if let Ok(path) = get_env_var(Self::DSC_RESOURCE_PATH_ENV_VAR) {
            let paths = std::env::split_paths(&path).collect::<Vec<PathBuf>>();
            debug!("{}", t!(
                "settings.sources.environment.debugLoadedVar",
                env_var = Self::DSC_RESOURCE_PATH_ENV_VAR,
                value = serde_json::to_string(&paths).unwrap()
            ));
            Some(paths)
        } else {
            debug!("{}", t!(
                "settings.sources.environment.debugUndefinedVar",
                env_var = Self::DSC_RESOURCE_PATH_ENV_VAR
            ));
            None
        }
    }

    /// Retrieves the value of the `DSC_RESTRICTED_PATH` environment variable
    /// and parses it into a vector of [`PathBuf`].
    ///
    /// # Returns
    ///
    /// - [`Some`] [`Vec<PathBuf>`] if the environment variable is set.
    /// - [`None`] if the environment variable is not set.
    pub fn get_env_restricted_path() -> Option<Vec<PathBuf>> {
        debug!("{}", t!(
            "settings.sources.environment.debugLoadingVar",
            env_var = Self::DSC_RESTRICTED_PATH_ENV_VAR
        ));

        if let Ok(path) = get_env_var(Self::DSC_RESTRICTED_PATH_ENV_VAR) {
            let paths = std::env::split_paths(&path).collect::<Vec<PathBuf>>();
            debug!("{}", t!(
                "settings.sources.environment.debugLoadedVar",
                env_var = Self::DSC_RESTRICTED_PATH_ENV_VAR,
                value = serde_json::to_string(&paths).unwrap()
            ));
            Some(paths)
        } else {
            debug!("{}", t!(
                "settings.sources.environment.debugUndefinedVar",
                env_var = Self::DSC_RESTRICTED_PATH_ENV_VAR
            ));
            None
        }
    }

    /// Retrieves the value of the `DSC_IGNORE_SETTINGS_FILE` environment
    /// variable and parses it into a boolean.
    ///
    /// # Parsing
    ///
    /// This function interprets the following values case insensitively:
    ///
    /// - `"true"` or `"1"` as `true`
    /// - `"false"` or `"0"` as `false`
    ///
    /// Any other value is invalid.
    ///
    /// # Returns
    ///
    /// - [`Some`] `true` if the environment variable is set to "true" or "1".
    /// - [`Some`] `false` if the environment variable is set to "false" or "0".
    /// - [`None`] if the environment variable is not set.
    ///
    /// # Errors
    ///
    /// If the environment variable is set but contains an invalid value, this
    /// function returns a [`DscSettingsError::LoadEnvironmentError`] error.
    pub fn get_env_ignore_settings_file() -> Result<Option<IgnoreSettingsFileField>, DscSettingsError> {
        debug!("{}", t!(
            "settings.sources.environment.debugLoadingVar",
            env_var = Self::DSC_IGNORE_SETTINGS_FILE_ENV_VAR
        ));
        let Ok(value) = get_env_var(Self::DSC_IGNORE_SETTINGS_FILE_ENV_VAR) else {
            debug!("{}", t!(
                "settings.sources.environment.debugUndefinedVar",
                env_var = Self::DSC_IGNORE_SETTINGS_FILE_ENV_VAR
            ));
            return Ok(None);
        };

        match Self::parse_boolean_env_var(&value) {
            Ok(boolean_value) => {
                debug!("{}", t!(
                    "settings.sources.environment.debugLoadedVar",
                    env_var = Self::DSC_IGNORE_SETTINGS_FILE_ENV_VAR,
                    value = boolean_value
                ));
                Ok(Some(boolean_value.into()))
            },
            Err(source) => Err(DscSettingsError::LoadEnvironmentError {
                env_var: Self::DSC_IGNORE_SETTINGS_FILE_ENV_VAR,
                source: Box::new(source),
            }),
        }
    }

    /// Creates a new instance of [`EnvironmentData`] by reading the relevant
    /// environment variables.
    ///
    /// This function reads the following environment variables:
    /// - `DSC_TRACE_LEVEL`: The trace level to use.
    /// - `DSC_TRACE_FORMAT`: The trace format to use.
    /// - `DSC_RESOURCE_PATH`: A list of paths to use when searching for
    ///   resources, separated by the platform-specific path separator
    ///   (`;` on Windows, `:` on Unix-like systems).
    /// - `DSC_RESTRICTED_PATH`: A list of paths to use when searching for and
    ///   invoking resources, extensions, and other executables, separated by
    ///   the platform-specific path separator.
    /// - `DSC_IGNORE_SETTINGS_FILE`: Whether to ignore the settings file.
    ///
    /// When an environment variable is not set or is invalid, the corresponding
    /// field will be `None`. This function emits warnings for any invalid
    /// environment variable values, but will not return an error. Use
    /// [`try_from_env()`] if you want to handle errors instead of emitting
    /// warnings and setting the field to `None`.
    ///
    /// [`try_from_env()`]: Self::try_from_env
    pub fn from_env() -> Self {
        Self {
            dsc_resource_reuse: match Self::get_env_resource_reuse() {
                Ok(value) => value,
                Err(err) => { warn!("{err}"); None },
            },
            dsc_trace_level: match Self::get_env_trace_level() {
                Ok(level) => level,
                Err(err) => {
                    warn!("{}", t!(
                        "settings.sources.environment.warnIgnoreInvalidVar",
                        env_var = Self::DSC_TRACE_LEVEL_ENV_VAR,
                        err = err
                    ));
                    None
                }
            },
            dsc_trace_format: match Self::get_env_trace_format() {
                Ok(format) => format,
                Err(err) => {
                    warn!("{}", t!(
                        "settings.sources.environment.warnIgnoreInvalidVar",
                        env_var = Self::DSC_TRACE_FORMAT_ENV_VAR,
                        err = err
                    ));
                    None
                }
            },
            dsc_progress_format: match Self::get_env_progress_format() {
                Ok(format) => format,
                Err(err) => {
                    warn!("{}", t!(
                        "settings.sources.environment.warnIgnoreInvalidVar",
                        env_var = Self::DSC_PROGRESS_FORMAT_ENV_VAR,
                        err = err
                    ));
                    None
                }
            },
            dsc_resource_path: Self::get_env_resource_path(),
            dsc_restricted_path: Self::get_env_restricted_path(),
            dsc_ignore_settings_file: match Self::get_env_ignore_settings_file() {
                Ok(val) => val,
                Err(err) => {
                    warn!("{}", t!(
                        "settings.sources.environment.warnIgnoreInvalidVar",
                        env_var = Self::DSC_IGNORE_SETTINGS_FILE_ENV_VAR,
                        err = err
                    ));
                    None
                }
            },
        }
    }

    /// Creates a new instance of [`EnvironmentData`] by reading the relevant
    /// environment variables.
    ///
    /// This function reads the same environment variables as [`from_env()`],
    /// but returns an error if any of them are defined with invalid values.
    ///
    /// # Errors
    ///
    /// Returns a [`DscSettingsError::LoadEnvironmentMultipleErrors`] if any of
    /// the environment variables are defined with invalid values.
    ///
    /// [`from_env()`]: Self::from_env
    pub fn try_from_env() -> Result<Self, DscSettingsError> {
        let mut errors = Vec::new();
        let mut data = Self::default();

        match Self::get_env_resource_reuse() {
            Ok(value) => data.dsc_resource_reuse = value,
            Err(err) => errors.push(err),
        }
        match Self::get_env_trace_level() {
            Ok(level) => data.dsc_trace_level = level,
            Err(err) => errors.push(err),
        }
        match Self::get_env_trace_format() {
            Ok(format) => data.dsc_trace_format = format,
            Err(err) => errors.push(err),
        }
        match Self::get_env_progress_format() {
            Ok(format) => data.dsc_progress_format = format,
            Err(err) => errors.push(err),
        }
        data.dsc_resource_path = Self::get_env_resource_path();
        data.dsc_restricted_path = Self::get_env_restricted_path();
        match Self::get_env_ignore_settings_file() {
            Ok(val) => data.dsc_ignore_settings_file = val,
            Err(err) => errors.push(err),
        }

        if errors.is_empty() {
            Ok(data)
        } else {
            Err(DscSettingsError::LoadEnvironmentMultipleErrors{errors})
        }
    }

    /// Parses a boolean environment variable value.
    ///
    /// This function interprets the following values case insensitively:
    ///
    /// - `"true"` or `"1"` as `true`
    /// - `"false"` or `"0"` as `false`
    ///
    /// # Errors
    ///
    /// If the value isn't one of the recognized boolean representations, this
    /// function returns a [`EnvVarUnparseableBoolean`].
    ///
    /// # Examples
    ///
    /// The following example shows how different string values are parsed into
    /// boolean values:
    ///
    /// ```rust
    /// use dsc_lib::settings::sources::EnvironmentData;
    /// assert_eq!(EnvironmentData::parse_boolean_env_var("true").unwrap(), true);
    /// assert_eq!(EnvironmentData::parse_boolean_env_var("True").unwrap(), true);
    /// assert_eq!(EnvironmentData::parse_boolean_env_var("TRUE").unwrap(), true);
    /// assert_eq!(EnvironmentData::parse_boolean_env_var("tRuE").unwrap(), true);
    /// assert_eq!(EnvironmentData::parse_boolean_env_var("1").unwrap(), true);
    /// assert_eq!(EnvironmentData::parse_boolean_env_var("false").unwrap(), false);
    /// assert_eq!(EnvironmentData::parse_boolean_env_var("False").unwrap(), false);
    /// assert_eq!(EnvironmentData::parse_boolean_env_var("FALSE").unwrap(), false);
    /// assert_eq!(EnvironmentData::parse_boolean_env_var("fAlSe").unwrap(), false);
    /// assert_eq!(EnvironmentData::parse_boolean_env_var("0").unwrap(), false);
    /// assert!(EnvironmentData::parse_boolean_env_var("invalid").is_err());
    /// ```
    ///
    /// [`EnvVarUnparseableBoolean`]: DscSettingsError::EnvVarUnparseableBoolean
    pub fn parse_boolean_env_var(value: &str) -> Result<bool, DscSettingsError> {
        match value.to_lowercase().as_str() {
            "true" | "1" => Ok(true),
            "false" | "0" => Ok(false),
            _ => Err(DscSettingsError::EnvVarUnparseableBoolean {
                value: value.to_string(),
            }),
        }
    }
}

// Private API
impl EnvironmentData {
    /// Indicates whether any of the fields were populated from environment
    /// variables.
    ///
    /// This method is used when deciding whether to serialize the environment
    /// data and for processing to enable skipping when no variables were
    /// defined.
    ///
    /// # Returns
    ///
    /// `true` if any of the environment variable fields are populated,
    /// otherwise `false`.
    pub(crate) fn any_defined(&self) -> bool {
        if self.dsc_resource_reuse.is_some() { return true; }
        self.dsc_trace_format.is_some() ||
        self.dsc_trace_level.is_some() ||
        self.dsc_progress_format.is_some() ||
        self.dsc_resource_path.is_some() ||
        self.dsc_restricted_path.is_some() ||
        self.dsc_ignore_settings_file.is_some()
    }
}
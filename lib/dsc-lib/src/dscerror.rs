// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use miette::Diagnostic;
use rust_i18n::t;
use std::{path::PathBuf, str::Utf8Error};

use indicatif::style::TemplateError;
use thiserror::Error;
use tree_sitter::LanguageError;

#[derive(Error, Debug, Diagnostic)]
pub enum DscError {
    #[error("{t}: {resource} ({code}): {message}", t = t!("dscresources.jsonrpc.applicationError"))]
    JsonRpc { resource: String, code: i32, message: String, data: Option<Box<serde_json::Value>> },
    #[error("{t}: {0}", t = t!("dscerror.adapterNotFound"))]
    AdapterNotFound(String),

    #[error("{t}: {0}", t = t!("dscerror.booleanConversion"))]
    BooleanConversion(#[from] std::str::ParseBoolError),

    #[error("{t} '{0}' [{t2} {1}] {2}", t = t!("dscerror.commandResource"), t2 = t!("dscerror.exitCode"))]
    Command(String, i32, String),

    #[error("{t} '{0}' [{t2} {1}] {2}", t = t!("dscerror.commandExecutable"), t2 = t!("dscerror.exitCode"))]
    CommandExit(String, i32, String),

    #[error("{t} '{0}' [{t2} {1}] {t3}: {2}", t = t!("dscerror.commandResource"), t2 = t!("dscerror.exitCode"), t3 = t!("dscerror.manifestDescription"))]
    CommandExitFromManifest(String, i32, String),

    #[error("{0}")]
    CommandNotFound(String),

    #[error("{t}", t = t!(
        "dscerror.commandNotInRestrictedDirs",
        name = exe_name,
        parent = exe_folder.to_string_lossy(),
        dirs = serde_json::to_string(&restricted_dirs).unwrap()
    ))]
    CommandNotInRestrictedDirs {
        exe_name: String,
        exe_folder: PathBuf,
        restricted_dirs: Vec<PathBuf>,
    },

    #[error("{t} {0} {t2} '{1}'", t = t!("dscerror.commandOperation"), t2 = t!("dscerror.forExecutable"))]
    CommandOperation(String, String),

    #[error("{0}")]
    Extension(String),

    #[error("{t} '{0}': {1}", t = t!("dscerror.function"))]
    Function(String, String),

    #[error("{t} '{0}': {1}", t = t!("dscerror.function"))]
    FunctionArg(String, String),

    /// The reason must not include any input value.
    #[error("{t} '{0}': {1}", t = t!("dscerror.function"))]
    ValueFreeFunctionArg(&'static str, String),

    #[error("{t}: {0}", t = t!("dscerror.integerConversion"))]
    IntegerConversion(#[from] std::num::ParseIntError),

    #[error("{t}:\n{0}", t = t!("dscerror.invalidConfiguration"))]
    InvalidConfiguration(String),

    #[error("{t}: {0}.  {t2}: {1}", t = t!("dscerror.unsupportedManifestVersion"), t2 = t!("dscerror.mustBe"))]
    InvalidManifestSchemaVersion(String, String),

    #[error("{t} '{0}', {t2} {1}, {t3} {2}", t = t!("dscerror.invalidFunctionParameterCount"), t2 = t!("dscerror.expected"), t3 = t!("dscerror.got"))]
    InvalidFunctionParameterCount(String, usize, usize),

    #[error(transparent)]
    DateVersion(#[from] crate::types::DateVersionError),

    #[error("{t} '{0}': {1}", t = t!("dscerror.invalidExitCode"))]
    InvalidExitCode(String, core::num::ParseIntError),

    #[error("{t} '{0}': {t2}", t = t!("dscerror.invalidExitCode"), t2 = t!("dscerror.invalidExitCodePlusPrefix"))]
    InvalidExitCodePlusPrefix(String),

    #[error("{0}")]
    InvalidManifest(String),

    #[error("{t} '{0}': {1}", t = t!("dscerror.invalidRequiredVersion"))]
    InvalidRequiredVersion(String, String),

    #[error("{t} '{0}' - {t2}: '{1}'", t = t!("dscerror.invalidTagPrefix"), t2 = t!("dscerror.invalidTagSuffix"))]
    InvalidTag(String, String),

    #[error(transparent)]
    FullyQualifiedTypeName(#[from] crate::types::FullyQualifiedTypeNameError),

    #[error("IO: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON: {0}")]
    Json(#[from] serde_json::Error),

    #[error("{t}: {0}", t = t!("dscerror.language"))]
    Language(#[from] LanguageError),

    #[error("{t}: {0}\nJSON: {1}", t = t!("dscerror.manifest"))]
    Manifest(String, serde_json::Error),

    #[error("{t}: {0}\nYAML: {1}", t = t!("dscerror.manifest"))]
    ManifestYaml(String, serde_yaml::Error),

    #[error("{t}: {0}", t = t!("dscerror.missingManifest"))]
    MissingManifest(String),

    #[error("{t} '{0}' {t2} '{1}'", t = t!("dscerror.adapterBasedResource"), t2 = t!("dscerror.missingRequires"))]
    MissingRequires(String, String),

    #[error("{t}: {0}", t = t!("dscerror.schemaMissing"))]
    MissingSchema(String),

    #[error("{t}: {0}", t = t!("dscerror.notImplemented"))]
    NotImplemented(String),

    #[error("{t}: {0}", t = t!("dscerror.notSupported"))]
    NotSupported(String),

    #[error("{t}: {0}", t = t!("dscerror.numberConversion"))]
    NumberConversion(#[from] std::num::TryFromIntError),

    #[error("{t}: {0}", t = t!("dscerror.operation"))]
    Operation(String),

    #[error("{t}: {0}", t = t!("dscerror.parser"))]
    Parser(String),

    /// A built-in argument diagnostic that contains no input values.
    #[error("{t}: {0}", t = t!("dscerror.parser"))]
    BuiltinArgument(String),

    #[error("{t}: {reason}", t = t!("dscerror.parser"),
        reason = t!("parser.redactedSyntaxError", line = .line, column = .column))]
    ExpressionSyntax { line: usize, column: usize },

    #[error("{t}: {message}", t = t!("dscerror.parser"))]
    RuntimeFunctionDuringResolve { message: String },

    #[error("{t}: {0}", t = t!("dscerror.progress"))]
    Progress(#[from] TemplateError),

    #[cfg(windows)]
    #[error("{t}: {0}", t = t!("dscerror.registryHive"))]
    RegistryHive(#[from] registry::Error),

    #[cfg(windows)]
    #[error("{t}: {0}", t = t!("dscerror.registryIterator"))]
    RegistryIterator(#[from] registry::iter::values::Error),

    #[cfg(windows)]
    #[error("{t}: {0}", t = t!("dscerror.registryKey"))]
    RegistryKey(#[from] registry::key::Error),

    #[error("{t}: {0}", t = t!("dscerror.resourceMissingDirectory"))]
    ResourceMissingDirectory(String),

    #[error("{t}: {0}", t = t!("dscerror.resourceMissingPath"))]
    ResourceMissingPath(String),

    #[error("{t}: {0} {1}", t = t!("dscerror.resourceNotFound"))]
    ResourceNotFound(String, String),

    #[error("{t}: {0}", t = t!("dscerror.resourceManifestNotFound"))]
    ResourceManifestNotFound(String),

    #[error(transparent)]
    ResourceVersion(#[from] crate::types::ResourceVersionError),

    #[error(transparent)]
    ResourceVersionReq(#[from] crate::types::ResourceVersionReqError),

    #[error("{t}: {0}", t = t!("dscerror.schema"))]
    Schema(String),

    #[error("{t}: {0}", t = t!("dscerror.schemaNotAvailable"))]
    SchemaNotAvailable(String),

    #[error("{t}: {0}", t = t!("dscerror.securityContext"))]
    SecurityContext(String),

    #[error(transparent)]
    SecretArgs(#[from] crate::extensions::secret::SecretArgsError),

    #[error(transparent)]
    SemVer(#[from] crate::types::SemanticVersionError),

    #[error(transparent)]
    SemverReq(#[from] crate::types::SemanticVersionReqError),

    #[error(transparent)]
    TypeNameFilter(#[from] crate::types::TypeNameFilterError),

    #[error("{t}: {0}", t = t!("dscerror.utf16Conversion"))]
    Utf16Conversion(#[from] std::string::FromUtf16Error),

    #[error("{t}: {0}", t = t!("dscerror.utf8Conversion"))]
    Utf8Conversion(#[from] Utf8Error),

    #[error("{t}: {code:?} {message:?}", t = t!("dscerror.unknown"))]
    Unknown {
        code: i32,
        message: String,
    },

    #[error(transparent)]
    UnrecognizedSchemaUri(#[from] crate::schemas::dsc_repo::UnrecognizedSchemaUriError),

    #[error("{t} '{0}' {t2} '{1}'", t = t!("dscerror.extension"), t2 = t!("dscerror.unsupportedCapability"))]
    UnsupportedCapability(String, String),

    #[error("{t}: {0}", t = t!("dscerror.validation"))]
    Validation(String),

    #[error("{t}: {reason}", t = t!("dscerror.validation"), reason = t!("parser.secureValueTransformation"))]
    SecureValueTransformation,

    #[error(transparent)]
    WildcardTypeName(#[from] crate::types::WildcardTypeNameError),

    #[error("YAML: {0}")]
    Yaml(#[from] serde_yaml::Error),

    #[error("{t}: {0}", t = t!("dscerror.setting"))]
    Setting(String),
}

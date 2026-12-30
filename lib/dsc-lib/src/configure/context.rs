// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use time::OffsetDateTime;
use crate::{configure::config_doc::{ExecutionKind, Operation, UserFunctionDefinition}, dscresources::dscresource::{DscResource, redact_expression_inputs},extensions::dscextension::DscExtension};
use crate::functions::try_which::LookupCache;
use crate::resources::resource_invoke::ResourceInvoke;
use crate::types::SemanticVersion;
use dsc_lib_security_context::{get_security_context, SecurityContext};
use serde_json::{Map, Value};
use std::{cell::RefCell, collections::{HashMap, HashSet}, path::PathBuf, sync::{Arc, OnceLock}};

use super::config_doc::{Configuration, DataType, RestartRequired, SecurityContextKind};
use super::parameters::SECURE_VALUE_REDACTED;

#[derive(Debug, Clone, Eq, PartialEq)]
pub enum ProcessMode {
    Copy,
    Lambda,
    Normal,
    NoExpressionEvaluation,
    ParametersDefault,
    /// Retain static restrictions while evaluating the enclosed transient mode.
    StaticResolution(Box<ProcessMode>),
    UserFunction,
}

impl ProcessMode {
    pub(crate) fn is(&self, mode: Self) -> bool {
        match self {
            Self::StaticResolution(current) => current.is(mode),
            _ => self == &mode,
        }
    }

    pub(crate) fn is_static_resolution(&self) -> bool {
        matches!(self, Self::StaticResolution(_))
    }

    pub(crate) fn set(&mut self, mode: Self) {
        match self {
            Self::StaticResolution(current) => current.set(mode),
            _ => *self = mode,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct ConfigResourceOutcome {
    pub changed: bool,
    pub restart_required: Option<Vec<RestartRequired>>,
}

/// Expression and invocation state.
///
/// Hosts that previously assigned `properties`, `references`, or `variables` directly
/// must now use [`Self::set_unclassified_properties`], [`Self::insert_reference`], or
/// [`Self::insert_variable`] so the values and their diagnostic classification stay in sync.
/// For parameters, replace direct map reads with [`Self::parameters`] and mutations with
/// [`Self::bind_parameter`], [`Self::remove_parameter`], or [`Self::clear_parameters`].
#[derive(Clone, Debug)]
pub struct Context {
    pub(crate) config_resource_outcome: std::sync::Arc<std::sync::Mutex<Option<ConfigResourceOutcome>>>,
    pub(crate) config_resource_stack: Vec<(String, String)>,
    pub config_root: Option<PathBuf>,
    pub(crate) resource_processes: std::sync::Arc<std::sync::Mutex<crate::dscresources::jsonrpc::ProcessPool>>,
    pub(crate) schema_validators: Arc<super::schema_cache::ValidatorCache>,
    pub(crate) reuse_resources: bool,
    pub(crate) reuse_resource: bool,
    pub(crate) resource_progress: Option<crate::progress::ProgressBar>,
    pub copy: HashMap<String, i64>,
    pub copy_current_loop_name: String,
    /// The semantic version of DSC that is processing the configuration.
    ///
    /// Defaults to the version of the `dsc-lib` crate. A host that knows its own version, like
    /// the `dsc` CLI, sets it with
    /// [`Configurator::new_with_dsc_version`](crate::configure::Configurator::new_with_dsc_version).
    pub dsc_version: SemanticVersion,
    pub(crate) executable_lookup_cache: Option<Arc<LookupCache>>,
    pub execution_type: ExecutionKind,
    pub extensions: Vec<DscExtension>,
    pub lambda_raw_args: std::cell::RefCell<Option<Vec<crate::parser::functions::FunctionArg>>>,
    pub lambda_variables: HashMap<String, Value>,
    pub lambdas: std::cell::RefCell<HashMap<String, crate::parser::functions::Lambda>>,
    pub operation: Option<Operation>,
    pub outputs: Map<String, Value>,
    pub(crate) sensitive_outputs: HashSet<String>,
    parameters: HashMap<String, (Value, DataType)>,
    pub process_expressions: bool,
    pub process_mode: ProcessMode,
    pub processing_parameter_defaults: bool,
    properties: Option<Map<String, Value>>,
    properties_sensitive: bool,
    pub(super) properties_awaiting_schema: bool,
    evaluated_properties_sensitive: bool,
    references: Map<String, Value>,
    sensitive_references: HashSet<String>,
    sensitive_bound_parameters: HashSet<String>,
    sensitive_variables: HashSet<String>,
    sensitive_names: HashSet<String>,
    sensitive_declarations: bool,
    pub(crate) inherited_sensitive_inputs: bool,
    // Transport, adapter, and nested configuration contexts can report sensitive invocation data.
    pub(crate) sensitive_invocation_arguments: Arc<std::sync::atomic::AtomicBool>,
    pub restart_required: Option<Vec<RestartRequired>>,
    pub security_context: SecurityContextKind,
    /// The resource IDs of the instances whose what-if set DSC simulated from a test.
    pub(crate) simulated_sets: HashSet<String>,
    /// Set by the transport or adapter that ran a set when it simulated the what-if from a test.
    /// The flag is shared with clones of the context, so an adapter can report it to its caller.
    pub(crate) synthetic_what_if: Arc<std::sync::atomic::AtomicBool>,
    pub start_datetime: OffsetDateTime,
    pub state_changed: HashMap<String, bool>,
    pub stdout: Option<String>,
    pub system_root: PathBuf,
    pub target_resource: Option<DscResource>,
    pub user_functions: HashMap<String, UserFunctionDefinition>,
    function_body_sensitivity: RefCell<HashMap<String, (String, bool)>>,
    variables: Map<String, Value>,
}

impl Context {
    /// Treat inputs inherited from an unclassified parent envelope as sensitive.
    pub fn mark_inherited_inputs_sensitive(&mut self) {
        self.inherited_sensitive_inputs = true;
    }

    /// Record declared diagnostic sensitivity without binding or evaluating values.
    pub fn classify_configuration_inputs(&mut self, config: &Configuration) {
        let mut parser = crate::parser::Statement::new().ok();
        self.sensitive_declarations = config.parameters.iter().flat_map(|parameters| parameters.values())
            .any(|parameter| is_secure_type(&parameter.parameter_type)
                || parameter.default_value.as_ref().is_some_and(|value| {
                    parser.as_mut().is_none_or(|parser| parser.value_may_produce_sensitive_value(value))
                }))
            || config.functions.iter().flatten().flat_map(|function| function.members.values())
                .any(|function| has_secure_function_signature(function)
                    || parser.as_mut().is_none_or(|parser| parser.expression_may_produce_sensitive_value(&function.output.value)));
    }

    pub(crate) fn has_sensitive_expression_inputs(&self) -> bool {
        self.has_sensitive_properties() || self.has_sensitive_ambient_inputs()
    }

    pub(crate) fn has_sensitive_resource_inputs(&self, resource: &dyn ResourceInvoke) -> bool {
        self.has_sensitive_evaluated_inputs() || (self.properties_sensitive
            && self.classify_pending_properties(resource) != Some(false))
    }

    fn classify_pending_properties(&self, resource: &dyn ResourceInvoke) -> Option<bool> {
        if !self.properties_awaiting_schema {
            return None;
        }
        let input = Value::Object(self.properties.as_ref()?.clone());
        let schema = super::input_diagnostic_schema(resource)?;
        Some(redact_expression_inputs(&input, &schema) != input)
    }

    pub(super) fn refresh_property_sensitivity(&mut self, resource: &dyn ResourceInvoke) {
        if let Some(sensitive) = self.classify_pending_properties(resource) {
            self.properties_sensitive = sensitive;
            self.properties_awaiting_schema = false;
        }
    }

    pub(crate) fn has_sensitive_evaluated_inputs(&self) -> bool {
        self.evaluated_properties_sensitive || self.has_sensitive_ambient_inputs()
    }

    pub(crate) fn has_sensitive_properties(&self) -> bool {
        self.properties_sensitive || self.evaluated_properties_sensitive
    }

    pub(crate) fn has_sensitive_ambient_inputs(&self) -> bool {
        self.inherited_sensitive_inputs || self.sensitive_declarations || !self.sensitive_variables.is_empty()
            || !self.sensitive_bound_parameters.is_empty()
            || self.has_sensitive_functions()
    }

    fn has_sensitive_functions(&self) -> bool {
        let mut cache = self.function_body_sensitivity.borrow_mut();
        cache.retain(|name, _| self.user_functions.contains_key(name));
        let mut parser = None;
        self.user_functions.iter().any(|(name, function)| {
            if has_secure_function_signature(function) {
                return true;
            }
            let body = &function.output.value;
            if let Some((previous, sensitive)) = cache.get(name) && previous == body {
                return *sensitive;
            }
            let sensitive = parser.get_or_insert_with(|| crate::parser::Statement::new().ok())
                .as_mut().is_none_or(|parser| parser.expression_may_produce_sensitive_value(body));
            cache.insert(name.clone(), (body.clone(), sensitive));
            sensitive
        })
    }

    /// Borrow the current resource inputs.
    pub fn properties(&self) -> Option<&Map<String, Value>> {
        self.properties.as_ref()
    }

    /// Store resource inputs whose diagnostic sensitivity has not been classified.
    pub fn set_unclassified_properties(&mut self, properties: Option<Map<String, Value>>) {
        self.set_properties(properties, true);
    }

    /// Store resource inputs, classifying them with an already available schema.
    pub fn set_resource_properties(&mut self, resource: &dyn ResourceInvoke, properties: Option<Map<String, Value>>) {
        let schema = super::input_diagnostic_schema(resource);
        let awaiting_schema = schema.is_none() && properties.as_ref().is_some_and(|properties| !properties.is_empty());
        let sensitive = properties.as_ref().is_some_and(|properties| {
            !properties.is_empty() && schema.as_ref().is_none_or(|schema| {
                let input = Value::Object(properties.clone());
                redact_expression_inputs(&input, schema) != input
            })
        });
        self.set_properties(properties, sensitive);
        self.properties_awaiting_schema = awaiting_schema;
    }

    pub(crate) fn set_properties(&mut self, properties: Option<Map<String, Value>>, sensitive: bool) {
        self.set_evaluated_properties(properties, sensitive, false);
    }

    pub(crate) fn transfer_adapter_properties(&mut self, properties: Map<String, Value>) {
        let unclassified = !properties.is_empty() && self.properties.as_ref() != Some(&properties);
        self.set_evaluated_properties(Some(properties), unclassified || self.properties_sensitive, self.evaluated_properties_sensitive);
    }

    pub(super) fn set_evaluated_properties(&mut self, properties: Option<Map<String, Value>>, sensitive: bool, derived: bool) {
        self.properties_sensitive = properties.is_some() && sensitive;
        self.properties_awaiting_schema = false;
        self.evaluated_properties_sensitive = properties.is_some() && derived;
        self.properties = properties;
    }

    pub(super) fn property_sensitivity(&self) -> (bool, bool) {
        (self.properties_sensitive, self.evaluated_properties_sensitive)
    }

    /// Store a reference result. Pass `true` if its sensitivity is unknown or it contains
    /// sensitive values without secure wrappers.
    pub fn insert_reference(&mut self, id: String, value: Value, sensitive: bool) {
        if sensitive || crate::util::contains_secure_value(&value) {
            self.sensitive_references.insert(id.clone());
        } else {
            self.sensitive_references.remove(&id);
        }
        self.references.insert(id, value);
    }

    /// Borrow a stored reference result.
    pub fn reference(&self, id: &str) -> Option<&Value> {
        self.references.get(id)
    }

    pub(super) fn insert_output(&mut self, name: String, value: Value, sensitive: bool) {
        if sensitive {
            self.sensitive_outputs.insert(name.clone());
        } else {
            self.sensitive_outputs.remove(&name);
        }
        self.outputs.insert(name, value);
    }

    pub(crate) fn clear_outputs(&mut self) {
        self.outputs.clear();
        self.sensitive_outputs.clear();
    }

    pub(crate) fn has_sensitive_references(&self) -> bool {
        !self.sensitive_references.is_empty()
    }

    pub(crate) fn is_sensitive_reference(&self, id: &str) -> bool {
        self.sensitive_references.contains(id)
    }

    /// Borrow the current parameter bindings.
    pub fn parameters(&self) -> &HashMap<String, (Value, DataType)> {
        &self.parameters
    }

    /// Insert or replace a parameter binding. Pass `true` if its sensitivity is unknown or
    /// the value is sensitive without a secure type or wrapper. Secure types and wrappers
    /// are detected even when `sensitive` is `false`.
    pub fn bind_parameter(&mut self, name: String, value: Value, kind: DataType, sensitive: bool) {
        if sensitive || is_secure_type(&kind) || crate::util::contains_secure_value(&value) {
            self.sensitive_bound_parameters.insert(name.clone());
        } else {
            self.sensitive_bound_parameters.remove(&name);
        }
        self.parameters.insert(name, (value, kind));
    }

    /// Remove a parameter binding and return its value and type, if present.
    pub fn remove_parameter(&mut self, name: &str) -> Option<(Value, DataType)> {
        self.sensitive_bound_parameters.remove(name);
        self.parameters.remove(name)
    }

    /// Remove all parameter bindings and their sensitivity classifications.
    pub fn clear_parameters(&mut self) {
        self.sensitive_bound_parameters.clear();
        self.parameters.clear();
    }

    /// Store a variable. Pass `true` if its sensitivity is unknown or it contains
    /// sensitive values without secure wrappers.
    pub fn insert_variable(&mut self, name: String, value: Value, sensitive: bool) {
        if sensitive || crate::util::contains_secure_value(&value) {
            self.sensitive_variables.insert(name.clone());
        } else {
            self.sensitive_variables.remove(&name);
        }
        self.variables.insert(name, value);
    }

    /// Borrow a stored variable.
    pub fn variable(&self, name: &str) -> Option<&Value> {
        self.variables.get(name)
    }

    pub(super) fn mark_sensitive_name(&mut self, name: String) {
        self.sensitive_names.insert(name);
    }

    pub(crate) fn is_sensitive_name(&self, name: &str) -> bool {
        self.sensitive_names.contains(name)
    }

    pub(super) fn diagnostic_name<'a>(&self, name: &'a str) -> &'a str {
        if self.inherited_sensitive_inputs || self.is_sensitive_name(name) {
            SECURE_VALUE_REDACTED
        } else {
            name
        }
    }

    pub(super) fn diagnostic_expression<'a>(&self, value: &'a str) -> &'a str {
        if self.has_sensitive_expression_inputs() || super::value_is_expression(value) {
            SECURE_VALUE_REDACTED
        } else {
            self.diagnostic_name(value)
        }
    }

    pub(super) fn restore_copy_loops(&mut self, copy_loops: &Map<String, Value>) {
        for (loop_name, value) in copy_loops {
            if let Some(index) = value.as_i64() {
                self.copy.insert(loop_name.clone(), index);
                self.copy_current_loop_name.clone_from(loop_name);
            }
        }
    }

    pub(crate) fn is_config_resource_scope(&self) -> bool {
        !self.config_resource_stack.is_empty()
            || std::env::var_os(crate::dscresources::config_resource::CONFIG_RESOURCE_STACK_ENV).is_some()
    }

    /// Set or clear the progress bar attached to resource invocations.
    pub fn set_resource_progress(&mut self, progress: Option<crate::progress::ProgressBar>) {
        self.resource_progress = progress;
    }

    /// Apply document and instance reuse restrictions without overriding an inherited prohibition.
    pub fn restrict_resource_reuse(&mut self, document: Option<bool>, instance: Option<bool>) {
        self.reuse_resources &= document.unwrap_or(true);
        self.reuse_resource = instance.unwrap_or(true);
    }

    /// Finish an invocation scope, preserving its original failure if cleanup also fails.
    pub fn complete_resource_operation<T>(&self, result: Result<T, crate::DscError>) -> Result<T, crate::DscError> {
        let cleanup = self.resource_processes.lock().unwrap().finish();
        match (result, cleanup) {
            (Err(err), cleanup) => {
                if let Err(cleanup) = cleanup { tracing::warn!("{cleanup}"); }
                Err(err)
            },
            (Ok(_), Err(err)) => Err(err),
            (Ok(value), Ok(())) => Ok(value),
        }
    }
    #[must_use]
    pub fn new() -> Self {
        Self {
            config_resource_outcome: Default::default(),
            config_resource_stack: Vec::new(),
            config_root: None,
            resource_processes: Default::default(),
            schema_validators: Default::default(),
            reuse_resources: std::env::var("DSC_RESOURCE_REUSE_FORBIDDEN").as_deref() != Ok("1")
                && crate::settings::global::get_or_init().resolved().resource_reuse.value,
            reuse_resource: true,
            resource_progress: None,
            copy: HashMap::new(),
            copy_current_loop_name: String::new(),
            dsc_version: dsc_lib_version(),
            executable_lookup_cache: None,
            execution_type: ExecutionKind::Actual,
            extensions: Vec::new(),
            lambda_raw_args: std::cell::RefCell::new(None),
            lambda_variables: HashMap::new(),
            lambdas: std::cell::RefCell::new(HashMap::new()),
            operation: None,
            outputs: Map::new(),
            sensitive_outputs: HashSet::new(),
            parameters: HashMap::new(),
            process_expressions: true,
            process_mode: ProcessMode::Normal,
            processing_parameter_defaults: false,
            properties: None,
            properties_sensitive: false,
            properties_awaiting_schema: false,
            evaluated_properties_sensitive: false,
            references: Map::new(),
            sensitive_references: HashSet::new(),
            sensitive_bound_parameters: HashSet::new(),
            sensitive_variables: HashSet::new(),
            sensitive_names: HashSet::new(),
            sensitive_declarations: false,
            inherited_sensitive_inputs: false,
            function_body_sensitivity: RefCell::default(),
            restart_required: None,
            security_context: match get_security_context() {
                SecurityContext::Admin => SecurityContextKind::Elevated,
                SecurityContext::User => SecurityContextKind::Restricted,
            },
            simulated_sets: HashSet::new(),
            synthetic_what_if: Arc::default(),
            sensitive_invocation_arguments: Arc::default(),
            start_datetime: super::local_now(),
            state_changed: HashMap::new(),
            stdout: None,
            system_root: get_default_os_system_root(),
            target_resource: None,
            user_functions: HashMap::new(),
            variables: Map::new(),
        }
    }
}

fn is_secure_type(kind: &DataType) -> bool {
    matches!(kind, DataType::SecureString | DataType::SecureObject)
}

fn has_secure_function_signature(function: &UserFunctionDefinition) -> bool {
    is_secure_type(&function.output.r#type)
        || function.parameters.iter().flatten().any(|parameter| is_secure_type(&parameter.r#type))
}

impl Default for Context {
    fn default() -> Self {
        Self::new()
    }
}

/// Returns the version of the `dsc-lib` crate as a semantic version.
///
/// This is the default DSC version for a [`Context`] when the host doesn't provide its own.
///
/// The version is parsed from the cargo manifest on the first call and cached in
/// [`DSC_LIB_VERSION`], so later calls only clone the cached value.
///
/// # Panics
///
/// Panics if the version in the cargo manifest isn't a valid semantic version. Cargo rejects
/// such a manifest at build time, so this can't happen for a built crate.
fn dsc_lib_version() -> SemanticVersion {
    DSC_LIB_VERSION.get_or_init(|| {
        let manifest_version = env!("CARGO_PKG_VERSION");
        match SemanticVersion::parse(manifest_version) {
            Ok(version) => version,
            Err(err) => unreachable!("unable to parse '{manifest_version}' as a semantic version: {err}"),
        }
    }).clone()
}

/// Cached value for the version of the `dsc-lib` crate as a [`SemanticVersion`].
///
/// Initialized by the first call to [`dsc_lib_version`].
static DSC_LIB_VERSION: OnceLock<SemanticVersion> = OnceLock::new();

#[cfg(target_os = "windows")]
fn get_default_os_system_root() -> PathBuf {
    // use SYSTEMDRIVE env var to get the default target path, append trailing separator
    let system_drive = std::env::var("SYSTEMDRIVE").unwrap_or_else(|_| "C:".to_string());
    PathBuf::from(system_drive + "\\")
}

#[cfg(not(target_os = "windows"))]
fn get_default_os_system_root() -> PathBuf {
    PathBuf::from("/")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parameter_sensitivity_tracks_rebinding_and_removal() {
        let mut context = Context::new();
        context.bind_parameter("input".into(), json!({"items": ["public"]}), DataType::Object, false);
        assert!(!context.has_sensitive_evaluated_inputs());

        for (value, kind, sensitive) in [
            (json!({"items": [{"secureString": "private"}]}), DataType::Object, false),
            (json!([{"nested": {"secureObject": {}}}]), DataType::Array, false),
            (json!("private"), DataType::SecureString, false),
            (json!({}), DataType::SecureObject, false),
            (json!("derived"), DataType::String, true),
        ] {
            context.bind_parameter("input".into(), value, kind, sensitive);
            assert!(context.has_sensitive_evaluated_inputs());
            context.bind_parameter("input".into(), json!("public"), DataType::String, false);
            assert!(!context.has_sensitive_evaluated_inputs());
        }

        context.bind_parameter("input".into(), json!("derived"), DataType::String, true);
        context.bind_parameter("other".into(), json!("derived"), DataType::String, true);
        assert_eq!(context.remove_parameter("input"), Some((json!("derived"), DataType::String)));
        assert!(context.has_sensitive_evaluated_inputs());
        context.remove_parameter("other");
        assert!(!context.has_sensitive_evaluated_inputs());
        context.bind_parameter("input".into(), json!("public"), DataType::String, false);
        assert!(!context.has_sensitive_evaluated_inputs());
    }

    #[test]
    fn clearing_cloned_parameters_resets_only_the_clone() {
        let mut original = Context::new();
        original.bind_parameter("input".into(), json!("derived"), DataType::String, true);
        let mut clone = original.clone();
        assert!(clone.has_sensitive_evaluated_inputs());

        clone.clear_parameters();
        assert!(clone.parameters().is_empty());
        assert!(!clone.has_sensitive_evaluated_inputs());
        clone.bind_parameter("input".into(), json!("public"), DataType::String, false);
        assert!(!clone.has_sensitive_evaluated_inputs());
        assert!(original.has_sensitive_evaluated_inputs());
    }
}

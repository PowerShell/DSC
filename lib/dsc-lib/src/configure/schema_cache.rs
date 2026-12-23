// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use std::{collections::{BTreeMap, HashMap}, sync::{Arc, LazyLock, Mutex, RwLock}};
use jsonschema::Validator;
use serde_json::Value;

use crate::{dscerror::DscError, types::{FullyQualifiedTypeName, ResourceVersion}};

pub(crate) type SchemaCache = BTreeMap<FullyQualifiedTypeName, HashMap<ResourceVersion, Value>>;

pub(crate) static RESOURCE_SCHEMAS: LazyLock<RwLock<SchemaCache>> = LazyLock::new(|| RwLock::new(SchemaCache::new()));

pub(crate) fn get_resource_schema(type_name: &FullyQualifiedTypeName, version: &ResourceVersion) -> Option<Value> {
    let cache = RESOURCE_SCHEMAS.read().unwrap();
    if let Some(schemas) = cache.get(type_name) && let Some(schema) = schemas.get(version) {
        return Some(schema.clone());
    }
    None
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum SchemaVariant {
    Original,
    AdapterGetFilter,
    AdapterOutput,
}

pub(crate) struct CompiledSchema {
    pub(crate) validator: Validator,
    pub(crate) schema: Value,
    pub(crate) input_schema: Option<Value>,
}

#[derive(Default)]
pub(crate) struct ValidatorCache(Mutex<HashMap<(String, SchemaVariant), Arc<CompiledSchema>>>);

impl std::fmt::Debug for ValidatorCache {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("ValidatorCache").finish_non_exhaustive()
    }
}

impl ValidatorCache {
    pub(crate) fn get_or_compile(&self, source: String, variant: SchemaVariant) -> Result<Arc<CompiledSchema>, DscError> {
        let key = (source, variant);
        let mut entries = self.0.lock().unwrap();
        if let Some(compiled) = entries.get(&key) {
            return Ok(Arc::clone(compiled));
        }

        let mut schema: Value = serde_json::from_str(&key.0)?;
        let mut input_schema = None;
        match variant {
            SchemaVariant::Original => {},
            SchemaVariant::AdapterGetFilter => {
                if let Some(required) = schema.get("x-dsc-getRequired").and_then(Value::as_array).cloned() {
                    schema["required"] = Value::Array(required);
                }
            },
            SchemaVariant::AdapterOutput => {
                if let Some(output_schema) = schema.get("x-dsc-outputSchema").cloned() {
                    input_schema = Some(std::mem::replace(&mut schema, output_schema));
                }
            },
        }
        let validator = Validator::new(&schema).map_err(|error| DscError::Schema(error.to_string()))?;
        let compiled = Arc::new(CompiledSchema { validator, schema, input_schema });
        entries.insert(key, Arc::clone(&compiled));
        Ok(compiled)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn validators_reuse_matching_schema_and_distinguish_adapter_variants() {
        let cache = ValidatorCache::default();
        let schema = json!({
            "required": ["name", "value"],
            "x-dsc-getRequired": ["name"],
            "x-dsc-outputSchema": {"required": ["observed"]},
        }).to_string();
        let input = cache.get_or_compile(schema.clone(), SchemaVariant::Original).unwrap();
        let filter = cache.get_or_compile(schema.clone(), SchemaVariant::AdapterGetFilter).unwrap();
        let output = cache.get_or_compile(schema.clone(), SchemaVariant::AdapterOutput).unwrap();
        let repeated = cache.get_or_compile(schema, SchemaVariant::Original).unwrap();
        assert!(Arc::ptr_eq(&input, &repeated));
        assert!(!input.validator.is_valid(&json!({"name": "echo"})));
        assert!(filter.validator.is_valid(&json!({"name": "echo"})));
        assert!(!output.validator.is_valid(&json!({"name": "echo", "value": 1})));
        assert!(output.validator.is_valid(&json!({"observed": 1})));
        let different = cache.get_or_compile(r#"{"type":"boolean"}"#.into(), SchemaVariant::Original).unwrap();
        assert!(!different.validator.is_valid(&json!({"name": "echo", "value": 1})));
    }
}

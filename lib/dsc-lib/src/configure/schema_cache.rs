// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use std::{collections::HashMap, path::PathBuf, sync::{Arc, LazyLock, Mutex, RwLock}};
use jsonschema::{Draft, Registry, Validator, uri};
use serde_json::{Value, json};

use crate::{dscerror::DscError, dscresources::dscresource::DscResource, types::{FullyQualifiedTypeName, ResourceVersion}};

#[derive(Default)]
struct ResourceSchemaCache {
    generation: u64,
    entries: HashMap<(SchemaResourceIdentity, SchemaResourceIdentity), Value>,
}

#[derive(PartialEq, Eq, Hash)]
struct SchemaResourceIdentity {
    type_name: FullyQualifiedTypeName,
    version: ResourceVersion,
    path: Option<PathBuf>,
    cache_manifest: Option<PathBuf>,
    adapter: Option<FullyQualifiedTypeName>,
}

impl From<&DscResource> for SchemaResourceIdentity {
    fn from(resource: &DscResource) -> Self {
        Self {
            type_name: resource.type_name.clone(),
            version: resource.version.clone(),
            path: resource.path.clone(),
            cache_manifest: resource.cache_manifest.clone(),
            adapter: resource.require_adapter.clone(),
        }
    }
}

static RESOURCE_SCHEMAS: LazyLock<RwLock<ResourceSchemaCache>> = LazyLock::new(RwLock::default);

impl ResourceSchemaCache {
    fn is_eligible(&self, source: &DscResource, target: &DscResource) -> bool {
        let current = Some(self.generation);
        target.schema.is_none()
            && source.discovery_generation == current && target.discovery_generation == current
    }

    fn get(&self, source: &DscResource, target: &DscResource) -> Option<Value> {
        if self.is_eligible(source, target) {
            self.entries.get(&(source.into(), target.into())).cloned()
        } else {
            None
        }
    }

    fn insert(&mut self, source: &DscResource, target: &DscResource, schema: Value) {
        if self.is_eligible(source, target) {
            self.entries.insert((source.into(), target.into()), schema);
        }
    }

    fn invalidate(&mut self, generation: u64) {
        self.entries.clear();
        self.generation = generation;
    }
}

pub(crate) fn get_resource_schema(source: &DscResource, target: &DscResource) -> Option<Value> {
    RESOURCE_SCHEMAS.read().unwrap().get(source, target)
}

pub(crate) fn cache_resource_schema(source: &DscResource, target: &DscResource, schema: Value) {
    RESOURCE_SCHEMAS.write().unwrap().insert(source, target, schema);
}

pub(crate) fn invalidate_resource_schemas(generation: u64) {
    RESOURCE_SCHEMAS.write().unwrap().invalidate(generation);
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum SchemaVariant {
    Original,
    AdapterGetFilter,
    AdapterOutput,
}

pub(crate) struct CompiledSchema {
    pub(crate) validator: Validator,
    /// For adapter output, this is the combined diagnostic schema, not the validator's input.
    pub(crate) schema: Value,
}

const OUTPUT_SCHEMA: &str = "x-dsc-outputSchema";

fn schema_error(error: impl std::fmt::Display) -> DscError {
    DscError::Schema(error.to_string())
}

fn compile_adapter_output(document: &mut Value, mut output: Value) -> Result<Validator, DscError> {
    fn rebase_local_pointers(
        schema: &mut schemars::Schema, output: &Value, entry: &str, draft: Draft, diagnostic_parent: Option<&Value>,
    ) {
        let draft = draft.detect(schema.as_value());
        if draft.create_resource_ref(schema.as_value()).id().is_some() {
            return;
        }
        let reference_keywords: &[&str] = if draft == Draft::Draft202012 { &["$ref", "$dynamicRef"] } else { &["$ref"] };
        let mut parent_ref = None;
        for &keyword in reference_keywords {
            if let Some(fragment) = schema.get(keyword).and_then(Value::as_str).and_then(|reference| {
                if reference.is_empty() { Some("") } else { reference.strip_prefix('#') }
            })
                && let Ok(pointer) = urlencoding::decode(fragment)
                && output.pointer(&pointer).is_some() {
                if keyword == "$ref" && !pointer.is_empty()
                    && diagnostic_parent.is_some_and(|parent| parent.pointer(&pointer).is_some()) {
                    parent_ref = Some(json!({"$ref": format!("#{fragment}")}));
                }
                let reference = format!("{entry}{fragment}");
                schema.insert(keyword.into(), Value::String(reference));
            }
        }
        let mut rebase = |child: &mut schemars::Schema| rebase_local_pointers(child, output, entry, draft, diagnostic_parent);
        schemars::transform::transform_subschemas(&mut rebase, schema);
        for keyword in ["unevaluatedProperties", "unevaluatedItems"] {
            if let Some(child) = schema.get_mut(keyword).and_then(|value| value.try_into().ok()) {
                rebase(child);
            }
        }
        for keyword in ["dependentSchemas", "dependencies"] {
            if let Some(children) = schema.get_mut(keyword).and_then(Value::as_object_mut) {
                for child in children.values_mut().filter_map(|value| value.try_into().ok()) {
                    rebase(child);
                }
            }
        }
        // Keep standalone validation precedence, but honor sensitivity from either target.
        if let Some(reference) = parent_ref {
            if let Some(all_of) = schema.get_mut("allOf").and_then(Value::as_array_mut) {
                all_of.push(reference);
            } else {
                schema.insert("allOf".into(), json!([reference]));
            }
        }
    }

    let draft = Draft::default().detect(document);
    let base = uri::from_str("json-schema:///").map_err(schema_error)?;
    let root = draft.create_resource_ref(document).id()
        .map_or(Ok(base.clone()), |id| uri::resolve_against(&base.borrow(), id))
        .map_err(schema_error)?;
    let root_uri = root.as_str().split('#').next().unwrap_or(root.as_str());

    // Index the annotation as a subschema so its own identifier and dialect are recognized.
    let mut definitions: serde_json::Map<String, Value> = document.get("definitions").cloned()
        .map_or_else(|| Ok(serde_json::Map::new()), serde_json::from_value)
        .map_err(schema_error)?;
    let mut name = OUTPUT_SCHEMA.to_string();
    while definitions.contains_key(&name) {
        name.push('_');
    }
    let entry = format!("#/definitions/{name}");
    let mut original = output.clone();
    if original.is_object() && original.get("$schema").is_none()
        && let Some(dialect) = document.get("$schema") {
        original["$schema"] = dialect.clone();
    }
    if !original.is_boolean() {
        jsonschema::meta::validate(&original).map_err(schema_error)?;
    }
    if let Ok(schema) = <&mut schemars::Schema>::try_from(&mut output) {
        // Older standalone output schemas could refer to their own definitions.
        rebase_local_pointers(schema, &original, &entry, draft, None);
    }
    definitions.insert(name.clone(), output);
    document["definitions"] = Value::Object(definitions);

    let validator = {
        let registry = Registry::new().add(base.as_str(), &*document).map_err(schema_error)?
            .prepare().map_err(schema_error)?;
        let mut selector = json!({"$ref": format!("{root_uri}{entry}")});
        if let Some(dialect) = document.get("$schema") {
            selector["$schema"] = dialect.clone();
        }
        let mut selector_uri = "json-schema:///dsc-observed".to_string();
        while registry.contains_resource(&selector_uri) {
            selector_uri.push('_');
        }
        Validator::options().with_registry(&registry).with_base_uri(selector_uri)
            .build(&selector).map_err(schema_error)?
    };

    // For diagnostics only, walk both desired and observed constraints in the same document.
    let mut diagnostic_output = original.clone();
    if let Ok(schema) = <&mut schemars::Schema>::try_from(&mut diagnostic_output) {
        rebase_local_pointers(schema, &original, &entry, draft, Some(document));
        document["definitions"][name] = diagnostic_output;
    }
    if let Some(all_of) = document.get_mut("allOf").and_then(Value::as_array_mut) {
        all_of.push(json!({"$ref": entry}));
    } else {
        document["allOf"] = json!([{"$ref": entry}]);
    }
    Ok(validator)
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
        if variant == SchemaVariant::AdapterGetFilter
            && let Some(required) = schema.get("x-dsc-getRequired").and_then(Value::as_array).cloned() {
            schema["required"] = Value::Array(required);
        }
        let validator = if variant == SchemaVariant::AdapterOutput
            && let Some(output) = schema.get(OUTPUT_SCHEMA).cloned() {
            compile_adapter_output(&mut schema, output)?
        } else {
            Validator::new(&schema).map_err(schema_error)?
        };
        let compiled = Arc::new(CompiledSchema { validator, schema });
        entries.insert(key, Arc::clone(&compiled));
        Ok(compiled)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn invalidation_rejects_schema_results_from_old_adapters_or_targets() {
        let mut cache = ResourceSchemaCache::default();
        let mut target = DscResource::new();
        target.type_name = "Test/Resource".parse().unwrap();
        target.version = "1.0.0".parse().unwrap();
        target.discovery_generation = Some(0);
        let mut source = target.clone();
        source.type_name = "Test/Adapter".parse().unwrap();
        let old_schema = json!({"type": "string"});
        let new_schema = json!({"type": "object"});
        cache.insert(&source, &target, old_schema.clone());
        cache.invalidate(1);
        assert!(cache.entries.is_empty());
        let mut current_source = source.clone();
        current_source.discovery_generation = Some(1);
        let mut current_target = target.clone();
        current_target.discovery_generation = Some(1);
        cache.insert(&current_source, &current_target, new_schema.clone());
        cache.insert(&source, &current_target, old_schema.clone());
        cache.insert(&current_source, &target, old_schema);
        assert_eq!(cache.get(&current_source, &current_target), Some(new_schema));
    }

    #[test]
    fn inline_target_schema_neither_reads_nor_overwrites_shared_schema() {
        let mut cache = ResourceSchemaCache::default();
        let mut target = DscResource::new();
        target.type_name = "Test/Resource".parse().unwrap();
        target.version = "1.0.0".parse().unwrap();
        target.discovery_generation = Some(0);
        let mut adapter = target.clone();
        adapter.type_name = "Test/Adapter".parse().unwrap();
        let mut other_adapter = adapter.clone();
        other_adapter.type_name = "Test/OtherAdapter".parse().unwrap();
        let shared = json!({"type": "object"});
        let inline = json!({"type": "string"});
        let mut inline_target = target.clone();
        inline_target.schema = inline.as_object().cloned();

        cache.insert(&adapter, &target, shared.clone());
        assert_eq!(cache.get(&other_adapter, &inline_target), None);
        cache.insert(&other_adapter, &inline_target, inline);
        assert_eq!(cache.get(&adapter, &target), Some(shared));
    }

    #[test]
    fn resource_schemas_are_isolated_by_provider_and_manifest() {
        let mut cache = ResourceSchemaCache::default();
        let mut target = DscResource::new();
        target.type_name = "Test/Resource".parse().unwrap();
        target.discovery_generation = Some(0);
        let mut adapter = target.clone();
        adapter.type_name = "Test/Adapter".parse().unwrap();
        adapter.path = Some("first/adapter.dsc.resource.json".into());
        let mut other_manifest = adapter.clone();
        other_manifest.path = Some("second/adapter.dsc.resource.json".into());
        let mut other_provider = adapter.clone();
        other_provider.type_name = "Test/OtherAdapter".parse().unwrap();
        let public = json!({"type": "object"});
        let sensitive = json!({"properties": {"token": {"writeOnly": true}}});
        cache.insert(&adapter, &target, public.clone());
        assert_eq!(cache.get(&other_manifest, &target), None);
        assert_eq!(cache.get(&other_provider, &target), None);
        cache.insert(&other_manifest, &target, sensitive.clone());
        assert_eq!(cache.get(&adapter, &target), Some(public));
        assert_eq!(cache.get(&other_manifest, &target), Some(sensitive));
    }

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

    #[test]
    fn adapter_output_schema_inherits_parent_dialect_and_reference_base() {
        let schema = json!({
            "$schema": "http://json-schema.org/draft-07/schema#",
            "$id": "https://example.test/resource.json",
            "required": ["desiredOnly"],
            "definitions": {
                "observed": {
                    "$id": "observed.json",
                    "type": "object",
                    "required": ["name"],
                    "properties": {"name": {"$ref": "resource.json#/definitions/name"}}
                },
                "name": {"type": "string"}
            },
            "x-dsc-outputSchema": {
                "$ref": "observed.json",
                "not": {}
            }
        }).to_string();
        let cache = ValidatorCache::default();
        let output = cache.get_or_compile(schema.clone(), SchemaVariant::AdapterOutput).unwrap();
        let input = cache.get_or_compile(schema, SchemaVariant::Original).unwrap();
        assert!(output.validator.is_valid(&json!({"name": "example"})));
        assert!(!output.validator.is_valid(&json!({"name": 1})));
        assert!(!input.validator.is_valid(&json!({"name": "example"})));
    }

    #[test]
    fn adapter_output_schema_can_declare_its_own_dialect_and_id() {
        let schema = json!({
            "$schema": "http://json-schema.org/draft-07/schema#",
            "$id": "https://example.test/resource.json",
            "x-dsc-outputSchema": {
                "$schema": "https://json-schema.org/draft/2020-12/schema",
                "$id": "observed.json",
                "$defs": {"value": {"type": "string"}},
                "prefixItems": [{"$ref": "#/$defs/value"}],
                "items": false
            }
        }).to_string();
        let output = ValidatorCache::default().get_or_compile(schema, SchemaVariant::AdapterOutput).unwrap();
        assert!(output.validator.is_valid(&json!(["example"])));
        assert!(!output.validator.is_valid(&json!([1])));
        assert!(!output.validator.is_valid(&json!(["example", "extra"])));
    }

    #[test]
    fn relocated_output_schema_preserves_recursive_self_references() {
        for (keyword, reference) in [("$ref", ""), ("$ref", "#"), ("$dynamicRef", ""), ("$dynamicRef", "#")] {
            let schema = json!({
                "$schema": "https://json-schema.org/draft/2020-12/schema",
                "required": ["desiredOnly"],
                "x-dsc-outputSchema": {
                    "required": ["name"],
                    "properties": {"child": {keyword: reference}}
                }
            });
            let output = ValidatorCache::default().get_or_compile(schema.to_string(), SchemaVariant::AdapterOutput).unwrap();
            assert!(output.validator.is_valid(&json!({"name": "outer", "child": {"name": "inner"}})), "{keyword}: {reference}");
            assert!(!output.validator.is_valid(&json!({"name": "outer", "child": {"desiredOnly": true}})), "{keyword}: {reference}");
        }
    }

    #[test]
    fn colliding_output_definition_keeps_local_constraints_and_both_targets_sensitive() {
        use crate::dscresources::dscresource::{redact_with_schema, schema_error_message};
        for parent_is_sensitive in [true, false] {
            let schema = json!({
                "$defs": {"secret": {"type": "boolean", "writeOnly": parent_is_sensitive}},
                "x-dsc-outputSchema": {
                    "$defs": {"secret": {"type": "integer", "writeOnly": !parent_is_sensitive}},
                    "patternProperties": {"^credential": {"$ref": "#/$defs/secret"}}
                }
            });
            let output = ValidatorCache::default().get_or_compile(schema.to_string(), SchemaVariant::AdapterOutput).unwrap();
            assert!(output.validator.is_valid(&json!({"credential1": 1})));
            assert!(!output.validator.is_valid(&json!({"credential1": true})));
            let value = json!({"credential1": "collision-canary", "name": "public"});
            let redacted = redact_with_schema(&value, &output.schema);
            assert_ne!(redacted["credential1"], value["credential1"]);
            assert_eq!(redacted["name"], "public");
            let error = output.validator.validate(&value).unwrap_err();
            let message = schema_error_message(&error, &value, [&output.schema]);
            assert!(!message.contains("collision-canary"), "{message}");
            assert!(message.contains("/credential1"), "{message}");
        }
    }

    #[test]
    fn relocated_output_schema_preserves_references_under_additional_subschema_keywords() {
        for (dialect, keyword, subschema, valid, invalid) in [
            ("https://json-schema.org/draft/2020-12/schema", "unevaluatedProperties",
                json!({"$ref": "#/definitions/check"}), json!({"key": "name"}), json!({"key": 1})),
            ("https://json-schema.org/draft/2020-12/schema", "unevaluatedItems",
                json!({"$ref": "#/definitions/check"}), json!(["name"]), json!([1])),
            ("https://json-schema.org/draft/2020-12/schema", "dependentSchemas",
                json!({"key": {"$ref": "#/definitions/check"}}), json!({"other": 1}), json!({"key": 1})),
            ("http://json-schema.org/draft-07/schema#", "dependencies",
                json!({"key": {"$ref": "#/definitions/check"}}), json!({"other": 1}), json!({"key": 1})),
        ] {
            let schema = json!({
                "$schema": dialect,
                "x-dsc-outputSchema": {"definitions": {"check": {"type": "string"}}, keyword: subschema}
            });
            let output = ValidatorCache::default().get_or_compile(schema.to_string(), SchemaVariant::AdapterOutput).unwrap();
            assert!(output.validator.is_valid(&valid), "{keyword}");
            assert!(!output.validator.is_valid(&invalid), "{keyword}");
        }
    }

    #[test]
    fn adapter_output_redaction_resolves_draft4_resource_ids() {
        use crate::dscresources::dscresource::{redact_with_schema, schema_error_message};
        let schema = json!({
            "$schema": "http://json-schema.org/draft-04/schema#",
            "id": "https://example.test/resource",
            "definitions": {"secret": {"type": "integer"}},
            "x-dsc-outputSchema": {
                "id": "observed",
                "definitions": {"secret": {"type": "integer", "writeOnly": true}},
                "properties": {"credential": {"$ref": "#/definitions/secret"}}
            }
        });
        let output = ValidatorCache::default().get_or_compile(schema.to_string(), SchemaVariant::AdapterOutput).unwrap();
        let value = json!({"credential": "draft4-canary", "name": "public"});
        let redacted = redact_with_schema(&value, &output.schema);
        assert_ne!(redacted["credential"], value["credential"]);
        assert_eq!(redacted["name"], "public");
        let error = output.validator.validate(&value).unwrap_err();
        let message = schema_error_message(&error, &value, [&output.schema]);
        assert!(!message.contains("draft4-canary"), "{message}");
        assert!(message.contains("/credential"), "{message}");
    }

    #[test]
    fn adapter_output_redaction_does_not_use_modern_ids_for_draft4_references() {
        assert_legacy_reference_is_redacted("http://json-schema.org/draft-04/schema#", "id");
    }

    #[test]
    fn adapter_output_redaction_does_not_use_modern_definitions_for_draft6_or_draft7_references() {
        for draft in ["http://json-schema.org/draft-06/schema#", "http://json-schema.org/draft-07/schema#"] {
            assert_legacy_reference_is_redacted(draft, "$id");
        }
    }

    fn assert_legacy_reference_is_redacted(draft: &str, id_keyword: &str) {
        use crate::dscresources::dscresource::{redact_with_schema, schema_error_message};
        let schema = json!({
            "$schema": draft,
            id_keyword: "https://example.test/resource",
            "$defs": {"public": {"$id": "https://example.test/secret", "type": "integer"}},
            "definitions": {"secret": {id_keyword: "secret", "type": "integer", "writeOnly": true}},
            "x-dsc-outputSchema": {
                "properties": {"credential": {"$ref": "secret"}}
            }
        });
        let output = ValidatorCache::default().get_or_compile(schema.to_string(), SchemaVariant::AdapterOutput).unwrap();
        let value = json!({"credential": "shadowed-canary", "name": "public"});
        let redacted = redact_with_schema(&value, &output.schema);
        assert_ne!(redacted["credential"], value["credential"]);
        assert_eq!(redacted["name"], "public");
        let error = output.validator.validate(&value).unwrap_err();
        let message = schema_error_message(&error, &value, [&output.schema]);
        assert!(!message.contains("shadowed-canary"), "{message}");
        assert!(message.contains("/credential"), "{message}");
    }

    #[test]
    fn adapter_output_redaction_inherits_the_referenced_parent_draft() {
        use crate::dscresources::dscresource::{redact_with_schema, schema_error_message};
        let schema = json!({
            "$schema": "https://json-schema.org/draft/2019-09/schema",
            "$id": "https://example.test/resource",
            "$defs": {"node": {
                "$id": "https://example.test/node",
                "$recursiveAnchor": true,
                "properties": {
                    "secret": {"type": "integer", "writeOnly": true},
                    "child": {"$recursiveRef": "#"}
                }
            }},
            "x-dsc-outputSchema": {
                "$schema": "https://json-schema.org/draft/2020-12/schema",
                "$id": "https://example.test/output",
                "patternProperties": {"^node": {"$ref": "https://example.test/node"}}
            }
        });
        let output = ValidatorCache::default().get_or_compile(schema.to_string(), SchemaVariant::AdapterOutput).unwrap();
        let value = json!({"node1": {"child": {"secret": "inherited-draft-canary"}}, "name": "public"});
        let redacted = redact_with_schema(&value, &output.schema);
        assert_ne!(redacted["node1"]["child"], value["node1"]["child"]);
        assert_eq!(redacted["name"], "public");
        let error = output.validator.validate(&value).unwrap_err();
        assert_eq!(error.instance_path().to_string(), "/node1/child/secret");
        let message = schema_error_message(&error, &value, [&output.schema]);
        assert!(!message.contains("inherited-draft-canary"), "{message}");
        assert!(message.contains("/node1/child"), "{message}");
    }

    #[test]
    fn adapter_output_schema_applies_relative_root_id_once() {
        let schema = json!({
            "$id": "dir/resource.json",
            "$defs": {"name": {"$id": "name.json", "type": "string"}},
            "x-dsc-outputSchema": {"$ref": "/dir/name.json"}
        });
        let output = ValidatorCache::default().get_or_compile(schema.to_string(), SchemaVariant::AdapterOutput).unwrap();
        assert!(output.validator.is_valid(&json!("example")));
        assert!(!output.validator.is_valid(&json!(1)));
    }
}

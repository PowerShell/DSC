---
description: Author reusable DSC resources as parameterized configuration documents.
ms.date: 12/15/2026
ms.topic: reference
title: DSC configuration resource schema reference
---

# DSC configuration resource schema reference

A configuration resource packages a configuration as a discoverable resource. Consumers specify its
type and input properties instead of duplicating its nested resource instances. DSC reports its
kind as `configResource`. Unlike a group, it exposes only declared configuration outputs as public state.

## File format and discovery

Publish a UTF-8 JSON or YAML file ending in `.dsc.configResource.json`, `.dsc.configResource.yaml`, or
`.dsc.configResource.yml` in a configured resource search directory. Extensions are case-insensitive.
Discovery uses the same search paths and version selection as other resources; it doesn't inspect
ordinary configuration files or execute the configuration resource's children.

The configuration resource uses its dedicated schema, for example
`https://aka.ms/dsc/schemas/vNext/bundled/configResource/configResource.json`. This new schema is generated
from the Rust models with the repository's schema exporter.

The root contains a required `manifest` and the existing [configuration document][01] fields,
including `resources`, `parameters`, `variables`, `directives`, and `outputs`. Documents using the
ordinary configuration schema don't accept `manifest`; command-resource manifests can't declare
`kind: configResource`.

The same file can also run directly with `dsc config get`, `set`, `test`, or `validate --file <path>`.
In this mode, DSC processes the nested configuration normally. The manifest's operation list and
the resource-only requirement for matching types on shared parameter/output names don't apply.

## Manifest

| Property | Required | Meaning |
|---|---|---|
| `type` | Yes | Fully qualified resource type name. |
| `version` | Yes | Resource version used for discovery and version requirements. |
| `operations` | Yes | Nonempty, unique list drawn from `get`, `set`, `test`, `delete`, and `export`. |
| `description` | No | Description displayed by resource discovery. |
| `author` | No | Resource author. |
| `tags` | No | Tags using the normal resource tag syntax. |

Operations are declared, not inferred from child resources. DSC doesn't synthesize an undeclared
configuration-resource operation. Children must support the operations that the configuration
resource actually invokes. A request for an undeclared operation fails before the resource invokes
its children, and the error names the operation.

What-if isn't an operation. It's available for every configuration resource that declares `set`
or `delete`, and DSC reports the `setWhatIf` and `deleteWhatIf` capabilities for them.

Configuration resources don't support the resolve operation, which belongs to importer resources.
They also have no invoke operation, which belongs to actions.

Don't declare `schema` in the manifest. DSC infers the resource's JSON Schema from `parameters` and
`outputs`. Parameter-only names become write-only properties (`writeOnly: true`); non-secure
output-only names become read-only properties (`readOnly: true`). Names declared in both must have
matching types when the file is used as a resource; mismatches are errors before child operations run.
DSC maps `int` to JSON Schema `integer`, `bool` to `boolean`, and secure parameters to their underlying
type with `writeOnly: true`. Secure output-only names are omitted from the public schema because
secure outputs are skipped. Object and array declarations don't infer nested property or item types.
Output copy loops aren't supported and are skipped at runtime. Output-only copy names are omitted
from the public schema. A copy declaration sharing a parameter name still participates in structural
type matching as an array of its declared item type.

Parameter defaults and constraints retain their normal input-binding behavior; they aren't output
constraints or part of structural schema matching. Conditional outputs may omit properties. These
resource-contract restrictions don't apply when running the file as an ordinary configuration.

Consumers can supply only properties declared in `parameters`. A read-only output isn't an accepted
input, even though it appears in the inferred schema. To expose an input in public state, declare a
non-secure output with the same name and type; declaring a parameter alone doesn't return its value.
Don't add `readOnly` or `writeOnly` fields to parameter or output declarations. DSC infers these
annotations from the declarations.

## Inputs and defaults

Consumer properties bind to parameters of the same name. DSC evaluates consumer expressions in the
consumer's scope once, then evaluates the configuration resource's expressions in an isolated
configuration scope. A supplied literal string that looks like an expression isn't evaluated again.

Existing parameter types, constraints, default values, and secure-value handling apply. After binding
parameters and their defaults, DSC validates their declared types and constraints.
Resource listings omit secure parameter defaults and allowed values without changing input binding.
Secure parameter constraints apply to the unwrapped value for both defaults and explicitly supplied
inputs; DSC retains the secure wrapper for storage and forwarding.
Unknown parameter names, missing required parameters, and validation failures are errors before any
child operation runs, including direct resource get, set, and test calls.

Configuration validation checks known input values without executing the configuration resource.
Checks for unresolved consumer expressions and expression-based defaults are deferred until
execution, when DSC validates all effective inputs.

Child parameters, variables, functions, references, and outputs don't leak into the consumer's scope.
The configuration resource inherits the host version, system root, and resource-reuse prohibitions.
Its security requirements are checked normally; nesting doesn't grant elevation. `DSC_CONFIG_ROOT`
resolves to the definition's directory for its expressions and child processes without changing the
caller's environment. Nested configuration resources are supported, and recursive invocation is rejected.

## Outputs and operation results

Define at least one non-secure value [output][02]. Secure outputs are skipped according to the existing
configuration rules and their definitions are omitted from resource listings. Public outputs must not
contain secure transport values. Conditional outputs
can be omitted; if all conditions are false, the public state is an empty object.

Secure values can be forwarded intact to resources without exposing their contents in DSC trace logs.
When consumer properties target secure parameters, DSC suppresses their expression-evaluation
payload diagnostics and wraps the evaluated inputs before subsequent payload logging.
Secure parameter defaults, including expression-based defaults, are evaluated without payload
diagnostics before DSC wraps their values. Inline-discovery traces omit response payloads, which
can also contain secure defaults.
Literal `secureString` and `secureObject` transport wrappers in resource properties are opaque:
DSC doesn't evaluate expressions inside them, including wrappers nested in objects or arrays.
Within configuration resources and their nested groups, applying expression functions to secure values or
accessing their wrapped contents isn't supported. These operations are rejected before they can remove
the secure wrapper. Variables retain the same restriction. Ordinary configurations outside this scope
retain their existing behavior.

- **Get** returns evaluated outputs as `actualState`.
- **Set** returns outputs evaluated against child before/after result views as `beforeState` and
  `afterState`. Compliant pretests preserve observed-only properties in both views.
  `changedProperties` lists changed public output names.
- **Test** returns outputs evaluated against child desired/actual result views. `inDesiredState`
  aggregates every child test result, even if the public outputs don't expose the drift. Read-only
  outputs appear only in `actualState`; DSC doesn't evaluate them against child desired state or
  include them in `differingProperties`.

Resource properties shared by inputs and outputs have matching declared types, but DSC doesn't
compare input parameters directly to the public output object to decide compliance. Parent
`reference()` reads output properties directly, including read-only properties.
Parent `stateChanged()` retains aggregate child changes, including changes hidden by public outputs.
Restart requirements flow through execution information, not extra public state properties.
Groups preserve child compliance and restart requirements across subprocess boundaries.
Configuration-resource set results also carry an aggregate `executionInformation.stateChanged`
signal, so changes hidden by nested configuration-resource outputs aren't lost when a group
invokes them.

Outputs are projections, not extra deployments. Before-state and desired-state projection doesn't
rerun child mutations. Outputs using operation context, such as `stateChanged()`, retain that context
for both projections.

### What-if

When you invoke **Set** with what-if, DSC runs the children in what-if mode and changes nothing.
Each child uses its own what-if support, or the synthetic what-if that DSC derives from its test.

- `beforeState` and `afterState` are the outputs evaluated against the children's state before and
  after the simulated set. `changedProperties` lists the outputs that would change.
- A child with its own what-if support returns the state that it expects, and DSC uses that state
  as it is for the after-state projection.
- A synthetic what-if returns only the desired properties of a child. For the after-state
  projection, DSC merges them into the observed state of the child, including nested objects, so
  that outputs reading the properties that the child only observes still evaluate. An observed
  `_exist` is projected as `true`, because the child would exist. When the child is already in
  the desired state, DSC uses its observed state.
- DSC doesn't install a child resource during what-if. The what-if fails when a child isn't
  available yet.
- The what-if messages of the children are returned once each in `_metadata.whatIf`, which is how
  resources with their own what-if support return them.

A child that doesn't support what-if, such as a `Microsoft.DSC/Group` instance, fails the what-if
for the configuration resource.

### Removing an instance

A configuration resource supports `_exist` in one of two ways. A definition can't use both.

- Declare a boolean `_exist` parameter. DSC then reports the `setHandlesExist` capability and passes
  `_exist` to **Set** like any other parameter. The definition decides which children receive it.
  Declare an `_exist` output as well to return it.
- Declare the `delete` operation. DSC then accepts `_exist` as a property without a parameter and
  handles it for the whole definition, as described below.

With `delete` declared and `_exist` set to `false`:

- **Delete** removes the children in reverse invocation order, so a child is removed before the
  resources it depends on. DSC first gets every child in invocation order, which resolves
  references between them, and checks that each one supports delete or handles `_exist`. If a child
  doesn't, the operation fails before anything is removed. Groups can't be removed this way.
- A configuration that sets `_exist: false` on the instance invokes **Get**, **Delete**, and **Get**
  again, and reports the difference between the two states.
- **Test** and **Get** ask every child for `_exist: false`. The instance is compliant when every
  child is in the desired state or reports `_exist: false`; the other properties of a child describe
  its present state and aren't compared. `desiredState` includes `_exist: false`, and
  `differingProperties` lists only `_exist` when a child still exists.
- **Delete** with what-if removes nothing and returns the messages of the children in
  `_metadata.whatIf`. For a child without its own what-if support, DSC adds a message that names the
  child when it would be removed. A child that is already gone gets no message. In a configuration,
  the instance reports `stateChanged` as `true` when a child would be removed, while `beforeState`
  and `afterState` are the same because nothing was removed.

Outputs still have to evaluate after the children are removed. Read child properties with functions
such as `tryGet()` and `coalesce()` when a removed child doesn't return them.

### Export

**Export** returns one instance: the state that **Get** returns for the input, or for the parameter
defaults when there's no input. A configuration resource can't enumerate the instances that exist on
a system. The exported instance leaves out read-only outputs, because they aren't accepted as input,
so you can use the exported instance as input again. Write-only parameters aren't exported either.

Use tracing to diagnose nested resources. `configResource` spans identify type, version, source,
and operation; normal result objects don't include child result trees. Child failures propagate as failures.
As with ordinary configurations, execution isn't transactional: a later failure doesn't roll back
resources already applied.

## Examples

### Discover and invoke a configuration resource

The repository includes a reusable greeting at
`dsc\examples\config-resources\greeting.dsc.configResource.yaml` and a consumer at
`dsc\examples\config-resource.dsc.config.yaml`. From the repository root, with the debug Echo
resource available:

```powershell
$env:DSC_RESOURCE_PATH = Join-Path (Get-Location) 'dsc\examples\config-resources'
dsc resource list Example/Greeting
dsc resource list --tags greeting
dsc config get --file .\dsc\examples\config-resource.dsc.config.yaml
dsc config get --file .\dsc\examples\config-resources\greeting.dsc.configResource.yaml
```

The consumer reads `greeting` with
`[reference(resourceId('Example/Greeting', 'greeting')).greeting]`, which returns `Hello, DSC!`.

### Expose input-only, shared, and computed properties

Save the following definition as `message.dsc.configResource.json` in a resource search directory.
The example requires the debug Echo resource.

```json
{
  "$schema": "https://aka.ms/dsc/schemas/vNext/bundled/configResource/configResource.json",
  "manifest": {
    "type": "Example/Message",
    "version": "1.0.0",
    "operations": ["get", "set", "test"]
  },
  "parameters": {
    "prefix": { "type": "string", "defaultValue": "Hello, " },
    "message": { "type": "string", "defaultValue": "DSC!" }
  },
  "resources": [
    {
      "name": "message",
      "type": "Microsoft.DSC.Debug/Echo",
      "properties": { "output": "[parameters('message')]" }
    }
  ],
  "outputs": {
    "message": {
      "type": "string",
      "value": "[reference(resourceId('Microsoft.DSC.Debug/Echo', 'message')).output]"
    },
    "renderedMessage": {
      "type": "string",
      "value": "[concat(parameters('prefix'), reference(resourceId('Microsoft.DSC.Debug/Echo', 'message')).output)]"
    }
  }
}
```

Inspect the inferred schema with `dsc resource schema -r Example/Message`:

```json
{
  "type": "object",
  "properties": {
    "prefix": { "type": "string", "writeOnly": true },
    "message": { "type": "string" },
    "renderedMessage": { "type": "string", "readOnly": true }
  },
  "additionalProperties": false
}
```

With the defaults, `dsc resource get -r Example/Message` returns `message: "DSC!"` and
`renderedMessage: "Hello, DSC!"` in `actualState`, but doesn't return `prefix`. Consumers can override
`prefix` and `message`, not `renderedMessage`.

For `dsc resource test -r Example/Message`, `renderedMessage` appears in `actualState` only. DSC
doesn't evaluate that output against the child's desired state or report it in `differingProperties`.
The shared `message` output is projected for both desired and actual state, while child test results
determine `inDesiredState`. An input-only property such as `prefix` doesn't itself appear in either
public state projection.

[01]: ../config/document.md
[02]: ../config/output.md

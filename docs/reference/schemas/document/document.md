---
description: Author reusable DSC resources as parameterized configuration documents.
ms.date: 11/30/2026
ms.topic: reference
title: DSC document resource schema reference
---

# DSC document resource schema reference

A document resource packages a configuration as a discoverable resource. Consumers specify its
type and input properties instead of duplicating its nested resource instances. DSC reports its
kind as `document`. Unlike a group, it exposes only declared configuration outputs as public state.

## File format and discovery

Publish a UTF-8 JSON or YAML file ending in `.dsc.document.json`, `.dsc.document.yaml`, or
`.dsc.document.yml` in a configured resource search directory. Discovery uses the same search
paths and version selection as other resources; it doesn't inspect ordinary configuration files
or execute the document's resources.

The document uses the document-resource schema, for example
`https://aka.ms/dsc/schemas/vNext/bundled/document/document.json`. This new schema is generated
from the Rust models with the repository's schema exporter.

The root contains a required `manifest` and the existing [configuration document][01] fields,
including `resources`, `parameters`, `variables`, `directives`, and `outputs`. Ordinary configuration
documents don't accept `manifest`; command-resource manifests can't declare `kind: document`.

## Manifest

| Property | Required | Meaning |
|---|---|---|
| `type` | Yes | Fully qualified resource type name. |
| `version` | Yes | Resource version used for discovery and version requirements. |
| `operations` | Yes | Nonempty, unique list drawn from `get`, `set`, and `test`. |
| `schema` | Yes | Inline JSON Schema describing the effective input properties. |
| `description` | No | Description displayed by resource discovery. |
| `author` | No | Resource author. |
| `tags` | No | Tags using the normal resource tag syntax. |

Operations are declared, not inferred from child resources. DSC doesn't synthesize an undeclared
document operation. Children must support the operations that the document actually invokes.
The first implementation doesn't support export, delete, resolve, invoke, or what-if for document
resources. These requests fail before the document invokes its children.

The input schema can use `$defs` and local fragment `$ref` references. References to external schemas
aren't supported; discovery doesn't download schemas. The schema describes inputs, not returned outputs.

## Inputs and defaults

Consumer properties bind to parameters of the same name. DSC evaluates consumer expressions in the
consumer's scope once, then evaluates the document's own expressions in an isolated configuration
scope. A supplied literal string that looks like an expression isn't evaluated again.

Existing parameter types, constraints, default values, and secure-value handling apply. After binding
parameters and their defaults, DSC validates the effective input object against `manifest.schema`.
Secure parameter constraints apply to the unwrapped value for both defaults and explicitly supplied
inputs; DSC retains the secure wrapper for storage and forwarding.
JSON Schema `default` annotations don't supply runtime defaults. Unknown parameter names and schema
validation failures are errors, before any child operation runs.

Configuration validation checks known input values without executing the document. Checks for
unresolved consumer expressions, expression-based defaults, and related cross-property schema
conditions are deferred until execution, when DSC validates all effective inputs.

Child parameters, variables, functions, references, and outputs don't leak into the consumer's scope.
The document inherits the host version, system root, and resource-reuse prohibitions. Its security
requirements are checked normally; nesting doesn't grant elevation. `DSC_CONFIG_ROOT` resolves to the
definition's directory for document expressions and child processes without changing the caller's
environment. Nested document resources are supported, and recursive document invocation is rejected.

## Outputs and operation results

Define at least one non-secure value [output][02]. Secure outputs are skipped according to the existing
configuration rules. Public outputs must not contain secure transport values. Conditional outputs
can be omitted; if all conditions are false, the public state is an empty object.

Secure values can be forwarded intact to resources without exposing their contents in DSC trace logs.
Secure parameter defaults, including expression-based defaults, are evaluated without payload
diagnostics before DSC wraps their values.
Literal `secureString` and `secureObject` transport wrappers in resource properties are opaque:
DSC doesn't evaluate expressions inside them, including wrappers nested in objects or arrays.
Within document resources and their nested groups, applying expression functions to secure values or
accessing their wrapped contents isn't supported. These operations are rejected before they can remove
the secure wrapper. Variables retain the same restriction. Ordinary configurations outside this scope
retain their existing behavior.

- **Get** returns evaluated outputs as `actualState`.
- **Set** returns outputs evaluated against child before/after result views as `beforeState` and
  `afterState`. Compliant pretests preserve observed-only properties in both views.
  `changedProperties` lists changed public output names.
- **Test** returns outputs evaluated against child desired/actual result views. `inDesiredState`
  aggregates every child test result, even if the public outputs don't expose the drift.

Inputs and outputs can have different names and shapes. DSC doesn't compare input parameters directly
to the public output object to decide compliance. Parent `reference()` reads output properties directly.
Parent `stateChanged()` retains aggregate child changes, including changes hidden by public outputs.
Restart requirements flow through execution information, not extra public state properties.
Groups preserve child compliance and restart requirements across subprocess boundaries.
Document set results also carry an aggregate `executionInformation.stateChanged` signal, so
changes hidden by nested document outputs aren't lost when a group invokes them.

Outputs are projections, not extra deployments. Before-state and desired-state projection doesn't
rerun child mutations. Outputs using operation context, such as `stateChanged()`, retain that context
for both projections.

Use tracing to diagnose nested resources. Document spans identify type, version, source, and operation;
normal result objects don't include child result trees. Child failures propagate as failures.
As with ordinary configurations, execution isn't transactional: a later failure doesn't roll back
resources already applied.

## Example

The repository includes a reusable greeting at
`dsc\examples\document-resources\greeting.dsc.document.yaml` and a consumer at
`dsc\examples\document-resource.dsc.config.yaml`. From the repository root, with the debug Echo
resource available:

```powershell
$env:DSC_RESOURCE_PATH = Join-Path (Get-Location) 'dsc\examples\document-resources'
dsc resource list Example/Greeting
dsc config get --file .\dsc\examples\document-resource.dsc.config.yaml
```

The consumer reads `greeting` with
`[reference(resourceId('Example/Greeting', 'greeting')).greeting]`, which returns `Hello, DSC!`.

[01]: ../config/document.md
[02]: ../config/output.md

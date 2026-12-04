---
description: Command line reference for the 'dsc config resolve' command
ms.date:     12/03/2026
ms.topic:    reference
title:       dsc config resolve
---

# dsc config resolve

## Synopsis

Generates a self-contained, statically resolved configuration without invoking resources.

## Syntax

```sh
dsc config resolve [--input <INPUT> | --file <FILE>] [--output-format <FORMAT>]
                   [--preserve-properties <TYPE>]...
```

Use the configuration-level parameter options before `resolve`:

```sh
dsc config --parameters-file values.yaml --parameter name value resolve --file config.yaml
```

Use `--file -` to read JSON or YAML from stdin. `--input` and `--file` are mutually exclusive.
The output formats are `json`, `pretty-json`, and `yaml`, following the other configuration commands.

## Description

The `resolve` subcommand binds configuration parameters, evaluates static expressions, and embeds
included configurations. The command returns a configuration document, not resource operation
results. Save the document to deploy it later.

Resolution is performed entirely by the DSC engine. It doesn't discover resources, initialize
extensions, invoke resource operations, or run resource schema and validation commands. Ordinary
resources and adapters don't need to be installed on the resolving machine. The command validates
configuration structure and parameter constraints, but doesn't validate resource-specific properties.

### Includes, groups, and dependencies

DSC recursively replaces built-in `Microsoft.DSC/Include` declarations with
`Microsoft.DSC/Group` declarations containing the resolved child configuration. Existing built-in
groups and `Microsoft.DSC/Assertion` configurations are resolved recursively. Each retains its local
parameter scope and resource names.
Resources are ordered by `dependsOn` within each scope, with dependencies before their dependents.
Dependencies on an Include are rewritten to target its replacement Group.

All Include configuration and parameter input forms are supported. Relative paths are based on the
directory containing the declaring configuration file. Inline configurations inherit that directory.
Relative paths containing `..` are rejected. Recursive file includes raise an error; including the
same file in separate branches is allowed.

Inline `configuration` objects receive the same parent expression-evaluation pass as during
deployment. Escape expressions intended for the child with an extra opening bracket, such as
`"[[parameters('message')]"`. File contents and `configurationContent` strings aren't traversed
during that parent pass.

Custom groups, importers, and adapters remain resource declarations. DSC doesn't invoke their
Resolve capability or attempt to expand their implementation-specific configuration formats.
Since manifests aren't discovered, DSC can't infer which custom resources own expression scopes.
For these types, use `--preserve-properties Contoso/Group` to retain properties verbatim for the
resource to evaluate during deployment. Repeat the option for multiple types. Type matching is
case-insensitive, and the option applies throughout nested configurations. Without the option,
custom resource properties are evaluated in the declaring configuration's scope.

Preserved properties can contain unevaluated runtime expressions and retain their own parameter
and variable definitions. Built-in Includes, Groups, and Assertions are always resolved by the
engine, regardless of this option.
Preserving properties on an expanded copy-loop instance or an instance with saved `copyLoops`
metadata isn't supported. Resolution fails rather than emitting `copyIndex()` expressions without
their original loop context.

### Server mode

The `invoke_dsc_config` server tool supports `"operation": "resolve"` and returns the resolved
document in `result`. Supply preserved resource types through the optional `preserve_properties`
array. Configuration parameters use the same `parameters` input as other server operations.
Relative Include paths use the server process's working directory. Like the CLI command, server
resolution doesn't discover or invoke resources or extensions. The `what_if` option is only valid
for `set`, not `resolve`.

### Expression evaluation

Pure functions, supplied parameters, variables, user functions, lambdas, resource conditions, and
resource copy loops can be evaluated statically. Values retain their JSON types, including values
inside nested arrays and objects. Nested arrays that deployment can't consume as literals are
encoded as constant `json()` expressions at a property boundary. Resolved literal strings that
begin with `[` are escaped so that deploying the output doesn't reinterpret them as expressions.

Functions requiring system or runtime information raise an error instead of being evaluated or
left unresolved. These include `envvar()`, `context()`, `reference()`, `secret()`, `tryWhich()`,
`utcNow()`, `systemRoot()`, `path()`, `properties()`, `stdout()`, `stateChanged()`, and
`restartRequired()`. `path()` depends on the resolving machine's platform, so target paths must be
supplied as parameters instead.
The restriction also applies when these functions are evaluated inside defaults, user functions,
or lambdas. Supply target-specific information as parameters instead.

Resolved output removes parameter, variable, and user-function definitions and expands resource copy
loops. Schema-required dependency and output expressions remain as constant expressions containing
only resolved values, such as `resourceId('Example/Resource','First')` or `json('42')`.
Output copy loops and resource-level `resources` declarations aren't supported by this operation.
Saved `Microsoft.DSC.copyLoops` metadata supplies the resource's property-evaluation context and is
removed after materialization. Other metadata isn't interpreted as expressions.

Secure output declarations retain their `secureString` or `secureObject` types so deployment
continues to suppress those outputs. Their materialized expressions, like resource properties,
can still contain sensitive values in the resolved document.

> [!IMPORTANT]
> A resolved document can contain supplied sensitive parameter values. Protect the output as you
> would the original secrets. Resolution isn't a redaction operation.

## Example

This parent configuration includes a child configuration with a target-specific parameter:

```yaml
# parent.yaml
$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
parameters:
  message:
    type: string
resources:
- name: Included
  type: Microsoft.DSC/Include
  properties:
    configurationFile: child.yaml
    parameters:
      message: "[parameters('message')]"
```

```yaml
# child.yaml
$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
parameters:
  message:
    type: string
resources:
- name: Echo
  type: Microsoft.DSC.Debug/Echo
  properties:
    output: "[concat('Target: ', parameters('message'))]"
```

```sh
dsc config --parameter message server01 resolve --file parent.yaml --output-format yaml
```

The resulting document contains the embedded group and its resolved property:

```yaml
$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
contentVersion: null
resources:
- name: Included
  type: Microsoft.DSC/Group
  properties:
    $schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
    contentVersion: null
    resources:
    - name: Echo
      type: Microsoft.DSC.Debug/Echo
      properties:
        output: 'Target: server01'
```

## Errors

Invalid configuration structure, missing or invalid parameters, prohibited runtime expressions,
include errors, duplicate resource identities, and missing or circular dependencies produce a
nonzero exit code. The command doesn't emit a partially resolved configuration.

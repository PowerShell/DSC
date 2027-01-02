---
description: Microsoft.DSC/Include resource reference documentation
ms.date:     07/24/2026
ms.topic:    reference
title:       Microsoft.DSC/Include
---

# Microsoft.DSC/Include

## Synopsis

Includes a nested configuration document, with optional parameters, into the current configuration.

## Metadata

```yaml
Version    : 0.2.0
Kind       : importer
Tags       : [Windows, Linux, MacOS]
Author     : Microsoft
```

## Instance definition syntax

```yaml
resources:
  - name: <instance name>
    type: Microsoft.DSC/Include
    properties:
      # Specify the nested configuration with one of the following properties:
      configurationFile:    string # Path to a configuration document file.
      configurationContent: string # Inline configuration document as text.
      configuration:        object # Inline configuration document.
      # Optionally specify parameters with one of the following properties:
      parametersFile:    string # Path to a parameters file.
      parametersContent: string # Inline parameters as text.
      parameters:        object # Inline parameter name/value pairs.
```

## Description

The `Microsoft.DSC/Include` resource lets you compose a configuration from more than one
configuration document. Instead of defining every resource instance in a single document, you can
author smaller documents and reference them from a parent document. When DSC processes an instance
of the `Microsoft.DSC/Include` resource, it resolves the nested configuration document, applies any
parameters you specify, and runs the operation against the nested resources as a group.

Use the `Microsoft.DSC/Include` resource when you want to:

- Reuse a common configuration document across multiple parent configurations.
- Split a large configuration into smaller, focused documents that are easier to maintain.
- Apply the same configuration with different parameter values in different contexts.

You define the nested configuration in one of three mutually exclusive ways:

- Reference a document on disk with the [configurationFile](#configurationfile) property.
- Embed the document inline as text with the [configurationContent](#configurationcontent) property.
- Embed the document as an object with the [configuration](#configuration) property.

Similarly, you can optionally pass parameters to the nested document in one of three mutually
exclusive ways:

- Reference a parameters file on disk with the [parametersFile](#parametersfile) property.
- Embed the parameters inline as text with the [parametersContent](#parameterscontent) property.
- Specify parameter name/value pairs as an object with the [parameters](#parameters) property.

Both the configuration and the parameters can be authored as either YAML or JSON. DSC detects the
format when it parses the content.

> [!NOTE]
> This resource is installed with DSC itself on any systems.
>
> You can update this resource by updating DSC. When you update DSC, the updated version of this
> resource is automatically available.

### Path resolution and security

When you specify a relative path for the [configurationFile](#configurationfile) or
[parametersFile](#parametersfile) properties, DSC resolves the path against the directory of the
parent configuration document. DSC uses the `DSC_CONFIG_ROOT` environment variable to determine
that directory. When you invoke DSC with configuration content instead of a file on disk, DSC
resolves relative paths against the current working directory.

For security, relative paths **can't** reference a parent directory. A path that contains a `..`
segment raises an error. To include a configuration outside of the parent document's directory, use
an absolute path or construct the path with a configuration function like [path()][05] or
[systemRoot()][06].

### Nested and repeated includes

An included configuration document can itself contain instances of the `Microsoft.DSC/Include`
resource. DSC resolves each level of nesting in turn, so you can build a hierarchy of configuration
documents. You can also define more than one `Microsoft.DSC/Include` instance in the same document
to compose several configurations together.

Use [dsc config resolve](../../../../cli/config/resolve.md) to embed included documents in a
self-contained configuration without invoking any resources. Resolution replaces each Include with
a Group, evaluates static expressions in the child's own scope, and orders its resources by their
dependencies. Nested file paths are resolved relative to the file declaring the Include.
Inline `configuration` objects still receive a parent evaluation pass, so expressions intended for
the child must use the same `[[` escaping as during deployment.
Runtime functions such as `envvar()` and `systemRoot()` aren't available during static resolution.

## Capabilities

The resource has the following capabilities:

- `get` - You can use the resource to retrieve the actual state of the nested resource instances.
- `set` - You can use the resource to enforce the desired state for the nested resource instances.
- `whatIf` - You can use the resource with the `--what-if` option of the `dsc config set` command to
  see how the nested resource instances would change without applying the changes.
- `test` - You can use the resource to check whether the nested resource instances are in the
  desired state.

Because this resource is an [importer resource][03], it doesn't manage state directly. Instead, it
resolves the nested configuration document and DSC invokes the requested operation against the
resources defined in that document.

For more information about resource capabilities, see [DSC resource capabilities][01].

## Examples

1. [Include a configuration file][07] - Shows how to reference a configuration document and pass it
   a parameters file.
1. [Include inline configuration content][08] - Shows how to embed a configuration document and its
   parameters directly in the parent document.

## Properties

The following list describes the properties for the resource.

- **Configuration properties:** <a id="configuration-properties"></a> You must define exactly one of
  the following properties to specify the nested configuration document. An instance that defines
  none of these properties, or more than one, is invalid.

  - [configurationFile](#configurationfile) - The path to a configuration document file.
  - [configurationContent](#configurationcontent) - An inline configuration document as text.
  - [configuration](#configuration) - An inline configuration document as an object.

- **Parameter properties:** <a id="parameter-properties"></a> You can optionally define one of the
  following properties to pass parameters to the nested configuration document. An instance that
  defines more than one of these properties is invalid.

  - [parametersFile](#parametersfile) - The path to a parameters file.
  - [parametersContent](#parameterscontent) - Inline parameters as text.
  - [parameters](#parameters) - Inline parameter name/value pairs as an object.

### configurationFile

<details><summary>Expand for <code>configurationFile</code> property metadata</summary>

```yaml
Type             : string
IsRequired       : false
IsKey            : false
IsReadOnly       : false
IsWriteOnly      : false
```

</details>

Defines the path to the configuration document file to include. The file can be authored as YAML or
JSON. When you specify a relative path, DSC resolves it against the parent configuration document's
directory and the path can't reference a parent directory. For more information, see
[Path resolution and security](#path-resolution-and-security).

Define exactly one of the [configuration properties](#configuration-properties).

### configurationContent

<details><summary>Expand for <code>configurationContent</code> property metadata</summary>

```yaml
Type             : string
IsRequired       : false
IsKey            : false
IsReadOnly       : false
IsWriteOnly      : false
```

</details>

Defines the configuration document to include as inline text. The content can be authored as YAML or
JSON. Use this property when you want to keep the nested configuration in the same document rather
than referencing a separate file.

Define exactly one of the [configuration properties](#configuration-properties).

### configuration

<details><summary>Expand for <code>configuration</code> property metadata</summary>

```yaml
Type             : object
IsRequired       : false
IsKey            : false
IsReadOnly       : false
IsWriteOnly      : false
```

</details>

Defines the nested configuration document as an object instead of a file path or serialized text.
The object has the same structure as a DSC configuration document.

Define exactly one of the [configuration properties](#configuration-properties).

Expressions in the object are evaluated in the parent configuration. To defer an expression to the
nested configuration, escape its opening bracket with another bracket, for example
`"[[parameters('message')]"`.

### parametersFile

<details><summary>Expand for <code>parametersFile</code> property metadata</summary>

```yaml
Type             : string
IsRequired       : false
IsKey            : false
IsReadOnly       : false
IsWriteOnly      : false
```

</details>

Defines the path to a parameters file that supplies values for the parameters defined in the nested
configuration document. The file can be authored as YAML or JSON. When you specify a relative path,
DSC resolves it against the parent configuration document's directory and the path can't reference a
parent directory. For more information, see
[Path resolution and security](#path-resolution-and-security).

Define at most one of the [parameter properties](#parameter-properties). This property
is optional. When you don't specify parameters, the nested configuration uses the default value for
each of its parameters.

### parametersContent

<details><summary>Expand for <code>parametersContent</code> property metadata</summary>

```yaml
Type             : string
IsRequired       : false
IsKey            : false
IsReadOnly       : false
IsWriteOnly      : false
```

</details>

Defines the parameters for the nested configuration document as inline text. The content can be
authored as YAML or JSON. Use this property when you want to keep the parameter values in the same
document rather than referencing a separate file.

Define at most one of the [parameter properties](#parameter-properties). This property is
optional. When you don't specify parameters, the nested configuration uses the default value for
each of its parameters.

### parameters

<details><summary>Expand for <code>parameters</code> property metadata</summary>

```yaml
Type             : object
IsRequired       : false
IsKey            : false
IsReadOnly       : false
IsWriteOnly      : false
```

</details>

Defines parameter name/value pairs for the nested configuration as an object. Unlike a parameters
file, this object doesn't require an outer `parameters` property. Values can use expressions to
reference parameters in the parent configuration. Omitted values use the nested configuration's
parameter defaults.

Define at most one of the [parameter properties](#parameter-properties).

```yaml
resources:
  - name: get os info
    type: Microsoft.DSC/Include
    properties:
      configurationFile: osinfo_parameters.dsc.yaml
      parameters:
        osFamily: macOS
```

## Instance validating schema

The following snippet contains the JSON Schema that validates an instance of the resource. The
validating schema only includes schema keywords that affect how the instance is validated. All
non validating keywords are omitted.

```json
{
  "type": "object",
  "properties": {
    "configurationFile": {
      "title": "Configuration file",
      "description": "The path to the configuration document file to include.",
      "type": "string"
    },
    "configurationContent": {
      "title": "Configuration content",
      "description": "The configuration document to include as inline text.",
      "type": "string"
    },
    "configuration": {
      "type": "object"
    },
    "parametersFile": {
      "title": "Parameters file",
      "description": "The path to a parameters file for the included configuration.",
      "type": "string"
    },
    "parametersContent": {
      "title": "Parameters content",
      "description": "The parameters for the included configuration as inline text.",
      "type": "string"
    },
    "parameters": {
      "type": "object"
    }
  },
  "oneOf": [
    { "required": ["configurationFile"] },
    { "required": ["configurationContent"] },
    { "required": ["configuration"] }
  ],
  "not": {
    "anyOf": [
      { "required": ["parametersFile", "parametersContent"] },
      { "required": ["parametersFile", "parameters"] },
      { "required": ["parametersContent", "parameters"] }
    ]
  },
  "additionalProperties": false
}
```

## See also

- [Microsoft.DSC/Group resource][09]
- [Microsoft.DSC/Assertion resource][10]
- [Microsoft/OSInfo resource][11]
- [DSC configuration documents][04]
- [DSC resource capabilities][01]

<!-- Link reference definitions -->
[01]: ../../../../../concepts/resources/capabilities.md
[03]: ../../../../../concepts/resources/kinds.md
[04]: ../../../../../concepts/configuration-documents/overview.md
[05]: ../../../../schemas/config/functions/path.md
[06]: ../../../../schemas/config/functions/systemRoot.md
[07]: ./examples/include-a-configuration-file.md
[08]: ./examples/include-inline-configuration-content.md
[09]: ../Group/index.md
[10]: ../Assertion/index.md
[11]: ../../../Microsoft/OSInfo/index.md

---
description: Microsoft.Windows/EnvironmentVariable resource reference documentation
ms.date:     12/20/2026
ms.topic:    reference
title:       Microsoft.Windows/EnvironmentVariable
---

# Microsoft.Windows/EnvironmentVariable

## Synopsis

Manage a scalar user or machine environment variable stored in the Windows registry.

## Metadata

```yaml
Version    : 0.2.0
Kind       : resource
Tags       : [Windows, Environment]
Author     : Microsoft
```

## Instance definition syntax

```yaml
resources:
  - name: Manage a scalar environment variable
    type: Microsoft.Windows/EnvironmentVariable
    properties:
      # Required properties
      name: DSCExampleSingle
      # Optional properties
      scope: currentUser
      value: single value
      _exist: true
```

## Description

The `Microsoft.Windows/EnvironmentVariable` resource manages one scalar environment variable
stored in the Windows registry. The properties are specified directly on the resource instance,
without the `environmentVariables` array that
[Microsoft.Windows/EnvironmentVariableList][02] uses.

Operations behave as follows:

- **Get** returns the variable. A variable that doesn't exist is returned with `_exist: false` and
  without a `value`.
- **Set** creates, updates, or (when `_exist` is `false`) removes the variable.
- **Test** returns the actual state and `_inDesiredState`. A variable that doesn't exist is in the
  desired state when `_exist` is `false`.

To manage a delimiter-separated variable such as `Path` as an ordered list, use
[Microsoft.Windows/EnvironmentPathVariable][03]. To manage several variables at once or to export
variables, use [Microsoft.Windows/EnvironmentVariableList][02].

The resource is installed with DSC on Windows systems. You can update it by updating DSC.

## Requirements

- The resource is only usable on Windows.
- Setting or removing an `allUsers` variable requires an elevated process.

## Capabilities

The resource has the following capabilities:

- `get` - You can use the resource to retrieve the actual state of a variable.
- `set` - You can use the resource to enforce the desired state for a variable.
- `test` - You can use the resource to test whether a variable is in the desired state.

The resource doesn't implement `export`, so the following command isn't supported for it:

```powershell
dsc resource export -r Microsoft.Windows/EnvironmentVariable
```

Use [Microsoft.Windows/EnvironmentVariableList][02] to export variables instead:

```powershell
dsc resource export -r Microsoft.Windows/EnvironmentVariableList
```

For more information about resource capabilities, see [DSC resource capabilities][01].

## Examples

1. [Get, test, set, and remove a scalar environment variable][04] - Demonstrates a configuration
   document, the direct `dsc resource set` call, and cleanup.

## Properties

The following list describes the properties for the resource.

- **Required properties:** <a id="required-properties"></a> The following properties are always
  required when defining an instance of the resource.

  - [name](#name) - The environment variable name.

- **Key properties:** <a id="key-properties"></a> The schema doesn't mark any properties as keys.
  The resource identifies the variable by its `scope` and `name`.

- **Instance properties:** <a id="instance-properties"></a> The following properties are optional.
  They define the desired state for an instance of the resource.

  - [scope](#scope) - The registry scope of the variable.
  - [value](#value) - The variable value.
  - [_exist](#_exist) - Whether the variable should exist.

- **Read-only properties:** <a id="read-only-properties"></a> The resource returns the following
  properties, but they aren't configurable. For more information about read-only properties, see
  the "Read-only resource properties" section in [DSC resource properties][05].

  - [_inDesiredState](#_indesiredstate) - Whether the variable matches the desired state,
    returned by **Test**.

### name

<details><summary>Expand for <code>name</code> property metadata</summary>

```yaml
Type       : string
IsRequired : true
IsKey      : false
IsReadOnly : false
```

</details>

The environment variable name. It must not be empty.

### scope

<details><summary>Expand for <code>scope</code> property metadata</summary>

```yaml
Type         : string
IsRequired   : false
IsKey        : false
IsReadOnly   : false
DefaultValue : currentUser
ValidValues  : [allUsers, currentUser]
```

</details>

The registry scope for the variable. Use `currentUser` for the current user's variables
(`HKCU:\Environment`) or `allUsers` for machine-wide variables. Setting or removing an `allUsers`
variable requires an elevated process.

### value

<details><summary>Expand for <code>value</code> property metadata</summary>

```yaml
Type       : string
IsRequired : false
IsKey      : false
IsReadOnly : false
```

</details>

The variable value. **Set** and **Test** require `value` unless `_exist` is `false`.

### _exist

<details><summary>Expand for <code>_exist</code> property metadata</summary>

```yaml
Type         : boolean
IsRequired   : false
IsKey        : false
IsReadOnly   : false
DefaultValue : true
```

</details>

Whether the variable should exist. Set this property to `false` to remove the variable. When
`_exist` is `false`, **Set** and **Test** don't require a `value`.

### _inDesiredState

<a id="_indesiredstate"></a>

<details><summary>Expand for <code>_inDesiredState</code> property metadata</summary>

```yaml
Type       : boolean
IsRequired : false
IsKey      : false
IsReadOnly : true
```

</details>

Returned by **Test** to indicate whether the variable is in the desired state.

## Instance validating schema

The following snippet contains the JSON Schema that validates an instance of the resource.

```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "title": "Windows Environment Variable",
  "type": "object",
  "additionalProperties": false,
  "required": ["name"],
  "properties": {
    "scope": {
      "type": "string",
      "default": "currentUser",
      "enum": ["allUsers", "currentUser"]
    },
    "name": {
      "type": "string",
      "minLength": 1
    },
    "value": {
      "type": "string"
    },
    "_exist": {
      "type": "boolean",
      "default": true
    },
    "_inDesiredState": {
      "type": "boolean",
      "readOnly": true
    }
  }
}
```

## Exit codes

The resource returns the following exit codes from operations:

- [0](#exit-code-0) - Success
- [1](#exit-code-1) - Invalid arguments
- [2](#exit-code-2) - Invalid input
- [3](#exit-code-3) - Environment variable resource error
- [4](#exit-code-4) - Elevation required for setting or removing an `allUsers` variable

### Exit code 0

Indicates the resource operation completed without errors.

### Exit code 1

Indicates that the operation arguments are invalid, such as a missing required input argument.
The resource writes an error message to stderr.

### Exit code 2

Indicates that the input is invalid, such as malformed JSON, an empty `name`, or a missing `value`
for **Set** or **Test** when `_exist` isn't `false`. The resource writes an error message to
stderr.

### Exit code 3

Indicates an error while reading, writing, or removing a registry value. The resource writes an
error message to stderr.

### Exit code 4

Indicates that the process isn't elevated when setting or removing an `allUsers` variable. Run the
command in an elevated process.

## See also

- [Microsoft.Windows/EnvironmentPathVariable][03]
- [Microsoft.Windows/EnvironmentVariableList][02]
- [DSC resource capabilities][01]

<!-- Link reference definitions -->
[01]: ../../../../../concepts/resources/capabilities.md
[02]: ../EnvironmentVariableList/index.md
[03]: ../EnvironmentPathVariable/index.md
[04]: ./examples/manage-environment-variable-single.md
[05]: ../../../../../concepts/resources/properties.md#read-only-resource-properties

---
description: Microsoft.Windows/EnvironmentPathVariable resource reference documentation
ms.date:     12/20/2026
ms.topic:    reference
title:       Microsoft.Windows/EnvironmentPathVariable
---

# Microsoft.Windows/EnvironmentPathVariable

## Synopsis

Manage a delimiter-separated user or machine environment variable as an ordered list.

## Metadata

```yaml
Version    : 0.1.0
Kind       : resource
Tags       : [Windows, Environment, Path]
Author     : Microsoft
```

## Instance definition syntax

```yaml
resources:
  - name: Manage a path environment variable
    type: Microsoft.Windows/EnvironmentPathVariable
    properties:
      # Required properties
      name: DSCExamplePath
      # Optional properties
      scope: currentUser
      value:
        - C:\DSCExample\Bin
        - C:\DSCExample\Tools
      delimiter: ';'
      setAction: append
      _exist: true
```

## Description

The `Microsoft.Windows/EnvironmentPathVariable` resource manages one delimiter-separated
environment variable, such as `Path`, stored in the Windows registry. The resource represents the
stored string as an ordered array of entries. It splits and joins the entries with the
`delimiter`, which defaults to `;`.

Operations behave as follows:

- **Get** returns the variable with `value` split into entries. A variable that doesn't exist is
  returned with `_exist: false` and without a `value`. The write-only `delimiter` and `setAction`
  properties aren't returned.
- **Set** creates, updates, or (when `_exist` is `false`) removes the variable. See
  [setAction](#setaction) for how the requested entries are combined with the current value.
- **Test** returns the actual state and `_inDesiredState`. A variable that doesn't exist is in the
  desired state when `_exist` is `false`. See [setAction](#setaction) for how entries are
  compared.

To manage a scalar variable, use [Microsoft.Windows/EnvironmentVariable][02]. To manage several
variables at once or to export variables, use [Microsoft.Windows/EnvironmentVariableList][03].

The resource is installed with DSC on Windows systems. You can update it by updating DSC.

## Requirements

- The resource is only usable on Windows.
- Setting or removing an `allUsers` variable requires an elevated process.

## Capabilities

The resource has the following capabilities:

- `get` - You can use the resource to retrieve the actual state of a path variable.
- `set` - You can use the resource to enforce the desired state for a path variable.
- `test` - You can use the resource to test whether a path variable is in the desired state.

The resource doesn't implement `export`, so the following command isn't supported for it:

```powershell
dsc resource export -r Microsoft.Windows/EnvironmentPathVariable
```

Use [Microsoft.Windows/EnvironmentVariableList][03] to export variables instead. To get path
variables as arrays, pass a filter that has an array `value` or a `delimiter`:

```powershell
$filter = @{
    environmentVariables = @(
        @{ scope = 'currentUser'; name = 'DSCExamplePath'; value = @(); delimiter = ';' }
    )
} | ConvertTo-Json -Compress -Depth 5

dsc resource export -r Microsoft.Windows/EnvironmentVariableList --input $filter
```

For more information about resource capabilities, see [DSC resource capabilities][01].

## Examples

1. [Get, test, set, and export path environment variables][04] - Demonstrates a configuration
   document, a custom delimiter, `setAction` behavior, export through
   `EnvironmentVariableList`, and cleanup.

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
  - [value](#value) - The ordered path entries.
  - [delimiter](#delimiter) - The string that separates entries in the stored value.
  - [setAction](#setaction) - How the requested entries are combined with the current value.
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
Type       : array
IsRequired : false
IsKey      : false
IsReadOnly : false
```

</details>

The variable value as an ordered array of path entries. Entries must not be empty. **Set** and
**Test** require `value` unless `_exist` is `false`.

### delimiter

<details><summary>Expand for <code>delimiter</code> property metadata</summary>

```yaml
Type         : string
IsRequired   : false
IsKey        : false
IsReadOnly   : false
IsWriteOnly  : true
DefaultValue : ;
```

</details>

The string that separates entries in the stored registry value. It must not be empty. The
resource uses it to split and join the stored value but doesn't include it in output. When the
stored value uses a delimiter other than `;`, such as `::`, specify it for **Get**, **Set**, and
**Test**.

### setAction

<details><summary>Expand for <code>setAction</code> property metadata</summary>

```yaml
Type         : string
IsRequired   : false
IsKey        : false
IsReadOnly   : false
IsWriteOnly  : true
DefaultValue : clobber
ValidValues  : [prepend, append, clobber]
```

</details>

How **Set** combines the requested entries with the current value, and how **Test** decides
whether the current value is in the desired state:

- `clobber` replaces the current entries. **Test** reports the variable in the desired state only
  when the current entries equal the requested entries.
- `prepend` puts the requested entries before the existing entries. **Test** reports the variable
  in the desired state when the requested entries are already at the start.
- `append` puts the requested entries after the existing entries. **Test** reports the variable in
  the desired state when the requested entries are already at the end.

Entries are compared without regard to case.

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
  "title": "Windows Environment Path Variable",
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
      "type": "array",
      "items": {
        "type": "string",
        "minLength": 1
      }
    },
    "delimiter": {
      "type": "string",
      "writeOnly": true,
      "default": ";",
      "minLength": 1
    },
    "setAction": {
      "type": "string",
      "writeOnly": true,
      "default": "clobber",
      "enum": ["prepend", "append", "clobber"]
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

Indicates that the input is invalid, such as malformed JSON, an empty `name`, an empty
`delimiter`, or a missing `value` for **Set** or **Test** when `_exist` isn't `false`. The
resource writes an error message to stderr.

### Exit code 3

Indicates an error while reading, writing, or removing a registry value. The resource writes an
error message to stderr.

### Exit code 4

Indicates that the process isn't elevated when setting or removing an `allUsers` variable. Run the
command in an elevated process.

## See also

- [Microsoft.Windows/EnvironmentVariable][02]
- [Microsoft.Windows/EnvironmentVariableList][03]
- [DSC resource capabilities][01]

<!-- Link reference definitions -->
[01]: ../../../../../concepts/resources/capabilities.md
[02]: ../EnvironmentVariable/index.md
[03]: ../EnvironmentVariableList/index.md
[04]: ./examples/manage-environment-path-variable.md
[05]: ../../../../../concepts/resources/properties.md#read-only-resource-properties

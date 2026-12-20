---
description: Microsoft.Windows/EnvironmentVariableList resource reference documentation
ms.date:     12/19/2026
ms.topic:    reference
title:       Microsoft.Windows/EnvironmentVariableList
---

# Microsoft.Windows/EnvironmentVariableList

## Synopsis

Manage and export scalar and path environment variables stored in the Windows registry.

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
  - name: Manage user environment variables
    type: Microsoft.Windows/EnvironmentVariableList
    properties:
      # Each entry requires a name; get, test, and set require a non-empty array.
      environmentVariables:
        - name: DSCExampleGreeting
          # Optional properties
          scope: currentUser
          value: Hello from DSC
        - name: DSCExampleTools
          value:
            - C:\Tools\bin
            - C:\Tools\scripts
          setAction: append
```

## Description

The `Microsoft.Windows/EnvironmentVariableList` resource manages scalar and delimiter-separated
environment variables stored in the Windows registry. It can retrieve or test multiple variables,
set or remove them, and export variables from the current-user and all-users scopes. A string
`value` represents a scalar variable; an array `value` represents a path variable.

For path variables, the default delimiter is `;` and the default `setAction` is `clobber`.
`prepend` and `append` combine the requested entries with the existing value. Duplicate path entries
are removed without regard to case. Export represents values as scalar strings by default; specify
a filter with an array `value` to request path representation.

Operations behave as follows:

- **Get** returns the requested variables in input order. A variable that doesn't exist is
  returned with `_exist: false` and without a `value`. An entry with an array `value` returns the
  value split into path entries by the `delimiter`.
- **Set** creates, updates, or (when `_exist` is `false`) removes each variable. See
  [setAction](#setaction) for how path entries are combined.
- **Test** returns the actual state and `_inDesiredState`. A variable that doesn't exist is in the
  desired state when `_exist` is `false`. See [setAction](#setaction) for how path entries are
  compared.
- **Export** enumerates string and expandable-string variables in the `currentUser` scope followed
  by the `allUsers` scope. Variables of other registry types are skipped.

The resource rejects input where the same `scope` and `name` appear more than once, ignoring case
in the name, even when one entry is a scalar and another is a path.

The resource is installed with DSC on Windows systems. You can update it by updating DSC.

## Requirements

- The resource is only usable on Windows.
- Setting or removing an `allUsers` variable requires an elevated process.

## Capabilities

The resource has the following capabilities:

- `get` - You can use the resource to retrieve the actual state of one or more variables.
- `set` - You can use the resource to enforce the desired state for one or more variables.
- `test` - You can use the resource to test whether the variables are in the desired state.
- `export` - You can use the resource to retrieve the actual state of every variable, optionally
  filtered by scope, name, or value.

For more information about resource capabilities, see [DSC resource capabilities][01].

To export all variables in both scopes, run:

```powershell
dsc resource export -r Microsoft.Windows/EnvironmentVariableList
```

This is the only resource in the environment variable family that implements `export`. To filter
the output or export path variables, see [environmentVariables](#environmentvariables).

## Examples

1. [Configure, get, test, set, and export environment variables][02] - Demonstrates a configuration
   document, scalar and path variables, `setAction` behavior, export filters, and cleanup.

## Properties

The following list describes the properties for the resource.

- **Required properties:** <a id="required-properties"></a> The schema doesn't define any required
  top-level properties. For **Get**, **Test**, and **Set**, `environmentVariables` must contain at
  least one entry, and each entry must include `name`.

- **Key properties:** <a id="key-properties"></a> The schema doesn't mark any properties as keys.
  The resource identifies each variable by its `scope` and `name`.

- **Instance properties:** <a id="instance-properties"></a> The following properties are optional
  in the schema. They define the desired state for an instance of the resource.

  - [environmentVariables](#environmentvariables) - Variables to retrieve or manage.

- **Read-only properties:** <a id="read-only-properties"></a> The resource returns the following
  properties, but they aren't configurable. For more information about read-only properties, see
  the "Read-only resource properties" section in [DSC resource properties][03].

  - [_inDesiredState](#_indesiredstate) - Whether all variables match the desired state, returned
    by **Test**.

### environmentVariables

<details><summary>Expand for <code>environmentVariables</code> property metadata</summary>

```yaml
Type       : array
IsRequired : false
IsKey      : false
IsReadOnly : false
```

</details>

An array of scalar or path variable entries. Each entry requires `name`. **Get**, **Test**, and
**Set** require at least one entry; **Export** accepts an omitted or empty array to export all
variables. Export filters can specify `scope`, `name`, `value`, and `_exist`. A `name` filter
supports the `*` wildcard and is case-insensitive. Specified filter properties are combined with
AND; separate entries in the filter array are combined with OR.

An entry with a string `value` is treated as a scalar variable. An entry with an array `value` is
treated as a path variable. Path entries support `delimiter` and `setAction`.

For export filters, an entry is treated as a path filter when it specifies an array `value`,
`delimiter`, or `setAction`. Matching variables are then returned with a `value` array split by the
delimiter. Otherwise, matching variables are returned as scalars. When more than one filter matches
a variable, a path filter takes precedence. A scalar filter `value` must match the stored string
exactly, including case. A path filter `value` matches when the split entries are equal ignoring
case; an empty array matches any value. An `_exist: false` filter matches nothing, because export
returns only variables that exist.

#### scope

<details><summary>Expand for <code>environmentVariables[*].scope</code> property metadata</summary>

```yaml
Type        : string
IsRequired  : false
IsKey       : false
IsReadOnly  : false
DefaultValue: currentUser
ValidValues : [allUsers, currentUser]
```

</details>

The registry scope for the variable. Use `currentUser` for the current user's variables or
`allUsers` for machine-wide variables. Setting or removing an `allUsers` variable requires an
elevated process.

#### name

<details><summary>Expand for <code>environmentVariables[*].name</code> property metadata</summary>

```yaml
Type       : string
IsRequired : true
IsKey      : false
IsReadOnly : false
```

</details>

The environment variable name. It must not be empty. For export filters, `*` matches any sequence
of characters.

#### value

<details><summary>Expand for <code>environmentVariables[*].value</code> property metadata</summary>

```yaml
Type       : string | array
IsRequired : false
IsKey      : false
IsReadOnly : false
```

</details>

The scalar string or ordered array of path entries. For **Set** and **Test**, `value` is required
unless `_exist` is `false`. A path value cannot contain empty entries or the selected delimiter.
When used in an export filter, an array value requests path representation; an empty array matches
any path value.

#### delimiter

<details><summary>Expand for <code>environmentVariables[*].delimiter</code> property metadata</summary>

```yaml
Type         : string
IsRequired   : false
IsKey        : false
IsReadOnly   : false
IsWriteOnly  : true
DefaultValue : ;
```

</details>

The string that separates path entries in the registry value. It must not be empty, and no path
entry may contain it. The default is `;`. This property applies only to path entries. The resource
uses it to split and join the stored value but doesn't include it in output.

#### setAction

<details><summary>Expand for <code>environmentVariables[*].setAction</code> property metadata</summary>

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

How **Set** combines the requested path entries with the current value, and how **Test**
decides whether the current value is in the desired state:

- `clobber` replaces the current entries. **Test** reports the variable in the desired state only
  when the current entries equal the requested entries, so extra existing entries fail the test.
- `prepend` puts the requested entries before the existing entries. An existing entry that matches
  a requested entry is moved to the front. **Test** reports the variable in the desired state when
  the requested entries are already at the start.
- `append` puts the requested entries after the existing entries. An existing entry that matches a
  requested entry is moved to the end. **Test** reports the variable in the desired state when
  the requested entries are already at the end.

Entries are compared without regard to case, and only the first occurrence of an entry is kept.
For `prepend` and `append`, an entry that matches an existing one takes the casing of the
requested value. For example, `clobber` with `C:\One`, `c:\one`, and `C:\Two` stores
`C:\One;C:\Two`. This property applies only to path entries.

#### _exist

<details><summary>Expand for <code>environmentVariables[*]._exist</code> property metadata</summary>

```yaml
Type         : boolean
IsRequired   : false
IsKey        : false
IsReadOnly   : false
DefaultValue : true
```

</details>

Whether the variable should exist. Set this property to `false` to remove a variable. When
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

Returned by **Test** to indicate whether all requested variables are in the desired state.

## Instance validating schema

The following snippet contains the JSON Schema that validates an instance of the resource.

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "environmentVariables": {
      "type": "array",
      "items": {
        "anyOf": [
          { "$ref": "#/$defs/scalar" },
          { "$ref": "#/$defs/path" }
        ]
      }
    },
    "_inDesiredState": {
      "type": "boolean",
      "readOnly": true
    }
  },
  "$defs": {
    "commonProperties": {
      "scope": {
        "type": "string",
        "default": "currentUser",
        "enum": ["allUsers", "currentUser"]
      },
      "name": {
        "type": "string",
        "minLength": 1
      },
      "_exist": {
        "type": "boolean",
        "default": true
      }
    },
    "scalar": {
      "type": "object",
      "additionalProperties": false,
      "required": ["name"],
      "properties": {
        "scope": { "$ref": "#/$defs/commonProperties/scope" },
        "name": { "$ref": "#/$defs/commonProperties/name" },
        "value": { "type": "string" },
        "_exist": { "$ref": "#/$defs/commonProperties/_exist" }
      }
    },
    "path": {
      "type": "object",
      "additionalProperties": false,
      "required": ["name"],
      "properties": {
        "scope": { "$ref": "#/$defs/commonProperties/scope" },
        "name": { "$ref": "#/$defs/commonProperties/name" },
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
        "_exist": { "$ref": "#/$defs/commonProperties/_exist" }
      }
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

Indicates that the input is invalid. Common causes include:

- Malformed JSON, or properties that the schema doesn't define.
- An empty `environmentVariables` array for **Get**, **Test**, or **Set**.
- An empty variable name.
- A missing `value` for **Set** or **Test** when `_exist` isn't `false`.
- A duplicate `scope` and `name` combination.
- An empty `delimiter`, or a path entry that is empty or contains the `delimiter`.

The resource writes an error message to stderr.

### Exit code 3

Indicates an error while reading, writing, or removing a registry value, or another resource
operation error. This includes reading a variable stored with a registry type other than a string
or expandable string. The resource writes an error message to stderr.

### Exit code 4

Indicates that the process isn't elevated when setting or removing an `allUsers` variable. Run the
command in an elevated process.

## See also

- [DSC resource capabilities][01]

<!-- Link reference definitions -->
[01]: ../../../../../concepts/resources/capabilities.md
[02]: ./examples/manage-environment-variables.md
[03]: ../../../../../concepts/resources/properties.md#read-only-resource-properties

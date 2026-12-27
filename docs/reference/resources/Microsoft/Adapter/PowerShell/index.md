---
description: Microsoft.Adapter/PowerShell resource adapter reference documentation
ms.date:     03/23/2026
ms.topic:    reference
title:       Microsoft.Adapter/PowerShell
---

# Microsoft.Adapter/PowerShell

## Synopsis

Adapter for resources implemented as PowerShell DSC classes.

## Metadata

```yaml
Version:            0.1.0
Kind:               adapter
Tags:               [linux, windows, macos, pwsh, powershell]
Executable:         pwsh
MinimumDSCVersion:  3.2.0
```

## Adapted resource instance definition syntax

### Implicitly required adapter syntax

```yaml
- name: <instance name>
  type: <module name>/<resource name>
  properties: # adapted resource properties
    <property name>: <property value>
```

### Explicitly required adapter syntax

```yaml
- name: <instance name>
  type: <module name>/<resource name>
  properties: # adapted resource properties
    <property name>: <property value>
  directives:
    requireAdapter: Microsoft.Adapter/PowerShell
```

## Description

The `Microsoft.Adapter/PowerShell` adapter resource enables you to use PowerShell Desired State
Configuration (PSDSC) resources in DSC. The adapter discovers and invokes PSDSC resources
implemented as PowerShell classes compatible with PowerShell.

The adapter manages the PSDSC resources in PowerShell (`pwsh`), not Windows PowerShell (`powershell.exe`). To use
MOF-based PSDSC resources or PSDSC resources that require Windows PowerShell, use the
[Microsoft.Adapter/WindowsPowerShell][01] adapter.

This adapter doesn't use the **PSDesiredStateConfiguration** module. You don't need to install the
**PSDesiredStateConfiguration** module to use PSDSC resources in DSC through this adapter.

> [!NOTE]
> This adapter replaces the deprecated [Microsoft.DSC/PowerShell][02] adapter.
>
> In earlier versions of DSC, adapted resources were nested inside a parent adapter resource using
> the `properties.resources` array. Starting in DSC 3.2, each adapted resource is listed directly
> in the configuration document's `resources` array.
>
> You can use the [`requireAdapter` directive][03] to explicitly indicate that the instance should
> use this adapter. When you don't specify the `requireAdapter` directive, DSC invokes the adapted
> resource through the first adapter that indicates it can invoke the resource.

### PowerShell resource adapter cache

The process for discovering the PowerShell resources available to the adapter can be
time-consuming. To improve performance, the adapter caches PowerShell resources and modules during
discovery. If the cache doesn't exist during discovery, the adapter creates it.

The location of the cache depends on your operating system. The following table defines the path
for each platform.

| Platform |                      Path                |
| :------: | :----------------------------------------|
|  Linux   | `$HOME/.dsc/PSAdapterCache.json`         |
|  macOS   | `$HOME/.dsc/PSAdapterCache.json`         |
| Windows  | `%LOCALAPPDATA%\dsc\PSAdapterCache.json` |

The adapter versions the cache. The current version is `9`. If the version of the cache on a
machine differs from the current version, the adapter refreshes the cache.

The adapter checks whether the cache is stale on each run and refreshes it if:

- The `PSModulePath` environmental variable is updated.
- Any module is added or removed from the `PSModulePath`.
- Any related file in a cached PSDSC resource module has been updated since the cache was written.
  The adapter watches the `LastWriteTime` property of module files with the following extensions:
  `.ps1`, `.psd1`, and `.psm1`.

You can directly call the adapter script to clear the cache with the **Operation** parameter value
set to `ClearCache`:

```powershell
$adapterScript = dsc resource list Microsoft.Adapter/PowerShell |
    ConvertFrom-Json |
    Select-Object -ExpandProperty directory |
    Join-Path -ChildPath 'psDscAdapter\powershell.resource.ps1'

& $adapterScript -Operation ClearCache
```

## Requirements

- This adapter is available on Linux, macOS, and Windows systems.
- Using this adapter requires a supported version of PowerShell.

  DSC invokes the adapter as a
  PowerShell script. For more information about installing PowerShell, see
  [Install PowerShell on Windows, Linux, and macOS][04].
- This adapter only supports PSDSC resources implemented as PowerShell classes.

  To use PSDSC resources in DSC that aren't defined as PowerShell classes,
  use the [`Microsoft.Adapter/WindowsPowerShell`][01] adapter.

## Capabilities

The resource adapter has the following capabilities:

- `get` - Retrieve the actual state of an adapted DSC resource instance.
- `set` - Enforce the desired state for an adapted DSC resource instance.
- `test` - Determine whether an adapted DSC resource instance is in the desired state.
- `export` - Discover and enumerate adapted DSC resource instances available on the system.
- `list` - List available Windows PowerShell DSC resources that can be used as adapted DSC
  resources.

## Examples

- [Invoke a resource with the PowerShell adapter][05]
- [Configure a machine with the PowerShell adapter][06]

## Adapted resource instances

Define adapted resource instances directly in the configuration document's `resources` array.

To explicitly indicate that DSC should use this adapter for the resource instance, define the
`requireAdapter` directive as `Microsoft.Adapter/PowerShell`. When you don't specify the
`requireAdapter` directive, DSC invokes the adapted resource through the first adapter that
indicates it can invoke the resource.

Adapted resource instances are defined identically to non-adapted resource instances in a
configuration document with the following exceptions:

1. The fully qualified type name (`type` field) for the adapted instance is defined by the adapter.
   This adapter uses the following syntax for determining the fully qualified type name of a PSDSC
   resource:

   ```Syntax
   <module name>/<resource name>
   ```

   For example, if a PowerShell module named **TailspinToys** has a class-based PSDSC resource named
   `TSToy`, the fully qualified type name for that resource is `TailspinToys/TSToy`.

   For more information about type names in DSC, see
   [DSC Resource fully qualified type name schema reference][07].

1. Discovered resources include an embedded JSON schema describing their DSC properties. DSC uses
   this schema to validate property types, key and mandatory properties, and enumeration values
   before invoking the resource. To retrieve a resource's schema, replace the placeholders in:

   ```powershell
   dsc resource schema -r '<moduleName>/<resourceName>'
   ```

   Schemas use camelCase
   property names, preserving names that contain nonalphanumeric characters. Use the spelling
   shown in the schema, including for optional properties and key and mandatory properties listed
   in `required`. DSC rejects unknown names, noncanonical casing, and schema-invalid values before
   invoking the resource. The schema includes DSC's `_inDesiredState` test output property. DSC
   omits `_metadata` injection when the resource schema rejects it. Class properties marked
   `DscProperty(NotConfigurable)` are annotated `readOnly`.

   Enumeration values remain case insensitive unless `ValidateSet` specifies `IgnoreCase = $false`.
   Flags enums allow combined names such as `Read, Write` and are validated by PowerShell rather
   than constrained to individual members. Dynamic `ValidateSet` arguments that can't be resolved
   from the resource AST produce a warning and are also validated by PowerShell.
   Module-defined class properties use object schemas without nested member constraints. External
   enums and types without a known JSON representation are validated by the underlying PowerShell
   resource.
   The adapter doesn't implement a separate `validate` operation.

   Schemas also enforce discovered `ValidateSet` constraints, including constraints on array
   items. For known JSON types, properties accept explicit `null` only when they have an
   `[AllowNull()]` attribute or are both required and declared with a `Nullable[<PropertyType>]`
   type. Optional nullable value types can be omitted but don't accept explicit `null`. The adapter
   returns camelCase property names and omits unset optional null properties unless they explicitly
   allow null. Allowing a null array doesn't allow null array items unless the element type is
   nullable, as in `Nullable[int][]`. `ValidateSet` still applies after PowerShell's type conversion:
   null becomes an empty string, zero, or false for scalar string, numeric, or boolean properties,
   respectively, and is accepted only if that converted value belongs to the set. A constrained
   nullable value or array rejects null. Inferred enum members aren't a `ValidateSet` constraint.

   Schemas also express the storage bounds of integer types and the `ValidateRange`,
   `ValidateLength`, `ValidateCount`, and `ValidatePattern` attributes of class properties, in
   their short, namespace-qualified, and `Attribute`-suffixed forms. These keywords apply to
   desired state only. A schema keyword never rejects a value that PowerShell accepts. When JSON
   Schema can't express a constraint exactly, the schema is more lenient and PowerShell validates
   the value when DSC invokes the resource:

   - Integer properties get `minimum` and `maximum` for their type, such as `0` and `255` for
     `byte`, narrowed by `ValidateRange`. A `char` property accepts a string of one character.
   - `ValidateRange` on a `double` property maps to `minimum` and `maximum`. PowerShell rounds
     the value to an integer before it compares it with integer bounds, so `ValidateRange(1, 10)`
     maps to `0.5` and `10.5`. A `ValidateRangeKind` value maps to a bound at zero. Ranges on
     `single`, `decimal`, and string properties aren't mapped, because PowerShell converts the
     value before it validates it. For the same reason a range with `single` bounds isn't mapped,
     and a `double` bound of 2^53 or more isn't mapped for an integer property.
   - `ValidateLength` maps to `maxLength` and `minLength`. PowerShell counts UTF-16 code units and
     JSON Schema counts Unicode code points, so the minimum length isn't applied to a string that
     contains a character outside the Basic Multilingual Plane, such as an emoji.
   - `ValidateCount` maps to `minItems` and `maxItems` on an array property. `ValidateRange`,
     `ValidateLength`, and `ValidatePattern` on an array property apply to each item.
   - `ValidatePattern` maps to `pattern`. The adapter rewrites the .NET regular expression so that
     DSC, which matches ECMAScript patterns on code points, accepts the same strings: `\d`, `\w`,
     `\s`, and `.` become explicit Unicode classes, `$` also matches before a final newline, and
     the pattern ignores case unless the attribute sets `Options`. A string with a character
     outside the Basic Multilingual Plane passes the schema when the pattern has an element that
     could match half of a surrogate pair. The pattern isn't mapped when it uses a backreference,
     a lookbehind, a negative lookahead, `\b`, an inline option, an atomic group, character class
     subtraction, a Unicode block name, or repetition counts too large for the validator. A
     case-insensitive pattern isn't mapped either when it has a negated class or category with
     letters, marks, or characters outside ASCII, such as `[^a-z]` or `\P{L}`, because .NET and DSC
     exclude different case variants. It also isn't mapped when
     `Options` includes a value other than `IgnoreCase`, `CultureInvariant`, `ExplicitCapture`,
     `Compiled`, or `NonBacktracking`, or when a case-insensitive pattern is used in a Turkish or
     Azerbaijani culture.

   An attribute argument that isn't a constant, such as a method call, produces a warning and is
   validated by PowerShell. Members such as `[int]::MaxValue` are supported. Null follows the same
   rule as for `ValidateSet`: it's accepted only when the property allows null and zero or the
   empty string satisfies the attributes. An array property that allows null accepts it when
   `ValidateCount` with a minimum of zero is its only validation attribute. Schemas don't add a `format` for `guid`, `datetime`, or
   `uri` properties, because PowerShell accepts more input forms than those formats allow.
   An exported instance omits an optional numeric property that is still zero when its
   `ValidateRange` excludes zero, and an optional property that is still null when its validation
   attributes reject null. PowerShell validates every assignment, so the resource never set that
   property.

   SecureString input must be a string, not its serialized `Length` object. Credential and
   SecureString fields, including arrays, are marked `writeOnly`; schema-validation diagnostics
   omit sensitive values and retain safe instance/schema paths.
   Paths within redacted objects stop at the redacted field.
   Redaction follows bundled schema references and both uniform and positional array constraints.
   Array `contains` constraints also contribute sensitivity rules for every element.
   Percent-encoded reference fragments are masked conservatively rather than interpreted.
   Returned-state diagnostics retain sensitivity annotations from both input and output schemas;
   output validation still uses only the observed-state constraints.
   Required/additional-property errors retain safe field names unless their containing object
   has itself been redacted.
   References use the current embedded schema resource's scope rather than outer definitions.
   Diagnostics conservatively redact values whose schema references can't be resolved locally,
   including encoded pointers and anchors, rather than risk exposing sensitive values.
   This protection doesn't extend to earlier expression tracing of plaintext
   configuration literals or secure-parameter defaults. Avoid debug/trace logging of configurations
   containing plaintext secrets; expression-tracing redaction is tracked separately in
   [#1886](https://github.com/PowerShell/DSC/issues/1886).

   **Migration:** This is a breaking change from case-insensitive input names and PascalCase output.
   See [Migrating existing configurations](#migrating-existing-configurations) for worked examples.
   Deprecated full-configuration wrapper output is unchanged.

   Export filters can omit key and mandatory properties; the resource validates its own filters.
   Filter validation errors retain the target schema's sensitivity annotations without applying
   its desired-state constraints to the filter.
   Exported instances must still conform to the full resource schema. If resource metadata prevents
   schema generation, the adapter logs a warning naming the resource and exposes a permissive object
   schema so other resources remain discoverable. The fallback treats the whole instance as
   sensitive for validation diagnostics. Nonnumeric numeric value maps also produce a
   warning; numeric type validation remains in effect without the invalid enum constraint.
   Unevaluable `DscProperty` flags warn with the resource/property name and remain unset, without
   discarding other property metadata.

   Class-based schemas distinguish keys from other mandatory properties. The DSC-specific
   `x-dsc-getRequired` annotation lists the names required for a `get` filter. DSC uses that list
   instead of the full `required` list for single-resource adapted `get` input only, including when
   no input is supplied. Set/test input and export output still use the full desired-state schema.
   Schemas without `x-dsc-getRequired` retain parameterless get behavior and omit optional input
   arguments when no input was supplied.
   MOF metadata that doesn't distinguish
   keys from mandatory properties retains all mandatory names in the get-filter list.

   The `x-dsc-outputSchema` annotation describes observed state returned by get/test, including
   the get calls used by set. It requires keys and checks known JSON types, but allows null non-key
   values and doesn't apply input validation sets to observed defaults. A resource can therefore
   return a mandatory non-key value as null, or an optional integer at its default `0`, without
   invalidating a successful get. SecureString output is a serialized object rather than accepted
   string input. Export remains strict so exported instances can be used as desired-state input.
   For single-input adapted resources, engine-calculated `changedProperties` includes properties
   removed from observed state as well as added or changed properties. Ordinary resources and
   full-input adapters retain their existing comparison behavior.
   Engine-calculated test differences omit `writeOnly` fields because their input and output
   representations can differ.
   Authored schemas that reject additional properties must declare the adapter-owned boolean
   `_inDesiredState` field when validating test output.

   Generated observed-state schemas are self-contained and use explicit property schemas.
   Authored `x-dsc-outputSchema` subschemas inherit the resource schema's dialect and can reference
   shared definitions without applying desired-state constraints to observed state. If a fragment
   pointer matches both an output-local and parent definition, validation uses the output-local
   definition and diagnostics honor sensitivity from both. Validation
   diagnostics redact `writeOnly` values from every matching `patternProperties` schema and, for
   keys not covered by `properties` or `patternProperties`, the `additionalProperties` schema.

## Migrating existing configurations

This change affects resource instances invoked directly through `Microsoft.Adapter/PowerShell` or
`Microsoft.Adapter/WindowsPowerShell`, including direct `dsc resource` commands. It doesn't require
renaming properties inside the `resources` input of the deprecated `Microsoft.DSC/PowerShell` or
`Microsoft.Windows/WindowsPowerShell` full-configuration wrappers. Those wrappers retain their
existing input handling and output casing.

### Rename direct resource properties

For example, a Windows PowerShell Service instance that previously used PowerShell casing:

```yaml
resources:
  - name: Print spooler
    type: PSDesiredStateConfiguration/Service
    properties:
      Name: Spooler
      State: Running
```

must use the names in its generated schema:

```yaml
resources:
  - name: Print spooler
    type: PSDesiredStateConfiguration/Service
    properties:
      name: Spooler
      state: Running
```

Only resource property names change: the instance's `name` and `type` fields, resource type name, and
enumeration value `Running` aren't renamed. On Windows, inspect all names with:

```powershell
$schema = dsc resource schema -r PSDesiredStateConfiguration/Service | ConvertFrom-Json
$schema.properties.PSObject.Properties.Name
$schema.required
```

The same rule applies to CLI input: use `-i '{"name":"Spooler"}'`, not
`-i '{"Name":"Spooler"}'`. Required-property errors such as `"name" is a required property` can
mean that `Name` is present with the wrong casing, not that the intended value is absent.
An additional-properties error for `State` similarly means that `state` must be used. Unknown
names are rejected instead of bypassing their property constraints.

### Find casing changes across a document

Rather than correcting one reported error at a time, this PowerShell 7 example compares top-level
direct PowerShell resource instances in an existing JSON configuration against their generated
schemas. Run it where those resources are installed. It skips wrapper and non-PowerShell resource
schemas and reports names only, without modifying the file or printing property values:

```powershell
$document = Get-Content ./configuration.json -Raw | ConvertFrom-Json -AsHashtable
foreach ($instance in $document.resources) {
    if ($instance.type -in 'Microsoft.DSC/PowerShell', 'Microsoft.Windows/WindowsPowerShell') {
        continue
    }
    $schemaJson = dsc resource schema -r $instance.type
    if ($LASTEXITCODE -ne 0) { throw "Cannot retrieve schema for $($instance.type)" }
    $resourceSchema = $schemaJson | ConvertFrom-Json -AsHashtable
    if (-not $resourceSchema.ContainsKey('x-dsc-getRequired')) { continue }
    $names = @($resourceSchema.properties.Keys)
    foreach ($oldName in $instance.properties.Keys) {
        if ($names -ccontains $oldName) { continue }
        $matchesByCase = @($names | Where-Object { $_ -ieq $oldName })
        [pscustomobject]@{
            Resource = $instance.name
            OldName = $oldName
            SchemaName = if ($matchesByCase.Count) { $matchesByCase -join ', ' } else { '(unknown property)' }
        }
    }
}
```

Review unknown names separately; not every unknown name is a casing change. Repeat the check for
direct resource instances in included or nested configurations. Schemas describe types and
nullability too: omit unset optional properties instead of sending `null` unless the schema allows
it. Renaming alone doesn't correct invalid values.

### Update output consumers

Direct get/test output now uses `actualState.name`, not `actualState.Name`; set output uses the same
names in `beforeState` and `afterState`, and exported resource properties use those names too.
Empty and single-element arrays remain arrays, and enum array elements serialize as names.

PowerShell property access on the objects returned by `ConvertFrom-Json` is case insensitive, so
`$result.actualState.Name` continues to find `name`. Case-sensitive consumers must change: for
example, use `jq '.actualState.name'` instead of `jq '.actualState.Name'`. Scripts that enumerate
property names, compare raw JSON, or look up case-sensitive dictionary keys must also use the schema
spelling.

Unset optional null properties are omitted unless explicitly nullable. Consumers must handle a
missing property as well as an explicit null; don't assume that every optional schema property
appears in output. Observed state isn't necessarily valid desired-state input: supply mandatory
non-key values and convert serialized secret representations before reusing get/test output as input.
The deprecated full-configuration wrappers' output is unchanged.

## Exit codes

The resource uses the following exit codes to report success and errors:

- `0` - Success
- `1` - Error

### Exit code 0

Indicates the resource operation completed without errors.

### Exit code 1

Indicates the resource operation failed because the underlying DSC resource method didn't succeed.
When the adapter returns this exit code, it also emits an error message with details about the
failure.

## See also

- [Microsoft.Adapter/WindowsPowerShell][01]
- [Microsoft.DSC/PowerShell][02] (deprecated)

<!-- Link references -->
[01]: ../WindowsPowerShell/index.md
[02]: ../../DSC/PowerShell/index.md
[03]: ../../../../schemas/config/resource.md#requireadapter
[04]: /powershell/scripting/install/installing-powershell
[05]: examples/invoke-a-resource.md
[06]: examples/configure-a-machine.md
[07]: ../../../../schemas/definitions/resourceType.md

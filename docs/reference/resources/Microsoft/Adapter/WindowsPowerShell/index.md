---
description: Microsoft.Adapter/WindowsPowerShell resource adapter reference documentation
ms.date:     12/31/2026
ms.topic:    reference
title:       Microsoft.Adapter/WindowsPowerShell
---

# Microsoft.Adapter/WindowsPowerShell

## Synopsis

Adapter for resources implemented as binary, script, or PowerShell classes in Windows PowerShell.

## Metadata

```yaml
Version:            0.2.0
Kind:               adapter
Tags:               [windows, powershell]
Executable:         powershell
MinimumDSCVersion:  3.4.0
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
    requireAdapter: Microsoft.Adapter/WindowsPowerShell
```

## Description

DSC uses JSON-RPC for get, set, test, and export when resource reuse is enabled. It starts a
separate Windows PowerShell process for each operation when reuse is disabled or a request exceeds
the JSON-RPC size limit. Resource discovery continues to use a separate process.

The `Microsoft.Adapter/WindowsPowerShell` adapter resource enables you to use PowerShell Desired
State Configuration (PSDSC) resources in DSC. The adapter discovers and invokes PSDSC resources
compatible with Windows PowerShell and PSDSC version `1.1`.

The adapter manages the PSDSC resources in Windows PowerShell (powershell.exe), not PowerShell
(pwsh). To use class-based PSDSC resources in PowerShell, use the
[Microsoft.Adapter/PowerShell][01] adapter.

This adapter uses the **PSDesiredStateConfiguration** module v1.1. This module is built-in when
you install Windows and is located in
`%SystemRoot%\System32\WindowsPowerShell\v1.0\Modules`.

> [!NOTE]
> This adapter replaces the deprecated [Microsoft.Windows/WindowsPowerShell][02] adapter.
>
> In earlier versions of DSC, adapted resources were nested inside a parent adapter resource using
> the `properties.resources` array. Starting in DSC 3.2, each adapted resource is listed directly
> in the configuration document's `resources` array.
>
> You can use the [`requireAdapter` directive][03] to explicitly indicate that the instance should
> use this adapter. When you don't specify the `requireAdapter` directive, DSC invokes the adapted
> resource through the first adapter that indicates it can invoke the resource.

### Windows PowerShell resource adapter cache

The process for discovering the Windows PowerShell resources available to the adapter can be
time-consuming. To improve performance, the adapter caches Windows PowerShell resources and modules
during discovery. If the cache doesn't exist during discovery, the adapter creates it.

The following table defines the cache path for the Windows platform.

| Platform | Path                                            |
| :------: | :---------------------------------------------- |
| Windows  | `%LOCALAPPDATA%\dsc\WindowsPSAdapterCache.json` |

The adapter versions the cache. The current version is `7`. If the version of the cache on a
machine differs from the current version, the adapter refreshes the cache.

The adapter checks whether the cache is stale on each run and refreshes it if:

- The `PSModulePath` environmental variable is updated.
- Any module is added or removed from the `PSModulePath`.
- Any related file in a cached PSDSC resource module has been updated since the cache was written.
  The adapter watches the `LastWriteTime` property of module files with the following extensions:
  `.ps1`, `.psd1`, `.psm1`, and `.mof`.

You can directly call the adapter script to clear the cache with the **Operation** parameter value
set to `ClearCache`:

```powershell
$adapterScript = dsc resource list Microsoft.Adapter/WindowsPowerShell |
    ConvertFrom-Json |
    Select-Object -ExpandProperty directory |
    Join-Path -ChildPath 'psDscAdapter\powershell.resource.ps1'

& $adapterScript -Operation ClearCache
```

## Requirements

- This adapter is only available on Windows.
- The process security context must be elevated.

  For PSDSC 1.1, invoking DSC resources requires the process to run as Administrator. Attempting to
  invoke the resources in a non-elevated context fails.
- Windows PowerShell Desired State Configuration (PSDSC) depends on WinRM. If WinRM isn't setup on
  the machine, invoking PSDSC resources through the adapter will raise an error.

  You can use the [`Enable-PSRemoting` cmdlet][04] in an elevated Windows PowerShell session to
  enable WinRM.
- PowerShell modules exposing PSDSC resources for use with this adapter must be installed in one of
  the following locations:

  - `%PROGRAMFILES%\WindowsPowerShell\Modules`
  - `%SystemRoot%\System32\WindowsPowerShell\v1.0\Modules`

  PSDSC 1.1 only finds PSDSC resources when the module containing them is installed in the machine
  scope. Modules containing PSDSC resources in the user scope or another non-default location
  aren't recognized by PSDSC 1.1 and can't be invoked through this adapter.

## Capabilities

The resource adapter has the following capabilities:

- `get` - Retrieve the actual state of an adapted DSC resource instance.
- `set` - Enforce the desired state for an adapted DSC resource instance.
- `test` - Determine whether an adapted DSC resource instance is in the desired state.
- `delete` - Remove an adapted DSC resource instance.
- `export` - Discover and enumerate adapted DSC resource instances available on the system.
- `list` - List available Windows PowerShell DSC resources that can be used as adapted DSC
  resources.

> [!NOTE]
> The `delete` and `export` capabilities are only available for class-based PSDSC resources.
> Script-based and binary PSDSC resources don't support these operations.

### Delete operation

A class-based PSDSC resource supports the `delete` operation when it defines a static `Delete`
method that takes an instance of the class and returns nothing:

```powershell
static [void] Delete([TSToy] $instance)
{
    # Remove the instance. Throw an exception if that fails.
}
```

The adapter creates the instance from the input properties and passes it to the method. The
operation fails when the method throws an exception or when the class doesn't define a `Delete`
method with this signature.

To remove an instance with [dsc config set][07], the class must also have an `_exist` property.
When the desired state sets `_exist` to `false` and the class has no `SetHandlesExist` method, DSC
calls `Delete` instead of `Set`. DSC doesn't call `Delete` when `Get` returns `_exist` as `false`,
because the instance is already removed. In what-if mode, DSC uses the result of `Test` and doesn't
call `Delete`.

## Examples

- [Manage a Windows service with the WindowsPowerShell adapter][05]

## Adapted resource instances

Define adapted resource instances directly in the configuration document's `resources` array.

To explicitly indicate that DSC should use this adapter for the resource instance, define the
`requireAdapter` directive as `Microsoft.Adapter/WindowsPowerShell`. When you don't specify the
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

   For example, if a PowerShell module named **TailspinToys** has a script-based PSDSC resource named
   `TSToy`, the fully qualified type name for that resource is `TailspinToys/TSToy`.

   For more information about type names in DSC, see
   [DSC Resource fully qualified type name schema reference][06].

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
   Script-based and binary schemas/output omit LCM and provider bookkeeping such as `DependsOn`,
   `PsDscRunAsCredential`, `PSComputerName`, `ModuleName`, and `ModuleVersion`. Legitimate MOF
   read-only properties, such as Script's `Result`, are included with `readOnly` metadata.

   Enumeration values remain case insensitive unless `ValidateSet` specifies `IgnoreCase = $false`.
   Flags enum combinations are left to PowerShell validation. Unresolved dynamic `ValidateSet`
   arguments produce a warning instead of preventing discovery of other resources.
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
   SecureString input accepts strings rather than serialized `Length` objects. Credential and
   SecureString schemas, including arrays, mark sensitive values `writeOnly` so validation
   diagnostics can redact them while retaining safe instance/schema paths.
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
   Earlier expression tracing can still expose plaintext configuration
   literals or secure-parameter defaults. Avoid debug/trace logging of configurations containing
   plaintext secrets; this separate limitation is tracked in
   [#1886](https://github.com/PowerShell/DSC/issues/1886).

   **Migration:** This is a breaking change from case-insensitive input names and PascalCase output.
   Update configurations and output consumers to use the names and nullability reported by
   `dsc resource schema`. Deprecated full-configuration wrapper output is unchanged.

   **Export filtering is unsupported.** This adapter invokes parameterless `Export()` and doesn't
   forward a supplied filter. Don't use an export filter to limit discovery: all instances can be
   returned.
   Exported instances must still conform to the full resource schema. If resource metadata prevents
   schema generation, the adapter logs a warning naming the resource and exposes a permissive object
   schema so other resources remain discoverable. The fallback treats the whole instance as
   sensitive for validation diagnostics. Nonnumeric numeric value maps also produce a
   warning; numeric type validation remains in effect without the invalid enum constraint.
   Unevaluable `DscProperty` flags warn with the resource/property name and remain unset, without
   discarding other property metadata.

   Class-based schemas use the DSC-specific `x-dsc-getRequired` annotation to require only keys
   for single-resource adapted get filters, including when no input is supplied. Set/test/delete
   input and export output still use the full desired-state schema.
   Schemas without `x-dsc-getRequired` retain parameterless get behavior and omit optional input
   arguments when no input was supplied.
   Generated observed-state schemas are self-contained and use explicit property schemas.
   Authored `x-dsc-outputSchema` subschemas inherit the resource schema's dialect and can reference
   shared definitions without applying desired-state constraints to observed state. If a fragment
   pointer matches both an output-local and parent definition, validation uses the output-local
   definition and diagnostics honor sensitivity from both. Validation
   diagnostics redact `writeOnly` values from every matching `patternProperties` schema and, for
   keys not covered by `properties` or `patternProperties`, the `additionalProperties` schema.
   The `x-dsc-outputSchema` annotation
   must allow the adapter-owned boolean `_inDesiredState` field for test output, including in
   authored schemas that reject additional properties. The annotation
   describes observed get/test state: keys are required, known property types are checked, and
   non-key null values and defaults aren't rejected by desired-state constraints. If MOF output
   omits keys or returns null keys, observed state restores those keys from the original request,
   even when invocation prunes unsupported Get parameters. This doesn't
   apply to class resources or exports, which must supply their own keys. If MOF output
   metadata can't be read, the adapter warns and leaves unrecognized output properties unrestricted.
   It marks the entire input and observed state sensitive for validation and trace diagnostics
   because missing metadata can include secrets. Unknown input properties are still rejected;
   returned state itself is unchanged.
   MOF metadata that doesn't distinguish keys from mandatory properties retains all mandatory names
   in the get-filter list.
   For single-input adapted resources, engine-calculated `changedProperties` includes properties
   removed from observed state as well as added or changed properties. Ordinary resources and
   full-input adapters retain their existing comparison behavior.
   Engine-calculated test differences omit `writeOnly` fields because their input and output
   representations can differ.

## Migrating existing configurations

Direct adapted resource instances must use the generated schema's property spelling, such as
`name` and `state` for `PSDesiredStateConfiguration/Service` instead of `Name` and `State`. This
includes direct CLI input. Properties inside the deprecated `Microsoft.Windows/WindowsPowerShell`
full-configuration wrapper retain their existing handling and output casing.

See the PowerShell adapter's
[migration guide](../PowerShell/index.md#migrating-existing-configurations) for before/after YAML,
required/additional-property error explanations, a script that reports every top-level property
name needing migration, and guidance for PowerShell versus case-sensitive output consumers.

## Exit codes

The adapter resource returns the following exit codes from operations:

- [0](#exit-code-0) - Success
- [1](#exit-code-1) - Error

### Exit code 0

Indicates the resource operation completed without errors.

### Exit code 1

Indicates the resource operation failed because the underlying DSC resource method or
`Invoke-DscResource` call didn't succeed. When the adapter returns this exit code, it also emits
an error message with details about the failure.

## See also

- [Microsoft.Adapter/PowerShell][01]
- [Microsoft.Windows/WindowsPowerShell][02] (deprecated)

<!-- Link references -->
[01]: ../PowerShell/index.md
[02]: ../../Windows/WindowsPowerShell/index.md
[03]: ../../../../schemas/config/resource.md#requireadapter
[04]: https://learn.microsoft.com/powershell/module/microsoft.powershell.core/enable-psremoting?view=powershell-5.1&preserveView=true
[05]: examples/manage-a-windows-service.md
[06]: ../../../../schemas/definitions/resourceType.md
[07]: ../../../../cli/config/set.md

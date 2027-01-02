---
description: Microsoft.Adapter/GroupPolicyTemplate resource adapter reference documentation
ms.date:     12/20/2026
ms.topic:    reference
title:       Microsoft.Adapter/GroupPolicyTemplate
---

# Microsoft.Adapter/GroupPolicyTemplate

## Synopsis

Adapter that exposes Windows Group Policy ADMX templates as DSC resources.

## Metadata

```yaml
Version:    0.1.0
Kind:       adapter
Tags:       [Windows, GroupPolicy]
Executable: group_policy_template
```

## Adapted resource instance definition syntax

### Implicitly required adapter syntax

```yaml
- name: <instance name>
  type: GPO.<parent category>/<category>
  properties: # adapted resource properties
    scope: currentUser
    <policy name>: <policy state or policy settings>
```

### Explicitly required adapter syntax

```yaml
- name: <instance name>
  type: GPO.<parent category>/<category>
  properties: # adapted resource properties
    scope: currentUser
    <policy name>: <policy state or policy settings>
  directives:
    requireAdapter: Microsoft.Adapter/GroupPolicyTemplate
```

## Description

The `Microsoft.Adapter/GroupPolicyTemplate` adapter reads the Administrative Template (ADMX)
files installed on the machine and creates one DSC resource for each policy category. You can use
the resources to get and set Group Policy settings without the Group Policy editor. The adapter
reads and writes the policy values directly in the Windows registry.

The adapter discovers templates from the `%SystemRoot%\PolicyDefinitions` folder. It reads the
display names and descriptions from the ADML file for the current user locale. The templates that
are installed on the machine determine which resources the adapter lists. For example, the
`GPO.WindowsComponents/PowerShell` resource is only available when the
`PowerShellExecutionPolicy.admx` template is installed. If the adapter can't read a template, it
skips the template and writes a warning.

> [!NOTE]
> The adapter writes policy values to the registry. It doesn't use the Group Policy engine, so
> a domain Group Policy Object (GPO) can overwrite the values the next time policy refreshes.

### Resource type names

 The adapter creates a resource for each category with directly assigned policies. If the category
 has no declared parent, the adapter uses the category name for both segments:
 `GPO.<category>/<category>`.


```Syntax
GPO.<parent category>/<category>
```

The adapter replaces every character in the category names that isn't an ASCII letter, digit, or
underscore with an underscore (`_`). For example, the `PowerShell` category under the
`WindowsComponents` parent category is available as `GPO.WindowsComponents/PowerShell`, and the
`Arp` category under `ControlPanel` is `GPO.ControlPanel/Arp`.

To list the resources, use [dsc resource list][01] with the `--adapter` option:

```powershell
dsc resource list --adapter Microsoft.Adapter/GroupPolicyTemplate
```

### Resource properties

Each adapted resource has a `scope` property and one property for each policy in the category.

- The `scope` property selects the registry hive. The default value is `currentUser`.

  - `currentUser` reads and writes `HKEY_CURRENT_USER`.
  - `allUsers` reads and writes `HKEY_LOCAL_MACHINE`.

- The policy property names come from the ADMX policy names. The adapter removes the `Enable` and
  `Enabled` prefixes from the names. For example, the `EnableModuleLogging` policy is the
  `ModuleLogging` property.

- A policy that has no child settings is a string with one of the values `enabled`, `disabled`, or
  `notConfigured`:

  ```yaml
  NoAddPage: enabled
  ```

- A policy that has child settings is an object. The `state` property of the object is one of the
  values `Enabled`, `Disabled`, or `NotConfigured`. The other properties are the settings of the
  policy:

  ```yaml
  ModuleLogging:
    state: Enabled
    Listbox_ModuleNames:
      - Microsoft.PowerShell.*
  ```

  > [!NOTE]
  > The casing of the state values is different for the two forms. Policies without child settings
  > use lower camel case (`notConfigured`), and policies with child settings use Pascal case
  > (`NotConfigured`). The adapter rejects values with the wrong casing.

The adapter maps the ADMX setting types to JSON schema types as follows:

| ADMX element | Schema type                                       |
| :----------- | :------------------------------------------------ |
| `boolean`    | `boolean`                                         |
| `decimal`    | `integer`, with `minimum` and `maximum` if defined |
| `enum`       | One of the values the template defines            |
| `list`       | Array of unique strings                           |
| `multiText`  | Array of strings                                  |
| `text`       | `string`                                          |

The command below currently returns the generated schema under an `embedded` property rather than
at the JSON root. The inner object describes the policy properties, but DSC doesn't enforce its
constraints when validating resource instances. Use [dsc resource schema][02] to inspect the output:

```powershell
dsc resource schema -r 'GPO.WindowsComponents/PowerShell'
```

### Get

The **Get** operation reads the registry values for the policies.

- When you don't specify any policy property, **Get** returns every policy in the category for
  the selected `scope`. This includes `dsc resource get -r <type>` without input. For policies
  with child settings, the result includes the state and every child setting that has a value in
  the registry. List settings return all of the values stored in the list's registry key.
- When you specify policies, **Get** only returns those policies. For a policy with child
  settings, specify the child settings you want to read. When you don't specify any child
  setting, **Get** only returns the `state`.
- The state of a policy is `enabled` when the registry values match the values the template
  defines for the enabled state, `disabled` when they match the disabled state, and
  `notConfigured` otherwise.
- A policy that doesn't apply to the selected `scope` is returned as not configured. For example,
  a policy that only applies to computers is `notConfigured` in the `currentUser` scope.

### Set

The **Set** operation writes the policy values you specify and then returns the result of the same
policies, read back from the registry. Policies that you don't specify aren't changed.

- Setting a policy to enabled or disabled applies the corresponding registry value and any entries
   in the template's `enabledList` or `disabledList`. If the template defines a `valueName` but no
   explicit value for that state, the adapter writes DWORD `1` for enabled or `0` for disabled.
   If the state has neither a registry value nor a list of entries, **Set** fails. For policies
   with child settings, configure them without specifying `state` instead.
- Setting a policy to not configured removes the main policy registry value and the entries in
   `enabledList` and `disabledList`. It doesn't clear child settings.
- Setting a list setting adds the values you specify without removing existing entries.
- Setting a policy that doesn't apply to the selected `scope` fails with an invalid input error.

The adapted resources don't implement **Test**. DSC calculates the test result by comparing the
desired state with the result of **Get**.

### Export

The adapter doesn't define an **Export** operation. When you export an adapted resource, DSC uses
**Get** instead. The export returns the state of the policies in the resource for the selected
`scope`. You can pass an instance with the `--input` or `--file` option of [dsc resource
export][03] to limit the policies, or to select the `scope`.

```powershell
dsc resource export -r 'GPO.WindowsComponents/PowerShell'
```

## Requirements

- This adapter is only available on Windows. On other platforms the adapter writes an error and
  returns exit code `3`.
- The ADMX templates for the policies you manage must be installed in
  `%SystemRoot%\PolicyDefinitions`.
- **Set** requires an elevated process. The adapter manifest sets the `requireSecurityContext`
  property of the **Set** operation to `elevated`, even for the `currentUser` scope.
- **Get** and **List** don't require elevation.

## Capabilities

The resource adapter has the following capabilities:

- `list` - Discover the ADMX policy categories as DSC resources.
- `get` - Retrieve the actual state of an adapted resource instance.
- `set` - Enforce the desired state for an adapted resource instance.

The adapted resources have the `get` and `set` capabilities. DSC can also export them by using
the `get` operation.

## Examples

- [Get, set, and export Group Policy settings][04]

## Adapted resource instances

Define adapted resource instances directly in the configuration document's `resources` array.

To explicitly indicate that DSC should use this adapter for the resource instance, define the
`requireAdapter` directive as `Microsoft.Adapter/GroupPolicyTemplate`. When you don't specify the
`requireAdapter` directive, DSC invokes the adapted resource through the first adapter that
indicates it can invoke the resource.

The following configuration document reads the PowerShell policies for the current user:

:::code language="yaml" source="examples/gpo-powershell.config.dsc.yaml":::

## Tests

The Pester tests for the adapter are in
[group_policy_template.tests.ps1](../../../../../../adapters/group_policy_template/tests/group_policy_template.tests.ps1).
The tests cover:

- Listing resources for the installed ADMX templates, including the `requireAdapter` value and the
  template path of each resource.
- Getting every current user policy of `GPO.WindowsComponents/PowerShell` without input.
- Setting and getting a policy without child settings (`GPO.ControlPanel/Arp`, `NoAddPage`) in the
  `enabled`, `disabled`, and `notConfigured` states.
- Setting and getting a list setting (`ModuleLogging.Listbox_ModuleNames`).

The tests that change the registry need an elevated session. They restore the original registry
values afterwards. Without elevation, the tests only run the read-only cases. Run the tests from
the repository root in an elevated PowerShell session:

```powershell
Invoke-Pester ./adapters/group_policy_template/tests/group_policy_template.tests.ps1
```

## Exit codes

The adapter returns the following exit codes:

- [0](#exit-code-0) - Success
- [1](#exit-code-1) - Invalid arguments
- [2](#exit-code-2) - Invalid input
- [3](#exit-code-3) - ADMX, ADML, or registry operation failed

### Exit code 0

Indicates the operation completed without errors.

### Exit code 1

Indicates the adapter received invalid arguments, such as a missing operation, an unknown
operation, or a missing `--resource-type`, `--resource-path`, or (for **Set**) `--input` argument.

### Exit code 2

Indicates the input is invalid. Common causes include:

- Malformed JSON.
- A `scope` value other than `allUsers` or `currentUser`.
- A policy property that doesn't exist in the resource.
- A policy state with the wrong value or casing.
- A child setting that doesn't exist in the policy, or a value that doesn't match the ADMX
  definition of the setting.
- A policy that doesn't apply to the selected `scope`.
- An ADMX template that no longer defines the resource.

### Exit code 3

Indicates the adapter couldn't locate or read the policy definitions, couldn't access the registry,
or was run on a platform other than Windows. **Get** and **Set** can fail if the required template
can't be read or parsed, or if it has no ADML file for either the current user's locale or `en-US`.
**List** warns and skips individual templates it can't load.

## See also

- [Microsoft.Adapter/PowerShell][05]
- [Microsoft.Windows/Registry][06]

<!-- Link reference definitions -->
[01]: ../../../../cli/resource/list.md
[02]: ../../../../cli/resource/schema.md
[03]: ../../../../cli/resource/export.md
[04]: ./examples/get-set-and-export-group-policy.md
[05]: ../PowerShell/index.md
[06]: ../../Windows/Registry/index.md

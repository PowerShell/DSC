---
description: >
  Demonstrates how to list, get, set, and export Group Policy settings with the
  Microsoft.Adapter/GroupPolicyTemplate adapter.
ms.date: 12/20/2026
ms.topic: reference
title: Get, set, and export Group Policy settings
---

# Get, set, and export Group Policy settings

This example uses the `GPO.WindowsComponents/PowerShell` resource, which the adapter creates from
the `PowerShellExecutionPolicy.admx` template. The commands that read state work in a standard
session. Commands that change state (**Set**) require an elevated session. Run those commands in a
disposable Windows profile where Module Logging is not configured and the module list is empty.
The cleanup commands reset the example policy; they don't restore pre-existing settings.

## List the adapted resources

Use [dsc resource list][01] with the `--adapter` option to list the resources the adapter creates
from the installed ADMX templates:

```powershell
dsc resource list --adapter Microsoft.Adapter/GroupPolicyTemplate
```

To check that the PowerShell resource is available, specify its type name:

```powershell
dsc resource list 'GPO.WindowsComponents/PowerShell' --adapter Microsoft.Adapter/GroupPolicyTemplate
```

 If the command doesn't return a resource, check that `PowerShellExecutionPolicy.admx` is installed
 in `%SystemRoot%\PolicyDefinitions`. Also check the listing warnings: the adapter skips templates
 it can't read or parse, including those with no matching ADML file for the current locale or `en-US`.

To see the properties of the resource, retrieve its schema with [dsc resource schema][02]:

```powershell
dsc resource schema -r 'GPO.WindowsComponents/PowerShell'
```

## Get the current state

Use [dsc resource get][03] without input to read every policy in the category for the current
user:

```powershell
dsc resource get -r 'GPO.WindowsComponents/PowerShell'
```

The result always includes the `scope`. Policies without child settings are strings, and policies
with child settings are objects that have a `state` property:

```yaml
actualState:
  scope: currentUser
  ModuleLogging:
    state: NotConfigured
    Listbox_ModuleNames: []
  ScriptBlockLogging:
    state: NotConfigured
  Transcripting:
    state: NotConfigured
```

The policies in the result depend on the installed template.

### Get with a configuration document

The following configuration document reads the same resource:

:::code language="yaml" source="gpo-powershell.config.dsc.yaml":::

Save the file as `gpo-powershell.config.dsc.yaml`, and then use [dsc config get][04]:

```powershell
dsc config get --file ./gpo-powershell.config.dsc.yaml
```

```yaml
results:
- name: GPO PowerShell
  type: GPO.WindowsComponents/PowerShell
  result:
    actualState:
      scope: currentUser
      ModuleLogging:
        state: NotConfigured
        Listbox_ModuleNames: []
```

### Get a specific policy

To read one policy, specify it in the input. For a policy with child settings, specify the
settings you want to read. A list setting requires an array, so use an empty array to read all of
its values:

```powershell
$inputJson = @{
    scope         = 'currentUser'
    ModuleLogging = @{ Listbox_ModuleNames = @() }
} | ConvertTo-Json -Compress -Depth 5

dsc resource get -r 'GPO.WindowsComponents/PowerShell' --input $inputJson
```

To read the machine-wide values, set the `scope` to `allUsers`.

## Set the policy

 **Set** requires an elevated session. Use the same Windows account for the read and write steps:
 `currentUser` uses the registry hive of the account running DSC, not the account that opened the
 original session. Save the following configuration document as `gpo-powershell-set.config.dsc.yaml`:

:::code language="yaml" source="gpo-powershell-set.config.dsc.yaml":::

Use [dsc config set][05] to enable module logging for the current user:

```powershell
dsc config set --file ./gpo-powershell-set.config.dsc.yaml
```

The result reports the state of the policies you specified before and after the operation:

```yaml
results:
- name: GPO PowerShell module logging
  type: GPO.WindowsComponents/PowerShell
  result:
    beforeState:
      scope: currentUser
      ModuleLogging:
        state: NotConfigured
        Listbox_ModuleNames: []
    afterState:
      scope: currentUser
      ModuleLogging:
        state: Enabled
        Listbox_ModuleNames:
        - Microsoft.PowerShell.*
```

 Use [dsc config test][06] with the same file to check the state. The result reports
 `inDesiredState: true` if module logging is enabled and `Microsoft.PowerShell.*` is the only list
 entry. **Set** leaves existing entries in place, so the test reports `false` if the list still
 contains any other entries.


```powershell
dsc config test --file ./gpo-powershell-set.config.dsc.yaml
```

## Export the policies

The adapter doesn't define an **Export** operation, so DSC exports an adapted resource by running
**Get**. Use [dsc resource export][07] with the resource type to export every policy of the
resource:

```powershell
dsc resource export -r 'GPO.WindowsComponents/PowerShell'
```

The output is a configuration document that you can use as a starting point for managing the
policies:

```yaml
$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
resources:
- name: PowerShell-0
  type: GPO.WindowsComponents/PowerShell
  properties:
    scope: currentUser
    ModuleLogging:
      state: Enabled
      Listbox_ModuleNames:
      - Microsoft.PowerShell.*
```

To limit the output or to select the scope, pass a resource instance as the filter with the
`--file` option. The following file exports only the module logging policy for the current user:

:::code language="yaml" source="dsc.export.yaml":::

Save the file as `dsc.export.yaml`, and then run:

```powershell
dsc resource export -r 'GPO.WindowsComponents/PowerShell' --file ./dsc.export.yaml
```

## Clean up

Set the policy to `NotConfigured` to delete its registry values. The adapter doesn't remove
entries from list settings, so remove the module name from the list separately if you don't want
it to remain in the registry:

```powershell
$inputJson = @{
    scope         = 'currentUser'
    ModuleLogging = @{ state = 'NotConfigured' }
} | ConvertTo-Json -Compress -Depth 5

 $inputJson | dsc resource set -r 'GPO.WindowsComponents/PowerShell' --file -
 if ($LASTEXITCODE -ne 0) { throw 'Failed to reset the module logging policy.' }

Remove-ItemProperty `
    -Path 'HKCU:\Software\Policies\Microsoft\Windows\PowerShell\ModuleLogging\ModuleNames' `
    -Name ([WildcardPattern]::Escape('Microsoft.PowerShell.*')) -ErrorAction Ignore
```

## Policies without child settings

A policy without child settings uses the lower camel case states `enabled`, `disabled`, and
`notConfigured`. For example, the `NoAddPage` policy of `GPO.ControlPanel/Arp` hides the **Add
 New Programs** page. Before running **Set**, use `dsc resource get -r 'GPO.ControlPanel/Arp'`
 and continue only if it reports `NoAddPage: notConfigured`. Otherwise, the cleanup won't
 restore your original setting.

```powershell
$inputJson = @{ NoAddPage = 'enabled' } | ConvertTo-Json -Compress

dsc resource set -r 'GPO.ControlPanel/Arp' --input $inputJson
dsc resource get -r 'GPO.ControlPanel/Arp' --input $inputJson
```

```yaml
actualState:
  scope: currentUser
  NoAddPage: enabled
```

Restore the policy by setting `NoAddPage` to `notConfigured`.

<!-- Link reference definitions -->
[01]: ../../../../../cli/resource/list.md
[02]: ../../../../../cli/resource/schema.md
[03]: ../../../../../cli/resource/get.md
[04]: ../../../../../cli/config/get.md
[05]: ../../../../../cli/config/set.md
[06]: ../../../../../cli/config/test.md
[07]: ../../../../../cli/resource/export.md

---
description: >
  Demonstrates how to get, test, set, export, and remove delimiter-separated path environment
  variables with Microsoft.Windows/EnvironmentPathVariable.
ms.date: 12/20/2026
ms.topic: reference
title: Get, test, set, and export path environment variables
---

# Get, test, set, and export path environment variables

This example manages two current-user path variables, so it doesn't require an elevated session.
`DSCExamplePath` uses the default `;` delimiter, and `DSCExamplePathCustom` uses `::`. **Set**
writes both variables to the Windows registry; the cleanup configuration at the end removes them.

## Configuration document

The configuration defines the desired entries for both variables:

:::code language="yaml" source="environment-path-variable.config.dsc.yaml":::

Save the file as `environment-path-variable.config.dsc.yaml`.

## Get the current state

Use [dsc config get][01] to retrieve the state for the configuration:

```powershell
dsc config get --file ./environment-path-variable.config.dsc.yaml
```

A variable that doesn't exist is returned with `_exist: false` and no `value`. The write-only
`delimiter` and `setAction` properties are never returned:

```yaml
results:
- name: Ensure the example path variable
  type: Microsoft.Windows/EnvironmentPathVariable
  result:
    actualState:
      scope: currentUser
      name: DSCExamplePath
      _exist: false
- name: Ensure the example path variable using a custom delimiter
  type: Microsoft.Windows/EnvironmentPathVariable
  result:
    actualState:
      scope: currentUser
      name: DSCExamplePathCustom
      _exist: false
```

You can also retrieve a variable directly with [dsc resource get][02]. Pass the `delimiter` when
the stored value doesn't use `;`:

```powershell
$inputJson = @{ name = 'DSCExamplePathCustom'; delimiter = '::' } | ConvertTo-Json -Compress

dsc resource get --resource Microsoft.Windows/EnvironmentPathVariable --input $inputJson
```

The value is split into ordered entries:

```yaml
actualState:
  scope: currentUser
  name: DSCExamplePathCustom
  value:
  - one
  - two
  _exist: true
```

## Set the configuration

Use [dsc config set][03] to create or update the variables:

```powershell
dsc config set --file ./environment-path-variable.config.dsc.yaml
```

The result reports the state before and after the operation. For `DSCExamplePath`, `append` adds
the requested entries after any existing entries. The variable is stored as
`C:\DSCExample\Bin;C:\DSCExample\Tools`. `DSCExamplePathCustom` is stored as `one::two`.

```yaml
results:
- name: Ensure the example path variable
  type: Microsoft.Windows/EnvironmentPathVariable
  result:
    beforeState:
      scope: currentUser
      name: DSCExamplePath
      _exist: false
    afterState:
      scope: currentUser
      name: DSCExamplePath
      value:
      - C:\DSCExample\Bin
      - C:\DSCExample\Tools
      _exist: true
```

To add an entry to an existing variable without replacing it, use `setAction` with
[dsc resource set][04]:

```powershell
$inputJson = @{
    name      = 'DSCExamplePath'
    value     = @('C:\DSCExample\New')
    setAction = 'append'
} | ConvertTo-Json -Compress

dsc resource set --resource Microsoft.Windows/EnvironmentPathVariable --input $inputJson
```

```yaml
beforeState:
  scope: currentUser
  name: DSCExamplePath
  value:
  - C:\DSCExample\Bin
  - C:\DSCExample\Tools
  _exist: true
afterState:
  scope: currentUser
  name: DSCExamplePath
  value:
  - C:\DSCExample\Bin
  - C:\DSCExample\Tools
  - C:\DSCExample\New
  _exist: true
```

## Test the configuration

Use [dsc config test][05] to check whether the current state matches the configuration:

```powershell
dsc config test --file ./environment-path-variable.config.dsc.yaml
```

Test applies the same `setAction` logic as **Set**. With `append`, the variable is in the desired
state when the requested entries are already at the end of the list. With `clobber`, the current
entries must equal the requested entries, so extra existing entries fail the test. Entries are
compared without regard to case.

```yaml
results:
- name: Ensure the example path variable using a custom delimiter
  type: Microsoft.Windows/EnvironmentPathVariable
  result:
    desiredState:
      scope: currentUser
      name: DSCExamplePathCustom
      value:
      - one
      - two
      delimiter: '::'
      setAction: clobber
    actualState:
      scope: currentUser
      name: DSCExamplePathCustom
      value:
      - one
      - two
      _exist: true
    inDesiredState: true
    differingProperties: []
```

## Export the variables

The `Microsoft.Windows/EnvironmentPathVariable` resource doesn't implement **Export**, so
`dsc resource export -r Microsoft.Windows/EnvironmentPathVariable` isn't supported. To export
path variables, use [Microsoft.Windows/EnvironmentVariableList][06] with a filter. An array
`value` or a `delimiter` in a filter entry requests path representation. An empty array matches
any value.

:::code language="yaml" source="environment-path-variable-export.config.dsc.yaml":::

Save the file as `environment-path-variable-export.config.dsc.yaml`, then run [dsc config
export][07]:

```powershell
dsc config export --file ./environment-path-variable-export.config.dsc.yaml
```

The output is a configuration document that you can use as a starting point for managing the
exported variables. Export omits the write-only `delimiter` property. Before testing or applying
this document, add `delimiter: '::'` to the `DSCExamplePathCustom` entry; otherwise, applying it
uses `;` and changes the stored value from `one::two` to `one;two`:

```yaml
$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
resources:
- name: Microsoft.Windows/EnvironmentVariableList
  type: Microsoft.Windows/EnvironmentVariableList
  properties:
    environmentVariables:
    - scope: currentUser
      name: DSCExamplePath
      value:
      - C:\DSCExample\Bin
      - C:\DSCExample\Tools
      - C:\DSCExample\New
      _exist: true
    - scope: currentUser
      name: DSCExamplePathCustom
      value:
      - one
      - two
      _exist: true
    - scope: allUsers
      name: Path
      value:
      - C:\Windows\system32
      - C:\Windows
      _exist: true
```

## Remove the example variables

Set `_exist` to `false` to remove a variable. The cleanup configuration removes both example
variables:

:::code language="yaml" source="environment-path-variable-remove.config.dsc.yaml":::

```powershell
dsc config set --file ./environment-path-variable-remove.config.dsc.yaml
```

The `afterState` for each removed variable shows `_exist: false`.

<!-- Link reference definitions -->
[01]: ../../../../../cli/config/get.md
[02]: ../../../../../cli/resource/get.md
[03]: ../../../../../cli/config/set.md
[04]: ../../../../../cli/resource/set.md
[05]: ../../../../../cli/config/test.md
[06]: ../../EnvironmentVariableList/index.md
[07]: ../../../../../cli/config/export.md

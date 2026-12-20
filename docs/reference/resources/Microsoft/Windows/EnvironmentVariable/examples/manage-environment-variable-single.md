---
description: >
  Demonstrates how to get, test, set, and remove a single scalar environment variable with
  Microsoft.Windows/EnvironmentVariable.
ms.date: 12/20/2026
ms.topic: reference
title: Get, test, set, and remove a scalar environment variable
---

# Get, test, set, and remove a scalar environment variable

This example manages one current-user scalar variable, `DSCExampleSingle`, so it doesn't require
an elevated session. Unlike [Microsoft.Windows/EnvironmentVariableList][01], the resource takes
the variable properties directly, without an `environmentVariables` array. **Set** writes the
variable to the Windows registry; the cleanup configuration at the end removes it.

## Configuration document

:::code language="yaml" source="environment-variable-single.config.dsc.yaml":::

Save the file as `environment-variable-single.config.dsc.yaml`.

## Get the current state

```powershell
dsc config get --file ./environment-variable-single.config.dsc.yaml
```

A variable that doesn't exist is returned with `_exist: false` and no `value`:

```yaml
results:
- name: Ensure the example scalar variable
  type: Microsoft.Windows/EnvironmentVariable
  result:
    actualState:
      scope: currentUser
      name: DSCExampleSingle
      _exist: false
```

## Set the variable

```powershell
dsc config set --file ./environment-variable-single.config.dsc.yaml
```

The result reports the state before and after the operation. The `afterState` has no
`environmentVariables` envelope:

```yaml
results:
- name: Ensure the example scalar variable
  type: Microsoft.Windows/EnvironmentVariable
  result:
    beforeState:
      scope: currentUser
      name: DSCExampleSingle
      _exist: false
    afterState:
      scope: currentUser
      name: DSCExampleSingle
      value: single value
      _exist: true
```

You can also set the variable directly with `dsc resource set`:

```powershell
$inputJson = @{ name = 'DSCExampleSingle'; value = 'single value' } | ConvertTo-Json -Compress

dsc resource set --resource Microsoft.Windows/EnvironmentVariable --input $inputJson
```

## Test the variable

```powershell
dsc config test --file ./environment-variable-single.config.dsc.yaml
```

After **Set**, the test reports `inDesiredState: true`:

```yaml
results:
- name: Ensure the example scalar variable
  type: Microsoft.Windows/EnvironmentVariable
  result:
    desiredState:
      scope: currentUser
      name: DSCExampleSingle
      value: single value
    actualState:
      scope: currentUser
      name: DSCExampleSingle
      value: single value
      _exist: true
    inDesiredState: true
    differingProperties: []
```

## Remove the variable

Set `_exist` to `false` to remove the variable. `value` isn't required in this case.

:::code language="yaml" source="environment-variable-single-remove.config.dsc.yaml":::

```powershell
dsc config set --file ./environment-variable-single-remove.config.dsc.yaml
```

The `afterState` shows `_exist: false`, and the value is gone from `HKCU:\Environment`.

## Export

`Microsoft.Windows/EnvironmentVariable` doesn't implement **Export**, so
`dsc resource export -r Microsoft.Windows/EnvironmentVariable` isn't supported. To export
variables, use [Microsoft.Windows/EnvironmentVariableList][01]:

```powershell
dsc resource export -r Microsoft.Windows/EnvironmentVariableList
```

<!-- Link reference definitions -->
[01]: ../../EnvironmentVariableList/index.md

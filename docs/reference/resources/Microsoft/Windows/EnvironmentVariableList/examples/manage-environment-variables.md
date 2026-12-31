---
description: >
  Demonstrates how to define, retrieve, test, set, and export environment variables with
  Microsoft.Windows/EnvironmentVariableList.
ms.date: 12/19/2026
ms.topic: reference
title: Configure, get, test, set, and export environment variables
---

# Configure, get, test, set, and export environment variables

This example uses a current-user scalar variable so it doesn't require an elevated session. Choose
a unique variable name before running it. **Set** writes the variable to the Windows registry; the
cleanup command at the end removes it.

## Configuration document

The configuration defines the desired value of one variable:

:::code language="yaml" source="environment-variable.config.dsc.yaml":::

Save the file as `environment-variable.config.dsc.yaml`.

## Get the current state

Use [dsc config get][01] to retrieve the state for the configuration:

```powershell
dsc config get --file ./environment-variable.config.dsc.yaml
```

The result includes the current value, or `_exist: false` if the variable hasn't been created:

```yaml
results:
- name: Ensure the example greeting variable
  type: Microsoft.Windows/EnvironmentVariableList
  result:
    actualState:
      environmentVariables:
      - scope: currentUser
        name: DSCExampleGreeting
        _exist: false
```

You can also retrieve a variable directly with [dsc resource get][02]:

```powershell
$inputJson = @{
    environmentVariables = @(
        @{ scope = 'currentUser'; name = 'DSCExampleGreeting' }
    )
} | ConvertTo-Json -Compress -Depth 5

dsc resource get --resource Microsoft.Windows/EnvironmentVariableList --input $inputJson
```

The resource operation returns the requested variable under `actualState`:

```yaml
actualState:
  environmentVariables:
  - scope: currentUser
    name: DSCExampleGreeting
    value: Hello from DSC
    _exist: true
```

## Test the configuration

Use [dsc config test][03] to check whether the current state matches the configuration:

```powershell
dsc config test --file ./environment-variable.config.dsc.yaml
```

When the value is missing or different, the test result reports `inDesiredState: false`. After
setting the configuration, it reports `inDesiredState: true`:

```yaml
results:
- name: Ensure the example greeting variable
  type: Microsoft.Windows/EnvironmentVariableList
  result:
    desiredState:
      environmentVariables:
      - name: DSCExampleGreeting
        scope: currentUser
        value: Hello from DSC
    actualState:
      environmentVariables:
      - scope: currentUser
        name: DSCExampleGreeting
        value: Hello from DSC
        _exist: true
    inDesiredState: true
```

## Set the configuration

Use [dsc config set][04] to create or update the variable:

```powershell
dsc config set --file ./environment-variable.config.dsc.yaml
```

The result reports the state before and after the operation:

```yaml
results:
- name: Ensure the example greeting variable
  type: Microsoft.Windows/EnvironmentVariableList
  result:
    beforeState:
      environmentVariables:
      - name: DSCExampleGreeting
        scope: currentUser
        _exist: false
    afterState:
      environmentVariables:
      - scope: currentUser
        name: DSCExampleGreeting
        value: Hello from DSC
        _exist: true
```

## Export the variable

Export without a filter returns all exportable variables in both scopes. Use [dsc resource
export][05] with the resource type:

```powershell
dsc resource export -r Microsoft.Windows/EnvironmentVariableList
```

To limit output to the example variable, pass a filter:

```powershell
$filter = @{
    environmentVariables = @(
        @{ scope = 'currentUser'; name = 'DSCExampleGreeting' }
    )
} | ConvertTo-Json -Compress -Depth 5

dsc resource export --resource Microsoft.Windows/EnvironmentVariableList --input $filter
```

The export result is a configuration document that can be used as a starting point for managing the
exported variable:

```yaml
$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
resources:
- name: Microsoft.Windows/EnvironmentVariableList
  type: Microsoft.Windows/EnvironmentVariableList
  properties:
    environmentVariables:
    - scope: currentUser
      name: DSCExampleGreeting
      value: Hello from DSC
      _exist: true
```

## Work with path variables

An entry with an array `value` is a path variable. The `setAction` property controls how **Set**
combines the entries with the current value, and **Test** uses the same logic. The default is
`clobber`.

The following commands create `DSCExampleTools`, then append and prepend entries. Matching
entries are compared without regard to case and moved to the requested end of the list:

```powershell
function Invoke-PathSet($values, $action) {
    $json = @{
        environmentVariables = @(
            @{ name = 'DSCExampleTools'; value = $values; setAction = $action }
        )
    } | ConvertTo-Json -Compress -Depth 5

    dsc resource set --resource Microsoft.Windows/EnvironmentVariableList --input $json
}

Invoke-PathSet @('C:\Tools\bin', 'C:\Tools\scripts') 'clobber'
Invoke-PathSet @('c:\tools\bin', 'C:\Tools\new') 'append'
Invoke-PathSet @('c:\tools\scripts') 'prepend'
```

After the `append` command, the stored value is `C:\Tools\scripts;c:\tools\bin;C:\Tools\new`. The
`bin` entry moved to the end and took the requested casing. After the `prepend` command, the stored
value is `c:\tools\scripts;c:\tools\bin;C:\Tools\new`, and the `prepend` result looks like this:

```yaml
afterState:
  environmentVariables:
  - scope: currentUser
    name: DSCExampleTools
    value:
    - c:\tools\scripts
    - c:\tools\bin
    - C:\Tools\new
    _exist: true
```

To check a path with [dsc resource test][06], use the same `setAction`. With `prepend`, the
variable is in the desired state when the requested entries are already first; with `clobber`,
extra entries make the test fail:

```powershell
$json = @{
    environmentVariables = @(
        @{ name = 'DSCExampleTools'; value = @('c:\tools\scripts'); setAction = 'prepend' }
    )
} | ConvertTo-Json -Compress -Depth 5

dsc resource test --resource Microsoft.Windows/EnvironmentVariableList --input $json
```

```yaml
desiredState:
  environmentVariables:
  - name: DSCExampleTools
    value:
    - c:\tools\scripts
    setAction: prepend
actualState:
  environmentVariables:
  - scope: currentUser
    name: DSCExampleTools
    value:
    - c:\tools\scripts
    - c:\tools\bin
    - C:\Tools\new
    _exist: true
inDesiredState: true
differingProperties: []
```

**Get** returns the variable as a path when the request has an array `value`, even an empty one:

```powershell
$json = @{
    environmentVariables = @(
        @{ name = 'DSCExampleTools'; value = @() }
        @{ name = 'DSCExampleMissing' }
    )
} | ConvertTo-Json -Compress -Depth 5

dsc resource get --resource Microsoft.Windows/EnvironmentVariableList --input $json
```

The results follow the input order. A variable that doesn't exist returns `_exist: false` and no
`value`:

```yaml
actualState:
  environmentVariables:
  - scope: currentUser
    name: DSCExampleTools
    value:
    - c:\tools\scripts
    - c:\tools\bin
    - C:\Tools\new
    _exist: true
  - scope: currentUser
    name: DSCExampleMissing
    _exist: false
```

## Export with filters

Each filter property in an entry must match (AND), and a variable is exported when it matches any
entry (OR). The `name` filter is case-insensitive and supports `*`. The following command exports
every current-user variable whose name starts with `dscexample`, as scalars:

```powershell
$filter = @{
    environmentVariables = @(
        @{ name = 'dscexample*' }
    )
} | ConvertTo-Json -Compress -Depth 5

dsc resource export --resource Microsoft.Windows/EnvironmentVariableList --input $filter
```

```yaml
$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
resources:
- name: Microsoft.Windows/EnvironmentVariableList
  type: Microsoft.Windows/EnvironmentVariableList
  properties:
    environmentVariables:
    - scope: currentUser
      name: DSCExampleGreeting
      value: Hello from DSC
      _exist: true
    - scope: currentUser
      name: DSCExampleTools
      value: c:\tools\scripts;c:\tools\bin;C:\Tools\new
      _exist: true
```

To export a variable as a path, include an array `value` or a `delimiter` in the filter. An empty
array matches any value:

```powershell
$filter = @{
    environmentVariables = @(
        @{ name = 'DSCExampleTools'; value = @(); delimiter = ';' }
    )
} | ConvertTo-Json -Compress -Depth 5

dsc resource export --resource Microsoft.Windows/EnvironmentVariableList --input $filter
```

```yaml
$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
resources:
- name: Microsoft.Windows/EnvironmentVariableList
  type: Microsoft.Windows/EnvironmentVariableList
  properties:
    environmentVariables:
    - scope: currentUser
      name: DSCExampleTools
      value:
      - c:\tools\scripts
      - c:\tools\bin
      - C:\Tools\new
      _exist: true
```

## Set multiple variables and handle errors

You can set or remove several variables in one request. Each `scope` and `name` combination can
appear only once. Setting or removing an `allUsers` variable from a process that isn't elevated
fails with exit code 4 and an elevation error, without changing the system. A path entry that
contains the delimiter, an empty `environmentVariables` array, and a missing `value` fail with
exit code 2.

## Remove the example variables

To clean up the variables created by this example, set `_exist` to `false`:

```powershell
$cleanup = @{
    environmentVariables = @(
        @{ scope = 'currentUser'; name = 'DSCExampleGreeting'; _exist = $false }
        @{ scope = 'currentUser'; name = 'DSCExampleTools'; _exist = $false }
    )
} | ConvertTo-Json -Compress -Depth 5

dsc resource set --resource Microsoft.Windows/EnvironmentVariableList --input $cleanup
```

The `afterState` for each removed variable shows `_exist: false`.

<!-- Link reference definitions -->
[01]: ../../../../../cli/config/get.md
[02]: ../../../../../cli/resource/get.md
[03]: ../../../../../cli/config/test.md
[04]: ../../../../../cli/config/set.md
[05]: ../../../../../cli/resource/export.md
[06]: ../../../../../cli/resource/test.md

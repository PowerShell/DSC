# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

Describe 'Include tests' {
    BeforeAll {
        $includePath = New-Item -ItemType Directory -Path (Join-Path $TestDrive 'include')
        Copy-Item (Join-Path $PSScriptRoot '../../examples/osinfo_parameters.dsc.yaml') -Destination $includePath
        $osinfoConfigPath = Get-Item (Join-Path $includePath 'osinfo_parameters.dsc.yaml')
        Copy-Item (Join-Path $PSScriptRoot '../../examples/osinfo.parameters.yaml') -Destination $includePath
        $osinfoParametersConfigPath = Get-Item (Join-Path $includePath 'osinfo.parameters.yaml')

        $logPath = Join-Path $TestDrive 'stderr.log'
    }

    It 'Include invalid config file' {
        $invalidConfig = @"
            `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            properties:
            - name: osinfo
              type: Microsoft.DSC/Include
              properties:
                configurationFile: include/non-existing.dsc.yaml
"@

        $invalidConfigPath = Join-Path $TestDrive 'invalid_config.dsc.yaml'
        $invalidConfig | Set-Content -Path $invalidConfigPath

        $config = @"
            `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            resources:
            - name: osinfo
              type: Microsoft.DSC/Include
              properties:
                configurationFile: $invalidConfigPath
"@
        $configPath = Join-Path $TestDrive 'config.dsc.yaml'
        $config | Set-Content -Path $configPath
        dsc config get -f $configPath 2>$null
        $LASTEXITCODE | Should -Be 2
    }

    It 'Include config file with default parameters' {
        $config = @"
            `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            resources:
            - name: osinfo
              type: Microsoft.DSC/Include
              properties:
                configurationFile: include/osinfo_parameters.dsc.yaml
"@
        $configPath = Join-Path $TestDrive 'config.dsc.yaml'
        $config | Set-Content -Path $configPath
        $out = dsc config get -f $configPath | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        if ($IsWindows) {
            $expectedOS = 'Windows'
        } elseif ($IsLinux) {
            $expectedOS = 'Linux'
        } else {
            $expectedOS = 'macOS'
        }
        $out.results[0].result[0].result.actualState.family | Should -Be $expectedOS
    }

    It 'Include config YAML content with default parameters' {
        # since this is YAML, we need to ensure correct indentation
        $includeContent = (Get-Content $osinfoConfigPath -Raw).Replace("`n", "`n" + (' ' * 20))

        $config = @"
            `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            resources:
            - name: osinfo
              type: Microsoft.DSC/Include
              properties:
                configurationContent: |
                    $includeContent
"@

        $configPath = Join-Path $TestDrive 'config.dsc.yaml'
        $config | Set-Content -Path $configPath
        $out = dsc config get -f $configPath | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        if ($IsWindows) {
            $expectedOS = 'Windows'
        } elseif ($IsLinux) {
            $expectedOS = 'Linux'
        } else {
            $expectedOS = 'macOS'
        }
        $out.results[0].result[0].result.actualState.family | Should -Be $expectedOS
    }

    It 'Include config JSON content with default parameters' {
        $osinfoJsonPath = Join-Path $PSScriptRoot '../../examples/osinfo_parameters.dsc.json'

        # for JSON, we can just have it as a single line
        $includeContent = (Get-Content $osinfoJsonPath -Raw).Replace("`n", "").Replace('"', '\"')

        $config = @"
            `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            resources:
            - name: osinfo
              type: Microsoft.DSC/Include
              properties:
                configurationContent: "$includeContent"
"@

        $configPath = Join-Path $TestDrive 'config.dsc.yaml'
        $config | Set-Content -Path $configPath
        $out = dsc config get -f $configPath | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        if ($IsWindows) {
            $expectedOS = 'Windows'
        } elseif ($IsLinux) {
            $expectedOS = 'Linux'
        } else {
            $expectedOS = 'macOS'
        }
        $out.results[0].result[0].result.actualState.family | Should -Be $expectedOS
    }

    It 'Include config with parameters file' {
        $config = @"
            `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            resources:
            - name: osinfo
              type: Microsoft.DSC/Include
              properties:
                configurationFile: include/osinfo_parameters.dsc.yaml
                parametersFile: include/osinfo.parameters.yaml
"@
        $configPath = Join-Path $TestDrive 'config.dsc.yaml'
        $config | Set-Content -Path $configPath
        $out = dsc config get -f $configPath | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        if ($IsWindows) {
            $expectedOS = 'Windows'
        } elseif ($IsLinux) {
            $expectedOS = 'Linux'
        } else {
            $expectedOS = 'macOS'
        }
        $out.results[0].result[0].result.actualState.family | Should -Be $expectedOS
    }

    It 'Include config with parameters content' {
        $parametersContentFile = Join-Path $PSScriptRoot '../../examples/osinfo.parameters.json'
        $parametersContent = (Get-Content $parametersContentFile -Raw).Replace("`n", "").Replace('"', '\"')

        $config = @"
            `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            resources:
            - name: osinfo
              type: Microsoft.DSC/Include
              properties:
                configurationFile: include/osinfo_parameters.dsc.yaml
                parametersContent: "$parametersContent"
"@
        $configPath = Join-Path $TestDrive 'config.dsc.yaml'
        $config | Set-Content -Path $configPath
        $out = dsc config get -f $configPath | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        if ($IsWindows) {
            $expectedOS = 'Windows'
        } elseif ($IsLinux) {
            $expectedOS = 'Linux'
        } else {
            $expectedOS = 'macOS'
        }
        $out.results[0].result[0].result.actualState.family | Should -Be $expectedOS
    }

    It 'Include config file with inline parameters from the parent configuration' {
        $config = @'
            $schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            parameters:
              family:
                type: string
                defaultValue: macOS
            resources:
            - name: osinfo
              type: Microsoft.DSC/Include
              properties:
                configurationFile: include/osinfo_parameters.dsc.yaml
                parameters:
                  osFamily: "[parameters('family')]"
'@
        $configPath = Join-Path $TestDrive 'config.dsc.yaml'
        $config | Set-Content -Path $configPath
        $out = dsc config test -f $configPath | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $out.results[0].result[0].result.desiredState.family | Should -BeExactly 'macOS'
        $out.hadErrors | Should -BeFalse
    }

    It 'Include inline configuration with <inputKind> parameters' -TestCases @(
        @{ inputKind = 'default' }
        @{ inputKind = 'inline' }
    ) {
        param($inputKind)

        $include = @{
            configuration = @{
                '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
                parameters = @{
                    message = @{ type = 'string'; defaultValue = 'default message' }
                }
                resources = @(
                    @{
                        name = 'echo'
                        type = 'Microsoft.DSC.Debug/Echo'
                        properties = @{ output = "[[parameters('message')]" }
                    }
                )
            }
        }
        $expected = 'default message'
        if ($inputKind -eq 'inline') {
            $include.parameters = @{ message = 'inline message' }
            $expected = 'inline message'
        }
        $config = @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
            resources = @(
                @{ name = 'include'; type = 'Microsoft.DSC/Include'; properties = $include }
            )
        } | ConvertTo-Json -Depth 20

        $out = dsc config get -i $config | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $out.results[0].result[0].result.actualState.output | Should -BeExactly $expected
        $out.hadErrors | Should -BeFalse
    }

    It 'Include preserves inline object parameters containing a value property' {
        $config = @'
            $schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            resources:
            - name: include
              type: Microsoft.DSC/Include
              properties:
                configuration:
                  $schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
                  parameters:
                    settings:
                      type: object
                  resources:
                  - name: echo
                    type: Microsoft.DSC.Debug/Echo
                    properties:
                      output: "[[parameters('settings')]"
                parameters:
                  settings:
                    value: 42
                    unit: seconds
'@

        $out = dsc config get -i $config | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $out.hadErrors | Should -BeFalse
        $actual = $out.results[0].result[0].result.actualState.output
        $actual.value | Should -Be 42
        $actual.unit | Should -BeExactly 'seconds'
        @($actual.psobject.Properties).Count | Should -Be 2
    }

    It 'Invalid file path: <test>' -TestCases @(
        @{ test = 'non-existing configuration'; config = 'include/non-existing.dsc.yaml'; parameters = $null }
        @{ test = 'non-existing parameters'; config = 'include/osinfo_parameters.dsc.yaml'; parameters = 'include/non-existing.parameters.yaml' }
        @{ test = 'configuration referencing parent directory'; config = '../include/osinfo_parameters.dsc.yaml'; parameters = $null }
        @{ test = 'parameters referencing parent directory'; config = 'include/osinfo_parameters.dsc.yaml'; parameters = '../include/non-existing.parameters.yaml' }
    ) {
        param($config, $parameters)

        $configYaml = @"
            `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            resources:
            - name: osinfo
              type: Microsoft.DSC/Include
              properties:
                configurationFile: $config
                parametersFile: $parameters
"@

        $configPath = Join-Path $TestDrive 'config.dsc.yaml'
        $configYaml | Set-Content -Path $configPath
        $out = dsc config get -f $configPath 2> $logPath
        $LASTEXITCODE | Should -Be 2
        $log = Get-Content -Path $logPath -Raw
        $log | Should -BeLike "*ERROR*"
    }

    It 'Valid absolute file path: <test>' -TestCases @(
        @{ test = 'configuration'; config = 'include/osinfo_parameters.dsc.yaml'; parameters = $null }
        @{ test = 'parameters'; config = 'include/osinfo_parameters.dsc.yaml'; parameters = 'include/osinfo.parameters.yaml' }
    ) {
        param($test, $config, $parameters)

        if ($test -eq 'configuration') {
            $config = Join-Path $TestDrive $config
        } elseif ($test -eq 'parameters') {
            $parameters = Join-Path $TestDrive $parameters
        } else {
            throw "Invalid test case: $test"
        }

        $configYaml = @"
            `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            resources:
            - name: osinfo
              type: Microsoft.DSC/Include
              properties:
                configurationFile: $config
                parametersFile: $parameters
"@

        $configPath = Join-Path $TestDrive 'config.dsc.yaml'
        $configYaml | Set-Content -Path $configPath
        $out = dsc config get -f $configPath | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        if ($IsWindows) {
            $expectedOS = 'Windows'
        } elseif ($IsLinux) {
            $expectedOS = 'Linux'
        } else {
            $expectedOS = 'macOS'
        }
        $out.results[0].result[0].result.actualState.family | Should -Be $expectedOS
    }

    It 'Multiple includes' {
        $echoConfig = @'
$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
resources:
- name: one
  type: Microsoft.DSC.Debug/Echo
  properties:
    output: one
'@

        $echoConfigPath = Join-Path $TestDrive 'echo.dsc.yaml'
        $echoConfig | Set-Content -Path $echoConfigPath -Encoding utf8
        # need to escape backslashes for YAML
        $echoConfigPathParent = (Split-Path $echoConfigPath -Parent).Replace('\', '\\')
        $echoConfigPathLeaf = (Split-Path $echoConfigPath -Leaf).Replace('\', '\\')
        $directorySeparator = [System.IO.Path]::DirectorySeparatorChar.ToString().Replace('\', '\\')

        $nestedIncludeConfig = @"
`$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
resources:
- name: nested
  type: Microsoft.DSC/Include
  properties:
    configurationFile: "[concat('$echoConfigPathParent', '$directorySeparator', '$echoConfigPathLeaf')]"
"@

        $nestedIncludeConfigPath = Join-Path $TestDrive 'nested_include.dsc.yaml'
        $nestedIncludeConfig | Set-Content -Path $nestedIncludeConfigPath -Encoding utf8

        $includeConfig = @"
`$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
resources:
- name: include
  type: Microsoft.DSC/Include
  properties:
    configurationFile: $echoConfigPath
- name: include nested
  type: Microsoft.DSC/Include
  properties:
    configurationFile: $nestedIncludeConfigPath
"@

        $out = $includeConfig | dsc config get -f - | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $out.results[0].result[0].result.actualState.output | Should -Be 'one'
        $out.results[1].result[0].name | Should -Be 'nested'
        $out.results[1].result[0].type | Should -Be 'Microsoft.DSC/Include'
        $out.results[1].result[0].result.actualState.name | Should -Be 'one'
        $out.results[1].result[0].result.actualState.type | Should -Be 'Microsoft.DSC.Debug/Echo'
        $out.results[1].result[0].result.actualState.result.actualState.output | Should -Be 'one'
    }

    It 'Set with include works' {
        $echoConfig = @'
$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
resources:
- name: one
  type: Microsoft.DSC.Debug/Echo
  properties:
    output: Hello World
'@

        $echoConfigPath = Join-Path $TestDrive 'echo.dsc.yaml'
        $echoConfig | Set-Content -Path $echoConfigPath -Encoding utf8
        # need to escape backslashes for YAML
        $echoConfigPathParent = (Split-Path $echoConfigPath -Parent).Replace('\', '\\')
        $echoConfigPathLeaf = (Split-Path $echoConfigPath -Leaf).Replace('\', '\\')
        $directorySeparator = [System.IO.Path]::DirectorySeparatorChar.ToString().Replace('\', '\\')

        $includeConfig = @"
`$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
resources:
- name: nested
  type: Microsoft.DSC/Include
  properties:
    configurationFile: "[concat('$echoConfigPathParent', '$directorySeparator', '$echoConfigPathLeaf')]"
"@

        $out = dsc config set -i $includeConfig | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $out.results[0].result.beforeState[0].name | Should -Be 'one'
        $out.results[0].result.beforeState[0].type | Should -Be 'Microsoft.DSC.Debug/Echo'
        $out.results[0].result.afterState[0].result.afterState.output | Should -Be 'Hello World'
        $out.hadErrors | Should -Be $false
    }

    It 'Test with include works' {
        $includeYaml = Join-Path $PSScriptRoot ../../../dsc/examples/include.dsc.yaml
        $out = dsc config test -f $includeYaml | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $out.results[0].type | Should -BeExactly 'Microsoft.DSC/Include'
        $out.results[0].result[0].name | Should -BeExactly 'os'
        $out.results[0].result[0].type | Should -BeExactly 'Microsoft/OSInfo'
        $out.results[0].result[0].result.desiredState.family | Should -BeExactly 'macOS'

        $family = if ($isWindows) {
            'Windows'
        } elseif ($IsLinux) {
            'Linux'
        } elseif ($IsMacOS) {
            'macOS'
        } else {
            'Unknown'
        }

        $out.results[0].result[0].result.actualState.family | Should -BeExactly $family
        ($expectedState, $expectedDiff) = if ($IsMacOS) {
            $true, 0
        } else {
            $false, 1
        }

        $out.results[0].result[0].result.inDesiredState | Should -Be $expectedState
        $out.results[0].result[0].result.differingProperties.Count | Should -Be $expectedDiff
    }

    It 'stateChanged function reports <expected> for <testName> with <operation>' -TestCases @(
        $unchanged = @{ name = 'child'; type = 'Microsoft.DSC.Debug/Echo'; properties = @{ output = 'same' } }
        # Test/Set doesn't support what-if, and Test/WhatIfArgKind only reports a change in what-if
        foreach ($case in @(
            @{ operation = 'set'; changed = @{ name = 'child'; type = 'Test/Set'; properties = @{ value = 'new' } } }
            @{ operation = 'set --what-if'; changed = @{ name = 'child'; type = 'Test/WhatIfArgKind'; properties = @{ executionType = 'Actual' } } }
        )) {
            @{ operation = $case.operation; testName = 'a changed included resource'; child = $case.changed; depth = 1; expected = $true }
            @{ operation = $case.operation; testName = 'an unchanged included resource'; child = $unchanged; depth = 1; expected = $false }
            @{ operation = $case.operation; testName = 'a changed resource in a nested include'; child = $case.changed; depth = 2; expected = $true }
        }
    ) {
        param($operation, $child, $depth, $expected)

        $resources = @($child)
        foreach ($level in 1..$depth) {
            $content = @{
                '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
                resources = $resources
            } | ConvertTo-Json -Depth 20 -Compress
            $resources = @(
                @{ name = 'include'; type = 'Microsoft.DSC/Include'; properties = @{ configurationContent = $content } }
            )
        }
        $config = @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
            resources = $resources + @(
                @{
                    name = 'dependent'
                    type = 'Microsoft.DSC.Debug/Echo'
                    condition = "[stateChanged(resourceId('Microsoft.DSC/Include', 'include'))]"
                    properties = @{ output = 'ran' }
                    dependsOn = @("[resourceId('Microsoft.DSC/Include', 'include')]")
                }
            )
        } | ConvertTo-Json -Depth 20 -Compress

        [string[]]$arguments = $operation -split ' '
        $out = dsc config @arguments -i $config 2> $TestDrive/error.log | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.log -Raw)
        $out.results[0].executionInformation.stateChanged | Should -Be $expected
        $out.results[0].result.changedProperties | Should -BeNullOrEmpty
        $out.results.name | Should -Be $(if ($expected) { @('include', 'dependent') } else { @('include') })
    }

    It 'set reports the restart that an included resource requires' {
        $content = @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
            resources = @(
                @{ name = 'restart'; type = 'Test/RestartRequired'; properties = @{ _restartRequired = @(@{ system = 'included' }) } }
            )
        } | ConvertTo-Json -Depth 20 -Compress
        $config = @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
            resources = @(
                @{ name = 'include'; type = 'Microsoft.DSC/Include'; properties = @{ configurationContent = $content } }
                @{
                    name = 'dependent'
                    type = 'Microsoft.DSC.Debug/Echo'
                    condition = "[restartRequired('system')]"
                    properties = @{ output = 'ran' }
                    dependsOn = @("[resourceId('Microsoft.DSC/Include', 'include')]")
                }
            )
        } | ConvertTo-Json -Depth 20 -Compress

        $out = dsc config set -i $config 2> $TestDrive/error.log | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.log -Raw)
        $out.results[0].executionInformation.restartRequired.system | Should -Be @('included')
        $out.executionInformation.restartRequired.system | Should -Be @('included')
        $out.results.name | Should -Be @('include', 'dependent')
    }
}

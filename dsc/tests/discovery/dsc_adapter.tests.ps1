# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

Describe 'Tests for adapter support' {
    Context 'Adapter support single resource' {
        BeforeAll {
            $OldPSModulePath = $env:PSModulePath
            $env:PSModulePath += [System.IO.Path]::PathSeparator + (Resolve-Path "$PSScriptRoot/../../../adapters/powershell/Tests")
        }

        AfterAll {
            $env:PSModulePath = $OldPSModulePath
        }


        It 'Direct resource invocation for: <operation>' -TestCases @(
            @{ operation = 'get' },
            @{ operation = 'set' },
            @{ operation = 'test' },
            @{ operation = 'export' }
        ){
            param($operation)

            $out = dsc resource $operation -r Adapted/One -i '{"one":"1"}' 2>$TestDrive/error.log | ConvertFrom-Json -Depth 10
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.log | Out-String)
            switch ($operation) {
                'get' {
                    $out.actualState.one | Should -BeExactly 'value1'
                }
                'set' {
                    $out.afterState.one | Should -BeExactly 'value1'
                }
                'test' {
                    $out.actualState.one | Should -BeExactly 'value1'
                    $out.inDesiredState | Should -BeFalse
                    $out.differingProperties | Should -Be @('one')
                }
                'export' {
                    $out.resources.count | Should -Be 2
                    $out.resources[0].type | Should -BeExactly 'Adapted/One'
                    $out.resources[0].name | Should -BeExactly 'first'
                    $out.resources[0].properties.one | Should -BeExactly 'first1'
                    $out.resources[1].type | Should -BeExactly 'Adapted/One'
                    $out.resources[1].name | Should -BeExactly 'second'
                    $out.resources[1].properties.one | Should -BeExactly 'second1'
                }
            }
        }

        It 'Config resource invocation for: <operation>' -TestCases @(
            @{ operation = 'get' },
            @{ operation = 'set' },
            @{ operation = 'test' },
            @{ operation = 'export' }
        ){
            param($operation)

        $config_yaml = @"
            `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            resources:
            - name: Test
              type: Adapted/Two
              properties:
                two: '2'
"@
            $out = dsc config $operation -i $config_yaml 2>$TestDrive/error.log | ConvertFrom-Json -Depth 10
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.log | Out-String)
            switch ($operation) {
                'get' {
                    $out.results.Count | Should -Be 1
                    $out.results[0].Name | Should -Be 'Test'
                    $out.results[0].type | Should -BeExactly 'Adapted/Two'
                    $out.results[0].result.actualState.two | Should -BeExactly 'value2' -Because ($out | ConvertTo-Json -Depth 10 | Out-String)
                }
                'set' {
                    $out.results.Count | Should -Be 1
                    $out.results[0].Name | Should -Be 'Test'
                    $out.results[0].type | Should -BeExactly 'Adapted/Two'
                    $out.results[0].result.afterState.two | Should -BeExactly 'value2' -Because ($out | ConvertTo-Json -Depth 10 | Out-String)
                }
                'test' {
                    $out.results.Count | Should -Be 1
                    $out.results[0].Name | Should -Be 'Test'
                    $out.results[0].type | Should -BeExactly 'Adapted/Two'
                    $out.results[0].result.actualState.two | Should -BeExactly 'value2' -Because ($out | ConvertTo-Json -Depth 10 | Out-String)
                    $out.results[0].result.inDesiredState | Should -BeFalse
                    $out.results[0].result.differingProperties | Should -Be @('two') -Because ($out | ConvertTo-Json -Depth 10 | Out-String)
                }
                'export' {
                    $out.resources.Count | Should -Be 2
                    $out.resources[0].Name | Should -Be 'first'
                    $out.resources[0].type | Should -BeExactly 'Adapted/Two'
                    $out.resources[0].properties.two | Should -BeExactly 'first2'
                    $out.resources[1].Name | Should -Be 'second'
                    $out.resources[1].type | Should -BeExactly 'Adapted/Two'
                    $out.resources[1].properties.two | Should -BeExactly 'second2'
                }
            }
        }

        It 'Specifying adapted resource version succeeds for <operation>' -TestCases @(
            @{ operation = 'get' },
            @{ operation = 'set' },
            @{ operation = 'test' },
            @{ operation = 'export' }
        ){
            param($operation)

            $config_yaml = @"
                `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
                resources:
                - name: Test
                  type: Adapted/One
                  requireVersion: =1.0.0
                  properties:
                    one: '1'
"@
            $out = dsc config $operation -i $config_yaml 2>$TestDrive/error.log | ConvertFrom-Json -Depth 10
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.log | Out-String)
            switch ($operation) {
                'get' {
                    $out.results[0].result.actualState.one | Should -BeExactly 'value1'
                }
                'set' {
                    $out.results[0].result.afterState.one | Should -BeExactly 'value1'
                }
                'test' {
                    $out.results[0].result.actualState.one | Should -BeExactly 'value1'
                    $out.results[0].result.inDesiredState | Should -BeFalse
                    $out.results[0].result.differingProperties | Should -Be @('one')
                }
                'export' {
                    $out.resources[0].properties.one | Should -BeExactly 'first1'
                    $out.resources[1].properties.one | Should -BeExactly 'second1'
                }
            }
        }

        It 'Specifying invalid adapted resource version fails for <operation>' -TestCases @(
            @{ operation = 'get' },
            @{ operation = 'set' },
            @{ operation = 'test' },
            @{ operation = 'export' }
        ){
            param($operation)

            $config_yaml = @"
                `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
                resources:
                - name: Test
                  type: Adapted/One
                  requireVersion: =2.0.0
                  properties:
                    one: '1'
"@
            $out = dsc config $operation -i $config_yaml 2>$TestDrive/error.log
            $LASTEXITCODE | Should -Be 2 -Because (Get-Content $TestDrive/error.log | Out-String)
            $errorContent = Get-Content $TestDrive/error.log -Raw
            $errorContent | Should -Match "Resource not found: Adapted/One =2.0.0" -Because $errorContent
            $out | Should -BeNullOrEmpty -Because $errorContent
        }

        It 'Specifying invalid adapter via metadata fails' {
            $config_yaml = @"
                `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
                resources:
                - name: Test
                  type: Test/Invalid
                  properties:
                    output: '1'
                  directives:
                    requireAdapter: InvalidAdapter/Invalid
"@
            $out = dsc config get -i $config_yaml 2>$TestDrive/error.log
            $LASTEXITCODE | Should -Be 2 -Because (Get-Content $TestDrive/error.log | Out-String)
            $errorContent = Get-Content $TestDrive/error.log -Raw
            $errorContent | Should -Match "Adapter not found: InvalidAdapter/Invalid" -Because $errorContent
            $out | Should -BeNullOrEmpty -Because $errorContent
        }

        It 'Specifying two adapters for same resource works' {
            $config_yaml = @'
                $schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
                resources:
                - name: Test
                  type: TestClassResource/TestClassResource
                  properties:
                    Name: 'Hello'
                  directives:
                    requireAdapter: Microsoft.DSC/PowerShell
                - name: Test2
                  type: TestClassResource/TestClassResource
                  properties:
                    name: 'Bye'
                  directives:
                    requireAdapter: Microsoft.Adapter/PowerShell
'@
            $out = dsc -l trace config get -i $config_yaml 2>$TestDrive/error.log | ConvertFrom-Json -Depth 10
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.log | Out-String)
            $out.results.Count | Should -Be 2
            $out.results[0].type | Should -BeExactly 'TestClassResource/TestClassResource'
            $out.results[0].Name | Should -Be 'Test'
            $out.results[0].result.actualState.Name | Should -BeExactly 'Hello'
            $out.results[1].type | Should -BeExactly 'TestClassResource/TestClassResource'
            $out.results[1].Name | Should -Be 'Test2'
            $out.results[1].result.actualState.Name | Should -BeExactly 'Bye'
            $out.results[1].result.actualState.PSObject.Properties.Name -ccontains 'name' | Should -BeTrue
            "$TestDrive/error.log" | Should -FileContentMatch "Invoking get for 'Microsoft.DSC/PowerShell'" -Because (Get-Content $TestDrive/error.log | Out-String)
            "$TestDrive/error.log" | Should -FileContentMatch "Invoking get for 'Microsoft.Adapter/PowerShell'" -Because (Get-Content $TestDrive/error.log | Out-String)
        }
    }

    Context 'Full adapter pretests' {
        BeforeAll {
            $previousResourcePath = $env:DSC_RESOURCE_PATH
            $previousRestrictedPath = $env:DSC_RESTRICTED_PATH
            $env:DSC_RESOURCE_PATH = $null
            $dscHome = Split-Path (Get-Command dsc -ErrorAction Stop).Source -Parent
            $pwshHome = Split-Path (Get-Command pwsh -ErrorAction Stop).Source -Parent
            $env:DSC_RESTRICTED_PATH = @($TestDrive, $dscHome, $pwshHome) -join [System.IO.Path]::PathSeparator
            $scriptPath = Join-Path $TestDrive 'pretest-adapter.ps1'
            @'
param([string]$Operation, [string]$TestState)
$ErrorActionPreference = 'Stop'
if ($Operation -eq 'fail-get') {
    throw 'adapter get failed'
}
$configuration = $input | Out-String | ConvertFrom-Json
$resource = $configuration.resources[0]
if ($resource.properties.logPath) {
    Add-Content -LiteralPath $resource.properties.logPath -Value $Operation
}
$properties = @{ value = 'current'; id = 'generated' }
if ($Operation -eq 'set') {
    if ($resource.properties.value -eq 'current') {
        throw 'compliant adapter set should be skipped'
    }
    $properties.value = $resource.properties.value
}
if ($Operation -in 'get', 'set' -and $TestState -and $resource.properties.value -notlike 'copied-*') {
    $properties.value = $TestState
} elseif ($Operation -eq 'get' -and $TestState) {
    $properties.value = $resource.properties.value
}
$state = @{ result = @(@{ name = $resource.name; type = $resource.type; properties = $properties }) }
if ($Operation -eq 'test') {
    $state._inDesiredState = $resource.properties.value -eq 'current'
    if ($TestState -eq 'compliance-only') {
        $state.result[0].properties = @{ InDesiredState = $state._inDesiredState }
    }
}
$state | ConvertTo-Json -Depth 10 -Compress
'@ | Set-Content -LiteralPath $scriptPath
            @{
                '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json'
                type = 'Test/PretestAdapter'
                version = '1.0.0'
                kind = 'adapter'
                adapter = @{ inputKind = 'full' }
                get = @{ executable = 'pwsh'; args = @('-NoProfile', '-File', $scriptPath, 'get'); input = 'stdin' }
                test = @{ executable = 'pwsh'; args = @('-NoProfile', '-File', $scriptPath, 'test', 'full'); input = 'stdin'; return = 'state' }
                set = @{ executable = 'pwsh'; args = @('-NoProfile', '-File', $scriptPath, 'set'); input = 'stdin'; return = 'state' }
                schema = @{ embedded = @{ type = 'object' } }
            } | ConvertTo-Json -Depth 10 |
                Set-Content -LiteralPath (Join-Path $TestDrive 'pretest-adapter.dsc.resource.json')
            @{
                '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/resource/adapted/manifest.json'
                type = 'Test/PretestAdapted'
                version = '1.0.0'
                kind = 'resource'
                requireAdapter = 'Test/PretestAdapter'
                capabilities = @('get', 'set', 'test')
                content = @{}
                schema = @{
                    type = 'object'
                    properties = @{ value = @{ type = 'string' }; id = @{ type = 'string'; readOnly = $true }; logPath = @{ type = 'string' } }
                }
            } | ConvertTo-Json -Depth 10 |
                Set-Content -LiteralPath (Join-Path $TestDrive 'pretest-adapted.dsc.adaptedresource.json')
        }

        AfterAll {
            $env:DSC_RESOURCE_PATH = $previousResourcePath
            $env:DSC_RESTRICTED_PATH = $previousRestrictedPath
        }

        It 'preserves observed properties for a <State> set with <TestState> test results' -ForEach @(
            @{ State = 'compliant'; Value = 'current'; Changed = $false; TestState = 'full' }
            @{ State = 'noncompliant'; Value = 'updated'; Changed = $true; TestState = 'full' }
            @{ State = 'compliant'; Value = 'current'; Changed = $false; TestState = 'compliance-only' }
            @{ State = 'noncompliant'; Value = 'updated'; Changed = $true; TestState = 'compliance-only' }
        ) {
            $manifestPath = Join-Path $TestDrive 'pretest-adapter.dsc.resource.json'
            $manifest = Get-Content -LiteralPath $manifestPath -Raw | ConvertFrom-Json -AsHashtable
            $manifest.get.args[-1] = 'get'
            $manifest.test.args[-1] = $TestState
            $manifest | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $manifestPath
            $configuration = @{
                '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
                resources = @(@{ name = 'adapted'; type = 'Test/PretestAdapted'; properties = @{ value = $Value } })
                outputs = @{ changed = @{ type = 'bool'; value = "[stateChanged(resourceId('Test/PretestAdapted', 'adapted'))]" } }
            }
            $errorPath = Join-Path $TestDrive 'pretest-adapter.log'
            $out = dsc config set -i ($configuration | ConvertTo-Json -Depth 10) 2> $errorPath | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorPath -Raw)
            $out.hadErrors | Should -BeFalse
            $out.outputs.changed | Should -Be $Changed
            $result = $out.results[0].result
            $result.beforeState.value | Should -BeExactly 'current'
            $result.beforeState.id | Should -BeExactly 'generated'
            $result.afterState.value | Should -BeExactly $Value
            $result.afterState.id | Should -BeExactly 'generated'
            if ($Changed) {
                $result.changedProperties | Should -Be @('value')
            } else {
                $result.changedProperties | Should -BeNullOrEmpty
            }
        }

        It 'preserves observed properties and normalizes beforeState for compliant what-if with <TestState> test results' -ForEach @(
            @{ TestState = 'full' }
            @{ TestState = 'compliance-only' }
        ) {
            $manifestPath = Join-Path $TestDrive 'pretest-adapter.dsc.resource.json'
            $manifest = Get-Content -LiteralPath $manifestPath -Raw | ConvertFrom-Json -AsHashtable
            $manifest.get.args[-1] = 'get'
            $manifest.test.args[-1] = $TestState
            $manifest | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $manifestPath

            $adaptedLog = Join-Path $TestDrive "pretest-adapter-whatif-adapted-$TestState.log"
            $adaptedConfig = @{
                '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
                resources = @(@{ name = 'adapted'; type = 'Test/PretestAdapted'; properties = @{ value = 'current'; logPath = $adaptedLog } })
            }
            $errorPath = Join-Path $TestDrive "pretest-adapter-whatif-adapted-$TestState-err.log"
            $out = dsc config set --what-if -i ($adaptedConfig | ConvertTo-Json -Depth 10) 2> $errorPath | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorPath -Raw)
            $out.hadErrors | Should -BeFalse
            @(Get-Content -LiteralPath $adaptedLog) | Should -Be @('test', 'get')
            $result = $out.results[0].result
            $result.beforeState.value | Should -BeExactly 'current'
            $result.beforeState.id | Should -BeExactly 'generated'
            $result.beforeState.PSObject.Properties.Name | Should -Not -Contain '_inDesiredState'
            $result.afterState.value | Should -BeExactly 'current'
            $result.afterState.id | Should -BeExactly 'generated'
            $result.afterState.PSObject.Properties.Name | Should -Not -Contain '_inDesiredState'
            $result.changedProperties | Should -BeNullOrEmpty

            $directLog = Join-Path $TestDrive "pretest-adapter-whatif-direct-$TestState.log"
            $directConfig = @{
                '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
                resources = @(
                    @{
                        name       = 'fullAdapter'
                        type       = 'Test/PretestAdapter'
                        properties = @{
                            resources = @(@{ name = 'adapted'; type = 'Test/PretestAdapted'; properties = @{ value = 'current'; logPath = $directLog } })
                        }
                    }
                )
            }
            $directErrorPath = Join-Path $TestDrive "pretest-adapter-whatif-direct-$TestState-err.log"
            $directOut = dsc config set --what-if -i ($directConfig | ConvertTo-Json -Depth 10) 2> $directErrorPath | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $directErrorPath -Raw)
            $directOut.hadErrors | Should -BeFalse
            @(Get-Content -LiteralPath $directLog) | Should -Be @('test', 'get')
            $directResult = $directOut.results[0].result
            $directResult.beforeState.PSObject.Properties.Name | Should -Contain 'resources'
            $directResult.beforeState.PSObject.Properties.Name | Should -Not -Contain 'result'
            $directResult.beforeState.PSObject.Properties.Name | Should -Not -Contain '_inDesiredState'
            $directResult.beforeState.resources[0].properties.value | Should -BeExactly 'current'
            $directResult.beforeState.resources[0].properties.id | Should -BeExactly 'generated'
            $directResult.afterState.PSObject.Properties.Name | Should -Not -Contain '_inDesiredState'
            $directResult.afterState.result[0].properties.value | Should -BeExactly 'current'
            $directResult.afterState.result[0].properties.id | Should -BeExactly 'generated'
            $directResult.changedProperties | Should -BeNullOrEmpty
        }

        It 'protects references to full-adapter <Operation> results derived from sensitive arguments' -ForEach @(
            @{ Operation = 'get'; State = 'actualState' }
            @{ Operation = 'set'; State = 'afterState' }
        ) {
            $manifestPath = Join-Path $TestDrive 'pretest-adapter.dsc.resource.json'
            $originalManifest = Get-Content -LiteralPath $manifestPath -Raw
            $manifest = $originalManifest | ConvertFrom-Json -AsHashtable
            $canary = 'private-full-adapter-argument'
            $manifest.get.args = @('-NoProfile', '-File', $scriptPath, 'get')
            $manifest[$Operation].args = @('-NoProfile', '-File', $scriptPath, $Operation, @{
                expression = '[json(''{"secureString":"private-full-adapter-argument"}'').secureString]'
            })
            $configuration = @{
                '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
                resources = @(
                    @{ name = 'adapted'; type = 'Test/PretestAdapted'; properties = @{ value = 'public' } }
                    @{
                        name = 'consumer'
                        type = 'Test/PretestAdapted'
                        dependsOn = @("[resourceId('Test/PretestAdapted', 'adapted')]")
                        properties = @{ value = "[concat('copied-', reference(resourceId('Test/PretestAdapted', 'adapted')).value)]" }
                    }
                )
            }
            $trace = Join-Path $TestDrive 'pretest-adapter-reference.log'
            try {
                $manifest | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $manifestPath
                $result = dsc --trace-level trace --progress-format none config $Operation -i ($configuration | ConvertTo-Json -Depth 10) 2> $trace |
                    ConvertFrom-Json
                $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $trace -Raw)
                $result.hadErrors | Should -BeFalse
                $result.results[0].result.$State.value | Should -BeExactly $canary
                $result.results[1].result.$State.value | Should -BeExactly "copied-$canary"
                $trace | Should -Not -FileContentMatch $canary
            } finally {
                $originalManifest | Set-Content -LiteralPath $manifestPath -NoNewline
            }
        }

        It 'propagates get failures after a compliant adapter pretest' {
            $manifestPath = Join-Path $TestDrive 'pretest-adapter.dsc.resource.json'
            $manifest = Get-Content -LiteralPath $manifestPath -Raw | ConvertFrom-Json -AsHashtable
            $manifest.get.args[-1] = 'fail-get'
            $manifest.test.args[-1] = 'compliance-only'
            $manifest | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $manifestPath
            $configuration = @{
                '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
                resources = @(@{ name = 'adapted'; type = 'Test/PretestAdapted'; properties = @{ value = 'current' } })
            }
            $errorPath = Join-Path $TestDrive 'pretest-adapter.log'
            $out = dsc config set -i ($configuration | ConvertTo-Json -Depth 10) 2> $errorPath
            $LASTEXITCODE | Should -Not -Be 0
            $out | Should -BeNullOrEmpty
            $diagnostics = Get-Content -LiteralPath $errorPath -Raw
            $diagnostics | Should -Match 'Child process diagnostic details are redacted'
            $diagnostics | Should -Not -Match 'adapter get failed'
        }

        It 'reuses synthetic test get state without duplicate adapter get for <Mode>' -ForEach @(
            @{ Mode = 'actual'; WhatIf = $false }
            @{ Mode = 'what-if'; WhatIf = $true }
        ) {
            $scriptPath = Join-Path $TestDrive 'synthetic-test-adapter.ps1'
            @'
param([string]$Operation)
$ErrorActionPreference = 'Stop'
$props = $input | Out-String | ConvertFrom-Json
if ($props.logPath) {
    Add-Content -LiteralPath $props.logPath -Value $Operation
}
if ($Operation -eq 'set') {
    throw 'compliant adapter set should be skipped'
}
@{ value = 'current'; id = 'generated'; logPath = $props.logPath } | ConvertTo-Json -Depth 10 -Compress
'@ | Set-Content -LiteralPath $scriptPath
            @{
                '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json'
                type      = 'Test/SyntheticTestAdapter'
                version   = '1.0.0'
                kind      = 'adapter'
                adapter   = @{ inputKind = 'single' }
                get       = @{ executable = 'pwsh'; args = @('-NoProfile', '-File', $scriptPath, 'get'); input = 'stdin' }
                set       = @{ executable = 'pwsh'; args = @('-NoProfile', '-File', $scriptPath, 'set'); input = 'stdin'; return = 'state'; implementsPretest = $false }
                schema    = @{ embedded = @{ type = 'object' } }
            } | ConvertTo-Json -Depth 10 |
                Set-Content -LiteralPath (Join-Path $TestDrive 'synthetic-test-adapter.dsc.resource.json')
            @{
                '$schema'      = 'https://aka.ms/dsc/schemas/v3/bundled/resource/adapted/manifest.json'
                type           = 'Test/SyntheticTestAdapted'
                version        = '1.0.0'
                kind           = 'resource'
                requireAdapter = 'Test/SyntheticTestAdapter'
                capabilities   = @('get', 'set')
                content        = @{}
                schema         = @{
                    type       = 'object'
                    properties = @{
                        value   = @{ type = 'string' }
                        id      = @{ type = 'string'; readOnly = $true }
                        logPath = @{ type = 'string' }
                    }
                }
            } | ConvertTo-Json -Depth 10 |
                Set-Content -LiteralPath (Join-Path $TestDrive 'synthetic-test-adapted.dsc.adaptedresource.json')

            $logPath = Join-Path $TestDrive "synthetic-adapter-$Mode.log"
            $configuration = @{
                '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
                resources = @(
                    @{
                        name       = 'adapted'
                        type       = 'Test/SyntheticTestAdapted'
                        properties = @{ value = 'current'; logPath = $logPath }
                    }
                )
            }
            $errorPath = Join-Path $TestDrive "synthetic-adapter-$Mode-err.log"
            $dscArgs = @('config', 'set')
            if ($WhatIf) {
                $dscArgs += '--what-if'
            }
            $dscArgs += @('-i', ($configuration | ConvertTo-Json -Depth 10))
            $out = & dsc @dscArgs 2> $errorPath | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorPath -Raw)
            $out.hadErrors | Should -BeFalse
            $calls = @(Get-Content -LiteralPath $logPath)
            $calls | Should -Be @('get')
            $result = $out.results[0].result
            $result.beforeState.value | Should -BeExactly 'current'
            $result.beforeState.id | Should -BeExactly 'generated'
            $result.afterState.value | Should -BeExactly 'current'
            $result.afterState.id | Should -BeExactly 'generated'
            $result.changedProperties | Should -BeNullOrEmpty
        }

        It 'reuses get state without duplicate adapter get when adapter test has no return for <Mode>' -ForEach @(
            @{ Mode = 'actual'; WhatIf = $false }
            @{ Mode = 'what-if'; WhatIf = $true }
        ) {
            $scriptPath = Join-Path $TestDrive 'no-return-test-adapter.ps1'
            @'
param([string]$Operation)
$ErrorActionPreference = 'Stop'
$props = $input | Out-String | ConvertFrom-Json
if ($props.logPath) {
    Add-Content -LiteralPath $props.logPath -Value $Operation
}
if ($Operation -eq 'set') {
    throw 'compliant adapter set should be skipped'
}
if ($Operation -eq 'test') {
    exit 0
}
@{ value = 'current'; id = 'generated'; logPath = $props.logPath } | ConvertTo-Json -Depth 10 -Compress
'@ | Set-Content -LiteralPath $scriptPath
            @{
                '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json'
                type      = 'Test/NoReturnTestAdapter'
                version   = '1.0.0'
                kind      = 'adapter'
                adapter   = @{ inputKind = 'single' }
                get       = @{ executable = 'pwsh'; args = @('-NoProfile', '-File', $scriptPath, 'get'); input = 'stdin' }
                test      = @{ executable = 'pwsh'; args = @('-NoProfile', '-File', $scriptPath, 'test'); input = 'stdin' }
                set       = @{ executable = 'pwsh'; args = @('-NoProfile', '-File', $scriptPath, 'set'); input = 'stdin'; return = 'state'; implementsPretest = $false }
                schema    = @{ embedded = @{ type = 'object' } }
            } | ConvertTo-Json -Depth 10 |
                Set-Content -LiteralPath (Join-Path $TestDrive 'no-return-test-adapter.dsc.resource.json')
            @{
                '$schema'      = 'https://aka.ms/dsc/schemas/v3/bundled/resource/adapted/manifest.json'
                type           = 'Test/NoReturnTestAdapted'
                version        = '1.0.0'
                kind           = 'resource'
                requireAdapter = 'Test/NoReturnTestAdapter'
                capabilities   = @('get', 'set', 'test')
                content        = @{}
                schema         = @{
                    type       = 'object'
                    properties = @{
                        value   = @{ type = 'string' }
                        id      = @{ type = 'string'; readOnly = $true }
                        logPath = @{ type = 'string' }
                    }
                }
            } | ConvertTo-Json -Depth 10 |
                Set-Content -LiteralPath (Join-Path $TestDrive 'no-return-test-adapted.dsc.adaptedresource.json')

            $logPath = Join-Path $TestDrive "no-return-adapter-$Mode.log"
            $configuration = @{
                '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
                resources = @(
                    @{
                        name       = 'adapted'
                        type       = 'Test/NoReturnTestAdapted'
                        properties = @{ value = 'current'; logPath = $logPath }
                    }
                )
            }
            $errorPath = Join-Path $TestDrive "no-return-adapter-$Mode-err.log"
            $dscArgs = @('config', 'set')
            if ($WhatIf) {
                $dscArgs += '--what-if'
            }
            $dscArgs += @('-i', ($configuration | ConvertTo-Json -Depth 10))
            $out = & dsc @dscArgs 2> $errorPath | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorPath -Raw)
            $out.hadErrors | Should -BeFalse
            $calls = @(Get-Content -LiteralPath $logPath)
            $calls | Should -Be @('test', 'get')
            $result = $out.results[0].result
            $result.beforeState.value | Should -BeExactly 'current'
            $result.beforeState.id | Should -BeExactly 'generated'
            $result.afterState.value | Should -BeExactly 'current'
            $result.afterState.id | Should -BeExactly 'generated'
            $result.changedProperties | Should -BeNullOrEmpty
        }
    }

    Context 'Adapted resource manifests' {
        It 'Adapted resource are found in individual manifest' {
            $out = dsc resource list 'Adapted/Three' 2>$TestDrive/error.log | ConvertFrom-Json -Depth 10
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.log | Out-String)
            $out.count | Should -Be 1
            $out.type | Should -BeExactly 'Adapted/Three'
            $out.kind | Should -BeExactly 'resource'
            $out.capabilities | Should -Be @('get', 'set', 'test', 'export')
            $parent = (Split-Path -Path (Get-Command dsc).Source -Parent)
            $expectedPath = Join-Path -Path $parent -ChildPath 'adaptedTest.dsc.adaptedResource.json'
            $out.path | Should -BeExactly $expectedPath
            $out.directory | Should -BeExactly $parent
            $out.requireAdapter | Should -BeExactly 'Test/Adapter'
            $out.schema.embedded | Should -Not -BeNullOrEmpty
        }

        It 'Adapted resource found in manifest list' {
            $out = dsc resource list 'Adapted/Two' 2>$TestDrive/error.log | ConvertFrom-Json -Depth 10
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.log | Out-String)
            $out.count | Should -Be 1
            $out.type | Should -BeExactly 'Adapted/Two'
            $out.kind | Should -BeExactly 'resource'
            $out.capabilities | Should -Be @('get', 'set', 'test', 'export')
            $parent = (Split-Path -Path (Get-Command dsc).Source -Parent)
            $expectedPath = Join-Path -Path $parent -ChildPath 'adaptedTest.dsc.adaptedResource.json'
            $out.path | Should -BeExactly $expectedPath
            $out.directory | Should -BeExactly $parent
            $out.requireAdapter | Should -BeExactly 'Test/Adapter'
            $out.schema | Should -Not -BeNullOrEmpty
        }

        It 'Specifying includeQuotes should include quotes for path' {
            $previousPathLog = $env:DSC_TEST_ADAPTER_PATH_LOG
            $pathLog = Join-Path $TestDrive 'adapter-path.json'
            try {
                $env:DSC_TEST_ADAPTER_PATH_LOG = $pathLog
                $out = dsc -l trace resource set -r Adapted/Two -i '{"two":"2"}' 2>$TestDrive/error.log |
                    ConvertFrom-Json -Depth 10
                $errorLog = Get-Content $TestDrive/error.log -Raw
                $LASTEXITCODE | Should -Be 0 -Because $errorLog
                $out.afterState.two | Should -BeExactly 'value2' -Because $errorLog
                $parent = Split-Path -Path (Get-Command dsc).Source -Parent
                $expectedPath = Join-Path -Path $parent -ChildPath 'adaptedTest.dsc.adaptedResource.json'
                $receivedPath = Get-Content -LiteralPath $pathLog -Raw | ConvertFrom-Json
                $receivedPath | Should -BeExactly "`"$expectedPath`""
            }
            finally {
                $env:DSC_TEST_ADAPTER_PATH_LOG = $previousPathLog
            }
        }

        It 'Adapted resource with condition false should not be returned' {
            $out = dsc -l debug resource list 'Adapted/Four' 2>$TestDrive/error.log
            $errorLog = Get-Content $TestDrive/error.log -Raw
            $LASTEXITCODE | Should -Be 0 -Because $errorLog
            $out | Should -BeNullOrEmpty -Because $errorLog
            $errorLog | Should -Match "Condition '.*?' not met, skipping manifest at .*? for resource 'Adapted/Four" -Because $errorLog
        }

        It 'Invoking <operation> on adapted resource works' -TestCases @(
            @{ operation = 'get' },
            @{ operation = 'set' },
            @{ operation = 'test' },
            @{ operation = 'export' }
        ){
            param($operation)
            $out = dsc resource $operation -r Adapted/Three -i '{"one":"3"}' 2>$TestDrive/error.log | ConvertFrom-Json -Depth 10
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.log | Out-String)
            $parent = (Split-Path -Path (Get-Command dsc).Source -Parent)
            $expectedPath = Join-Path -Path $parent -ChildPath 'adaptedTest.dsc.adaptedResource.json'
            switch ($operation) {
                'get' {
                    $out.actualState.one | Should -BeExactly 'value3'
                    $out.actualState.path | Should -BeExactly $expectedPath
                }
                'set' {
                    $out.afterState.one | Should -BeExactly 'value3'
                    $out.afterState.path | Should -BeExactly $expectedPath
                }
                'test' {
                    $out.actualState.one | Should -BeExactly 'value3'
                    $out.actualState.path | Should -BeExactly $expectedPath
                    $out.inDesiredState | Should -BeFalse
                    $out.differingProperties | Should -Be @('one')
                }
                'export' {
                    $out.resources.count | Should -Be 2
                    $out.resources[0].type | Should -BeExactly 'Adapted/Three'
                    $out.resources[0].name | Should -BeExactly 'first'
                    $out.resources[0].properties.one | Should -BeExactly 'first3'
                    $out.resources[1].type | Should -BeExactly 'Adapted/Three'
                    $out.resources[1].name | Should -BeExactly 'second'
                    $out.resources[1].properties.one | Should -BeExactly 'second3'
                }
            }
        }

        It 'Deprecated adapted resource shows message' {
            try {
                $dscHome = Split-Path (Get-Command dsc).Source -Parent
                $env:DSC_RESTRICTED_PATH = (Join-Path -Path $dscHome -ChildPath 'deprecated') + [System.IO.Path]::PathSeparator + $dscHome
                $out = dsc resource get -r Adapted/Deprecated -i '{}' 2>$TestDrive/error.log | ConvertFrom-Json
                $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.log | Out-String)
                $out | Should -Not -BeNullOrEmpty
                (Get-Content $TestDrive/error.log -Raw) | Should -Match "Resource 'Adapted/Deprecated' is deprecated: This adapted resource is deprecated" -Because (Get-Content $TestDrive/error.log | Out-String)
            } finally {
                $env:DSC_RESTRICTED_PATH = $null
            }
        }
    }
}

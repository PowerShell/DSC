Describe 'whatif tests' {
    AfterEach {
        if ($IsWindows) {
            Remove-Item -Path 'HKCU:\1' -Recurse -ErrorAction Ignore
        }
    }

    It 'config set whatif when actual state matches desired state' {
        $config_yaml = @"
            `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            resources:
            - name: Hello
              type: Microsoft.DSC.Debug/Echo
              properties:
                output: hello
"@
        $what_if_result = $config_yaml | dsc config set -w -f - | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $set_result = $config_yaml | dsc config set -f - | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $what_if_result.metadata.'Microsoft.DSC'.executionType | Should -BeExactly 'whatIf'
        $what_if_result.results.result.beforeState.output | Should -Be $set_result.results.result.beforeState.output
        $what_if_result.results.result.afterState.output | Should -Be $set_result.results.result.afterState.output
        $what_if_result.results.result.changedProperties | Should -Be $set_result.results.result.changedProperties
        $what_if_result.hadErrors | Should -BeFalse
        $what_if_result.results.Count | Should -Be 1
    }

    It 'config set whatif when actual state does not match desired state' -Skip:(!$IsWindows) {
        # TODO: change/create cross-plat resource that implements set without just matching desired state
        $config_yaml = @"
            `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            resources:
            - name: Registry
              type: Microsoft.Windows/Registry
              properties:
                keyPath: 'HKCU\1\2'
"@
        $what_if_result = dsc config set -w -i $config_yaml | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $set_result = dsc config set -i $config_yaml | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $what_if_result.metadata.'Microsoft.DSC'.executionType | Should -BeExactly 'whatIf'
        $what_if_result.results.result.beforeState._exist | Should -Be $set_result.results.result.beforeState._exist
        $what_if_result.results.result.beforeState.keyPath | Should -Be $set_result.results.result.beforeState.keyPath
        $what_if_result.results.result.afterState.KeyPath | Should -Be $set_result.results.result.afterState.keyPath
        # can be changed back to the following once _metadata is pulled out of resource return
        # $what_if_result.results.result.changedProperties | Should -Be $set_result.results.result.changedProperties
        $what_if_result.results.result.changedProperties | Should -Be @('_metadata', '_exist')
        $what_if_result.hadErrors | Should -BeFalse
        $what_if_result.results.Count | Should -Be 1
    }

    It 'config set whatif for group resource' {
        $result = dsc config set -f $PSScriptRoot/../../examples/groups.dsc.yaml -w | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $result.metadata.'Microsoft.DSC'.executionType | Should -BeExactly 'whatIf'
        $result.hadErrors | Should -BeFalse
        $result.results.name | Should -Be @('First Group', 'Last Group')
        $result.results[0].result[0].result.afterState.output | Should -BeExactly 'First'
        $result.results[0].result[1].result.name | Should -Be @('Nested First', 'Nested Second')
        $result.results[0].result[1].result[1].result.afterState.output | Should -BeExactly 'Nested Second'
    }

    It 'config set whatif passes what-if to the resources nested in <type>' -TestCases @(
        @{ type = 'Microsoft.DSC/Group' }
        @{ type = 'Microsoft.DSC/Include' }
    ) {
        param($type)
        $nested = @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
            resources = @(@{ name = 'nested'; type = 'Test/WhatIfArgKind'; properties = @{ executionType = 'Actual' } })
        }
        $properties = if ($type -eq 'Microsoft.DSC/Include') {
            @{ configurationContent = ($nested | ConvertTo-Json -Depth 10 -Compress) }
        } else {
            $nested
        }
        $config = @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
            resources = @(@{ name = 'outer'; type = $type; properties = $properties })
        } | ConvertTo-Json -Depth 10

        foreach ($case in @(
            @{ arguments = @('--what-if'); expected = 'WhatIf' }
            @{ arguments = @(); expected = 'Actual' }
        )) {
            $arguments = $case.arguments
            $result = dsc config set @arguments -i $config | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0
            $result.hadErrors | Should -BeFalse
            # A group returns the nested results directly, an importer returns them as its state
            $nestedResult = if ($type -eq 'Microsoft.DSC/Include') {
                $result.results[0].result.afterState[0]
            } else {
                $result.results[0].result[0]
            }
            $nestedResult.name | Should -BeExactly 'nested'
            $nestedResult.result.afterState.executionType | Should -BeExactly $case.expected
        }
    }

    It 'config set whatif previews resources that depend on a passing assertion' {
        $config_yaml = @"
        `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
        resources:
        - name: Preconditions
          type: Microsoft.DSC/Assertion
          properties:
            `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            resources:
            - name: assertion
              type: Microsoft.DSC.Debug/Echo
              properties:
                output: hello
        - name: dependent
          type: Test/WhatIfArgKind
          properties:
            executionType: Actual
          dependsOn:
          - "[resourceId('Microsoft.DSC/Assertion', 'Preconditions')]"
"@
        $what_if_result = $config_yaml | dsc config set -w -f - | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $set_result = $config_yaml | dsc config set -f - | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $what_if_result.metadata.'Microsoft.DSC'.executionType | Should -BeExactly 'whatIf'
        $what_if_result.hadErrors | Should -BeFalse
        $what_if_result.results.name | Should -Be @('Preconditions', 'dependent')
        $what_if_result.results[0].result.afterState[0].result.inDesiredState | Should -BeTrue
        $what_if_result.results[0].result.changedProperties | Should -BeNullOrEmpty
        $what_if_result.results[0].result.afterState[0].result.actualState.output |
            Should -BeExactly $set_result.results[0].result.afterState[0].result.actualState.output
        $what_if_result.results[1].result.afterState.executionType | Should -BeExactly 'WhatIf'
    }

    It 'config set whatif fails when an assertion fails' {
        $otherFamily = $IsWindows ? 'Linux' : 'Windows'
        $config_yaml = @"
        `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
        resources:
        - name: Preconditions
          type: Microsoft.DSC/Assertion
          properties:
            `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            resources:
            - name: assertion
              type: Microsoft/OSInfo
              properties:
                family: $otherFamily
"@
        $result = $config_yaml | dsc config set -w -f - 2> "$TestDrive/assertion.log"
        $LASTEXITCODE | Should -Be 2
        $result | Should -BeNullOrEmpty
        $log = Get-Content "$TestDrive/assertion.log" -Raw
        $log | Should -Match 'Assertion failed'
        $log | Should -Not -Match 'Not implemented'
    }

    It 'actual execution of WhatIf resource' {
        $config_yaml = @"
        `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
        resources:
        - name: WhatIf
          type: Test/WhatIf
          properties:
            executionType: Actual
"@
        $result = $config_yaml | dsc config set -f - | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $result.metadata.'Microsoft.DSC'.executionType | Should -BeExactly 'actual'
        $result.results.result.afterState.executionType | Should -BeExactly 'Actual'
        $result.results.result.changedProperties | Should -Be $null
        $result.hadErrors | Should -BeFalse
        $result.results.Count | Should -Be 1
    }

    It 'what-if execution of WhatIf resource via <alias>' -TestCases @(
        @{ alias = '-w' }
        @{ alias = '--what-if' }
        @{ alias = '--dry-run' }
        @{ alias = '--noop' }
    ) {
        param($alias)
        $config_yaml = @"
        `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
        resources:
        - name: WhatIf
          type: Test/WhatIf
          properties:
            executionType: Actual
"@
        $result = $config_yaml | dsc config set $alias -f - | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $result.metadata.'Microsoft.DSC'.executionType | Should -BeExactly 'whatIf'
        $result.results.result.afterState.executionType | Should -BeExactly 'WhatIf'
        $result.results.result.changedProperties | Should -BeExactly 'executionType'
        $result.hadErrors | Should -BeFalse
        $result.results.Count | Should -Be 1
    }

    It 'Test/WhatIfNative resource with set operation and WhatIfArgKind works' {
        $config_yaml = @"
        `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
        resources:
        - name: WhatIfArgKind
          type: Test/WhatIfArgKind
          properties:
            executionType: Actual
"@
        $what_if_result = $config_yaml | dsc config set -w -f - | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $what_if_result.metadata.'Microsoft.DSC'.executionType | Should -BeExactly 'whatIf'
        $what_if_result.results[0].result.afterState.executionType | Should -BeExactly 'WhatIf'
        $what_if_result.hadErrors | Should -BeFalse
        $set_result = $config_yaml | dsc config set -f - | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $set_result.hadErrors | Should -BeFalse
        $set_result.metadata.'Microsoft.DSC'.executionType | Should -BeExactly 'actual'
        $set_result.results[0].result.afterState.executionType | Should -BeExactly 'Actual'
    }

    It 'Echo resource with synthetic what-if works' {
        $config_yaml = @"
        `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
        resources:
        - name: SyntheticWhatIf
          type: Microsoft.DSC.Debug/Echo
          properties:
            output: test
"@
        $what_if_result = $config_yaml | dsc config set -w -f - | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $what_if_result.hadErrors | Should -BeFalse
        $what_if_result.metadata.'Microsoft.DSC'.executionType | Should -BeExactly 'whatIf'
        $set_result = $config_yaml | dsc config set -f - | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $set_result.hadErrors | Should -BeFalse
        $set_result.metadata.'Microsoft.DSC'.executionType | Should -BeExactly 'actual'
    }

    It 'Test/WhatIfDelete resource and WhatIfArgKind works' {
        $config_yaml = @"
        `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
        resources:
        - name: WhatIfDelete
          type: Test/WhatIfDelete
          properties:
            _exist: false
"@
        $what_if_result = $config_yaml | dsc config set -w -f - | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $what_if_result.hadErrors | Should -BeFalse
        $what_if_result.metadata.'Microsoft.DSC'.executionType | Should -BeExactly 'whatIf'
        $what_if_result.results[0].metadata.whatIf[0] | Should -BeExactly 'Delete what-if message 1'
        $what_if_result.results[0].executionInformation.whatIf[0] | Should -BeExactly 'Delete what-if message 1'
        $what_if_result.results[0].metadata.whatIf[1] | Should -BeExactly 'Delete what-if message 2'
        $what_if_result.results[0].executionInformation.whatIf[1] | Should -BeExactly 'Delete what-if message 2'
        $set_result = $config_yaml | dsc config set -f - | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $set_result.hadErrors | Should -BeFalse
        $set_result.metadata.'Microsoft.DSC'.executionType | Should -BeExactly 'actual'
        $set_result.results[0].metadata.whatIf | Should -BeNullOrEmpty
        $set_result.results[0].executionInformation.whatIf | Should -BeNullOrEmpty
    }

    It 'Synthetic what-if for delete resource works' {
        $config_yaml = @"
            `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            resources:
            - name: Delete
              type: Test/Delete
              properties:
                _exist: false
"@
        $out = $config_yaml | dsc config set -w -f - | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $out.hadErrors | Should -BeFalse
        $out.results.Count | Should -Be 1
        $out.results[0].type | Should -BeExactly 'Test/Delete'
        $out.results[0].result.beforeState.deleteCalled | Should -BeTrue
        $out.results[0].result.beforeState._exist | Should -BeFalse
        $out.results[0].result.afterState.deleteCalled | Should -BeNullOrEmpty
        $out.results[0].result.afterState._exist | Should -BeFalse
        $out.metadata.'Microsoft.DSC'.executionType | Should -BeExactly 'whatIf'
    }

    It 'dsc resource delete supports what-if flag' {
        $result = dsc resource delete -r Test/WhatIfDelete -i '{"_exist": false}' --what-if | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $result._metadata.whatIf | Should -Not -BeNullOrEmpty
        $result._metadata.whatIf | Should -Contain 'Delete what-if message 1'
        $result._metadata.whatIf | Should -Contain 'Delete what-if message 2'
    }

    It 'dsc resource delete synthetic what-if logs info message and produces no output' {
        $result = dsc -l info resource delete -r Test/Delete -i '{"_exist": false}' --what-if 2>&1
        $LASTEXITCODE | Should -Be 0
        "$result" | Should -Match 'generate synthetic what-if'
        "$result" | Should -Not -Match '^\s*\{'
    }
    
    It 'Test/WhatIfReturnDiff resource returns state and diff in what-if mode' {
        $config_yaml = @"
        `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
        resources:
        - name: WhatIfReturn StateAndDiff
          type: Test/WhatIfReturnDiff
          properties:
            executionType: Actual
"@
        $what_if_result = $config_yaml | dsc config set -w -f - | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $what_if_result.hadErrors | Should -BeFalse
        $what_if_result.metadata.'Microsoft.DSC'.executionType | Should -BeExactly 'whatIf'
        $what_if_result.results[0].result.beforeState.executionType | Should -BeExactly 'Actual'
        $what_if_result.results[0].result.afterState.executionType | Should -BeExactly 'WhatIf'
        $what_if_result.results[0].result.afterState.fromResource | Should -BeExactly 'ResourceProvidedDiff'
        $what_if_result.results[0].result.changedProperties | Should -BeExactly 'fromResource'
        $what_if_result.results.Count | Should -Be 1
    }

    It 'Test/WhatIfReturnDiff resource returns state only in actual mode' {
        $config_yaml = @"
        `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
        resources:
        - name: WhatIfReturn StateAndDiff
          type: Test/WhatIfReturnDiff
          properties:
            executionType: Actual
"@
        $actual_result = $config_yaml | dsc config set -f - | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $actual_result.hadErrors | Should -BeFalse
        $actual_result.metadata.'Microsoft.DSC'.executionType | Should -BeExactly 'actual'
        $actual_result.results[0].result.beforeState.executionType | Should -BeExactly 'Actual'
        $actual_result.results[0].result.afterState.executionType | Should -BeExactly 'Actual'
        $actual_result.results[0].result.afterState.fromResource | Should -BeNullOrEmpty
        $actual_result.results[0].result.changedProperties | Should -Be $null
        $actual_result.results.Count | Should -Be 1
    }

    Context 'Compliant synthetic what-if' {
        BeforeAll {
            $script:previousResourcePath = $env:DSC_RESOURCE_PATH
            $script:previousRestrictedPath = $env:DSC_RESTRICTED_PATH
            $env:DSC_RESOURCE_PATH = $null
            $dscHome = Split-Path (Get-Command dsc -ErrorAction Stop).Source -Parent
            $pwshHome = Split-Path (Get-Command pwsh -ErrorAction Stop).Source -Parent
            $env:DSC_RESTRICTED_PATH = @($TestDrive, $dscHome, $pwshHome) -join [System.IO.Path]::PathSeparator

            $resourceScript = Join-Path $TestDrive 'compliant-whatif-resource.ps1'
            @'
param([string]$Operation)
$ErrorActionPreference = 'Stop'
$inputObj = $input | Out-String | ConvertFrom-Json
if ($inputObj.logPath) {
    Add-Content -LiteralPath $inputObj.logPath -Value $Operation
}
if ($Operation -eq 'set') {
    throw 'set must not be invoked during compliant synthetic what-if'
}
$state = @{
    value          = 'observed'
    extra          = 'from-system'
    logPath        = $inputObj.logPath
    emitRefreshEnv = [bool]$inputObj.emitRefreshEnv
}
if ($inputObj.emitRefreshEnv) {
    $state._metadata = @{ _refreshEnv = $true; custom = 'preserved' }
}
if ($Operation -eq 'test') {
    $state._inDesiredState = $true
}
$state | ConvertTo-Json -Depth 10 -Compress
'@ | Set-Content -LiteralPath $resourceScript

            @{
                '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json'
                type      = 'Test/CompliantSyntheticWhatIf'
                version   = '1.0.0'
                get       = @{ executable = 'pwsh'; args = @('-NoProfile', '-File', $resourceScript, 'get'); input = 'stdin' }
                test      = @{ executable = 'pwsh'; args = @('-NoProfile', '-File', $resourceScript, 'test'); input = 'stdin'; return = 'state' }
                set       = @{ executable = 'pwsh'; args = @('-NoProfile', '-File', $resourceScript, 'set'); input = 'stdin'; return = 'state'; implementsPretest = $false }
                schema    = @{
                    embedded = @{
                        type       = 'object'
                        properties = @{
                            value           = @{ type = 'string' }
                            extra           = @{ type = 'string' }
                            logPath         = @{ type = 'string' }
                            emitRefreshEnv  = @{ type = 'boolean' }
                            _inDesiredState = @{ type = 'boolean' }
                            _metadata       = @{ type = 'object' }
                        }
                    }
                }
            } | ConvertTo-Json -Depth 10 |
                Set-Content -LiteralPath (Join-Path $TestDrive 'compliant-whatif.dsc.resource.json')
        }

        AfterAll {
            $env:DSC_RESOURCE_PATH = $script:previousResourcePath
            $env:DSC_RESTRICTED_PATH = $script:previousRestrictedPath
        }

        It 'Preserves observed state and reports no changes for compliant non-adapter resource' {
            $logPath = Join-Path $TestDrive 'compliant-nonadapter-whatif.log'
            $config = @{
                '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
                resources = @(
                    @{
                        name       = 'item'
                        type       = 'Test/CompliantSyntheticWhatIf'
                        properties = @{
                            value   = 'desired'
                            logPath = $logPath
                        }
                    }
                )
            }

            $errorPath = Join-Path $TestDrive 'compliant-nonadapter-whatif-err.log'
            $out = dsc config set --what-if -i ($config | ConvertTo-Json -Depth 10) 2> $errorPath | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorPath -Raw)
            $out.hadErrors | Should -BeFalse
            $out.metadata.'Microsoft.DSC'.executionType | Should -BeExactly 'whatIf'
            $calls = @(Get-Content -LiteralPath $logPath)
            $calls | Should -Contain 'test'
            $calls | Should -Not -Contain 'set'
            $out.results[0].result.beforeState.value | Should -BeExactly 'observed'
            $out.results[0].result.beforeState.extra | Should -BeExactly 'from-system'
            $out.results[0].result.beforeState.PSObject.Properties.Name | Should -Not -Contain '_inDesiredState'
            $out.results[0].result.afterState.value | Should -BeExactly 'observed'
            $out.results[0].result.afterState.extra | Should -BeExactly 'from-system'
            $out.results[0].result.afterState.PSObject.Properties.Name | Should -Not -Contain '_inDesiredState'
            $out.results[0].result.changedProperties | Should -BeNullOrEmpty
        }

        It 'Ignores _refreshEnv metadata during compliant synthetic what-if preview' {
            $logPath = Join-Path $TestDrive 'compliant-whatif-refreshenv.log'
            $config = @{
                '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
                resources = @(
                    @{
                        name       = 'item'
                        type       = 'Test/CompliantSyntheticWhatIf'
                        properties = @{
                            value          = 'desired'
                            logPath        = $logPath
                            emitRefreshEnv = $true
                        }
                    }
                )
            }

            $errorPath = Join-Path $TestDrive 'compliant-whatif-refreshenv-err.log'
            $out = dsc -l info config set --what-if -i ($config | ConvertTo-Json -Depth 10) 2> $errorPath | ConvertFrom-Json
            $infoLog = Get-Content -LiteralPath $errorPath -Raw
            $LASTEXITCODE | Should -Be 0 -Because $infoLog
            $out.hadErrors | Should -BeFalse
            $infoLog | Should -Match "Resource returned '_refreshEnv' which is ignored in what-if mode"
            $infoLog | Should -Not -Match "Resource returned '_refreshEnv' which indicates environment variable refresh is needed"
            $out.results[0].metadata._refreshEnv | Should -BeNullOrEmpty
            $out.results[0].metadata.custom | Should -BeExactly 'preserved'
            $out.results[0].result.changedProperties | Should -BeNullOrEmpty
        }
    }

    Context 'actions nested in group resources' {
        BeforeAll {
            # The action adds a line to the log each time it runs without what-if, which stands in for changing the system
            @'
param([switch]$WhatIf)
if (-not $WhatIf) {
    Add-Content -LiteralPath $env:TEST_MUTATING_ACTION_LOG -Value 'mutated'
}
@{ whatIf = [bool]$WhatIf } | ConvertTo-Json -Compress
'@ | Set-Content -LiteralPath (Join-Path $TestDrive 'mutating.ps1')

            @{
                '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/action/manifest.json'
                type = 'Test/MutatingAction'
                version = '0.1.0'
                invoke = @{
                    executable = 'pwsh'
                    args = @('-NoLogo', '-NonInteractive', '-NoProfile', '-File', './mutating.ps1', @{ whatIfArg = '-WhatIf' })
                    outputSchema = @{ embedded = @{ type = 'object' } }
                }
                supportedOperations = @('get', 'set', 'test')
            } | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath (Join-Path $TestDrive 'mutating.dsc.action.json')

            # Wraps the action in the group resources, from the outermost to the innermost
            function New-NestedActionConfig {
                param([string[]]$Groups)

                $config = @{
                    '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
                    resources = @(@{ name = 'action'; type = 'Test/MutatingAction' })
                }
                for ($i = $Groups.Count - 1; $i -ge 0; $i--) {
                    $properties = if ($Groups[$i] -eq 'Include') {
                        @{ configurationContent = ($config | ConvertTo-Json -Depth 30 -Compress) }
                    } else {
                        $config
                    }
                    $config = @{
                        '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
                        resources = @(@{ name = "level $i"; type = "Microsoft.DSC/$($Groups[$i])"; properties = $properties })
                    }
                }
                $config | ConvertTo-Json -Depth 30 -Compress
            }
        }

        BeforeEach {
            $previousResourcePath = $env:DSC_RESOURCE_PATH
            $previousRestrictedPath = $env:DSC_RESTRICTED_PATH
            $previousActionLog = $env:TEST_MUTATING_ACTION_LOG
            $previousWhatIf = $env:DSC_CONFIG_WHAT_IF
            $env:DSC_RESOURCE_PATH = $TestDrive
            $env:DSC_RESTRICTED_PATH = $null
            $env:TEST_MUTATING_ACTION_LOG = Join-Path $TestDrive "$([guid]::NewGuid()).log"
            $env:DSC_CONFIG_WHAT_IF = $null
        }

        AfterEach {
            $env:DSC_RESOURCE_PATH = $previousResourcePath
            $env:DSC_RESTRICTED_PATH = $previousRestrictedPath
            $env:TEST_MUTATING_ACTION_LOG = $previousActionLog
            $env:DSC_CONFIG_WHAT_IF = $previousWhatIf
        }

        It 'config set whatif does not run an action for real in <groups>' -TestCases @(
            @{ groups = @('Assertion') }
            @{ groups = @('Group') }
            @{ groups = @('Include') }
            @{ groups = @('Assertion', 'Group') }
            @{ groups = @('Assertion', 'Include') }
            @{ groups = @('Assertion', 'Assertion') }
            @{ groups = @('Group', 'Assertion') }
        ) {
            param($groups)
            $null = dsc config set --what-if -i (New-NestedActionConfig -Groups $groups) 2> "$TestDrive/error.log"
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content "$TestDrive/error.log" -Raw)
            $env:TEST_MUTATING_ACTION_LOG | Should -Not -Exist
        }

        It 'config set runs an action for real in nested groups' {
            $null = dsc config set -i (New-NestedActionConfig -Groups 'Assertion', 'Group') 2> "$TestDrive/error.log"
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content "$TestDrive/error.log" -Raw)
            $env:TEST_MUTATING_ACTION_LOG | Should -Exist
        }

        It 'the inherited what-if mode does not apply to a configuration that is not nested' {
            $env:DSC_CONFIG_WHAT_IF = '1'
            $config = @{
                '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
                resources = @(@{ name = 'actual'; type = 'Test/WhatIfArgKind'; properties = @{ executionType = 'Actual' } })
            } | ConvertTo-Json -Depth 10
            $result = dsc config set -i $config | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0
            $result.metadata.'Microsoft.DSC'.executionType | Should -BeExactly 'actual'
            $result.results[0].result.afterState.executionType | Should -BeExactly 'Actual'
        }

        It 'the inherited what-if mode does not apply to <group> in a configuration that is not nested' -TestCases @(
            @{ group = 'Group' }
            @{ group = 'Include' }
        ) {
            param($group)
            $env:DSC_CONFIG_WHAT_IF = '1'
            $result = dsc config set -i (New-NestedActionConfig -Groups $group) 2> "$TestDrive/error.log" | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content "$TestDrive/error.log" -Raw)
            $result.metadata.'Microsoft.DSC'.executionType | Should -BeExactly 'actual'
            $env:TEST_MUTATING_ACTION_LOG | Should -Exist
        }
    }
}

# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

Describe 'Group resource tests' {
    It 'Nested groups should work for get' {
        $out = (dsc config get -f $PSScriptRoot/../../examples/groups.dsc.yaml -o yaml | Out-String).Trim()
        $LASTEXITCODE | Should -Be 0
        $out | Should -BeLike @'
executionInformation:
  duration: PT*S
  endDatetime: *
  executionType: actual
  operation: get
  securityContext: *
  startDatetime: *
  version: 3*
metadata:
  Microsoft.DSC:
    duration: PT*S
    endDatetime: *
    executionType: Actual
    operation: Get
    securityContext: *
    startDatetime: *
    version: 3*
results:
- executionInformation:
    duration: *
  metadata:
    Microsoft.DSC:
      duration: *
  name: First Group
  type: Microsoft.DSC/Group
  result:
  - executionInformation:
      duration: *
    metadata:
      Microsoft.DSC:
        duration: *
    name: First
    type: Microsoft.DSC.Debug/Echo
    result:
      actualState:
        output: First
  - executionInformation:
      duration: *
    metadata:
      Microsoft.DSC:
        duration: *
    name: Nested Group
    type: Microsoft.DSC/Group
    result:
    - executionInformation:
        duration: *
      metadata:
        Microsoft.DSC:
          duration: *
      name: Nested First
      type: Microsoft.DSC.Debug/Echo
      result:
        actualState:
          output: Nested First
    - executionInformation:
        duration: *
      metadata:
        Microsoft.DSC:
          duration: *
      name: Nested Second
      type: Microsoft.DSC.Debug/Echo
      result:
        actualState:
          output: Nested Second
- executionInformation:
    duration: *
  metadata:
    Microsoft.DSC:
      duration: *
  name: Last Group
  type: Microsoft.DSC/Group
  result:
  - executionInformation:
      duration: *
    metadata:
      Microsoft.DSC:
        duration: *
    name: Last
    type: Microsoft.DSC.Debug/Echo
    result:
      actualState:
        output: Last
messages: `[`]
hadErrors: false
'@ -Because $out
    }


    Context 'state before the set of nested resources' {
        BeforeAll {
            # Each action adds a line to the log when it runs, to count the runs
            @'
Add-Content -LiteralPath $env:TEST_NESTED_ACTION_LOG -Value 'ran'
@{ ran = $true } | ConvertTo-Json -Compress
'@ | Set-Content -LiteralPath (Join-Path $TestDrive 'nested.ps1')

            foreach ($action in @(
                @{ name = 'SetOnly'; operations = @('set') }
                @{ name = 'GetAndSet'; operations = @('get', 'set') }
                @{ name = 'TestOnly'; operations = @('test') }
            )) {
                @{
                    '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/action/manifest.json'
                    type = "Test/$($action.name)"
                    version = '0.1.0'
                    invoke = @{
                        executable = 'pwsh'
                        args = @('-NoLogo', '-NonInteractive', '-NoProfile', '-File', './nested.ps1', @{ whatIfArg = '-WhatIf' })
                        outputSchema = @{ embedded = @{ type = 'object' } }
                    }
                    supportedOperations = $action.operations
                } | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath (Join-Path $TestDrive "$($action.name).dsc.action.json")
            }

            # Wraps the resources in the group resources, from the outermost to the innermost
            function New-NestedConfig {
                param([string[]]$Groups, [object[]]$Resources)

                $config = @{
                    '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
                    resources = $Resources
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
            $previousActionLog = $env:TEST_NESTED_ACTION_LOG
            $env:DSC_RESOURCE_PATH = $TestDrive
            $env:DSC_RESTRICTED_PATH = $null
            $env:TEST_NESTED_ACTION_LOG = Join-Path $TestDrive "$([guid]::NewGuid()).log"
        }

        AfterEach {
            $env:DSC_RESOURCE_PATH = $previousResourcePath
            $env:DSC_RESTRICTED_PATH = $previousRestrictedPath
            $env:TEST_NESTED_ACTION_LOG = $previousActionLog
        }

        It '<operation> runs a <action> action once in <groups>' -TestCases @(
            foreach ($operation in 'set', 'set --what-if') {
                @{ operation = $operation; action = 'SetOnly'; groups = @('Group') }
                @{ operation = $operation; action = 'SetOnly'; groups = @('Include') }
                @{ operation = $operation; action = 'SetOnly'; groups = @('Group', 'Include') }
                @{ operation = $operation; action = 'GetAndSet'; groups = @('Group') }
                @{ operation = $operation; action = 'GetAndSet'; groups = @('Include') }
                @{ operation = $operation; action = 'TestOnly'; groups = @('Assertion') }
            }
        ) {
            param($operation, $action, $groups)

            $config = New-NestedConfig -Groups $groups -Resources @(@{ name = 'action'; type = "Test/$action" })
            [string[]]$arguments = $operation -split ' '
            $null = dsc config @arguments -i $config 2> "$TestDrive/error.log"
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content "$TestDrive/error.log" -Raw)
            @(Get-Content -LiteralPath $env:TEST_NESTED_ACTION_LOG).Count | Should -Be 1
        }

        It '<operation> evaluates a stateChanged condition in <group>' -TestCases @(
            foreach ($operation in 'set', 'set --what-if') {
                @{ operation = $operation; group = 'Group' }
                @{ operation = $operation; group = 'Include' }
            }
        ) {
            param($operation, $group)

            $config = New-NestedConfig -Groups $group -Resources @(
                @{ name = 'first'; type = 'Microsoft.DSC.Debug/Echo'; properties = @{ output = 'same' } }
                foreach ($condition in "stateChanged(resourceId('Microsoft.DSC.Debug/Echo', 'first'))", "not(stateChanged(resourceId('Microsoft.DSC.Debug/Echo', 'first')))") {
                    @{
                        name = "when $condition"
                        type = 'Microsoft.DSC.Debug/Echo'
                        condition = "[$condition]"
                        properties = @{ output = 'ran' }
                        dependsOn = @("[resourceId('Microsoft.DSC.Debug/Echo', 'first')]")
                    }
                }
            )
            [string[]]$arguments = $operation -split ' '
            $out = dsc config @arguments -i $config 2> "$TestDrive/error.log" | ConvertFrom-Json -Depth 30
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content "$TestDrive/error.log" -Raw)
            $children = if ($group -eq 'Include') { $out.results[0].result.afterState } else { $out.results[0].result }
            $children.name | Should -Be @('first', "when not(stateChanged(resourceId('Microsoft.DSC.Debug/Echo', 'first')))")
        }

        It 'set returns the state before the set of the resources nested in <groups>' -TestCases @(
            @{ groups = @('Include') }
            @{ groups = @('Include', 'Include') }
            @{ groups = @('Include', 'Group') }
            @{ groups = @('Assertion') }
        ) {
            param($groups)

            $config = New-NestedConfig -Groups $groups -Resources @(
                @{ name = 'child'; type = 'Microsoft.DSC.Debug/Echo'; properties = @{ output = 'state' } }
            )
            $out = dsc config set -i $config 2> "$TestDrive/error.log" | ConvertFrom-Json -Depth 30
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content "$TestDrive/error.log" -Raw)
            $before = $out.results[0].result.beforeState
            if ($groups.Count -gt 1) {
                $before[0].type | Should -BeExactly "Microsoft.DSC/$($groups[1])"
                $before = $before[0].result
            }
            $before.Count | Should -Be 1
            $before[0].name | Should -BeExactly 'child'
            $before[0].type | Should -BeExactly 'Microsoft.DSC.Debug/Echo'
            $before[0].result.actualState.output | Should -BeExactly 'state'
        }

        It 'set gets the state of a group resource that does not return nested results' {
            # The group logs each operation and returns the same object as its state
            @'
param([string]$Operation)
Add-Content -LiteralPath $env:TEST_NESTED_ACTION_LOG -Value $Operation
@{ value = 1 } | ConvertTo-Json -Compress
'@ | Set-Content -LiteralPath (Join-Path $TestDrive 'stategroup.ps1')

            $command = {
                param($operation)
                @{
                    executable = 'pwsh'
                    args = @('-NoLogo', '-NonInteractive', '-NoProfile', '-File', './stategroup.ps1', $operation)
                }
            }
            @{
                '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json'
                type = 'Test/StateGroup'
                version = '0.1.0'
                kind = 'group'
                get = & $command 'get'
                set = (& $command 'set') + @{ implementsPretest = $true; return = 'state' }
                schema = @{ embedded = @{ type = 'object' } }
            } | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath (Join-Path $TestDrive 'stategroup.dsc.resource.json')

            $config = @{
                '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
                resources = @(@{ name = 'group'; type = 'Test/StateGroup'; properties = @{ value = 1 } })
            } | ConvertTo-Json -Depth 10 -Compress
            $out = dsc config set -i $config 2> "$TestDrive/error.log" | ConvertFrom-Json -Depth 30
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content "$TestDrive/error.log" -Raw)
            Get-Content -LiteralPath $env:TEST_NESTED_ACTION_LOG | Should -Be @('get', 'set')
            $out.results[0].result.beforeState.value | Should -Be 1
            $out.results[0].result.changedProperties | Should -BeNullOrEmpty
        }
    }
}

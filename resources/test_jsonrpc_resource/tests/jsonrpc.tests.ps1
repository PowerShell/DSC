# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

Describe 'Shared JSON-RPC resource server' {
    BeforeAll {
        $previousResourcePath = $env:DSC_RESOURCE_PATH
        $previousRestrictedPath = $env:DSC_RESTRICTED_PATH
        $previousReuse = $env:DSC_RESOURCE_REUSE

        $manifestPath = Join-Path $PSScriptRoot '../test_jsonrpc.dsc.resource.json'
        $manifest = Get-Content -LiteralPath $manifestPath -Raw | ConvertFrom-Json -AsHashtable
        $manifest.version = '99.0.0'
        $manifest.jsonrpc.executable = (Get-Command test_jsonrpc_resource -CommandType Application -ErrorAction Stop).Source
        $manifest | ConvertTo-Json -Depth 20 |
            Set-Content -LiteralPath (Join-Path $TestDrive 'test_jsonrpc.dsc.resource.json')
        $env:DSC_RESOURCE_PATH = $TestDrive
        $env:DSC_RESTRICTED_PATH = $null
        $env:DSC_RESOURCE_REUSE = 'true'
        $errorPath = Join-Path $TestDrive 'error.log'
    }

    AfterAll {
        $env:DSC_RESOURCE_PATH = $previousResourcePath
        $env:DSC_RESTRICTED_PATH = $previousRestrictedPath
        $env:DSC_RESOURCE_REUSE = $previousReuse
    }

    It 'reuses a JSON-RPC-only process for multiple configuration instances' {
        $configuration = @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
            resources = @(
                @{
                    type = 'Test/JsonRpcResource'
                    name = 'first'
                    directives = @{ requireVersion = '=99.0.0' }
                    properties = @{ value = 'one' }
                }
                @{
                    type = 'Test/JsonRpcResource'
                    name = 'second'
                    directives = @{ requireVersion = '=99.0.0' }
                    properties = @{ value = 'two' }
                    dependsOn = @("[resourceId('Test/JsonRpcResource', 'first')]")
                }
            )
        } | ConvertTo-Json -Compress -Depth 10
        $result = dsc config get -i $configuration 2>$errorPath | ConvertFrom-Json -Depth 20
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorPath -Raw)
        $result.hadErrors | Should -BeFalse
        $result.results | Should -HaveCount 2
        $result.results[0].result.actualState.value | Should -BeExactly 'one'
        $result.results[0].result.actualState.getCount | Should -Be 1
        $result.results[1].result.actualState.value | Should -BeExactly 'two'
        $result.results[1].result.actualState.getCount | Should -Be 2
    }

    It 'exports an instance without input properties even when reuse is disabled' {
        $env:DSC_RESOURCE_REUSE = 'false'
        try {
            $result = dsc resource export -r Test/JsonRpcResource -v '=99.0.0' 2>$errorPath |
                ConvertFrom-Json -Depth 20
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorPath -Raw)
            $result.resources | Should -HaveCount 1
            $result.resources[0].properties.value | Should -BeExactly 'exported'
        } finally {
            $env:DSC_RESOURCE_REUSE = 'true'
        }
    }

    Context 'Request frame size' {
        BeforeAll {
            $fallbackScript = Join-Path $TestDrive 'Get-TestJsonRpcFallback.ps1'
            @'
$ErrorActionPreference = 'Stop'
$properties = [Console]::In.ReadToEnd() | ConvertFrom-Json
@{ value = [string]$properties.value.Length; getCount = 0 } | ConvertTo-Json -Compress
'@ | Set-Content -LiteralPath $fallbackScript

            $manifest = Get-Content -LiteralPath (Join-Path $TestDrive 'test_jsonrpc.dsc.resource.json') -Raw |
                ConvertFrom-Json -AsHashtable
            $manifest.version = '99.0.1'
            $manifest.get = @{
                executable = (Get-Process -Id $PID).Path
                args = @('-NoProfile', '-File', $fallbackScript)
                input = 'stdin'
            }
            $manifest | ConvertTo-Json -Depth 20 |
                Set-Content -LiteralPath (Join-Path $TestDrive 'fallback.dsc.resource.json')

            # With an embedded schema, get is the first invocation (ID 2 after initialize).
            $emptyFrame = '{"jsonrpc":"2.0","id":2,"method":"dsc_invoke","params":{"operation":"get","executionType":"actual","resourceType":"Test/JsonRpcResource","context":{"targetResource":null},"properties":{"value":""}}}'
            $valueLengthAtLimit = 16MB - [Text.Encoding]::UTF8.GetByteCount($emptyFrame)
            $atLimitPath = Join-Path $TestDrive 'at-limit.json'
            $overLimitPath = Join-Path $TestDrive 'over-limit.json'
            '{"value":"' + ('a' * $valueLengthAtLimit) + '"}' |
                Set-Content -LiteralPath $atLimitPath -NoNewline
            '{"value":"' + ('a' * ($valueLengthAtLimit + 1)) + '"}' |
                Set-Content -LiteralPath $overLimitPath -NoNewline
        }

        BeforeEach {
            $env:DSC_RESOURCE_REUSE = "$Reuse".ToLowerInvariant()
        }

        AfterEach {
            $env:DSC_RESOURCE_REUSE = 'true'
        }

        It 'uses the expected transport at the frame limit with reuse set to <Reuse>' -ForEach @(
            @{ Reuse = $true; GetCount = 1 }
            @{ Reuse = $false; GetCount = 0 }
        ) {
            $output = dsc resource get -r Test/JsonRpcResource -v '=99.0.1' -f $atLimitPath 2>$errorPath
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorPath -Raw)
            $state = ($output | ConvertFrom-Json).actualState
            $state.getCount | Should -Be $GetCount
            if ($Reuse) {
                $state.value.Length | Should -Be $valueLengthAtLimit
            } else {
                $state.value | Should -BeExactly "$valueLengthAtLimit"
            }
        }

        It 'passes input one byte over the frame limit to the executable with reuse set to <Reuse>' -ForEach @(
            @{ Reuse = $true }
            @{ Reuse = $false }
        ) {
            $output = dsc resource get -r Test/JsonRpcResource -v '=99.0.1' -f $overLimitPath 2>$errorPath
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorPath -Raw)
            $state = ($output | ConvertFrom-Json).actualState
            $state.getCount | Should -Be 0
            $state.value | Should -BeExactly "$($valueLengthAtLimit + 1)"
        }

        It 'rejects input one byte over the limit without a fallback with reuse set to <Reuse>' -ForEach @(
            @{ Reuse = $true }
            @{ Reuse = $false }
        ) {
            $null = dsc resource get -r Test/JsonRpcResource -v '=99.0.0' -f $overLimitPath 2>$errorPath
            $LASTEXITCODE | Should -Not -Be 0
            Get-Content -LiteralPath $errorPath -Raw |
                Should -Match "JSON-RPC request for operation 'get' on resource 'Test/JsonRpcResource' exceeds the 16777216-byte limit and has no executable fallback"
        }
    }
}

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
}

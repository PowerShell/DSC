# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

Describe 'OSInfo JSON-RPC operations' {
    BeforeAll {
        function Invoke-OsInfoRpc {
            param([hashtable[]]$Operation)

            $requests = @(
                @{
                    jsonrpc = '2.0'
                    id      = 0
                    method  = 'initialize'
                    params  = @{ protocolVersions = @(1) }
                }
                for ($index = 0; $index -lt $Operation.Count; $index++) {
                    $parameters = @{
                        resourceType  = 'Microsoft/OSInfo'
                        executionType = 'actual'
                    }
                    foreach ($key in $Operation[$index].Keys) {
                        $parameters[$key] = $Operation[$index][$key]
                    }
                    @{
                        jsonrpc = '2.0'
                        id      = $index + 1
                        method  = 'dsc_invoke'
                        params  = $parameters
                    }
                }
                @{ jsonrpc = '2.0'; id = $Operation.Count + 1; method = 'shutdown' }
                @{ jsonrpc = '2.0'; method = 'exit' }
            )
            $responses = $requests | ForEach-Object { $_ | ConvertTo-Json -Depth 20 -Compress } |
                osinfo jsonrpc 2>$TestDrive/error.log | ConvertFrom-Json -Depth 30
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive/error.log -Raw)
            $responses | Should -HaveCount ($Operation.Count + 2)
            for ($index = 0; $index -lt $responses.Count; $index++) {
                $responses[$index].jsonrpc | Should -BeExactly '2.0'
                $responses[$index].id | Should -Be $index
            }
            $responses[0].result.protocolVersion | Should -Be 1
            $responses | Select-Object -Skip 1 -First $Operation.Count
        }

        $expected = osinfo | ConvertFrom-Json
    }

    It 'gets, tests, and exports in one process' {
        $responses = @(Invoke-OsInfoRpc -Operation @(
            @{ operation = 'get' }
            @{ operation = 'test'; properties = @{ family = $expected.family } }
            @{ operation = 'test'; properties = @{ version = '0.0.0-nonexistent' } }
            @{ operation = 'export' }
        ))

        $responses | Where-Object error | Should -BeNullOrEmpty
        $responses[0].result.family | Should -BeExactly $expected.family
        $responses[0].result.version | Should -BeExactly $expected.version
        $responses[1].result._inDesiredState | Should -BeTrue
        $responses[2].result._inDesiredState | Should -BeFalse
        $responses[3].result | Should -HaveCount 1
        $responses[3].result[0]._name | Should -Not -BeNullOrEmpty
    }

    It 'returns errors for unsupported operations without corrupting subsequent responses' {
        $responses = @(Invoke-OsInfoRpc -Operation @(
            @{ operation = 'set'; properties = @{ family = $expected.family } }
            @{ operation = 'test'; properties = @{ unknown = $true } }
            @{ operation = 'get' }
        ))

        $responses[0].error.code | Should -Be -32602
        $responses[0].error.message | Should -BeLike '*Unsupported JSON-RPC resource operation: set*'
        $responses[1].error.code | Should -Be -32602
        $responses[1].error.message | Should -Match 'unknown field .unknown.'
        $responses[2].result.family | Should -BeExactly $expected.family
    }
}

Describe 'OSInfo DSC transport integration with reuse <Reuse>' -ForEach @(
    @{ Reuse = 'true' }
    @{ Reuse = 'false' }
) {
    BeforeAll {
        $previousReuse = $env:DSC_RESOURCE_REUSE
        $previousResourcePath = $env:DSC_RESOURCE_PATH
        $previousRestrictedPath = $env:DSC_RESTRICTED_PATH
        $env:DSC_RESTRICTED_PATH = $null
        $env:DSC_RESOURCE_REUSE = $Reuse
        $resourceDirectory = Join-Path $TestDrive 'resources'
        New-Item -Path $resourceDirectory -ItemType Directory | Out-Null
        $manifestPath = Join-Path $PSScriptRoot '../osinfo.dsc.resource.json'
        $manifest = Get-Content -LiteralPath $manifestPath -Raw | ConvertFrom-Json -AsHashtable
        # The exe-home manifest is always discovered, so pin a unique version to select this copy.
        $manifest.version = '99.0.0'
        if ($Reuse -eq 'true') {
            # A JSON-RPC-only manifest proves these tests can't use the executable fallbacks.
            foreach ($operation in 'get', 'test', 'export') {
                $manifest[$operation].Remove('executable')
                $manifest[$operation].Remove('args')
                $manifest[$operation].Remove('input')
            }
        }
        else {
            # An unresolvable JSON-RPC executable proves these tests use the executable fallbacks.
            $manifest.jsonrpc.executable = 'osinfo-jsonrpc-unavailable'
        }
        $manifest | ConvertTo-Json -Depth 20 |
            Set-Content -LiteralPath (Join-Path $resourceDirectory 'osinfo.dsc.resource.json')
        $env:DSC_RESOURCE_PATH = $resourceDirectory
        $expected = osinfo | ConvertFrom-Json
    }

    AfterAll {
        $env:DSC_RESOURCE_REUSE = $previousReuse
        $env:DSC_RESOURCE_PATH = $previousResourcePath
        $env:DSC_RESTRICTED_PATH = $previousRestrictedPath
    }

    It 'supports get, test, and export' {
        $get = dsc resource get -r Microsoft/OSInfo -v '=99.0.0' 2>$TestDrive/error.log | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive/error.log -Raw)
        $get.actualState.family | Should -BeExactly $expected.family

        $json = @{ family = $expected.family } | ConvertTo-Json -Compress
        $test = dsc resource test -r Microsoft/OSInfo -v '=99.0.0' -i $json 2>$TestDrive/error.log | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive/error.log -Raw)
        $test.inDesiredState | Should -BeTrue

        $export = dsc resource export -r Microsoft/OSInfo -v '=99.0.0' 2>$TestDrive/error.log | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive/error.log -Raw)
        $export.resources | Should -HaveCount 1
        $export.resources[0].properties.family | Should -BeExactly $expected.family
    }

    It 'supports multiple instances in a configuration' {
        $configuration = @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
            resources = @(
                @{ name = 'family'; type = 'Microsoft/OSInfo'; requireVersion = '=99.0.0'; properties = @{ family = $expected.family } }
                @{ name = 'version'; type = 'Microsoft/OSInfo'; requireVersion = '=99.0.0'; properties = @{ version = '0.0.0-nonexistent' } }
            )
        } | ConvertTo-Json -Depth 10
        $result = dsc config test -i $configuration 2>$TestDrive/error.log | ConvertFrom-Json -Depth 30
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive/error.log -Raw)
        $result.results | Should -HaveCount 2
        $result.results[0].result.inDesiredState | Should -BeTrue
        $result.results[1].result.inDesiredState | Should -BeFalse
    }
}

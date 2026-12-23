# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

Describe 'Process JSON-RPC operations' {
    BeforeAll {
        function Invoke-ProcessRpc {
            param([hashtable[]]$Operation)

            $requests = @(
                @{
                    jsonrpc = '2.0'
                    id = 0
                    method = 'initialize'
                    params = @{ protocolVersions = @(1) }
                }
                for ($index = 0; $index -lt $Operation.Count; $index++) {
                    $parameters = @{
                        resourceType = 'Microsoft.System/Process'
                        executionType = 'actual'
                    }
                    foreach ($key in $Operation[$index].Keys) {
                        $parameters[$key] = $Operation[$index][$key]
                    }
                    @{
                        jsonrpc = '2.0'
                        id = $index + 1
                        method = 'dsc_invoke'
                        params = $parameters
                    }
                }
                @{ jsonrpc = '2.0'; id = $Operation.Count + 1; method = 'shutdown' }
                @{ jsonrpc = '2.0'; method = 'exit' }
            )
            $responses = $requests | ForEach-Object { $_ | ConvertTo-Json -Depth 20 -Compress } |
                process jsonrpc 2>$TestDrive\error.log | ConvertFrom-Json -Depth 30
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
            $responses | Should -HaveCount ($Operation.Count + 2)
            for ($index = 0; $index -lt $responses.Count; $index++) {
                $responses[$index].jsonrpc | Should -BeExactly '2.0'
                $responses[$index].id | Should -Be $index
            }
            $responses[0].result.protocolVersion | Should -Be 1
            $responses[-1].PSObject.Properties.Name | Should -Contain 'result'
            $responses[-1].result | Should -BeNullOrEmpty
            $responses | Select-Object -Skip 1 -First $Operation.Count
        }
    }

    It 'gets and exports processes in one process' {
        $responses = @(Invoke-ProcessRpc -Operation @(
            @{ operation = 'get'; properties = @{ pid = $PID } }
            @{ operation = 'export'; properties = @{ pid = $PID } }
            @{ operation = 'export' }
        ))

        $responses | Where-Object error | Should -BeNullOrEmpty
        $responses[0].result.pid | Should -Be $PID
        $responses[0].result.name | Should -Not -BeNullOrEmpty
        @($responses[1].result) | Should -HaveCount 1
        $responses[1].result[0].pid | Should -Be $PID
        $responses[2].result.pid | Should -Contain $PID
    }

    It 'returns operation errors without corrupting subsequent responses' {
        $responses = @(Invoke-ProcessRpc -Operation @(
            @{ operation = 'get'; properties = @{ name = 'dsc-no-such-process-cf04a8a2' } }
            @{ operation = 'get'; properties = @{ name = '*' } }
            @{ operation = 'set'; properties = @{ pid = $PID } }
            @{ operation = 'export'; properties = @{ name = 'dsc-no-such-process-cf04a8a2*' } }
            @{ operation = 'get'; properties = @{ pid = $PID } }
        ))

        $responses[0].error.code | Should -Be -32000
        $responses[0].error.message | Should -Match 'No matching process'
        $responses[1].error.code | Should -Be -32602
        $responses[2].error.code | Should -Be -32602
        $responses[3].PSObject.Properties.Name | Should -Contain 'result'
        @($responses[3].result) | Should -HaveCount 0
        $responses[4].result.pid | Should -Be $PID
    }
}

Describe 'Process DSC transport integration with reuse <Reuse>' -ForEach @(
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
        $manifestPath = Join-Path $PSScriptRoot '..\process.dsc.manifests.json'
        $manifests = @((Get-Content -LiteralPath $manifestPath -Raw | ConvertFrom-Json -AsHashtable).resources)
        foreach ($manifest in $manifests) {
            # A unique version keeps DSC from selecting the manifest installed beside dsc.
            $manifest.version = '99.0.0'
            if ($Reuse -eq 'true') {
                # JSON-RPC-only manifests prove these tests can't use the executable fallbacks.
                foreach ($operation in 'get', 'export') {
                    $manifest[$operation].Remove('executable')
                    $manifest[$operation].Remove('args')
                }
            }
        }
        @{ resources = $manifests } | ConvertTo-Json -Depth 20 |
            Set-Content -LiteralPath (Join-Path $resourceDirectory 'process.dsc.manifests.json')
        $env:DSC_RESOURCE_PATH = $resourceDirectory
    }

    AfterAll {
        $env:DSC_RESOURCE_REUSE = $previousReuse
        $env:DSC_RESOURCE_PATH = $previousResourcePath
        $env:DSC_RESTRICTED_PATH = $previousRestrictedPath
    }

    It 'supports get, synthetic test, and filtered export' {
        $json = @{ pid = $PID } | ConvertTo-Json -Compress
        $get = dsc resource get -r Microsoft.System/Process -v '=99.0.0' -i $json 2>$TestDrive\error.log | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
        $get.actualState.pid | Should -Be $PID

        $test = dsc resource test -r Microsoft.System/Process -v '=99.0.0' -i $json 2>$TestDrive\error.log | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
        $test.inDesiredState | Should -BeTrue

        $export = dsc resource export -r Microsoft.System/Process -v '=99.0.0' -i $json 2>$TestDrive\error.log |
            ConvertFrom-Json -Depth 20
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
        $export.resources | Should -HaveCount 1
        $export.resources[0].properties.pid | Should -Be $PID
    }

    It 'supports multiple instances in a configuration' {
        $configuration = @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
            resources = @(
                @{ name = 'first'; type = 'Microsoft.System/Process'; requireVersion = '=99.0.0'; properties = @{ pid = $PID } }
                @{ name = 'second'; type = 'Microsoft.System/Process'; requireVersion = '=99.0.0'; properties = @{ pid = $PID } }
            )
        } | ConvertTo-Json -Depth 20 -Compress

        $result = dsc config get -i $configuration 2>$TestDrive\error.log | ConvertFrom-Json -Depth 30
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
        $result.hadErrors | Should -BeFalse
        $result.results | Should -HaveCount 2
        $result.results.result.actualState.pid | Should -Be @($PID, $PID)
    }

    It 'reports resource errors' {
        '{"name":"dsc-no-such-process-cf04a8a2"}' |
            dsc resource get -r Microsoft.System/Process -v '=99.0.0' -f - 2>$TestDrive\error.log
        $LASTEXITCODE | Should -Not -Be 0
        Get-Content -Raw $TestDrive\error.log | Should -Match 'No matching process'
    }
}

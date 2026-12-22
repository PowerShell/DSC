# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

Describe 'Echo JSON-RPC transport' {
    BeforeAll {
        $resourceType = 'Microsoft.DSC.Debug/Echo'
        $initialize = @{
            jsonrpc = '2.0'; id = 1; method = 'initialize'
            params = @{ protocolVersions = @(1) }
        }
        $shutdown = @{ jsonrpc = '2.0'; id = 99; method = 'shutdown' }
        $exit = @{ jsonrpc = '2.0'; method = 'exit' }

        function New-EchoRequest {
            param(
                [int]$Id,
                [string]$Operation,
                [hashtable]$Properties
            )

            $request = @{
                jsonrpc = '2.0'; id = $Id; method = 'dsc_invoke'
                params = @{ resourceType = $resourceType; operation = $Operation; executionType = 'actual' }
            }
            if ($PSBoundParameters.ContainsKey('Properties')) {
                $request.params.properties = $Properties
            }
            $request
        }
    }

    It 'returns the declared result shapes over one process and applies the same redaction as the CLI' {
        $properties = @{
            output = @(@{ secureString = 'example' }, @{ nested = @{ secureObject = @{ value = 5 } } })
        }
        $visibleProperties = @{ output = @{ secureString = 'example' }; showSecrets = $true }
        $requests = @(
            $initialize
            (New-EchoRequest -Id 2 -Operation schema)
            (New-EchoRequest -Id 3 -Operation get -Properties $properties)
            (New-EchoRequest -Id 4 -Operation get -Properties $visibleProperties)
            (New-EchoRequest -Id 5 -Operation test -Properties $properties)
            (New-EchoRequest -Id 6 -Operation set -Properties $properties)
            (New-EchoRequest -Id 7 -Operation export -Properties $properties)
            $shutdown
            $exit
        )
        $responses = @($requests | ForEach-Object { ConvertTo-Json -InputObject $_ -Compress -Depth 10 } |
            dscecho jsonrpc 2>$TestDrive/error.log | ConvertFrom-Json -AsHashtable)
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $TestDrive/error.log)
        $responses.id | Should -Be @(1, 2, 3, 4, 5, 6, 7, 99)
        $responses[0].result.protocolVersion | Should -Be 1
        ($responses[1].result | ConvertTo-Json -Compress -Depth 20) |
            Should -BeExactly (dscecho | ConvertFrom-Json -AsHashtable | ConvertTo-Json -Compress -Depth 20)
        $responses[2].result.output[0] | Should -BeExactly '<secureValue>'
        $responses[2].result.output[1].nested | Should -BeExactly '<secureValue>'
        $responses[3].result.output | Should -BeExactly 'example'
        foreach ($index in 4, 5, 7) {
            $responses[$index].Contains('result') | Should -BeTrue
            $responses[$index].result | Should -BeNullOrEmpty
        }
        $responses[6].result | Should -HaveCount 1
        ($responses[6].result[0] | ConvertTo-Json -Compress -Depth 10) |
            Should -BeExactly ($responses[2].result | ConvertTo-Json -Compress -Depth 10)
    }

    It 'reports malformed requests and invalid properties without dropping the session' {
        $requests = @(
            (New-EchoRequest -Id 0 -Operation schema)
            $initialize
            (New-EchoRequest -Id 2 -Operation get -Properties @{})
            (New-EchoRequest -Id 3 -Operation export -Properties @{ output = 'after error' })
            $shutdown
            $exit
        )
        $messages = @('not JSON') + @($requests | ForEach-Object { ConvertTo-Json -InputObject $_ -Compress -Depth 10 })
        $responses = @($messages | dscecho jsonrpc 2>$TestDrive/error.log | ConvertFrom-Json -AsHashtable)
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $TestDrive/error.log)
        $responses[0].error.code | Should -Be -32700
        $responses[1].error.code | Should -Be -32600
        $responses[3].id | Should -Be 2
        $responses[3].error.code | Should -Be -32602
        $responses[4].result[0].output | Should -BeExactly 'after error'
    }

    It 'preserves DSC operation results with resource reuse set to <Reuse>' -ForEach @(
        @{ Reuse = 'true' }
        @{ Reuse = 'false' }
    ) {
        $previousReuse = $env:DSC_RESOURCE_REUSE
        try {
            $env:DSC_RESOURCE_REUSE = $Reuse
            $inputJson = '{"output":"echo value"}'
            $errorPath = Join-Path $TestDrive 'error.log'

            $schema = dsc resource schema -r $resourceType 2>$errorPath | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $errorPath)
            $schema.required | Should -Contain 'output'

            $get = dsc resource get -r $resourceType -i $inputJson 2>$errorPath | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $errorPath)
            $get.actualState.output | Should -BeExactly 'echo value'

            $test = dsc resource test -r $resourceType -i $inputJson 2>$errorPath | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $errorPath)
            $test.inDesiredState | Should -BeTrue
            $test.actualState.output | Should -BeExactly 'echo value'

            $set = dsc resource set -r $resourceType -i $inputJson 2>$errorPath | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $errorPath)
            $set.beforeState.output | Should -BeExactly 'echo value'
            $set.afterState.output | Should -BeExactly 'echo value'

            $export = dsc resource export -r $resourceType -i $inputJson 2>$errorPath | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $errorPath)
            $export.resources | Should -HaveCount 1
            $export.resources[0].properties.output | Should -BeExactly 'echo value'
        } finally {
            $env:DSC_RESOURCE_REUSE = $previousReuse
        }
    }
}

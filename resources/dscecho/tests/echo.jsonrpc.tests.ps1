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
        $responses[3].error.message | Should -BeExactly 'Error JSON does not match schema: missing field `output`'
        $responses[4].result[0].output | Should -BeExactly 'after error'
    }

    It 'rejects <Case> with invalid params and keeps the session usable' -ForEach @(
        @{ Case = 'an unsupported resource type'; Field = 'resourceType'; Value = 'Other/Echo'; Message = 'Unsupported Echo JSON-RPC resource type: Other/Echo' }
        @{ Case = 'an unsupported operation'; Field = 'operation'; Value = 'delete'; Message = 'Unsupported Echo JSON-RPC operation: delete' }
        @{ Case = 'missing properties'; Field = 'properties'; Value = $null; Message = 'Echo properties are required.' }
    ) {
        $invalid = New-EchoRequest -Id 2 -Operation get -Properties @{ output = 'value' }
        if ($null -eq $Value) {
            $invalid.params.Remove($Field)
        } else {
            $invalid.params[$Field] = $Value
        }
        $requests = @(
            $initialize
            $invalid
            (New-EchoRequest -Id 3 -Operation get -Properties @{ output = 'after error' })
            $shutdown
            $exit
        )
        $responses = @($requests | ForEach-Object { ConvertTo-Json -InputObject $_ -Compress -Depth 10 } |
            dscecho jsonrpc 2>$TestDrive/error.log | ConvertFrom-Json -AsHashtable)
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $TestDrive/error.log)
        $responses[1].error.code | Should -Be -32602
        $responses[1].error.message | Should -BeExactly $Message
        $responses[2].result.output | Should -BeExactly 'after error'
    }

    It 'selects JSON-RPC from the shipped manifest for every instance in a configuration' {
        $previousReuse = $env:DSC_RESOURCE_REUSE
        try {
            $env:DSC_RESOURCE_REUSE = $null
            $configuration = @{
                '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
                resources = @(
                    @{ name = 'first'; type = $resourceType; properties = @{ output = 'one' } }
                    @{ name = 'second'; type = $resourceType; properties = @{ output = 'two' } }
                )
            } | ConvertTo-Json -Depth 10
            $result = dsc -l trace config get -i $configuration 2>$TestDrive/error.log | ConvertFrom-Json
            $traceLog = Get-Content -Raw $TestDrive/error.log
            $LASTEXITCODE | Should -Be 0 -Because $traceLog
            $result.results.result.actualState.output | Should -Be @('one', 'two')
            $traceLog | Should -Not -Match "Invoking command '[^']*dscecho(\.exe)?' with"
        } finally {
            $env:DSC_RESOURCE_REUSE = $previousReuse
        }
    }

    Context 'DSC operations' {
        BeforeAll {
            # Copy the manifest without executable operations so only the JSON-RPC path can succeed.
            $rpcDirectory = (New-Item -ItemType Directory -Path (Join-Path $TestDrive 'rpc-only')).FullName
            $manifestPath = Join-Path $PSScriptRoot '..' 'echo.dsc.resource.json'
            $manifest = Get-Content -LiteralPath $manifestPath -Raw | ConvertFrom-Json -AsHashtable
            $manifest.version = '99.0.0'
            $manifest.jsonrpc.executable = (Get-Command dscecho -CommandType Application -ErrorAction Stop).Source
            foreach ($operation in 'get', 'set', 'test', 'export') {
                $manifest[$operation] = @{}
            }
            $manifest.schema = @{ command = @{} }
            $manifest | ConvertTo-Json -Depth 10 |
                Set-Content -LiteralPath (Join-Path $rpcDirectory 'echo-rpc.dsc.resource.json')

            function Invoke-EchoOperation {
                param(
                    [string]$Operation,
                    [string]$Version,
                    [switch]$UsesExecutable
                )

                $arguments = @('-l', 'trace', 'resource', $Operation, '-r', $resourceType, '-v', $Version)
                if ($Operation -ne 'schema') {
                    $arguments += @('-i', '{"output":"echo value"}')
                }
                $errorPath = Join-Path $TestDrive 'error.log'
                $output = dsc @arguments 2>$errorPath
                $traceLog = Get-Content -Raw $errorPath
                $LASTEXITCODE | Should -Be 0 -Because $traceLog
                # Executable invocations emit this trace; JSON-RPC requests don't.
                $executablePattern = "Invoking command '[^']*dscecho(\.exe)?' with"
                if ($UsesExecutable) {
                    $traceLog | Should -Match $executablePattern
                } else {
                    $traceLog | Should -Not -Match $executablePattern
                }
                $output | ConvertFrom-Json
            }

            function Assert-EchoOperation {
                param(
                    [string]$Version,
                    [switch]$UsesExecutable
                )

                $common = @{ Version = $Version; UsesExecutable = $UsesExecutable }
                (Invoke-EchoOperation -Operation schema @common).required | Should -Contain 'output'
                (Invoke-EchoOperation -Operation get @common).actualState.output | Should -BeExactly 'echo value'

                $test = Invoke-EchoOperation -Operation test @common
                $test.inDesiredState | Should -BeTrue
                $test.actualState.output | Should -BeExactly 'echo value'

                $set = Invoke-EchoOperation -Operation set @common
                $set.beforeState.output | Should -BeExactly 'echo value'
                $set.afterState.output | Should -BeExactly 'echo value'

                $export = Invoke-EchoOperation -Operation export @common
                $export.resources | Should -HaveCount 1
                $export.resources[0].properties.output | Should -BeExactly 'echo value'
            }
        }

        BeforeEach {
            $previousReuse = $env:DSC_RESOURCE_REUSE
            $previousResourcePath = $env:DSC_RESOURCE_PATH
            # A restricted path takes precedence over DSC_RESOURCE_PATH during discovery.
            $previousRestrictedPath = $env:DSC_RESTRICTED_PATH
            $env:DSC_RESTRICTED_PATH = $null
        }

        AfterEach {
            $env:DSC_RESOURCE_REUSE = $previousReuse
            $env:DSC_RESOURCE_PATH = $previousResourcePath
            $env:DSC_RESTRICTED_PATH = $previousRestrictedPath
        }

        It 'invokes every operation through JSON-RPC with resource reuse set to <Reuse>' -ForEach @(
            @{ Reuse = 'true' }
            @{ Reuse = 'false' }
        ) {
            $env:DSC_RESOURCE_REUSE = $Reuse
            $env:DSC_RESOURCE_PATH = (@($rpcDirectory, $previousResourcePath) | Where-Object { $_ }) -join [IO.Path]::PathSeparator
            Assert-EchoOperation -Version '=99.0.0'
        }

        It 'keeps the executable fallback for every operation when resource reuse is disabled' {
            $env:DSC_RESOURCE_REUSE = 'false'
            Assert-EchoOperation -Version '=1.1.0' -UsesExecutable
        }
    }
}

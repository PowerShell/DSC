# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

Describe 'Environment variable JSON-RPC operations' -Skip:(!$IsWindows) {
    BeforeAll {
        function Invoke-EnvironmentRpc {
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
                        resourceType = 'Microsoft.Windows/EnvironmentVariable'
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
            $messages = @($requests | ForEach-Object { $_ | ConvertTo-Json -Depth 20 -Compress } |
                environment_variable jsonrpc 2>$TestDrive\error.log | ConvertFrom-Json -Depth 30)
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
            # Each invocation sends a debug trace notification before its response.
            $traces = @($messages | Where-Object { $_.PSObject.Properties.Name -contains 'method' })
            $traces | Should -HaveCount $Operation.Count
            $traces.method | Select-Object -Unique | Should -BeExactly 'dsc_trace'
            $responses = @($messages | Where-Object { $_.PSObject.Properties.Name -notcontains 'method' })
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

    BeforeEach {
        $testName = "DSC_Environment_JsonRpc_$([guid]::NewGuid().ToString('N'))"
    }

    AfterEach {
        Remove-ItemProperty -Path 'HKCU:\Environment' -Name $testName -ErrorAction Ignore
        Remove-ItemProperty -Path 'HKCU:\Environment' -Name "${testName}_Path" -ErrorAction Ignore
    }

    It 'sets, reads, tests, and removes a variable in one process' {
        $responses = @(Invoke-EnvironmentRpc -Operation @(
            @{ operation = 'set'; properties = @{ name = $testName; value = 'first' } }
            @{ operation = 'get'; properties = @{ name = $testName } }
            @{ operation = 'test'; properties = @{ name = $testName; value = 'first' } }
            @{ operation = 'test'; properties = @{ name = $testName; value = 'second' } }
            @{ operation = 'set'; properties = @{ name = $testName; _exist = $false } }
            @{ operation = 'get'; properties = @{ name = $testName } }
        ))

        $responses | Where-Object error | Should -BeNullOrEmpty
        $responses[0].result.value | Should -BeExactly 'first'
        $responses[1].result.value | Should -BeExactly 'first'
        $responses[1].result.scope | Should -BeExactly 'currentUser'
        $responses[2].result.actualState._inDesiredState | Should -BeTrue
        $responses[2].result.diff | Should -BeNullOrEmpty
        $responses[3].result.actualState._inDesiredState | Should -BeFalse
        $responses[3].result.actualState.value | Should -BeExactly 'first'
        $responses[3].result.diff | Should -Be @('value')
        $responses[4].result._exist | Should -BeFalse
        $responses[5].result._exist | Should -BeFalse
        Get-ItemProperty -Path 'HKCU:\Environment' -Name $testName -ErrorAction Ignore |
            Should -BeNullOrEmpty
    }

    It 'manages path and list resource types' {
        $pathName = "${testName}_Path"
        $responses = @(Invoke-EnvironmentRpc -Operation @(
            @{
                resourceType = 'Microsoft.Windows/EnvironmentPathVariable'
                operation = 'set'
                properties = @{ name = $pathName; value = @('one', 'two'); delimiter = '::' }
            }
            @{
                resourceType = 'Microsoft.Windows/EnvironmentPathVariable'
                operation = 'test'
                properties = @{ name = $pathName; value = @('two'); delimiter = '::'; setAction = 'append' }
            }
            @{
                resourceType = 'Microsoft.Windows/EnvironmentVariableList'
                operation = 'set'
                properties = @{ environmentVariables = @(@{ name = $testName; value = 'listed' }) }
            }
            @{
                resourceType = 'Microsoft.Windows/EnvironmentVariableList'
                operation = 'test'
                properties = @{ environmentVariables = @(
                    @{ name = $testName; value = 'other' }
                    @{ name = $pathName; value = @('one', 'two'); delimiter = '::' }
                ) }
            }
        ))

        $responses | Where-Object error | Should -BeNullOrEmpty
        (ConvertTo-Json -InputObject $responses[0].result.value -Compress) | Should -BeExactly '["one","two"]'
        Get-ItemPropertyValue -Path 'HKCU:\Environment' -Name $pathName | Should -BeExactly 'one::two'
        $responses[1].result.actualState._inDesiredState | Should -BeTrue
        $responses[1].result.diff | Should -BeNullOrEmpty
        $responses[2].result.environmentVariables[0].value | Should -BeExactly 'listed'
        $responses[3].result.actualState._inDesiredState | Should -BeFalse
        $responses[3].result.actualState.environmentVariables | Should -HaveCount 2
        $responses[3].result.diff | Should -Be @('environmentVariables')
    }

    It 'exports each resource type with and without a filter' {
        Set-ItemProperty -Path 'HKCU:\Environment' -Name $testName -Value 'exported' -Type String

        $responses = @(Invoke-EnvironmentRpc -Operation @(
            @{ operation = 'export'; properties = @{ name = $testName } }
            @{ operation = 'export' }
            @{
                resourceType = 'Microsoft.Windows/EnvironmentPathVariable'
                operation = 'export'
                properties = @{ name = $testName; delimiter = ';' }
            }
            @{
                resourceType = 'Microsoft.Windows/EnvironmentVariableList'
                operation = 'export'
                properties = @{ environmentVariables = @(@{ name = $testName }) }
            }
        ))

        $responses | Where-Object error | Should -BeNullOrEmpty
        $responses[0].result | Should -HaveCount 1
        $responses[0].result[0].value | Should -BeExactly 'exported'
        ($responses[1].result | Where-Object name -EQ $testName).value | Should -BeExactly 'exported'
        (ConvertTo-Json -InputObject $responses[2].result[0].value -Compress) | Should -BeExactly '["exported"]'
        $responses[3].result | Should -HaveCount 1
        $responses[3].result[0].environmentVariables[0].value | Should -BeExactly 'exported'
    }

    It 'returns errors without corrupting subsequent responses' {
        $responses = @(Invoke-EnvironmentRpc -Operation @(
            @{ operation = 'set'; properties = @{ name = $testName } }
            @{ operation = 'set'; executionType = 'whatIf'; properties = @{ name = $testName; value = 'preview' } }
            @{ operation = 'delete'; properties = @{ name = $testName } }
            @{ resourceType = 'Microsoft.Windows/Registry'; operation = 'get'; properties = @{ name = $testName } }
            @{ operation = 'get'; properties = @{ name = $testName } }
        ))

        foreach ($index in 0..3) {
            $responses[$index].error.code | Should -Be -32602
            $responses[$index].error.message | Should -Not -BeNullOrEmpty
            $responses[$index].PSObject.Properties.Name | Should -Not -Contain 'result'
        }
        $responses[4].result._exist | Should -BeFalse
        Get-ItemProperty -Path 'HKCU:\Environment' -Name $testName -ErrorAction Ignore |
            Should -BeNullOrEmpty
    }
}

Describe 'Environment variable DSC transport integration with reuse <Reuse>' -Skip:(!$IsWindows) -ForEach @(
    @{ Reuse = 'true' }
    @{ Reuse = 'false' }
) {
    BeforeAll {
        $previousReuse = $env:DSC_RESOURCE_REUSE
        $previousResourcePath = $env:DSC_RESOURCE_PATH
        $previousRestrictedPath = $env:DSC_RESTRICTED_PATH
        $previousReuseForbidden = $env:DSC_RESOURCE_REUSE_FORBIDDEN
        $env:DSC_RESOURCE_REUSE = $Reuse
        # An inherited value would disable reuse regardless of DSC_RESOURCE_REUSE.
        $env:DSC_RESOURCE_REUSE_FORBIDDEN = $null
        # DSC_RESTRICTED_PATH takes precedence and would hide the copied manifests.
        $env:DSC_RESTRICTED_PATH = $null
        $resourceDirectory = Join-Path $TestDrive 'resources'
        New-Item -Path $resourceDirectory -ItemType Directory | Out-Null
        $manifestPath = Join-Path $PSScriptRoot '..\environment_variable.dsc.manifests.json'
        $manifests = @((Get-Content -LiteralPath $manifestPath -Raw | ConvertFrom-Json -AsHashtable).resources)
        foreach ($manifest in $manifests) {
            # A unique version keeps DSC from selecting the manifests installed with the executable.
            $manifest.version = '99.0.0'
            if ($Reuse -eq 'true') {
                # JSON-RPC-only manifests prove these tests can't use the executable fallbacks.
                # Without reuse, DSC uses the retained executable operations instead.
                foreach ($operation in 'get', 'set', 'test', 'export') {
                    $manifest[$operation].Remove('executable')
                    $manifest[$operation].Remove('args')
                }
            }
        }
        @{ resources = $manifests } | ConvertTo-Json -Depth 20 |
            Set-Content -LiteralPath (Join-Path $resourceDirectory 'environment_variable.dsc.manifests.json')
        $env:DSC_RESOURCE_PATH = $resourceDirectory
    }

    BeforeEach {
        $testName = "DSC_Environment_JsonRpc_$([guid]::NewGuid().ToString('N'))"
        $json = @{ name = $testName; value = 'desired' } | ConvertTo-Json -Compress
    }

    AfterEach {
        Remove-ItemProperty -Path 'HKCU:\Environment' -Name $testName -ErrorAction Ignore
    }

    AfterAll {
        $env:DSC_RESOURCE_REUSE = $previousReuse
        $env:DSC_RESOURCE_PATH = $previousResourcePath
        $env:DSC_RESTRICTED_PATH = $previousRestrictedPath
        $env:DSC_RESOURCE_REUSE_FORBIDDEN = $previousReuseForbidden
    }

    It 'supports set, test, get, and export' {
        $set = dsc resource set -r Microsoft.Windows/EnvironmentVariable -v '=99.0.0' -i $json 2>$TestDrive\error.log |
            ConvertFrom-Json -Depth 20
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
        $set.afterState.value | Should -BeExactly 'desired'

        $test = dsc resource test -r Microsoft.Windows/EnvironmentVariable -v '=99.0.0' -i $json 2>$TestDrive\error.log |
            ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
        $test.inDesiredState | Should -BeTrue

        $get = dsc resource get -r Microsoft.Windows/EnvironmentVariable -v '=99.0.0' -i $json 2>$TestDrive\error.log |
            ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
        $get.actualState.value | Should -BeExactly 'desired'

        $filter = @{ name = $testName } | ConvertTo-Json -Compress
        $export = dsc resource export -r Microsoft.Windows/EnvironmentVariable -v '=99.0.0' -i $filter 2>$TestDrive\error.log |
            ConvertFrom-Json -Depth 20
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
        $export.resources | Should -HaveCount 1
        $export.resources[0].properties.value | Should -BeExactly 'desired'
    }

    It 'supports configuration what-if and multiple instances' {
        $configuration = @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
            resources = @(
                @{
                    name = 'scalar'
                    type = 'Microsoft.Windows/EnvironmentVariable'
                    requireVersion = '=99.0.0'
                    properties = @{ name = $testName; value = 'desired' }
                }
                @{
                    name = 'list'
                    type = 'Microsoft.Windows/EnvironmentVariableList'
                    requireVersion = '=99.0.0'
                    properties = @{ environmentVariables = @(@{ name = $testName; value = 'desired' }) }
                }
            )
        } | ConvertTo-Json -Depth 20 -Compress

        $preview = dsc config set --what-if -i $configuration 2>$TestDrive\error.log | ConvertFrom-Json -Depth 30
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
        $preview.hadErrors | Should -BeFalse
        $preview.results | Should -HaveCount 2
        Get-ItemProperty -Path 'HKCU:\Environment' -Name $testName -ErrorAction Ignore |
            Should -BeNullOrEmpty

        $set = dsc config set -i $configuration 2>$TestDrive\error.log | ConvertFrom-Json -Depth 30
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
        $set.hadErrors | Should -BeFalse
        $set.results[0].result.afterState.value | Should -BeExactly 'desired'
        Get-ItemPropertyValue -Path 'HKCU:\Environment' -Name $testName | Should -BeExactly 'desired'
    }

    It 'reuses one process for instances of the same type' -Skip:($Reuse -ne 'true') {
        $configuration = @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
            resources = @(
                foreach ($suffix in 'first', 'second') {
                    @{
                        name = $suffix
                        type = 'Microsoft.Windows/EnvironmentVariable'
                        requireVersion = '=99.0.0'
                        properties = @{ name = "${testName}_$suffix" }
                    }
                }
            )
        } | ConvertTo-Json -Depth 20 -Compress

        $tracePath = Join-Path $TestDrive 'reuse-trace.jsonl'
        $result = dsc --trace-level debug --trace-format json config get -i $configuration 2>$tracePath |
            ConvertFrom-Json -Depth 30
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $tracePath -Raw)
        $result.hadErrors | Should -BeFalse
        $invocations = @(Get-Content -LiteralPath $tracePath |
            ForEach-Object { try { $_ | ConvertFrom-Json } catch { } } |
            Where-Object { $_.fields.message -like 'Invoking JSON-RPC get for Microsoft.Windows/EnvironmentVariable*' })
        $invocations | Should -HaveCount 2 -Because (Get-Content -LiteralPath $tracePath -Raw)
        @($invocations.fields.pid | Select-Object -Unique) | Should -HaveCount 1
    }
}

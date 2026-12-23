# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

BeforeDiscovery {
    $isAdmin = if ($IsWindows) {
        $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
        $principal = [Security.Principal.WindowsPrincipal]$identity
        $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
    }
    else {
        $false
    }
}

Describe 'User rights assignment JSON-RPC operations' -Skip:(!$IsWindows) {
    BeforeAll {
        $resourceType = 'Microsoft.Windows/UserRightsAssignment'
        # SeDenyBatchLogonRight is unassigned by default and denying batch logon to the test
        # accounts below has no effect on a running system.
        $testRight = 'SeDenyBatchLogonRight'
        $guests = 'BUILTIN\Guests'
        $anonymous = 'NT AUTHORITY\ANONYMOUS LOGON'

        function Invoke-UserRightRpc {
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
                        resourceType = $resourceType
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
                windows_security_policy jsonrpc 2>$TestDrive\error.log | ConvertFrom-Json -Depth 30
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

    It 'rejects invalid requests without ending the session' {
        $responses = @(Invoke-UserRightRpc -Operation @(
            @{ operation = 'delete'; properties = @{ right = $testRight } }
            @{ operation = 'get'; resourceType = 'Microsoft.Windows/Registry'; properties = @{ right = $testRight } }
            @{ operation = 'get'; properties = @{ right = $testRight; bogus = 1 } }
            @{ operation = 'export'; properties = @{ right = $testRight } }
        ))

        foreach ($response in $responses) {
            $response.error.code | Should -Be -32602
            $response.PSObject.Properties.Name | Should -Not -Contain 'result'
        }
    }

    It 'rejects options after the jsonrpc command' {
        $null = windows_security_policy jsonrpc --input '{}' 2>$TestDrive\error.log
        $LASTEXITCODE | Should -Be 1
        Get-Content -LiteralPath $TestDrive\error.log -Raw | Should -Match "Unknown option: '--input'"
    }

    Context 'Without elevation' -Skip:($isAdmin) {
        It 'returns the elevation error as a JSON-RPC error' {
            $responses = @(Invoke-UserRightRpc -Operation @(
                @{ operation = 'get'; properties = @{ right = $testRight } }
            ))

            $responses[0].error.code | Should -Be -32000
            $responses[0].error.message | Should -Match 'requires elevation'
        }
    }

    Context 'With elevation' -Skip:(!$isAdmin) {
        BeforeAll {
            $out = windows_security_policy get user-right --input (@{ right = $testRight } | ConvertTo-Json -Compress) 2>$TestDrive\error.log
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
            $script:originalState = $out | ConvertFrom-Json
        }

        AfterAll {
            if ($script:originalState) {
                $json = @{ right = $testRight; identity = @($script:originalState.identity) } | ConvertTo-Json -Compress
                $null = windows_security_policy set user-right --input $json 2>$TestDrive\error.log
                $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
            }
        }

        It 'sets, previews, tests, reads, and exports in one process' {
            $responses = @(Invoke-UserRightRpc -Operation @(
                @{ operation = 'set'; properties = @{ right = $testRight; identity = @($guests) } }
                @{
                    operation = 'set'
                    executionType = 'whatIf'
                    properties = @{ right = $testRight; identity = @($anonymous); setAction = 'add' }
                }
                @{ operation = 'test'; properties = @{ right = $testRight; identity = @($guests) } }
                @{ operation = 'test'; properties = @{ right = $testRight; identity = @($anonymous) } }
                @{ operation = 'get'; properties = @{ right = $testRight } }
                @{ operation = 'export' }
                @{ operation = 'get'; properties = @{ right = 'SeNotARight' } }
            ))

            $responses | Select-Object -First 6 | Where-Object error | Should -BeNullOrEmpty
            @($responses[0].result.identity) | Should -Be @($guests)
            @($responses[1].result.identity | Sort-Object) | Should -Be @($guests, $anonymous | Sort-Object)
            $responses[1].result._metadata.whatIf | Should -Not -BeNullOrEmpty
            $responses[2].result.actualState._inDesiredState | Should -BeTrue
            @($responses[2].result.diff) | Should -HaveCount 0
            $responses[3].result.actualState._inDesiredState | Should -BeFalse
            @($responses[3].result.diff) | Should -Be @('identity')
            @($responses[4].result.identity) | Should -Be @($guests)
            ($responses[5].result | Where-Object right -EQ $testRight).identity | Should -Be @($guests)
            $responses[6].error.code | Should -Be -32000
            $responses[6].error.message | Should -Match 'Unknown user right'
        }
    }
}

Describe 'User rights assignment DSC transport integration with reuse <Reuse>' -Skip:(!$IsWindows) -ForEach @(
    @{ Reuse = 'true' }
    @{ Reuse = 'false' }
) {
    BeforeAll {
        $resourceType = 'Microsoft.Windows/UserRightsAssignment'
        $testRight = 'SeDenyBatchLogonRight'
        $guests = 'BUILTIN\Guests'
        $anonymous = 'NT AUTHORITY\ANONYMOUS LOGON'
        $previousReuse = $env:DSC_RESOURCE_REUSE
        $previousResourcePath = $env:DSC_RESOURCE_PATH
        $previousRestrictedPath = $env:DSC_RESTRICTED_PATH
        # The restricted path takes precedence over DSC_RESOURCE_PATH.
        $env:DSC_RESTRICTED_PATH = $null
        $env:DSC_RESOURCE_REUSE = $Reuse
        $resourceDirectory = Join-Path $TestDrive 'resources'
        New-Item -Path $resourceDirectory -ItemType Directory | Out-Null
        $manifestPath = Join-Path $PSScriptRoot '..\windows_security_policy.dsc.manifests.json'
        $manifests = @((Get-Content -LiteralPath $manifestPath -Raw | ConvertFrom-Json -AsHashtable).resources)
        # A unique version keeps the installed manifest next to dsc from being selected instead.
        $version = '99.0.0'
        foreach ($manifest in $manifests) {
            $manifest.version = $version
        }
        if ($Reuse -eq 'true') {
            foreach ($manifest in $manifests) {
                # JSON-RPC-only manifests prove these tests can't use the executable fallbacks.
                foreach ($operation in 'get', 'set', 'test', 'export') {
                    $manifest[$operation].Remove('executable')
                    $manifest[$operation].Remove('args')
                }
            }
        }
        @{ resources = $manifests } | ConvertTo-Json -Depth 20 |
            Set-Content -LiteralPath (Join-Path $resourceDirectory 'windows_security_policy.dsc.manifests.json')
        $env:DSC_RESOURCE_PATH = $resourceDirectory
    }

    AfterAll {
        $env:DSC_RESOURCE_REUSE = $previousReuse
        $env:DSC_RESOURCE_PATH = $previousResourcePath
        $env:DSC_RESTRICTED_PATH = $previousRestrictedPath
    }

    Context 'With elevation' -Skip:(!$isAdmin) {
        BeforeAll {
            $json = @{ right = $testRight } | ConvertTo-Json -Compress
            $out = dsc resource get -r $resourceType -v "=$version" -i $json 2>$TestDrive\error.log
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
            $script:originalState = ($out | ConvertFrom-Json).actualState
        }

        AfterAll {
            if ($script:originalState) {
                $json = @{ right = $testRight; identity = @($script:originalState.identity) } | ConvertTo-Json -Compress
                $null = dsc resource set -r $resourceType -v "=$version" -i $json 2>$TestDrive\error.log
                $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
            }
        }

        It 'supports set, test, get, and export' {
            $json = @{ right = $testRight; identity = @($guests) } | ConvertTo-Json -Compress
            $set = dsc resource set -r $resourceType -v "=$version" -i $json 2>$TestDrive\error.log | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
            @($set.afterState.identity) | Should -Be @($guests)

            $test = dsc resource test -r $resourceType -v "=$version" -i $json 2>$TestDrive\error.log | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
            $test.inDesiredState | Should -BeTrue

            $mismatch = @{ right = $testRight; identity = @($anonymous) } | ConvertTo-Json -Compress
            $test = dsc resource test -r $resourceType -v "=$version" -i $mismatch 2>$TestDrive\error.log | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
            $test.inDesiredState | Should -BeFalse
            @($test.differingProperties) | Should -Be @('identity')

            $get = dsc resource get -r $resourceType -v "=$version" -i $json 2>$TestDrive\error.log | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
            @($get.actualState.identity) | Should -Be @($guests)

            $export = dsc resource export -r $resourceType -v "=$version" 2>$TestDrive\error.log | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
            ($export.resources.properties | Where-Object right -EQ $testRight).identity | Should -Be @($guests)
        }

        It 'supports configuration what-if and multiple instances' {
            $null = dsc resource set -r $resourceType -v "=$version" -i (@{ right = $testRight; identity = @($guests) } | ConvertTo-Json -Compress) 2>$TestDrive\error.log
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
            $configuration = @{
                '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
                resources = @(
                    @{
                        name = 'add'
                        type = $resourceType
                        requireVersion = "=$version"
                        properties = @{ right = $testRight; identity = @($anonymous); setAction = 'add' }
                    }
                    @{
                        name = 'read'
                        type = $resourceType
                        requireVersion = "=$version"
                        properties = @{ right = 'SeDenyServiceLogonRight'; identity = @(); setAction = 'add' }
                    }
                )
            } | ConvertTo-Json -Depth 20 -Compress

            $preview = dsc config set --what-if -i $configuration 2>$TestDrive\error.log | ConvertFrom-Json -Depth 30
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
            $preview.hadErrors | Should -BeFalse
            $preview.results | Should -HaveCount 2
            @($preview.results[0].result.afterState.identity | Sort-Object) | Should -Be @($guests, $anonymous | Sort-Object)

            $get = dsc resource get -r $resourceType -v "=$version" -i (@{ right = $testRight } | ConvertTo-Json -Compress) 2>$TestDrive\error.log | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
            @($get.actualState.identity) | Should -Be @($guests)
        }
    }
}

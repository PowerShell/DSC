# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

BeforeDiscovery {
    $isElevated = if ($IsWindows) {
        ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole(
            [Security.Principal.WindowsBuiltInRole]::Administrator)
    } else {
        $false
    }
    $hasNetSecurity = @(
        'Get-NetFirewallRule'
        'New-NetFirewallRule'
        'Remove-NetFirewallRule'
    ).Where({ $null -eq (Get-Command $_ -ErrorAction SilentlyContinue) }).Count -eq 0
}

Describe 'FirewallRuleList JSON-RPC operations' -Skip:(!$IsWindows) {
    BeforeAll {
        $resourceType = 'Microsoft.Windows/FirewallRuleList'
        $testRuleName = "DSC-WindowsFirewall-JsonRpc-Test-$([guid]::NewGuid())"

        function Invoke-FirewallRpc {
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
                windows_firewall jsonrpc 2>$TestDrive\error.log | ConvertFrom-Json -Depth 30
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

    AfterAll {
        if (Get-Command Remove-NetFirewallRule -ErrorAction SilentlyContinue) {
            Remove-NetFirewallRule -DisplayName $testRuleName -ErrorAction SilentlyContinue
        }
    }

    It 'gets and exports rules in one process' {
        $responses = @(Invoke-FirewallRpc -Operation @(
            @{ operation = 'get'; properties = @{ rules = @(@{ name = 'DSC-Missing-FirewallRule' }) } }
            @{ operation = 'export' }
            @{ operation = 'get'; properties = @{ rules = @() } }
        ))

        $responses | Where-Object error | Should -BeNullOrEmpty
        $responses[0].result.rules[0].name | Should -BeExactly 'DSC-Missing-FirewallRule'
        $responses[0].result.rules[0]._exist | Should -BeFalse
        $responses[1].result | Should -HaveCount 1
        $responses[1].result[0].rules | Should -Not -BeNullOrEmpty
        $responses[2].result.rules | Should -BeNullOrEmpty
    }

    It 'returns operation errors without corrupting subsequent responses' {
        $responses = @(Invoke-FirewallRpc -Operation @(
            @{ operation = 'get'; properties = @{ rules = @(@{ enabled = $true }) } }
            @{ operation = 'test'; properties = @{ rules = @() } }
            @{ operation = 'export'; properties = @{ rules = @() } }
            @{ operation = 'get'; resourceType = 'Microsoft.Windows/Registry'; properties = @{ rules = @() } }
            @{ operation = 'get'; properties = @{ rules = @() } }
        ))

        foreach ($index in 0..3) {
            $responses[$index].error.code | Should -Be -32602
        }
        $responses[4].PSObject.Properties.Name | Should -Not -Contain 'error'
    }

    It 'previews, creates, and removes a rule in one process' -Skip:(!$isElevated -or !$hasNetSecurity) {
        $desired = @{ name = $testRuleName; direction = 'Inbound'; action = 'Allow'; protocol = 6; localPorts = '32789' }
        $responses = @(Invoke-FirewallRpc -Operation @(
            @{ operation = 'set'; executionType = 'whatIf'; properties = @{ rules = @($desired) } }
            @{ operation = 'get'; properties = @{ rules = @(@{ name = $testRuleName }) } }
            @{ operation = 'set'; properties = @{ rules = @($desired) } }
            @{ operation = 'get'; properties = @{ rules = @(@{ name = $testRuleName }) } }
            @{ operation = 'set'; properties = @{ rules = @(@{ name = $testRuleName; _exist = $false }) } }
            @{ operation = 'get'; properties = @{ rules = @(@{ name = $testRuleName }) } }
        ))

        $responses | Where-Object error | Should -BeNullOrEmpty
        $responses[0].result.rules[0]._metadata.whatIf | Should -Not -BeNullOrEmpty
        $responses[1].result.rules[0]._exist | Should -BeFalse
        $responses[2].result.rules[0].localPorts | Should -BeExactly '32789'
        $responses[3].result.rules[0].PSObject.Properties.Name | Should -Not -Contain '_exist'
        $responses[4].result.rules[0]._exist | Should -BeFalse
        $responses[5].result.rules[0]._exist | Should -BeFalse
        Get-NetFirewallRule -DisplayName $testRuleName -ErrorAction SilentlyContinue | Should -BeNullOrEmpty
    }

    It 'previews updating and removing an existing rule without changing it' -Skip:(!$isElevated -or !$hasNetSecurity) {
        $desired = @{ name = $testRuleName; direction = 'Inbound'; action = 'Allow'; protocol = 6; localPorts = '32791' }
        $query = @{ operation = 'get'; properties = @{ rules = @(@{ name = $testRuleName }) } }
        $responses = @(Invoke-FirewallRpc -Operation @(
            @{ operation = 'set'; properties = @{ rules = @($desired) } }
            $query
            @{ operation = 'set'; executionType = 'whatIf'; properties = @{ rules = @(@{ name = $testRuleName; localPorts = '32792'; enabled = $false }) } }
            $query
            @{ operation = 'set'; executionType = 'whatIf'; properties = @{ rules = @(@{ name = $testRuleName; _exist = $false }) } }
            $query
        ))

        $responses | Where-Object error | Should -BeNullOrEmpty
        $before = $responses[1].result | ConvertTo-Json -Depth 10 -Compress
        $responses[2].result.rules[0].localPorts | Should -BeExactly '32792'
        $responses[2].result.rules[0].enabled | Should -BeFalse
        $responses[3].result | ConvertTo-Json -Depth 10 -Compress | Should -BeExactly $before
        $responses[4].result.rules[0]._metadata.whatIf | Should -Not -BeNullOrEmpty
        $responses[5].result | ConvertTo-Json -Depth 10 -Compress | Should -BeExactly $before
        $responses[5].result.rules[0].localPorts | Should -BeExactly '32791'
        Get-NetFirewallRule -DisplayName $testRuleName | Should -Not -BeNullOrEmpty
    }
}

Describe 'FirewallRuleList DSC transport integration with reuse <Reuse>' -Skip:(!$IsWindows) -ForEach @(
    @{ Reuse = 'true' }
    @{ Reuse = 'false' }
) {
    BeforeAll {
        $resourceType = 'Microsoft.Windows/FirewallRuleList'
        $testRuleName = "DSC-WindowsFirewall-JsonRpc-Transport-Test-$([guid]::NewGuid())"
        $previousReuse = $env:DSC_RESOURCE_REUSE
        $previousResourcePath = $env:DSC_RESOURCE_PATH
        $previousRestrictedPath = $env:DSC_RESTRICTED_PATH
        # The restricted path takes precedence over DSC_RESOURCE_PATH and would hide the fixture.
        $env:DSC_RESTRICTED_PATH = $null
        $env:DSC_RESOURCE_REUSE = $Reuse
        $resourceDirectory = Join-Path $TestDrive 'resources'
        New-Item -Path $resourceDirectory -ItemType Directory | Out-Null
        $manifestPath = Join-Path $PSScriptRoot '..\windows_firewall.dsc.resource.json'
        $manifest = Get-Content -LiteralPath $manifestPath -Raw | ConvertFrom-Json -AsHashtable
        # A unique version keeps DSC from selecting the manifest installed beside the executable.
        $manifest.version = '99.0.0'
        $requireVersion = '=99.0.0'
        if ($Reuse -eq 'true') {
            # A JSON-RPC-only manifest proves these tests can't use the executable fallbacks.
            foreach ($operation in 'get', 'set', 'export') {
                $manifest[$operation].Remove('executable')
                $manifest[$operation].Remove('args')
            }
        }
        $manifest | ConvertTo-Json -Depth 20 |
            Set-Content -LiteralPath (Join-Path $resourceDirectory 'windows_firewall.dsc.resource.json')
        $env:DSC_RESOURCE_PATH = $resourceDirectory
    }

    AfterAll {
        $env:DSC_RESOURCE_REUSE = $previousReuse
        $env:DSC_RESOURCE_PATH = $previousResourcePath
        $env:DSC_RESTRICTED_PATH = $previousRestrictedPath
        if (Get-Command Remove-NetFirewallRule -ErrorAction SilentlyContinue) {
            Remove-NetFirewallRule -DisplayName $testRuleName -ErrorAction SilentlyContinue
        }
    }

    It 'supports standalone get and export' {
        $inputJson = @{ rules = @(@{ name = 'DSC-Missing-FirewallRule' }) } | ConvertTo-Json -Depth 5 -Compress
        $get = dsc resource get -r $resourceType --version $requireVersion -i $inputJson 2>$TestDrive\error.log | ConvertFrom-Json -Depth 20
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
        $get.actualState.rules[0]._exist | Should -BeFalse

        $export = dsc resource export -r $resourceType --version $requireVersion 2>$TestDrive\error.log | ConvertFrom-Json -Depth 20
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
        $export.resources | Should -HaveCount 1
        $export.resources[0].properties.rules | Should -Not -BeNullOrEmpty
    }

    It 'supports configuration what-if and set' -Skip:(!$isElevated -or !$hasNetSecurity) {
        $properties = @{
            rules = @(@{ name = $testRuleName; direction = 'Inbound'; action = 'Allow'; protocol = 6; localPorts = '32790' })
        }
        $configuration = @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
            resources = @(@{ name = 'firewall'; type = $resourceType; requireVersion = $requireVersion; properties = $properties })
        } | ConvertTo-Json -Depth 20 -Compress

        $preview = dsc config set --what-if -i $configuration 2>$TestDrive\error.log | ConvertFrom-Json -Depth 30
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
        $preview.hadErrors | Should -BeFalse
        $preview.results[0].result.afterState.rules[0].name | Should -BeExactly $testRuleName
        Get-NetFirewallRule -DisplayName $testRuleName -ErrorAction SilentlyContinue | Should -BeNullOrEmpty

        $set = dsc config set -i $configuration 2>$TestDrive\error.log | ConvertFrom-Json -Depth 30
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
        $set.hadErrors | Should -BeFalse
        $set.results[0].result.afterState.rules[0].localPorts | Should -BeExactly '32790'
        Get-NetFirewallRule -DisplayName $testRuleName | Should -Not -BeNullOrEmpty
    }
}

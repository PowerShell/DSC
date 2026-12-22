# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

Describe 'Windows audit policy JSON-RPC operations' -Skip:(!$IsWindows) {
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

    BeforeAll {
        $logonGuid = '{0CCE9215-69AE-11D9-BED3-505054503030}'

        function Invoke-AuditPolicyRpc {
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
                        resourceType  = 'Microsoft.Windows/AuditPolicy'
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
                windows_audit_policy jsonrpc 2>$TestDrive\error.log | ConvertFrom-Json -Depth 30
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

    Context 'Protocol validation' {
        It 'Rejects <Name> and keeps serving' -TestCases @(
            @{ Name = 'an unknown resource type'; Operation = @{ resourceType = 'Microsoft.Windows/Registry'; operation = 'get'; properties = @{ subcategory = 'Logon' } } }
            @{ Name = 'an undeclared operation'; Operation = @{ operation = 'test'; properties = @{ subcategory = 'Logon' } } }
            @{ Name = 'missing properties'; Operation = @{ operation = 'get' } }
            @{ Name = 'unknown properties'; Operation = @{ operation = 'get'; properties = @{ subcategory = 'Logon'; unknown = $true } } }
        ) {
            $responses = @(Invoke-AuditPolicyRpc -Operation @($Operation))
            $responses[0].error.code | Should -Be -32602
            $responses[0].error.message | Should -Not -BeNullOrEmpty
            $responses[0].PSObject.Properties.Name | Should -Not -Contain 'result'
        }

        It 'Fails when the input ends without shutdown and exit' {
            $request = @{ jsonrpc = '2.0'; id = 0; method = 'initialize'; params = @{ protocolVersions = @(1) } }
            $null = $request | ConvertTo-Json -Compress | windows_audit_policy jsonrpc 2>$null
            $LASTEXITCODE | Should -Not -Be 0
        }

        It 'Rejects extra arguments' {
            $null = windows_audit_policy jsonrpc extra 2>$null
            $LASTEXITCODE | Should -Be 1
        }
    }

    Context 'Option operations' {
        It 'Reads an option' {
            $responses = @(Invoke-AuditPolicyRpc -Operation @(
                @{ resourceType = 'Microsoft.Windows/AuditPolicyOption'; operation = 'get'; properties = @{ name = 'CrashOnAuditFail' } }
            ))
            $responses | Where-Object error | Should -BeNullOrEmpty
            $responses[0].result.name | Should -BeExactly 'CrashOnAuditFail'
            $responses[0].result.enabled | Should -BeOfType [bool]
        }

        It 'Exports every option as an array' {
            $responses = @(Invoke-AuditPolicyRpc -Operation @(
                @{ resourceType = 'Microsoft.Windows/AuditPolicyOption'; operation = 'export' }
            ))
            $responses | Where-Object error | Should -BeNullOrEmpty
            $responses[0].result.name | Should -Be @('CrashOnAuditFail', 'FullPrivilegeAuditing', 'AuditBaseObjects', 'AuditBaseDirectories')
        }

        It 'Previews an option change without touching the registry' -Skip:(!$isAdmin) {
            $before = (Get-ItemProperty -Path 'HKLM:\SYSTEM\CurrentControlSet\Control\Lsa' -Name 'AuditBaseDirectories' -ErrorAction SilentlyContinue).AuditBaseDirectories
            $current = @(Invoke-AuditPolicyRpc -Operation @(
                @{ resourceType = 'Microsoft.Windows/AuditPolicyOption'; operation = 'get'; properties = @{ name = 'AuditBaseDirectories' } }
            ))[0].result.enabled
            $responses = @(Invoke-AuditPolicyRpc -Operation @(
                @{
                    resourceType  = 'Microsoft.Windows/AuditPolicyOption'
                    operation     = 'set'
                    executionType = 'whatIf'
                    properties    = @{ name = 'AuditBaseDirectories'; enabled = -not $current }
                }
            ))
            $responses | Where-Object error | Should -BeNullOrEmpty
            $responses[0].result.enabled | Should -Be (-not $current)
            $responses[0].result._metadata.whatIf | Should -Not -BeNullOrEmpty
            (Get-ItemProperty -Path 'HKLM:\SYSTEM\CurrentControlSet\Control\Lsa' -Name 'AuditBaseDirectories' -ErrorAction SilentlyContinue).AuditBaseDirectories |
                Should -Be $before
        }
    }

    Context 'Subcategory operations' -Skip:(!$isAdmin) {
        It 'Gets, previews, and exports in one process' {
            $responses = @(Invoke-AuditPolicyRpc -Operation @(
                @{ operation = 'get'; properties = @{ subcategory = $logonGuid } }
                @{ operation = 'export' }
                @{ resourceType = 'Microsoft.Windows/AuditPolicyList'; operation = 'get'; properties = @{ policies = @(@{ subcategory = $logonGuid }) } }
                @{ resourceType = 'Microsoft.Windows/AuditPolicyList'; operation = 'export' }
            ))
            $responses | Where-Object error | Should -BeNullOrEmpty
            $responses[0].result.guid | Should -BeExactly $logonGuid
            $responses[0].result.success | Should -BeOfType [bool]
            $responses[1].result.Count | Should -BeGreaterThan 50
            $responses[1].result.guid | Should -Contain $logonGuid
            $responses[2].result.policies | Should -HaveCount 1
            $responses[2].result.policies[0].guid | Should -BeExactly $logonGuid
            $responses[3].result | Should -HaveCount 1
            $responses[3].result[0].policies.Count | Should -Be $responses[1].result.Count
        }

        It 'Previews a subcategory change without applying it' {
            $current = @(Invoke-AuditPolicyRpc -Operation @(
                @{ operation = 'get'; properties = @{ subcategory = $logonGuid } }
            ))[0].result
            $responses = @(Invoke-AuditPolicyRpc -Operation @(
                @{ operation = 'set'; executionType = 'whatIf'; properties = @{ subcategory = $logonGuid; success = -not $current.success } }
                @{ operation = 'get'; properties = @{ subcategory = $logonGuid } }
            ))
            $responses | Where-Object error | Should -BeNullOrEmpty
            $responses[0].result.success | Should -Be (-not $current.success)
            $responses[0].result._metadata.whatIf | Should -Not -BeNullOrEmpty
            $responses[1].result.success | Should -Be $current.success
        }

        It 'Rejects an unknown subcategory as invalid parameters' {
            $responses = @(Invoke-AuditPolicyRpc -Operation @(
                @{ operation = 'get'; properties = @{ subcategory = 'Not A Subcategory' } }
            ))
            $responses[0].error.code | Should -Be -32602
        }
    }

    Context 'DSC engine integration' {
        It 'Gets and exports options through dsc' {
            $out = dsc resource get -r Microsoft.Windows/AuditPolicyOption -i '{"name":"CrashOnAuditFail"}' 2>$TestDrive\error.log
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
            ($out | ConvertFrom-Json).actualState.name | Should -BeExactly 'CrashOnAuditFail'
            $out = dsc resource export -r Microsoft.Windows/AuditPolicyOption 2>$TestDrive\error.log
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
            ($out | ConvertFrom-Json).resources.properties.name | Should -HaveCount 4
        }

        It 'Uses native what-if over JSON-RPC for dsc resource set' -Skip:(!$isAdmin) {
            $current = (dsc resource get -r Microsoft.Windows/AuditPolicy -i (@{ subcategory = $logonGuid } | ConvertTo-Json -Compress) | ConvertFrom-Json).actualState
            $desired = @{ subcategory = $logonGuid; success = -not $current.success } | ConvertTo-Json -Compress
            $out = dsc resource set -r Microsoft.Windows/AuditPolicy -i $desired --what-if 2>$TestDrive\error.log
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
            $result = $out | ConvertFrom-Json
            $result.afterState.success | Should -Be (-not $current.success)
            $result.changedProperties | Should -Contain 'success'
            (dsc resource get -r Microsoft.Windows/AuditPolicy -i (@{ subcategory = $logonGuid } | ConvertTo-Json -Compress) | ConvertFrom-Json).actualState.success |
                Should -Be $current.success
        }
    }
}

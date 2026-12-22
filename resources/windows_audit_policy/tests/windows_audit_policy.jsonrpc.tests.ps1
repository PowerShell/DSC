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
        BeforeAll {
            $previousReuse = $env:DSC_RESOURCE_REUSE
            $previousResourcePath = $env:DSC_RESOURCE_PATH
            $env:DSC_RESOURCE_REUSE = 'true'
            $resourceDirectory = Join-Path $TestDrive 'resources'
            New-Item -Path $resourceDirectory -ItemType Directory | Out-Null
            $manifestPath = Join-Path $PSScriptRoot '..\windows_audit_policy.dsc.manifests.json'
            $manifests = @((Get-Content -LiteralPath $manifestPath -Raw | ConvertFrom-Json -AsHashtable).resources)
            foreach ($manifest in $manifests) {
                # The shipped manifest in the DSC executable directory is always discovered, so these
                # uniquely versioned, JSON-RPC-only copies prove the executable fallbacks can't be used.
                $manifest.version = '99.0.0'
                foreach ($operation in 'get', 'set', 'export') {
                    $manifest[$operation].Remove('executable')
                    $manifest[$operation].Remove('args')
                }
            }
            @{ resources = $manifests } | ConvertTo-Json -Depth 30 |
                Set-Content -LiteralPath (Join-Path $resourceDirectory 'windows_audit_policy.dsc.manifests.json')
            $env:DSC_RESOURCE_PATH = $resourceDirectory

            function Invoke-Dsc {
                param([string[]]$Arguments)
                $out = dsc resource @Arguments -v '=99.0.0' 2>$TestDrive\error.log
                $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
                $out | ConvertFrom-Json -Depth 30
            }
        }

        AfterAll {
            $env:DSC_RESOURCE_REUSE = $previousReuse
            $env:DSC_RESOURCE_PATH = $previousResourcePath
        }

        It 'Discovers the JSON-RPC-only manifests' {
            $resources = dsc resource list 'Microsoft.Windows/AuditPolicy*' 2>$null | ConvertFrom-Json
            $resources | Where-Object version -EQ '99.0.0' | Should -HaveCount 3
        }

        It 'Gets and exports options through dsc' {
            $get = Invoke-Dsc -Arguments @('get', '-r', 'Microsoft.Windows/AuditPolicyOption', '-i', '{"name":"CrashOnAuditFail"}')
            $get.actualState.name | Should -BeExactly 'CrashOnAuditFail'
            $get.actualState.enabled | Should -BeOfType [bool]
            $export = Invoke-Dsc -Arguments @('export', '-r', 'Microsoft.Windows/AuditPolicyOption')
            $export.resources.properties.name | Should -HaveCount 4
        }

        It 'Uses native what-if over JSON-RPC for dsc resource set' -Skip:(!$isAdmin) {
            $inputJson = @{ subcategory = $logonGuid } | ConvertTo-Json -Compress
            $current = (Invoke-Dsc -Arguments @('get', '-r', 'Microsoft.Windows/AuditPolicy', '-i', $inputJson)).actualState
            $desired = @{ subcategory = $logonGuid; success = -not $current.success } | ConvertTo-Json -Compress
            $result = Invoke-Dsc -Arguments @('set', '-r', 'Microsoft.Windows/AuditPolicy', '-i', $desired, '--what-if')
            $result.afterState.success | Should -Be (-not $current.success)
            $result.afterState._metadata.whatIf | Should -Not -BeNullOrEmpty
            $result.changedProperties | Should -Contain 'success'
            (Invoke-Dsc -Arguments @('get', '-r', 'Microsoft.Windows/AuditPolicy', '-i', $inputJson)).actualState.success |
                Should -Be $current.success
        }

        It 'Gets and exports a subcategory list through dsc' -Skip:(!$isAdmin) {
            $inputJson = @{ policies = @(@{ subcategory = $logonGuid }) } | ConvertTo-Json -Compress -Depth 5
            $get = Invoke-Dsc -Arguments @('get', '-r', 'Microsoft.Windows/AuditPolicyList', '-i', $inputJson)
            $get.actualState.policies[0].guid | Should -BeExactly $logonGuid
            $export = Invoke-Dsc -Arguments @('export', '-r', 'Microsoft.Windows/AuditPolicyList')
            $export.resources | Should -HaveCount 1
            $export.resources[0].properties.policies.guid | Should -Contain $logonGuid
        }
    }
}

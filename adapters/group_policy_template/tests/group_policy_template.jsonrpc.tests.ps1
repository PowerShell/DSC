# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

Describe 'Microsoft.Adapter/GroupPolicyTemplate JSON-RPC operations' -Skip:(!$IsWindows) {
    BeforeDiscovery {
        # PowerShellExecutionPolicy.admx provides the adapted resource used by these tests.
        $templateMissing = !$IsWindows -or @(
            dsc resource list 'GPO.WindowsComponents/PowerShell' --adapter 'Microsoft.Adapter/GroupPolicyTemplate' |
                ConvertFrom-Json
        ).Count -eq 0
    }

    BeforeAll {
        $adapterType = 'Microsoft.Adapter/GroupPolicyTemplate'
        $resourceType = 'GPO.WindowsComponents/PowerShell'
        $resource = @(dsc resource list $resourceType --adapter $adapterType | ConvertFrom-Json) | Select-Object -First 1

        function Invoke-GroupPolicyRpc {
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
                        context = @{ targetResource = @{ path = $resource.path } }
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
                group_policy_template jsonrpc 2>$TestDrive/error.log | ConvertFrom-Json -Depth 30
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive/error.log -Raw)
            $responses | Should -HaveCount ($Operation.Count + 2)
            for ($index = 0; $index -lt $responses.Count; $index++) {
                $responses[$index].jsonrpc | Should -BeExactly '2.0'
                $responses[$index].id | Should -Be $index
            }
            $responses[0].result.protocolVersion | Should -Be 1
            $responses | Select-Object -Skip 1 -First $Operation.Count
        }
    }

    It 'gets adapted resource state repeatedly in one process' -Skip:$templateMissing {
        $responses = @(Invoke-GroupPolicyRpc -Operation @(
            @{ operation = 'get' }
            @{ operation = 'get'; properties = @{ scope = 'currentUser'; ModuleLogging = @{ state = 'NotConfigured' } } }
        ))

        $responses | Where-Object error | Should -BeNullOrEmpty
        $responses[0].result.scope | Should -BeExactly 'currentUser'
        $responses[0].result.psobject.Properties.Name | Should -Contain 'ModuleLogging'
        $responses[1].result.psobject.Properties.Name | Should -Contain 'ModuleLogging'
        $responses[1].result.psobject.Properties.Name | Should -HaveCount 2
    }

    It 'returns errors without corrupting subsequent responses' -Skip:$templateMissing {
        $responses = @(Invoke-GroupPolicyRpc -Operation @(
            @{ operation = 'test' }
            @{ operation = 'set'; executionType = 'whatIf'; properties = @{} }
            @{ operation = 'get'; context = @{} }
            @{ operation = 'get'; properties = @{ scope = 'invalid' } }
            @{ operation = 'get'; resourceType = 'GPO.Missing/Category' }
            @{ operation = 'get' }
        ))

        foreach ($response in $responses[0..4]) {
            $response.error.code | Should -Be -32602
            $response.error.message | Should -Not -BeNullOrEmpty
        }
        $responses[5].result.scope | Should -BeExactly 'currentUser'
    }

    Context 'Engine invocation without executable fallbacks' -Skip:$templateMissing {
        BeforeAll {
            $previousReuse = $env:DSC_RESOURCE_REUSE
            $previousResourcePath = $env:DSC_RESOURCE_PATH
            $env:DSC_RESOURCE_REUSE = 'true'

            # The exe-home manifest is always discovered, so the copies use a higher version that DSC
            # selects over it, and drop the executable operations so only JSON-RPC can serve them.
            function New-JsonRpcOnlyManifest {
                param([string]$Name, [string]$JsonRpcExecutable = 'group_policy_template')

                $directory = Join-Path $TestDrive $Name
                New-Item -Path $directory -ItemType Directory | Out-Null
                $manifestPath = Join-Path $PSScriptRoot '../group_policy_template.dsc.resource.json'
                $manifest = Get-Content -LiteralPath $manifestPath -Raw | ConvertFrom-Json -AsHashtable
                $manifest.version = '99.0.0'
                $manifest.jsonrpc.executable = $JsonRpcExecutable
                foreach ($operation in 'get', 'set') {
                    $manifest[$operation].Remove('executable')
                    $manifest[$operation].Remove('args')
                }
                $manifest | ConvertTo-Json -Depth 20 |
                    Set-Content -LiteralPath (Join-Path $directory 'group_policy_template.dsc.resource.json')
                $directory
            }

            $jsonRpcDirectory = New-JsonRpcOnlyManifest -Name 'jsonrpc'
            $missingDirectory = New-JsonRpcOnlyManifest -Name 'missing' -JsonRpcExecutable 'group_policy_template_missing'
            $json = @{ ModuleLogging = @{ state = 'NotConfigured' } } | ConvertTo-Json -Compress
        }

        AfterAll {
            $env:DSC_RESOURCE_REUSE = $previousReuse
            $env:DSC_RESOURCE_PATH = $previousResourcePath
        }

        It 'gets and tests an adapted resource over JSON-RPC' {
            $env:DSC_RESOURCE_PATH = $jsonRpcDirectory

            $get = dsc resource get -r $resourceType -i $json 2>$TestDrive/error.log | ConvertFrom-Json -Depth 20
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive/error.log -Raw)
            $get.actualState.scope | Should -BeExactly 'currentUser'
            $get.actualState.ModuleLogging.state | Should -BeIn 'Enabled', 'Disabled', 'NotConfigured'

            $null = dsc resource test -r $resourceType -i $json 2>$TestDrive/error.log
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive/error.log -Raw)
        }

        It 'uses the JSON-RPC-only adapter instead of the executable fallback' {
            # A missing JSON-RPC server must fail; success would mean another adapter manifest served the request.
            $env:DSC_RESOURCE_PATH = $missingDirectory

            $null = dsc resource get -r $resourceType -i $json 2>$TestDrive/error.log
            $LASTEXITCODE | Should -Not -Be 0
        }
    }
}

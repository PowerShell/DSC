# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

Describe 'Microsoft.Adapter/GroupPolicyTemplate JSON-RPC operations' -Skip:(!$IsWindows) {
    BeforeDiscovery {
        # PowerShellExecutionPolicy.admx provides the adapted resource used by these tests. Checking the file
        # rather than adapter discovery keeps discovery failures from silently skipping the tests.
        $templateMissing = !$IsWindows -or
            !(Test-Path -LiteralPath (Join-Path $env:SystemRoot 'PolicyDefinitions/PowerShellExecutionPolicy.admx'))
        $arpTemplateMissing = $templateMissing -or
            !(Test-Path -LiteralPath (Join-Path $env:SystemRoot 'PolicyDefinitions/AddRemovePrograms.admx'))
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
        $resourceType = 'GPO.WindowsComponents/PowerShell'
        $templatePath = Join-Path $env:SystemRoot 'PolicyDefinitions/PowerShellExecutionPolicy.admx'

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
                        context = @{ targetResource = @{ path = $templatePath } }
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
            @{ operation = 'get'; context = @{ targetResource = @{ path = (Join-Path $TestDrive 'missing.admx') } } }
            @{ operation = 'get' }
        ))

        foreach ($response in $responses[0..4]) {
            $response.error.code | Should -Be -32602
            $response.error.message | Should -Not -BeNullOrEmpty
        }
        $responses[5].error.code | Should -Be -32000
        $responses[5].error.message | Should -Not -BeNullOrEmpty
        $responses[6].result.scope | Should -BeExactly 'currentUser'
    }

    It 'sets and reads back a policy in one process' -Skip:($templateMissing -or !$isAdmin) {
        $stateKeyPath = 'HKCU:\Software\Policies\Microsoft\Windows\PowerShell\ModuleLogging'
        $listKeyPath = Join-Path $stateKeyPath 'ModuleNames'
        $stateValueName = 'EnableModuleLogging'
        $moduleName = "DscGroupPolicyTemplateJsonRpc_$PID"
        $stateKeyExisted = Test-Path -LiteralPath $stateKeyPath
        $listKeyExisted = Test-Path -LiteralPath $listKeyPath
        $stateValue = $null
        $listValue = $null
        if ($listKeyExisted) {
            $listKey = Get-Item -LiteralPath $listKeyPath
            if ($listKey.GetValueNames() -contains $moduleName) {
                $listValue = @{
                    Data = $listKey.GetValue($moduleName, $null, 'DoNotExpandEnvironmentNames')
                    Kind = $listKey.GetValueKind($moduleName)
                }
            }
        }
        if ($stateKeyExisted) {
            $stateKey = Get-Item -LiteralPath $stateKeyPath
            if ($stateKey.GetValueNames() -contains $stateValueName) {
                $stateValue = @{
                    Data = $stateKey.GetValue($stateValueName, $null, 'DoNotExpandEnvironmentNames')
                    Kind = $stateKey.GetValueKind($stateValueName)
                }
            }
        }

        try {
            $desired = @{ ModuleLogging = @{ state = 'Enabled'; Listbox_ModuleNames = @($moduleName) } }
            $responses = @(Invoke-GroupPolicyRpc -Operation @(
                @{ operation = 'set'; properties = $desired }
                @{ operation = 'get'; properties = $desired }
            ))

            $responses | Where-Object error | Should -BeNullOrEmpty
            foreach ($response in $responses) {
                $response.result.ModuleLogging.state | Should -BeExactly 'Enabled'
                $response.result.ModuleLogging.Listbox_ModuleNames | Should -Contain $moduleName
            }
        }
        finally {
            if ($null -ne $listValue) {
                (Get-Item -LiteralPath $listKeyPath).SetValue($moduleName, $listValue.Data, $listValue.Kind)
            }
            else {
                Remove-ItemProperty -LiteralPath $listKeyPath -Name $moduleName -ErrorAction Ignore
            }
            if ($null -ne $stateValue) {
                (Get-Item -LiteralPath $stateKeyPath).SetValue($stateValueName, $stateValue.Data, $stateValue.Kind)
            }
            else {
                Remove-ItemProperty -LiteralPath $stateKeyPath -Name $stateValueName -ErrorAction Ignore
            }
            foreach ($path in @(
                @{ Path = $listKeyPath; Existed = $listKeyExisted }
                @{ Path = $stateKeyPath; Existed = $stateKeyExisted }
            )) {
                if (!$path.Existed -and (Test-Path -LiteralPath $path.Path)) {
                    $key = Get-Item -LiteralPath $path.Path
                    if ($key.ValueCount -eq 0 -and $key.SubKeyCount -eq 0) {
                        Remove-Item -LiteralPath $path.Path
                    }
                }
            }
        }
    }

    Context 'Engine invocation without executable fallbacks' -Skip:$templateMissing {
        BeforeAll {
            $previousReuse = $env:DSC_RESOURCE_REUSE
            $previousResourcePath = $env:DSC_RESOURCE_PATH
            $previousRestrictedPath = $env:DSC_RESTRICTED_PATH
            # A restricted path takes precedence over DSC_RESOURCE_PATH and would bypass the fixtures.
            $env:DSC_RESTRICTED_PATH = $null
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
            $env:DSC_RESTRICTED_PATH = $previousRestrictedPath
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

        It 'routes adapted types from different ADMX paths through one configuration' -Skip:$arpTemplateMissing {
            # The engine pools JSON-RPC processes per adapter, so both instances share one server process
            # and each request must select its own adapted type and ADMX path.
            $env:DSC_RESOURCE_PATH = $jsonRpcDirectory
            $config = @{
                '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
                resources = @(
                    @{
                        name = 'powershell'
                        type = $resourceType
                        properties = @{ ModuleLogging = @{ state = 'NotConfigured' } }
                    }
                    @{
                        name = 'arp'
                        type = 'GPO.ControlPanel/Arp'
                        properties = @{ NoAddPage = 'NotConfigured' }
                    }
                )
            } | ConvertTo-Json -Depth 20

            $out = $config | dsc config get -f - 2>$TestDrive/error.log | ConvertFrom-Json -Depth 30
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive/error.log -Raw)
            $out.results | Should -HaveCount 2
            $powershell = ($out.results | Where-Object name -EQ 'powershell').result.actualState
            $arp = ($out.results | Where-Object name -EQ 'arp').result.actualState
            $powershell.psobject.Properties.Name | Should -Contain 'ModuleLogging'
            $powershell.psobject.Properties.Name | Should -Not -Contain 'NoAddPage'
            $arp.psobject.Properties.Name | Should -Contain 'NoAddPage'
            $arp.psobject.Properties.Name | Should -Not -Contain 'ModuleLogging'
        }

        It 'uses the JSON-RPC-only adapter instead of the executable fallback' {
            # A missing JSON-RPC server must fail; success would mean another adapter manifest served the request.
            $env:DSC_RESOURCE_PATH = $missingDirectory

            $null = dsc resource get -r $resourceType -i $json 2>$TestDrive/error.log
            $LASTEXITCODE | Should -Not -Be 0
            Get-Content -LiteralPath $TestDrive/error.log -Raw | Should -Match 'group_policy_template_missing'
        }
    }
}

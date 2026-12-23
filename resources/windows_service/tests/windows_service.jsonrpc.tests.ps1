# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

BeforeDiscovery {
    $isAdmin = if ($IsWindows) {
        $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
        $principal = [Security.Principal.WindowsPrincipal]$identity
        $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
    } else {
        $false
    }
}

Describe 'Windows Service JSON-RPC operations' -Skip:(!$IsWindows) {
    BeforeAll {
        $testServiceName = 'Spooler'

        function Invoke-ServiceRpc {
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
                        resourceType = 'Microsoft.Windows/Service'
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
                windows_service jsonrpc 2>$TestDrive\error.log | ConvertFrom-Json -Depth 30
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

    It 'gets existing and missing services in one process' {
        $responses = @(Invoke-ServiceRpc -Operation @(
            @{ operation = 'get'; properties = @{ name = $testServiceName } }
            @{ operation = 'get'; properties = @{ name = 'nonexistent_service_xyz' } }
        ))

        $responses | Where-Object error | Should -BeNullOrEmpty
        $responses[0].result.name | Should -BeExactly $testServiceName
        $responses[0].result._exist | Should -BeTrue
        $responses[0].result.startType | Should -Not -BeNullOrEmpty
        $responses[1].result.name | Should -BeExactly 'nonexistent_service_xyz'
        $responses[1].result._exist | Should -BeFalse
    }

    It 'previews set changes without changing the service' {
        $before = Get-Service -Name $testServiceName
        $desiredStartType = if ($before.StartType -eq 'Disabled') { 'Manual' } else { 'Disabled' }

        $responses = @(Invoke-ServiceRpc -Operation @(
            @{
                operation = 'set'
                executionType = 'whatIf'
                properties = @{ name = $testServiceName; startType = $desiredStartType }
            }
            @{
                operation = 'set'
                executionType = 'whatIf'
                properties = @{ name = $testServiceName; _exist = $false }
            }
            @{ operation = 'get'; properties = @{ name = $testServiceName } }
        ))

        $responses | Where-Object error | Should -BeNullOrEmpty
        $responses[0].result.startType | Should -BeExactly $desiredStartType
        $responses[0].result._metadata.whatIf | Should -Not -BeNullOrEmpty
        $responses[1].result._exist | Should -BeFalse
        $responses[1].result._metadata.whatIf | Should -Contain "Would delete service '$testServiceName'"
        $responses[2].result._exist | Should -BeTrue
        (Get-Service -Name $testServiceName).StartType | Should -Be $before.StartType
    }

    It 'exports services' {
        $responses = @(Invoke-ServiceRpc -Operation @(
            @{ operation = 'export' }
        ))

        $responses | Where-Object error | Should -BeNullOrEmpty
        $responses[0].result.Count | Should -BeGreaterThan 10
        $responses[0].result.name | Should -Contain $testServiceName
    }

    It 'returns operation errors without corrupting subsequent responses' {
        $responses = @(Invoke-ServiceRpc -Operation @(
            @{ operation = 'get'; properties = @{} }
            @{ operation = 'delete'; properties = @{ name = $testServiceName } }
            @{ operation = 'get'; properties = @{ name = $testServiceName } }
        ))

        $responses[0].error.code | Should -Be -32000
        $responses[0].PSObject.Properties.Name | Should -Not -Contain 'result'
        $responses[1].error.code | Should -Be -32602
        $responses[2].result._exist | Should -BeTrue
    }
}

Describe 'Windows Service DSC transport integration with reuse <Reuse>' -Skip:(!$IsWindows) -ForEach @(
    @{ Reuse = 'true' }
    @{ Reuse = 'false' }
) {
    BeforeAll {
        $testServiceName = 'Spooler'
        $previousReuse = $env:DSC_RESOURCE_REUSE
        $previousResourcePath = $env:DSC_RESOURCE_PATH
        $previousRestrictedPath = $env:DSC_RESTRICTED_PATH
        $env:DSC_RESTRICTED_PATH = $null
        $env:DSC_RESOURCE_REUSE = $Reuse
        $resourceDirectory = Join-Path $TestDrive 'resources'
        New-Item -Path $resourceDirectory -ItemType Directory | Out-Null
        $manifestPath = Join-Path $PSScriptRoot '..\windows_service.dsc.manifests.json'
        $manifests = @((Get-Content -LiteralPath $manifestPath -Raw | ConvertFrom-Json -AsHashtable).resources)
        foreach ($manifest in $manifests) {
            # A unique version keeps the built-in manifest from satisfying these requests.
            $manifest.version = '99.0.0'
        }
        if ($Reuse -eq 'true') {
            foreach ($manifest in $manifests) {
                # JSON-RPC-only manifests prove these tests can't use the executable fallbacks.
                foreach ($operation in 'get', 'set', 'export') {
                    $manifest[$operation].Remove('executable')
                    $manifest[$operation].Remove('args')
                }
            }
        } else {
            foreach ($manifest in $manifests) {
                # An unavailable launcher proves these tests use the executable fallback.
                $manifest.jsonrpc.executable = 'windows_service_jsonrpc_unavailable'
            }
        }
        @{ resources = $manifests } | ConvertTo-Json -Depth 20 |
            Set-Content -LiteralPath (Join-Path $resourceDirectory 'windows_service.dsc.manifests.json')
        $env:DSC_RESOURCE_PATH = $resourceDirectory
    }

    AfterAll {
        $env:DSC_RESOURCE_REUSE = $previousReuse
        $env:DSC_RESOURCE_PATH = $previousResourcePath
        $env:DSC_RESTRICTED_PATH = $previousRestrictedPath
    }

    It 'supports get, synthetic test, and export' {
        $json = @{ name = $testServiceName } | ConvertTo-Json -Compress

        $get = dsc resource get -r Microsoft.Windows/Service -v '=99.0.0' -i $json 2>$TestDrive\error.log | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
        $get.actualState.name | Should -BeExactly $testServiceName
        $get.actualState._exist | Should -BeTrue

        $desired = @{ name = $testServiceName; startType = $get.actualState.startType } | ConvertTo-Json -Compress
        $test = dsc resource test -r Microsoft.Windows/Service -v '=99.0.0' -i $desired 2>$TestDrive\error.log | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
        $test.inDesiredState | Should -BeTrue

        $export = dsc resource export -r Microsoft.Windows/Service -v '=99.0.0' 2>$TestDrive\error.log | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
        $export.resources.properties.name | Should -Contain $testServiceName
    }

    It 'supports configuration what-if without changing the service' -Skip:(!$isAdmin) {
        $before = Get-Service -Name $testServiceName
        $current = windows_service get --input (@{ name = $testServiceName } | ConvertTo-Json -Compress) |
            ConvertFrom-Json
        $desiredStartType = if ($current.startType -eq 'Disabled') { 'Manual' } else { 'Disabled' }
        $configuration = @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
            resources = @(
                @{
                    name = 'spooler'
                    type = 'Microsoft.Windows/Service'
                    requireVersion = '=99.0.0'
                    properties = @{ name = $testServiceName; startType = $desiredStartType }
                }
            )
        } | ConvertTo-Json -Depth 20 -Compress

        $preview = dsc config set --what-if -i $configuration 2>$TestDrive\error.log | ConvertFrom-Json -Depth 30
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
        $preview.hadErrors | Should -BeFalse
        $preview.results[0].result.afterState.startType | Should -BeExactly $desiredStartType
        # Synthetic preview doesn't produce resource messages, so this proves native what-if ran.
        $preview.results[0].metadata.whatIf |
            Should -Contain "Would change startType from '$($current.startType)' to '$desiredStartType'"
        (Get-Service -Name $testServiceName).StartType | Should -Be $before.StartType
    }
}

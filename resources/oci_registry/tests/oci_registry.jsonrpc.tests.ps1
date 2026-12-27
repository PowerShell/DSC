# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

Describe 'OCI Registry JSON-RPC operations' {
    BeforeAll {
        $resource = 'Microsoft.Registry.OpenContainerInitiative/Registry'

        function Invoke-OciRegistryRpc {
            param([hashtable[]]$Operation)

            $requests = @(
                @{ jsonrpc = '2.0'; id = 0; method = 'initialize'; params = @{ protocolVersions = @(1) } }
                for ($index = 0; $index -lt $Operation.Count; $index++) {
                    $parameters = @{ resourceType = $resource; executionType = 'actual' }
                    foreach ($key in $Operation[$index].Keys) {
                        $parameters[$key] = $Operation[$index][$key]
                    }
                    @{ jsonrpc = '2.0'; id = $index + 1; method = 'dsc_invoke'; params = $parameters }
                }
                @{ jsonrpc = '2.0'; id = $Operation.Count + 1; method = 'shutdown' }
                @{ jsonrpc = '2.0'; method = 'exit' }
            )
            $responses = $requests | ForEach-Object { $_ | ConvertTo-Json -Depth 20 -Compress } |
                oci_registry jsonrpc 2>$TestDrive/error.log | ConvertFrom-Json -Depth 30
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

    BeforeEach {
        $previousHome = $env:HOME
        $previousLocal = $env:LOCALAPPDATA
        $previousResourcePath = $env:DSC_RESOURCE_PATH
        $previousRestrictedPath = $env:DSC_RESTRICTED_PATH
        $previousReuse = $env:DSC_RESOURCE_REUSE
        $env:DSC_RESTRICTED_PATH = $null
        $root = Join-Path $TestDrive ([guid]::NewGuid().ToString())
        $env:HOME = $root
        $env:LOCALAPPDATA = $root
        $env:DSC_RESOURCE_PATH = Join-Path $root manifests
        New-Item -ItemType Directory -Path $env:DSC_RESOURCE_PATH -Force | Out-Null
        Copy-Item "$PSScriptRoot/../oci_registry.dsc.resource.json" $env:DSC_RESOURCE_PATH
        $folder = if ($IsWindows) { 'dsc' } else { '.dsc' }
        $settingsPath = Join-Path $root $folder 'Microsoft.Registry.OpenContainerInitaitive.settings.json'
    }

    AfterEach {
        $env:HOME = $previousHome
        $env:LOCALAPPDATA = $previousLocal
        $env:DSC_RESOURCE_PATH = $previousResourcePath
        $env:DSC_RESTRICTED_PATH = $previousRestrictedPath
        $env:DSC_RESOURCE_REUSE = $previousReuse
    }

    It 'previews, sets, tests, gets, and exports registries in one process' {
        $desired = @{ registries = @{ public = @{ location = 'example.com' } } }
        $responses = @(Invoke-OciRegistryRpc -Operation @(
            @{ operation = 'set'; executionType = 'whatIf'; properties = $desired }
            @{ operation = 'test'; properties = $desired }
            @{ operation = 'set'; properties = $desired }
            @{ operation = 'test'; properties = $desired }
            @{ operation = 'get'; properties = @{} }
            @{ operation = 'export' }
            @{ operation = 'schema' }
        ))

        $responses | Where-Object error | Should -BeNullOrEmpty
        $responses[0].result.actualState.registries.public.location | Should -BeExactly 'example.com'
        $responses[0].result.diff | Should -Be @('registries')
        $responses[1].result.actualState.registries.Microsoft | Should -Not -BeNullOrEmpty
        $responses[1].result.diff | Should -Be @('registries')
        $responses[2].result.actualState.registries.public.location | Should -BeExactly 'example.com'
        $responses[2].result.diff | Should -Be @('registries')
        @($responses[3].result.diff) | Should -HaveCount 0
        @($responses[4].result.registries.PSObject.Properties.Name) | Should -Be @('public')
        $responses[5].result | Should -HaveCount 1
        $responses[5].result[0]._name | Should -BeExactly 'OCI Registries'
        $responses[6].result.properties.registries | Should -Not -BeNullOrEmpty
        Test-Path -LiteralPath $settingsPath | Should -BeTrue
    }

    It 'returns invalid parameters for <Case> and keeps serving' -ForEach @(
        @{ Case = 'set without registries'; Request = @{ operation = 'set'; properties = @{} } }
        @{ Case = 'reserved name'; Request = @{ operation = 'set'; properties = @{ registries = @{ local = @{ location = 'example.com' } } } } }
        @{ Case = 'unsupported operation'; Request = @{ operation = 'delete'; properties = @{} } }
        @{ Case = 'unsupported resource'; Request = @{ operation = 'get'; resourceType = 'Other/Registry'; properties = @{} } }
    ) {
        $responses = @(Invoke-OciRegistryRpc -Operation @($Request, @{ operation = 'get'; properties = @{} }))
        $responses[0].error.code | Should -Be -32602
        $responses[1].result.registries.Microsoft.location | Should -BeExactly 'orasdscartifacts.azurecr.io'
        Test-Path -LiteralPath $settingsPath | Should -BeFalse
    }

    It 'returns an operation error for malformed settings and keeps serving' {
        New-Item -ItemType Directory -Path (Split-Path $settingsPath) -Force | Out-Null
        Set-Content -LiteralPath $settingsPath -Value 'not json'
        $responses = @(Invoke-OciRegistryRpc -Operation @(
            @{ operation = 'get'; properties = @{} }
            @{ operation = 'schema' }
        ))
        $responses[0].error.code | Should -Be -32000
        $responses[0].PSObject.Properties.Name | Should -Not -Contain 'result'
        $responses[1].result.properties.registries | Should -Not -BeNullOrEmpty
    }

    It 'supports DSC operations without executable fallbacks' {
        # A uniquely versioned JSON-RPC-only manifest proves DSC can't use the executable fallbacks
        # or the copy discovered beside dsc.
        $manifest = Get-Content -Raw "$PSScriptRoot/../oci_registry.dsc.resource.json" | ConvertFrom-Json -AsHashtable
        $manifest.version = '99.0.0'
        $version = '=99.0.0'
        foreach ($operation in 'get', 'set', 'test', 'export') {
            $manifest[$operation].Remove('executable')
            $manifest[$operation].Remove('args')
        }
        $manifest.schema.command = @{}
        $manifest | ConvertTo-Json -Depth 20 |
            Set-Content -LiteralPath (Join-Path $env:DSC_RESOURCE_PATH 'oci_registry.dsc.resource.json')
        $configuration = @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
            resources = @(@{
                name = 'Registries'; type = $resource; requireVersion = $version
                properties = @{
                    registries = @{ public = @{ location = 'example.com' } }
                    discoverTotalRetryTimeoutSeconds = 60
                }
            })
        } | ConvertTo-Json -Depth 10

        $output = $configuration | dsc config set -w -f - 2>$TestDrive/error.log
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $TestDrive/error.log)
        $result = ($output | ConvertFrom-Json).results[0].result
        $result.changedProperties | Should -Be @('registries', 'discoverTotalRetryTimeoutSeconds')
        $result.afterState.registries.public.location | Should -BeExactly 'example.com'
        $result.afterState.discoverTotalRetryTimeoutSeconds | Should -Be 60
        Test-Path -LiteralPath $settingsPath | Should -BeFalse

        $output = $configuration | dsc config set -f - 2>$TestDrive/error.log
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $TestDrive/error.log)
        $result = $output | ConvertFrom-Json
        $result.hadErrors | Should -BeFalse
        $result.results[0].result.changedProperties | Should -Be @('registries', 'discoverTotalRetryTimeoutSeconds')
        Test-Path -LiteralPath $settingsPath | Should -BeTrue

        $output = $configuration | dsc config test -f - 2>$TestDrive/error.log
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $TestDrive/error.log)
        ($output | ConvertFrom-Json).results[0].result.inDesiredState | Should -BeTrue

        $output = '{}' | dsc resource get -r $resource -v $version -f - 2>$TestDrive/error.log
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $TestDrive/error.log)
        @(($output | ConvertFrom-Json).actualState.registries.PSObject.Properties.Name) | Should -Be @('public')

        $output = dsc resource export -r $resource -v $version 2>$TestDrive/error.log
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $TestDrive/error.log)
        $exported = ($output | ConvertFrom-Json).resources
        $exported | Should -HaveCount 1
        $exported[0].name | Should -BeExactly 'OCI Registries'
        $exported[0].properties.registries.public.location | Should -BeExactly 'example.com'
        $exported[0].properties.discoverTotalRetryTimeoutSeconds | Should -Be 60

        $output = dsc resource schema -r $resource -v $version 2>$TestDrive/error.log
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $TestDrive/error.log)
        ($output | ConvertFrom-Json).properties.registries | Should -Not -BeNullOrEmpty
    }

    It 'uses executable fallbacks when resource reuse is disabled' {
        # An unusable JSON-RPC executable proves DSC uses the retained executable operations.
        $manifest = Get-Content -Raw "$PSScriptRoot/../oci_registry.dsc.resource.json" | ConvertFrom-Json -AsHashtable
        $manifest.version = '99.0.0'
        $manifest.jsonrpc.executable = 'oci_registry_jsonrpc_must_not_run'
        $manifest | ConvertTo-Json -Depth 20 |
            Set-Content -LiteralPath (Join-Path $env:DSC_RESOURCE_PATH 'oci_registry.dsc.resource.json')
        $env:DSC_RESOURCE_REUSE = 'false'
        $configuration = @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
            # The document directive disables reuse even if a machine policy enables it.
            directives = @{ reuseResources = $false }
            resources = @(@{
                name = 'Registries'; type = $resource; requireVersion = '=99.0.0'
                properties = @{
                    registries = @{ public = @{ location = 'example.com' } }
                    discoverTotalRetryTimeoutSeconds = 60
                }
            })
        } | ConvertTo-Json -Depth 10

        $output = $configuration | dsc config set -w -f - 2>$TestDrive/error.log
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $TestDrive/error.log)
        $result = ($output | ConvertFrom-Json).results[0].result
        $result.changedProperties | Should -Be @('registries', 'discoverTotalRetryTimeoutSeconds')
        $result.afterState.registries.public.location | Should -BeExactly 'example.com'
        $result.afterState.discoverTotalRetryTimeoutSeconds | Should -Be 60
        Test-Path -LiteralPath $settingsPath | Should -BeFalse

        $output = $configuration | dsc config set -f - 2>$TestDrive/error.log
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $TestDrive/error.log)
        $result = $output | ConvertFrom-Json
        $result.hadErrors | Should -BeFalse
        $result.results[0].result.changedProperties | Should -Be @('registries', 'discoverTotalRetryTimeoutSeconds')
        Test-Path -LiteralPath $settingsPath | Should -BeTrue
    }
}

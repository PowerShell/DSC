# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

BeforeDiscovery {
    $isElevated = if ($IsWindows) {
        ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole(
            [Security.Principal.WindowsBuiltInRole]::Administrator)
    } else {
        $false
    }
}

Describe 'DISM JSON-RPC operations' -Skip:(!$IsWindows) {
    BeforeAll {
        function Invoke-DismRpc {
            param([hashtable[]]$Operation)

            $requests = @(
                @{
                    jsonrpc = '2.0'
                    id = 0
                    method = 'initialize'
                    params = @{ protocolVersions = @(1) }
                }
                for ($index = 0; $index -lt $Operation.Count; $index++) {
                    $parameters = @{ executionType = 'actual' }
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
                dism_dsc jsonrpc 2>$TestDrive\error.log | ConvertFrom-Json -Depth 30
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

    It 'reuses one DISM session for multiple requests in one process' -Skip:(!$isElevated) {
        $export = dism_dsc export windows-feature | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $featureName = $export.features[0].featureName

        $responses = @(Invoke-DismRpc -Operation @(
            @{
                operation = 'get'
                resourceType = 'Microsoft.Windows/WindowsFeatureList'
                properties = @{ features = @(@{ featureName = $featureName }) }
            }
            @{
                operation = 'get'
                resourceType = 'Microsoft.Windows/OptionalFeatureList'
                properties = @{ features = @(@{ featureName = $featureName }) }
            }
            @{
                operation = 'export'
                resourceType = 'Microsoft.Windows/WindowsFeatureList'
                properties = @{ features = @(@{ featureName = $featureName }) }
            }
            @{ operation = 'export'; resourceType = 'Microsoft.Windows/OptionalFeatureList' }
        ))

        $responses | Where-Object error | Should -BeNullOrEmpty
        $responses[0].result.features[0].featureName | Should -BeExactly $featureName
        $responses[0].result.features[0].displayName | Should -Not -BeNullOrEmpty
        $responses[1].result.features[0].featureName | Should -BeExactly $featureName
        $responses[2].result | Should -HaveCount 1
        $responses[2].result[0].features.featureName | Should -Contain $featureName
        $responses[3].result | Should -HaveCount 1
        $responses[3].result[0].features | Should -Not -BeNullOrEmpty
    }

    It 'supports get and export for FeatureOnDemandList' -Skip:(!$isElevated) {
        $export = dism_dsc export feature-on-demand | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $capability = $export.capabilities | Select-Object -First 1
        if (-not $capability) {
            Set-ItResult -Skipped -Because 'The image has no capabilities'
            return
        }

        $responses = @(Invoke-DismRpc -Operation @(
            @{
                operation = 'get'
                resourceType = 'Microsoft.Windows/FeatureOnDemandList'
                properties = @{ capabilities = @(@{ identity = $capability.identity }) }
            }
            @{ operation = 'export'; resourceType = 'Microsoft.Windows/FeatureOnDemandList' }
        ))

        $responses | Where-Object error | Should -BeNullOrEmpty
        $responses[0].result.capabilities[0].identity | Should -BeExactly $capability.identity
        $responses[0].result.capabilities[0].state | Should -BeExactly $capability.state
        $responses[1].result | Should -HaveCount 1
        $responses[1].result[0].capabilities.identity | Should -Contain $capability.identity
    }

    It 'previews WindowsFeatureList set without changing state' -Skip:(!$isElevated) {
        $export = dism_dsc export windows-feature | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $feature = $export.features | Where-Object state -EQ 'NotPresent' | Select-Object -First 1
        if (-not $feature) {
            Set-ItResult -Skipped -Because 'No disabled feature is available to preview'
            return
        }

        $responses = @(Invoke-DismRpc -Operation @(
            @{
                operation = 'set'
                executionType = 'whatIf'
                resourceType = 'Microsoft.Windows/WindowsFeatureList'
                properties = @{ features = @(@{ featureName = $feature.featureName; state = 'Installed' }) }
            }
            @{
                operation = 'get'
                resourceType = 'Microsoft.Windows/WindowsFeatureList'
                properties = @{ features = @(@{ featureName = $feature.featureName }) }
            }
        ))

        $responses | Where-Object error | Should -BeNullOrEmpty
        $responses[0].result.features[0].state | Should -BeExactly 'Installed'
        $responses[0].result.features[0]._metadata.whatIf[0] |
            Should -Match "Would enable feature '$($feature.featureName)'"
        $responses[1].result.features[0].state | Should -BeExactly 'NotPresent'
    }

    It 'rejects invalid invocations and continues serving requests' {
        $responses = @(Invoke-DismRpc -Operation @(
            @{
                operation = 'test'
                resourceType = 'Microsoft.Windows/WindowsFeatureList'
                properties = @{ features = @(@{ featureName = 'Name' }) }
            }
            @{
                operation = 'set'
                executionType = 'whatIf'
                resourceType = 'Microsoft.Windows/OptionalFeatureList'
                properties = @{ features = @(@{ featureName = 'Name'; state = 'Installed' }) }
            }
            @{
                operation = 'get'
                resourceType = 'Microsoft.Windows/FeatureOnDemandList'
                properties = @{ capabilities = @() }
            }
            @{
                operation = 'get'
                resourceType = 'Microsoft.Windows/WindowsFeatureList'
                properties = @{ features = @(@{ unknown = $true }) }
            }
            @{
                operation = 'get'
                resourceType = 'Microsoft.Windows/Registry'
                properties = @{ keyPath = 'HKCU' }
            }
        ))

        foreach ($response in $responses) {
            $response.PSObject.Properties.Name | Should -Not -Contain 'result'
            $response.error.code | Should -Be -32602
            $response.error.message | Should -Not -BeNullOrEmpty
        }
    }
}

Describe 'DISM DSC transport integration with reuse <Reuse>' -Skip:(!$IsWindows) -ForEach @(
    @{ Reuse = 'true' }
    @{ Reuse = 'false' }
) {
    BeforeAll {
        $previousReuse = $env:DSC_RESOURCE_REUSE
        $previousResourcePath = $env:DSC_RESOURCE_PATH
        $previousRestrictedPath = $env:DSC_RESTRICTED_PATH
        $env:DSC_RESOURCE_REUSE = $Reuse
        # DSC_RESTRICTED_PATH overrides DSC_RESOURCE_PATH, which would hide the test manifests.
        $env:DSC_RESTRICTED_PATH = $null
        $resourceDirectory = Join-Path $TestDrive 'resources'
        New-Item -Path $resourceDirectory -ItemType Directory | Out-Null
        # The installed manifests are always discovered, so pin a unique version to target these copies.
        $testVersion = '99.0.0'
        foreach ($name in 'optionalfeature', 'featureondemand', 'windows_feature') {
            $manifestPath = Join-Path $PSScriptRoot "..\$name.dsc.resource.json"
            $manifest = Get-Content -LiteralPath $manifestPath -Raw | ConvertFrom-Json -AsHashtable
            $manifest.version = $testVersion
            if ($Reuse -eq 'true') {
                # JSON-RPC-only manifests prove these tests can't use the executable fallbacks.
                foreach ($operation in 'get', 'set', 'export') {
                    $manifest[$operation].Remove('executable')
                    $manifest[$operation].Remove('args')
                }
            }
            $manifest | ConvertTo-Json -Depth 30 |
                Set-Content -LiteralPath (Join-Path $resourceDirectory "$name.dsc.resource.json")
        }
        $env:DSC_RESOURCE_PATH = $resourceDirectory
    }

    AfterAll {
        $env:DSC_RESOURCE_REUSE = $previousReuse
        $env:DSC_RESOURCE_PATH = $previousResourcePath
        $env:DSC_RESTRICTED_PATH = $previousRestrictedPath
    }

    It 'supports get, export, and set what-if for WindowsFeatureList' -Skip:(!$isElevated) {
        $export = dsc resource export -r Microsoft.Windows/WindowsFeatureList -v "=$testVersion" 2>$TestDrive\error.log |
            ConvertFrom-Json -Depth 30
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
        $features = $export.resources[0].properties.features
        $features | Should -Not -BeNullOrEmpty
        $feature = $features[0]

        $inputJson = @{ features = @(@{ featureName = $feature.featureName }) } | ConvertTo-Json -Depth 5 -Compress
        $get = dsc resource get -r Microsoft.Windows/WindowsFeatureList -v "=$testVersion" -i $inputJson 2>$TestDrive\error.log |
            ConvertFrom-Json -Depth 30
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
        $get.actualState.features[0].featureName | Should -BeExactly $feature.featureName
        $get.actualState.features[0].state | Should -BeExactly $feature.state

        $desired = if ($feature.state -eq 'Installed') { 'NotPresent' } else { 'Installed' }
        $setJson = @{ features = @(@{ featureName = $feature.featureName; state = $desired }) } |
            ConvertTo-Json -Depth 5 -Compress
        $preview = dsc resource set --what-if -r Microsoft.Windows/WindowsFeatureList -v "=$testVersion" -i $setJson 2>$TestDrive\error.log |
            ConvertFrom-Json -Depth 30
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
        $preview.afterState.features[0].state | Should -BeExactly $desired
        $preview.afterState.features[0]._metadata.whatIf | Should -Not -BeNullOrEmpty

        $after = dsc resource get -r Microsoft.Windows/WindowsFeatureList -v "=$testVersion" -i $inputJson 2>$TestDrive\error.log |
            ConvertFrom-Json -Depth 30
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
        $after.actualState.features[0].state | Should -BeExactly $feature.state
    }

    It 'supports get for OptionalFeatureList' -Skip:(!$isElevated) {
        $export = dism_dsc export optional-feature | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $featureName = $export.features[0].featureName

        $inputJson = @{ features = @(@{ featureName = $featureName }) } | ConvertTo-Json -Depth 5 -Compress
        $get = dsc resource get -r Microsoft.Windows/OptionalFeatureList -v "=$testVersion" -i $inputJson 2>$TestDrive\error.log |
            ConvertFrom-Json -Depth 30
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
        $get.actualState.features[0].featureName | Should -BeExactly $featureName
    }
}

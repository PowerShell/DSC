# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

BeforeDiscovery {
    $transportCases = @(
        @{ Reuse = 'true' }
        @{ Reuse = 'false' }
    )
}

Describe 'Microsoft.DSC.Cache/Settings JSON-RPC' {
    BeforeAll {
        $originalAppData = $env:APPDATA
        $originalHome = $env:HOME
        $originalResourcePath = $env:DSC_RESOURCE_PATH
        $originalRestrictedPath = $env:DSC_RESTRICTED_PATH
        $originalReuse = $env:DSC_RESOURCE_REUSE

        function Invoke-CacheSettingsRpc {
            param([hashtable[]]$Operation)

            $requests = @(
                @{ jsonrpc = '2.0'; id = 0; method = 'initialize'; params = @{ protocolVersions = @(1) } }
                for ($index = 0; $index -lt $Operation.Count; $index++) {
                    $parameters = @{
                        resourceType = 'Microsoft.DSC.Cache/Settings'
                        executionType = 'actual'
                    }
                    foreach ($key in $Operation[$index].Keys) {
                        $parameters[$key] = $Operation[$index][$key]
                    }
                    @{ jsonrpc = '2.0'; id = $index + 1; method = 'dsc_invoke'; params = $parameters }
                }
                @{ jsonrpc = '2.0'; id = $Operation.Count + 1; method = 'shutdown' }
                @{ jsonrpc = '2.0'; method = 'exit' }
            )
            $responses = $requests | ForEach-Object { $_ | ConvertTo-Json -Depth 10 -Compress } |
                dsc_cache jsonrpc 2>$TestDrive/error.log | ConvertFrom-Json -Depth 20
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive/error.log -Raw)
            $responses | Should -HaveCount ($Operation.Count + 2)
            for ($index = 0; $index -lt $responses.Count; $index++) {
                $responses[$index].id | Should -Be $index
            }
            $responses[0].result.protocolVersion | Should -Be 1
            $responses | Select-Object -Skip 1 -First $Operation.Count
        }
    }

    BeforeEach {
        function Set-CacheSettingsTransport {
            param([string]$Reuse)

            $env:DSC_RESOURCE_REUSE = $Reuse
            $manifest = Get-Content -LiteralPath (Join-Path $PSScriptRoot '../cache_settings.dsc.resource.json') -Raw |
                ConvertFrom-Json -AsHashtable
            $version = $manifest.version
            if ($Reuse -eq 'true') {
                # A uniquely versioned JSON-RPC-only manifest proves this case can't use the executable fallbacks
                # from the manifest installed beside dsc.
                $version = '99.0.0'
                $manifest.version = $version
                foreach ($operation in 'get', 'set', 'test') {
                    $manifest[$operation].Remove('executable')
                    $manifest[$operation].Remove('args')
                }
                $manifest.schema.command = @{}
                $manifest | ConvertTo-Json -Depth 10 |
                    Set-Content -LiteralPath (Join-Path $fixture 'cache_settings.dsc.resource.json')
            }
            '-r', 'Microsoft.DSC.Cache/Settings', '-v', "=$version"
        }

        $fixture = Join-Path $TestDrive ([guid]::NewGuid().ToString())
        New-Item -ItemType Directory -Path $fixture | Out-Null
        $env:APPDATA = $fixture
        $env:HOME = $fixture
        $env:DSC_RESOURCE_PATH = $fixture
        $env:DSC_RESTRICTED_PATH = $null
    }

    AfterEach {
        $env:APPDATA = $originalAppData
        $env:HOME = $originalHome
        $env:DSC_RESOURCE_PATH = $originalResourcePath
        $env:DSC_RESTRICTED_PATH = $originalRestrictedPath
        $env:DSC_RESOURCE_REUSE = $originalReuse
    }

    It 'Serves get, set, and test operations in one process' {
        $responses = @(Invoke-CacheSettingsRpc -Operation @(
            @{ operation = 'get' }
            @{ operation = 'set'; properties = @{ removeAfterDaysLastUsed = 7; maxCacheSizeMB = 20 } }
            @{ operation = 'test'; properties = @{ maxCacheSizeMB = 20 } }
            @{ operation = 'test'; properties = @{ removeAfterDaysLastUsed = 8 } }
            @{ operation = 'set'; properties = @{ removeAfterDaysLastUsed = -1 } }
            @{ operation = 'get'; properties = @{} }
        ))

        $responses[0].result.removeAfterDaysLastUsed | Should -Be 30
        $responses[0].result.maxCacheSizeMB | Should -Be 50
        $responses[1].result.removeAfterDaysLastUsed | Should -Be 7
        $responses[1].result.maxCacheSizeMB | Should -Be 20
        $responses[2].result.actualState.maxCacheSizeMB | Should -Be 20
        $responses[2].result.diff | Should -HaveCount 0
        $responses[3].result.diff | Should -Be @('removeAfterDaysLastUsed')
        $responses[4].error.code | Should -Be -32602
        $responses[5].result.removeAfterDaysLastUsed | Should -Be 7
    }

    It 'Supports DSC operations with resource reuse <Reuse>' -ForEach $transportCases {
        $resourceArgs = @(Set-CacheSettingsTransport -Reuse $Reuse)

        $inputJson = '{"removeAfterDaysLastUsed":5,"maxCacheSizeMB":15}'
        $set = $inputJson | dsc resource set @resourceArgs -f - 2>$TestDrive/error.log | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.log -Raw)
        $set.afterState.removeAfterDaysLastUsed | Should -Be 5
        $set.afterState.maxCacheSizeMB | Should -Be 15

        $test = '{"maxCacheSizeMB":16}' | dsc resource test @resourceArgs -f - 2>$TestDrive/error.log |
            ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.log -Raw)
        $test.inDesiredState | Should -BeFalse
        $test.differingProperties | Should -Be @('maxCacheSizeMB')

        $get = '{}' | dsc resource get @resourceArgs -f - 2>$TestDrive/error.log | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.log -Raw)
        $get.actualState.maxCacheSizeMB | Should -Be 15

        $schema = dsc resource schema @resourceArgs 2>$TestDrive/error.log | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.log -Raw)
        $schema.properties.PSObject.Properties.Name | Should -Contain 'maxCacheSizeMB'
    }

    It 'Previews configuration changes without changing settings with resource reuse <Reuse>' -ForEach $transportCases {
        $resourceArgs = @(Set-CacheSettingsTransport -Reuse $Reuse)
        $version = $resourceArgs[-1].TrimStart('=')
        $settingsDirectory = if ($IsWindows) { Join-Path $fixture 'dsc' } else { Join-Path $fixture '.config/dsc' }
        $settingsFile = Join-Path $settingsDirectory 'Microsoft.DSC.Cache.settings.json'
        $configuration = @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
            resources = @(@{
                name = 'cache'
                type = 'Microsoft.DSC.Cache/Settings'
                requireVersion = "=$version"
                properties = @{ maxCacheSizeMB = 16 }
            })
        } | ConvertTo-Json -Depth 10

        $preview = dsc config set --what-if -i $configuration 2>$TestDrive/error.log | ConvertFrom-Json -Depth 10
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.log -Raw)
        $preview.results[0].result.changedProperties | Should -Be @('maxCacheSizeMB')
        $settingsDirectory | Should -Not -Exist

        New-Item -ItemType Directory -Path $settingsDirectory | Out-Null
        '{"maxCacheSizeMB":12}' | Set-Content -LiteralPath $settingsFile
        $preview = dsc config set --what-if -i $configuration 2>$TestDrive/error.log | ConvertFrom-Json -Depth 10
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.log -Raw)
        $preview.results[0].result.changedProperties | Should -Be @('maxCacheSizeMB')
        (Get-Content -LiteralPath $settingsFile -Raw | ConvertFrom-Json).maxCacheSizeMB | Should -Be 12
    }
}

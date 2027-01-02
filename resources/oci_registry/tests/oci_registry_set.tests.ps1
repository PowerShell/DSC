# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

Describe 'OCI Registry set' {
    BeforeAll {
        $previousRestrictedPath = $env:DSC_RESTRICTED_PATH
        $env:DSC_RESTRICTED_PATH = $null
    }
    AfterAll {
        $env:DSC_RESTRICTED_PATH = $previousRestrictedPath
    }
    BeforeEach {
        $previousHome = $env:HOME
        $previousLocal = $env:LOCALAPPDATA
        $previousResourcePath = $env:DSC_RESOURCE_PATH
        $root = Join-Path $TestDrive ([guid]::NewGuid().ToString())
        $env:HOME = $root
        $env:LOCALAPPDATA = $root
        $env:DSC_RESOURCE_PATH = Join-Path $root manifests
        New-Item -ItemType Directory -Path $env:DSC_RESOURCE_PATH -Force | Out-Null
        Copy-Item "$PSScriptRoot\..\oci_registry.dsc.resource.json" $env:DSC_RESOURCE_PATH
        $resource = 'Microsoft.Registry.OpenContainerInitiative/Registry'
    }
    AfterEach {
        $env:HOME = $previousHome
        $env:LOCALAPPDATA = $previousLocal
        $env:DSC_RESOURCE_PATH = $previousResourcePath
    }
    It 'persists registry locations and secret references without storing tokens' {
        $json = '{"registries":{"public":{"location":"example.com"},"private":{"location":"private.example","authentication":{"secretName":"access","secretVault":"vault"}}}}'
        $json | dsc resource set -r $resource -f - 2>$TestDrive\error.log
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $TestDrive\error.log)
        $output = '{}' | dsc resource get -r $resource -f - 2>$TestDrive\error.log
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $TestDrive\error.log)
        $state = ($output | ConvertFrom-Json).actualState
        @($state.registries.PSObject.Properties.Name) | Should -HaveCount 2
        $state.registries.private.authentication.secretName | Should -BeExactly access
        $folder = if ($IsWindows) { 'dsc' } else { '.dsc' }
        $settingsPath = Join-Path $root "$folder\Microsoft.Registry.OpenContainerInitaitive.settings.json"
        $file = Get-Content -Raw $settingsPath | ConvertFrom-Json
        @($file.PSObject.Properties.Name) | Should -HaveCount 1
        @($file.registries.PSObject.Properties.Name) | Should -HaveCount 2
    }
    It 'persists, tests, and removes a per-registry retries setting' {
        $folder = if ($IsWindows) { 'dsc' } else { '.dsc' }
        $settingsPath = Join-Path $root "$folder\Microsoft.Registry.OpenContainerInitaitive.settings.json"
        $desired = '{"registries":{"public":{"location":"example.com","retries":0}}}'
        $output = $desired | dsc resource set -r $resource -f - 2>$TestDrive\error.log
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $TestDrive\error.log)
        $result = $output | ConvertFrom-Json
        $result.changedProperties | Should -BeExactly @('registries')
        $result.afterState.registries.public.retries | Should -Be 0
        (Get-Content -Raw $settingsPath | ConvertFrom-Json).registries.public.retries | Should -Be 0

        $output = $desired | dsc resource test -r $resource -f - 2>$TestDrive\error.log
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $TestDrive\error.log)
        ($output | ConvertFrom-Json).inDesiredState | Should -BeTrue

        $output = '{"registries":{"public":{"location":"example.com"}}}' | dsc resource set -r $resource -f - 2>$TestDrive\error.log
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $TestDrive\error.log)
        ($output | ConvertFrom-Json).changedProperties | Should -BeExactly @('registries')
        (Get-Content -Raw $settingsPath | ConvertFrom-Json).registries.public.PSObject.Properties.Name |
            Should -Not -Contain 'retries'
    }
    It 'sets and removes a scoped Discover retry timeout without changing registries' {
        $registriesOnly = '{"registries":{"public":{"location":"example.com"}}}'
        $registriesOnly | dsc resource set -r $resource -f - 2>$TestDrive/error.log | Out-Null
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $TestDrive/error.log)

        $desired = '{"registries":{"public":{"location":"example.com"}},"discoverTotalRetryTimeoutSeconds":0}'
        $output = $desired | dsc resource set -r $resource -f - 2>$TestDrive/error.log
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $TestDrive/error.log)
        $result = $output | ConvertFrom-Json -AsHashtable
        $result.changedProperties | Should -BeExactly @('discoverTotalRetryTimeoutSeconds')
        $result.afterState.discoverTotalRetryTimeoutSeconds | Should -Be 0

        $output = '{"discoverTotalRetryTimeoutSeconds":0}' | dsc resource test -r $resource -f - 2>$TestDrive/error.log
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $TestDrive/error.log)
        ($output | ConvertFrom-Json).inDesiredState | Should -BeTrue

        $output = $registriesOnly | dsc resource set -r $resource -f - 2>$TestDrive/error.log
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $TestDrive/error.log)
        $result = $output | ConvertFrom-Json -AsHashtable
        $result.changedProperties | Should -BeExactly @('discoverTotalRetryTimeoutSeconds')
        $result.afterState.ContainsKey('discoverTotalRetryTimeoutSeconds') | Should -BeFalse
        $result.afterState.registries.public.location | Should -BeExactly 'example.com'
    }
    It 'rejects out-of-range retries value <Retries>' -ForEach @(
        @{ Retries = -1; Message = '-1 is less than the minimum of 0' }
        @{ Retries = 11; Message = '11 is greater than the maximum of 10' }
    ) {
        $folder = if ($IsWindows) { 'dsc' } else { '.dsc' }
        $settingsPath = Join-Path $root "$folder\Microsoft.Registry.OpenContainerInitaitive.settings.json"
        "{`"registries`":{`"public`":{`"location`":`"example.com`",`"retries`":$Retries}}}" |
            dsc resource set -r $resource -f - 2>$TestDrive/error.log
        $LASTEXITCODE | Should -Not -Be 0
        Get-Content -Raw $TestDrive/error.log | Should -Match $Message
        $settingsPath | Should -Not -Exist
    }
    It 'reports registry <Change> through <Operation> set' -ForEach @(
        @{ Change = 'removal'; Operation = 'resource'; Desired = '{"registries":{"public":{"location":"example.com"}}}' }
        @{ Change = 'clearing'; Operation = 'resource'; Desired = '{"registries":{}}' }
        @{ Change = 'removal'; Operation = 'config'; Desired = '{"registries":{"public":{"location":"example.com"}}}' }
        @{ Change = 'clearing'; Operation = 'config'; Desired = '{"registries":{}}' }
    ) {
        '{"registries":{"public":{"location":"example.com"},"private":{"location":"private.example"}}}' |
            dsc resource set -r $resource -f - 2>$TestDrive\error.log
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $TestDrive\error.log)
        $inputJson = if ($Operation -eq 'config') {
            @{
                '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
                resources = @(@{
                    name = 'Registries'; type = $resource
                    properties = $Desired | ConvertFrom-Json -AsHashtable
                })
            } | ConvertTo-Json -Depth 10
        } else {
            $Desired
        }
        $arguments = if ($Operation -eq 'config') { @('config', 'set') }
            else { @('resource', 'set', '-r', $resource) }
        $output = $inputJson | dsc @arguments -f - 2>$TestDrive\error.log
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $TestDrive\error.log)
        $result = $output | ConvertFrom-Json -AsHashtable
        if ($Operation -eq 'config') {
            $result.hadErrors | Should -BeFalse
            $result = $result.results[0].result
        }
        $result.changedProperties | Should -HaveCount 1
        $result.changedProperties | Should -Contain 'registries'
        $result.afterState.registries.Count | Should -Be $(if ($Change -eq 'clearing') { 0 } else { 1 })
        $result.afterState.registries.ContainsKey('private') | Should -BeFalse
        $output = '{}' | dsc resource get -r $resource -f - 2>$TestDrive\error.log
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $TestDrive\error.log)
        $actual = ($output | ConvertFrom-Json -AsHashtable).actualState.registries
        $actual.Count | Should -Be $result.afterState.registries.Count
        $actual.ContainsKey('private') | Should -BeFalse
    }
    It 'previews Registry changes without writing settings' {
        $configuration = @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
            resources = @(@{
                name = 'Registries'; type = $resource
                properties = @{ registries = @{ public = @{ location = 'example.com' } } }
            })
        } | ConvertTo-Json -Depth 10
        $folder = if ($IsWindows) { 'dsc' } else { '.dsc' }
        $settingsPath = Join-Path (Join-Path $root $folder) 'Microsoft.Registry.OpenContainerInitaitive.settings.json'
        foreach ($existing in @($false, $true)) {
            if ($existing) {
                '{"registries":{"existing":{"location":"existing.example"}}}' | dsc resource set -r $resource -f - 2>$TestDrive/error.log
                $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $TestDrive/error.log)
                $before = Get-Content -LiteralPath $settingsPath -Raw
            }
            $preview = $configuration | dsc config set --what-if -f - 2>$TestDrive/error.log | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $TestDrive/error.log)
            $preview.hadErrors | Should -BeFalse
            $preview.results[0].result.changedProperties | Should -Contain 'registries'
            $preview.results[0].result.afterState.registries.public.location | Should -BeExactly 'example.com'
            if ($existing) { Get-Content -LiteralPath $settingsPath -Raw | Should -BeExactly $before }
            else { $settingsPath | Should -Not -Exist }
        }
    }
    It 'detects and applies removal of <Property> from the complete registry list' -ForEach @(
        @{ Property = 'authentication' }
        @{ Property = 'secretVault' }
    ) {
        $initial = '{"registries":{"private":{"location":"example.com","authentication":{"secretName":"access","secretVault":"vault"}}}}'
        $initial | dsc resource set -r $resource -f - 2>$TestDrive\error.log
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
        $unchanged = $initial | dsc resource test -r $resource -f - 2>$TestDrive\error.log
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
        ($unchanged | ConvertFrom-Json).inDesiredState | Should -BeTrue

        $desired = $initial | ConvertFrom-Json -AsHashtable
        if ($Property -eq 'authentication') {
            $desired.registries.private.Remove('authentication')
        } else {
            $desired.registries.private.authentication.Remove('secretVault')
        }
        $json = $desired | ConvertTo-Json -Depth 10
        $tested = $json | dsc resource test -r $resource -f - 2>$TestDrive\error.log
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
        $tested = $tested | ConvertFrom-Json
        $tested.inDesiredState | Should -BeFalse
        $tested.differingProperties | Should -Contain 'registries'
        $tested.actualState.registries.private.authentication.secretVault | Should -BeExactly 'vault'

        $json | dsc resource set -r $resource -f - 2>$TestDrive\error.log
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
        $output = '{}' | dsc resource get -r $resource -f - 2>$TestDrive\error.log
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
        $actual = ($output | ConvertFrom-Json).actualState.registries.private
        if ($Property -eq 'authentication') {
            @($actual.PSObject.Properties.Name) | Should -Not -Contain 'authentication'
        } else {
            $actual.authentication.secretName | Should -BeExactly 'access'
            @($actual.authentication.PSObject.Properties.Name) | Should -Not -Contain 'secretVault'
        }
        $tested = $json | dsc resource test -r $resource -f - 2>$TestDrive\error.log
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
        ($tested | ConvertFrom-Json).inDesiredState | Should -BeTrue
    }
    It 'rejects set input <InputJson> before compliance can skip validation' -ForEach @(
        @{ InputJson = '{}'; Diagnostic = 'The registries property is required for set' }
        @{ InputJson = '{"registries":null}'; Diagnostic = 'JSON-RPC resource diagnostic details are redacted' }
    ) {
        $folder = if ($IsWindows) { 'dsc' } else { '.dsc' }
        $settingsPath = Join-Path $root "$folder\Microsoft.Registry.OpenContainerInitaitive.settings.json"
        $InputJson | dsc resource set -r $resource -f - 2>$TestDrive/error.log
        $LASTEXITCODE | Should -Be 2 -Because (Get-Content -Raw $TestDrive/error.log)
        Get-Content -Raw $TestDrive/error.log | Should -Match "ERROR.*\(-32602\): $Diagnostic"
        $settingsPath | Should -Not -Exist
        $configuration = @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
            resources = @(@{
                name = 'Registries'; type = $resource
                properties = $InputJson | ConvertFrom-Json -AsHashtable
            })
        } | ConvertTo-Json -Depth 10
        $configuration | dsc config set --what-if -f - 2>$TestDrive/error.log
        $LASTEXITCODE | Should -Be 2 -Because (Get-Content -Raw $TestDrive/error.log)
        Get-Content -Raw $TestDrive/error.log | Should -Match "ERROR.*\(-32602\): $Diagnostic"
        $settingsPath | Should -Not -Exist

        $desired = '{"registries":{"public":{"location":"example.com"}}}'
        $desired | dsc resource set -r $resource -f - 2>$TestDrive/error.log
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $TestDrive/error.log)
        $before = Get-Content -Raw $settingsPath
        $tested = $InputJson | dsc resource test -r $resource -f - 2>$TestDrive/error.log | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $TestDrive/error.log)
        $tested.inDesiredState | Should -BeTrue
        $configuration | dsc config set --what-if -f - 2>$TestDrive/error.log
        $LASTEXITCODE | Should -Be 2 -Because (Get-Content -Raw $TestDrive/error.log)
        Get-Content -Raw $TestDrive/error.log | Should -Match "ERROR.*\(-32602\): $Diagnostic"
        Get-Content -Raw $settingsPath | Should -BeExactly $before
        $InputJson | dsc resource set -r $resource -f - 2>$TestDrive/error.log
        $LASTEXITCODE | Should -Be 2 -Because (Get-Content -Raw $TestDrive/error.log)
        Get-Content -Raw $TestDrive/error.log | Should -Match "ERROR.*\(-32602\): $Diagnostic"
        Get-Content -Raw $settingsPath | Should -BeExactly $before
    }

    It 'does not rewrite a complete registry list that is already compliant' {
        $desired = '{"registries":{"public":{"location":"example.com"}}}'
        $desired | dsc resource set -r $resource -f - 2>$TestDrive/error.log
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $TestDrive/error.log)
        $folder = if ($IsWindows) { 'dsc' } else { '.dsc' }
        $settingsPath = Join-Path $root "$folder\Microsoft.Registry.OpenContainerInitaitive.settings.json"
        $timestamp = [datetime]::new(2000, 1, 1, 0, 0, 0, [DateTimeKind]::Utc)
        [IO.File]::SetLastWriteTimeUtc($settingsPath, $timestamp)
        $output = $desired | dsc resource set -r $resource -f - 2>$TestDrive/error.log
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $TestDrive/error.log)
        ($output | ConvertFrom-Json).changedProperties | Should -HaveCount 0
        [IO.File]::GetLastWriteTimeUtc($settingsPath) | Should -Be $timestamp
    }

    It 'ignores registry map key order when testing compliance' {
        '{"registries":{"public":{"location":"example.com"},"private":{"location":"private.example"}}}' |
            dsc resource set -r $resource -f - 2>$TestDrive\error.log
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $TestDrive\error.log)
        $tested = '{"registries":{"private":{"location":"private.example"},"public":{"location":"example.com"}}}' |
            dsc resource test -r $resource -f - 2>$TestDrive\error.log
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $TestDrive\error.log)
        ($tested | ConvertFrom-Json).inDesiredState | Should -BeTrue
    }

    It 'rejects an invalid registry without writing settings' -ForEach @(
        '{"registries":{"public":{}}}'
        '{"registries":{"private":{"location":"example.com","authentication":{}}}}'
        '{"registries":[{"one":{"location":"example.com"},"two":{"location":"example.com"}}]}'
    ) {
        $_ | dsc resource set -r $resource -f - 2>$TestDrive\error.log
        $LASTEXITCODE | Should -Not -Be 0
        $folder = if ($IsWindows) { 'dsc' } else { '.dsc' }
        Join-Path $root "$folder\Microsoft.Registry.OpenContainerInitaitive.settings.json" |
            Should -Not -Exist
    }

    It 'rejects reserved registry name <FriendlyName> with a specific error' -ForEach @(
        @{ FriendlyName = 'local' }
        @{ FriendlyName = 'LOCAL' }
        @{ FriendlyName = 'LoCaL' }
    ) {
        $json = @{ registries = @{ $FriendlyName = @{ location = 'example.com' } } } |
            ConvertTo-Json -Depth 5
        $json | dsc resource set -r $resource -f - 2>$TestDrive\error.log
        $LASTEXITCODE | Should -Not -Be 0
        Get-Content -LiteralPath $TestDrive\error.log -Raw |
            Should -Match "Registry friendly name '$FriendlyName' is reserved for locally discovered resources"
        $folder = if ($IsWindows) { 'dsc' } else { '.dsc' }
        Join-Path $root "$folder\Microsoft.Registry.OpenContainerInitaitive.settings.json" |
            Should -Not -Exist
    }
}

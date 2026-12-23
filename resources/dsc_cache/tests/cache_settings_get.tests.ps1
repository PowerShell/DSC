# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

Describe 'Microsoft.DSC.Cache/Settings get' {
    BeforeAll {
        $originalAppData = $env:APPDATA
        $originalHome = $env:HOME
        $originalResourcePath = $env:DSC_RESOURCE_PATH
        $originalRestrictedPath = $env:DSC_RESTRICTED_PATH
    }

    BeforeEach {
        $fixture = Join-Path $TestDrive ([guid]::NewGuid().ToString())
        New-Item -ItemType Directory -Path $fixture | Out-Null
        $env:APPDATA = $fixture
        $env:HOME = $fixture
        $env:DSC_RESOURCE_PATH = $fixture
        $env:DSC_RESTRICTED_PATH = $null
        $settingsDirectory = if ($IsWindows) { Join-Path $fixture 'dsc' } else { Join-Path $fixture '.config\dsc' }
        $settingsFile = Join-Path $settingsDirectory 'Microsoft.DSC.Cache.settings.json'
    }

    AfterEach {
        $env:APPDATA = $originalAppData
        $env:HOME = $originalHome
        $env:DSC_RESOURCE_PATH = $originalResourcePath
        $env:DSC_RESTRICTED_PATH = $originalRestrictedPath
    }

    It 'Returns effective defaults without creating settings or cache files' {
        $result = '{}' | dsc resource get -r Microsoft.DSC.Cache/Settings -f - 2>$TestDrive/error.log | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.log -Raw)
        $result.actualState.removeAfterDaysLastUsed | Should -Be 30
        $result.actualState.maxCacheSizeMB | Should -Be 50
        $settingsDirectory | Should -Not -Exist
    }

    It 'Applies defaults independently when a property is absent' {
        New-Item -ItemType Directory -Path $settingsDirectory | Out-Null
        '{"maxCacheSizeMB":12}' | Set-Content -LiteralPath $settingsFile
        $result = '{}' | dsc resource get -r Microsoft.DSC.Cache/Settings -f - 2>$TestDrive/error.log | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.log -Raw)
        $result.actualState.removeAfterDaysLastUsed | Should -Be 30
        $result.actualState.maxCacheSizeMB | Should -Be 12
    }

    It 'Reports invalid persisted settings instead of silently using defaults' {
        New-Item -ItemType Directory -Path $settingsDirectory | Out-Null
        '{"maxCacheSizeMB":-1}' | Set-Content -LiteralPath $settingsFile
        '{}' | dsc resource get -r Microsoft.DSC.Cache/Settings -f - 2>$TestDrive/error.log
        $LASTEXITCODE | Should -Not -Be 0
        Get-Content $TestDrive/error.log -Raw | Should -Not -BeNullOrEmpty
    }
}

# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

Describe 'Microsoft.DSC.Cache/Settings set' {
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
    }

    AfterEach {
        $env:APPDATA = $originalAppData
        $env:HOME = $originalHome
        $env:DSC_RESOURCE_PATH = $originalResourcePath
        $env:DSC_RESTRICTED_PATH = $originalRestrictedPath
    }

    It 'Persists both properties and supports testing' {
        $inputJson = '{"removeAfterDaysLastUsed":7,"maxCacheSizeMB":20}'
        $result = $inputJson | dsc resource set -r Microsoft.DSC.Cache/Settings -f - 2>$TestDrive/error.log | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.log -Raw)
        $result.afterState.removeAfterDaysLastUsed | Should -Be 7
        $result.afterState.maxCacheSizeMB | Should -Be 20
        $result = $inputJson | dsc resource test -r Microsoft.DSC.Cache/Settings -f - 2>$TestDrive/error.log | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.log -Raw)
        $result.inDesiredState | Should -BeTrue
    }

    It 'Ignores null properties in testing and reports numeric differences' {
        $inputJson = '{"removeAfterDaysLastUsed":null,"maxCacheSizeMB":null}'
        $inputJson | dsc resource set -r Microsoft.DSC.Cache/Settings -f - 2>$TestDrive/error.log | Out-Null
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.log -Raw)
        $result = $inputJson | dsc resource test -r Microsoft.DSC.Cache/Settings -f - 2>$TestDrive/error.log | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.log -Raw)
        $result.inDesiredState | Should -BeTrue
        $result = '{"removeAfterDaysLastUsed":null,"maxCacheSizeMB":12}' |
            dsc resource test -r Microsoft.DSC.Cache/Settings -f - 2>$TestDrive/error.log | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.log -Raw)
        $result.inDesiredState | Should -BeFalse
        $result.differingProperties | Should -Be @('maxCacheSizeMB')
    }

    It 'Preserves unspecified values and accepts zero to disable each limit' {
        '{"removeAfterDaysLastUsed":0,"maxCacheSizeMB":0}' |
            dsc resource set -r Microsoft.DSC.Cache/Settings -f - 2>$TestDrive/error.log | Out-Null
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.log -Raw)
        $result = '{"maxCacheSizeMB":12}' |
            dsc resource set -r Microsoft.DSC.Cache/Settings -f - 2>$TestDrive/error.log | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.log -Raw)
        $result.afterState.removeAfterDaysLastUsed | Should -Be 0
        $result.afterState.maxCacheSizeMB | Should -Be 12
    }

    It 'Rejects invalid settings values' -ForEach @(
        @{ InputJson = '{"removeAfterDaysLastUsed":-1}' }
        @{ InputJson = '{"maxCacheSizeMB":1.5}' }
        @{ InputJson = '{"maxCacheSizeMB":4294967296}' }
        @{ InputJson = '{"unknown":true}' }
    ) {
        $InputJson | dsc resource set -r Microsoft.DSC.Cache/Settings -f - 2>$TestDrive/error.log
        $LASTEXITCODE | Should -Not -Be 0
        Get-Content $TestDrive/error.log -Raw | Should -Not -BeNullOrEmpty
    }
}

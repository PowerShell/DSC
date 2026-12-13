# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

Describe 'Microsoft.DSC.Cache/Discover' {
    BeforeAll {
        $originalAppData = $env:APPDATA
        $originalHome = $env:HOME
        $originalResourcePath = $env:DSC_RESOURCE_PATH
        $originalRestrictedPath = $env:DSC_RESTRICTED_PATH

        function New-CachedVersion {
            param([string]$Version, [int]$DaysAgo = 0, [int]$Size = 0)
            $directory = Join-Path $cache "resource\test-package\Test.Cache\Example\$Version"
            New-Item -ItemType Directory -Path $directory -Force | Out-Null
            @{
                '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json'
                type = 'Test.Cache/Example'
                version = $Version
                get = @{
                    executable = (Get-Command pwsh).Source
                    args = @('-NoProfile', '-NonInteractive', '-Command', "'{`"version`":`"$Version`"}'")
                }
                schema = @{ embedded = @{ type = 'object'; properties = @{ version = @{ type = 'string' } } } }
            } | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath (Join-Path $directory 'example.dsc.resource.json')
            [IO.File]::WriteAllBytes((Join-Path $directory 'implementation'), [byte[]]::new($Size))
            $marker = Join-Path $directory '.dsc-last-used'
            [IO.File]::WriteAllText($marker, '')
            [IO.File]::SetLastWriteTimeUtc($marker, [datetime]::UtcNow.AddDays(-$DaysAgo))
            $directory
        }
    }

    BeforeEach {
        $fixture = Join-Path $TestDrive ([guid]::NewGuid().ToString())
        New-Item -ItemType Directory -Path $fixture | Out-Null
        $env:APPDATA = $fixture
        $env:HOME = $fixture
        $env:DSC_RESOURCE_PATH = $fixture
        $env:DSC_RESTRICTED_PATH = $null
        $cache = if ($IsWindows) { Join-Path $fixture 'dsc\cache' } else { Join-Path $fixture '.config\dsc\cache' }
    }

    AfterEach {
        $env:APPDATA = $originalAppData
        $env:HOME = $originalHome
        $env:DSC_RESOURCE_PATH = $originalResourcePath
        $env:DSC_RESTRICTED_PATH = $originalRestrictedPath
    }

    It 'Discovers complete versions without treating discovery as use' {
        $directory = New-CachedVersion -Version 1.0.0 -DaysAgo 2
        $marker = Join-Path $directory '.dsc-last-used'
        $before = [IO.File]::GetLastWriteTimeUtc($marker)
        $extension = dsc extension list Microsoft.DSC.Cache/Discover 2>$TestDrive/error.log | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.log -Raw)
        $extension.capabilities | Should -Contain discover
        $result = dsc resource list Test.Cache/Example 2>$TestDrive/error.log | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.log -Raw)
        $result.type | Should -BeExactly 'Test.Cache/Example'
        $result.version | Should -BeExactly '1.0.0'
        $result.path | Should -Be (Join-Path $directory 'example.dsc.resource.json')
        [IO.File]::GetLastWriteTimeUtc($marker) | Should -Be $before
    }

    It 'Records actual use of the selected version without refreshing another version' {
        $first = New-CachedVersion -Version 1.0.0 -DaysAgo 2
        $second = New-CachedVersion -Version 2.0.0 -DaysAgo 2
        $firstMarker = Join-Path $first '.dsc-last-used'
        $secondMarker = Join-Path $second '.dsc-last-used'
        $before = [IO.File]::GetLastWriteTimeUtc($secondMarker)
        $configuration = @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
            resources = @(@{ name = 'Cached version'; type = 'Test.Cache/Example'; requireVersion = '=1.0.0' })
        } | ConvertTo-Json -Depth 10
        $result = dsc config get --input $configuration 2>$TestDrive/error.log | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.log -Raw)
        $result.results[0].result.actualState.version | Should -BeExactly '1.0.0'
        [IO.File]::GetLastWriteTimeUtc($firstMarker) | Should -BeGreaterThan $before
        [IO.File]::GetLastWriteTimeUtc($secondMarker) | Should -Be $before
    }

    It 'Removes expired versions but leaves recent versions and incomplete staging alone' {
        $expired = New-CachedVersion -Version 1.0.0 -DaysAgo 31
        $recent = New-CachedVersion -Version 2.0.0 -DaysAgo 2
        $staging = Join-Path $cache '.install-incomplete'
        New-Item -ItemType Directory -Path $staging | Out-Null
        $result = dsc resource list Test.Cache/Example 2>$TestDrive/error.log | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.log -Raw)
        $result.version | Should -BeExactly '2.0.0'
        $expired | Should -Not -Exist
        $recent | Should -Exist
        $staging | Should -Exist
    }

    It 'Evicts older usage first until the configured size limit is met' {
        '{"removeAfterDaysLastUsed":0,"maxCacheSizeMB":1}' |
            dsc resource set -r Microsoft.DSC.Cache/Settings -f - 2>$TestDrive/error.log | Out-Null
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.log -Raw)
        $newest = New-CachedVersion -Version 1.0.0 -DaysAgo 0 -Size 600000
        $oldest = New-CachedVersion -Version 2.0.0 -DaysAgo 5 -Size 600000
        $result = dsc resource list Test.Cache/Example 2>$TestDrive/error.log | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.log -Raw)
        $result.version | Should -BeExactly '1.0.0'
        $oldest | Should -Not -Exist
        $newest | Should -Exist
        (Get-ChildItem (Join-Path $cache 'resource') -File -Recurse -Force | Measure-Object Length -Sum).Sum |
            Should -BeLessOrEqual 1MB
    }

    It 'Does not discover or clean the implicit cache when resource paths are restricted' {
        $expired = New-CachedVersion -Version 1.0.0 -DaysAgo 31
        $binaryDirectory = Split-Path (Get-Command dsc).Source -Parent
        $env:DSC_RESTRICTED_PATH = @($fixture, $binaryDirectory, $PSHOME) -join [IO.Path]::PathSeparator
        $result = dsc resource list Test.Cache/Example 2>$TestDrive/error.log | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.log -Raw)
        $result | Should -BeNullOrEmpty
        $expired | Should -Exist
    }

    It 'Inherits workspace resource restrictions in the discover extension' {
        $expired = New-CachedVersion -Version 1.0.0 -DaysAgo 31
        $settings = @{
            resourcePath = @{
                restricted = $true
                directories = @($fixture, (Split-Path (Get-Command dsc).Source -Parent), $PSHOME)
            }
        }
        $settings | ConvertTo-Json -Depth 10 | Set-Content (Join-Path $fixture 'dsc.settings.json')
        Push-Location $fixture
        try {
            $result = dsc resource list Test.Cache/Example 2>$TestDrive/error.log | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.log -Raw)
            $result | Should -BeNullOrEmpty
            $expired | Should -Exist
            $configuration = @{
                '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
                resources = @(@{
                    name = 'Nested restricted lookup'
                    type = 'Microsoft.DSC/Group'
                    properties = @{
                        '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
                        resources = @(@{ name = 'Cached resource'; type = 'Test.Cache/Example' })
                    }
                })
            } | ConvertTo-Json -Depth 20
            dsc config get --input $configuration 2>$TestDrive/error.log | Out-Null
            $LASTEXITCODE | Should -Not -Be 0
            $expired | Should -Exist
        } finally {
            Pop-Location
        }
    }

    It 'Anchors relative restrictions before nested commands change directory' {
        $env:DSC_RESOURCE_PATH = $null
        $directory = New-CachedVersion -Version 1.0.0
        Copy-Item -LiteralPath (Join-Path $directory 'example.dsc.resource.json') `
            -Destination (Join-Path $fixture 'local.dsc.resource.json')
        @{
            resourcePath = @{
                restricted = $true
                directories = @(
                    '.', (Split-Path (Get-Command dsc).Source -Parent), (Split-Path (Get-Command pwsh).Source -Parent)
                )
            }
        } | ConvertTo-Json -Depth 10 | Set-Content (Join-Path $fixture 'dsc.settings.json')
        $configuration = @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
            resources = @(@{
                name = 'Nested restricted lookup'; type = 'Microsoft.DSC/Group'
                properties = @{
                    '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
                    resources = @(@{ name = 'Local resource'; type = 'Test.Cache/Example'; properties = @{} })
                }
            })
        } | ConvertTo-Json -Depth 20
        Push-Location $fixture
        try {
            $result = dsc config get --input $configuration 2>$TestDrive/error.log | ConvertFrom-Json -Depth 30
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.log -Raw)
            $result.hadErrors | Should -BeFalse
        } finally {
            Pop-Location
        }
    }

    It 'Invokes <Transport> resources with empty restricted path entries' -ForEach @(
        @{ Transport = 'command' }
        @{ Transport = 'JSON-RPC' }
    ) {
        $directory = New-CachedVersion -Version 1.0.0
        $manifest = Get-Content (Join-Path $directory 'example.dsc.resource.json') -Raw | ConvertFrom-Json -AsHashtable
        if ($Transport -eq 'JSON-RPC') {
            $manifest.jsonrpc = @{
                executable = (Get-Command dsctest).Source; args = @('jsonrpc')
                initializeTimeoutMS = 5000; shutdownTimeoutMS = 5000
            }
            $manifest.get = @{}
        }
        $manifest | ConvertTo-Json -Depth 10 | Set-Content (Join-Path $fixture 'local.dsc.resource.json')
        $env:DSC_RESTRICTED_PATH = @(
            '', $fixture, (Split-Path (Get-Command dsc).Source -Parent), (Split-Path (Get-Command pwsh).Source -Parent), ''
        ) -join [IO.Path]::PathSeparator
        $result = dsc resource get -r Test.Cache/Example 2>$TestDrive/error.log | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.log -Raw)
        $result.actualState | Should -Not -BeNullOrEmpty
    }

    It 'Does not let <State> cache configuration break unrelated local resources' -ForEach @(
        @{ State = 'empty environment' }
        @{ State = 'relative environment' }
        @{ State = 'cache file' }
    ) {
        $directory = New-CachedVersion -Version 1.0.0
        Copy-Item -LiteralPath (Join-Path $directory 'example.dsc.resource.json') `
            -Destination (Join-Path $fixture 'local.dsc.resource.json')
        switch ($State) {
            'empty environment' { $env:APPDATA = ''; $env:HOME = '' }
            'relative environment' { $env:APPDATA = 'relative'; $env:HOME = 'relative' }
            'cache file' {
                Remove-Item -LiteralPath $cache -Recurse -Force
                [IO.File]::WriteAllText($cache, 'not a directory')
            }
        }
        $result = dsc resource get -r Test.Cache/Example 2>$TestDrive/error.log | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.log -Raw)
        $result.actualState.version | Should -BeExactly '1.0.0'
    }

    It 'Protects <Scenario> cached resources through configuration completion' -ForEach @(
        @{ Scenario = 'selected but not yet invoked'; CleanupFirst = $true; CachedAdapter = $false }
        @{ Scenario = 'idle pooled JSON-RPC'; CleanupFirst = $false; CachedAdapter = $false }
        @{ Scenario = 'selected adapted'; CleanupFirst = $true; CachedAdapter = $true }
    ) {
        $directory = New-CachedVersion -Version 1.0.0 -Size 2000000
        $manifestPath = Join-Path $directory 'example.dsc.resource.json'
        $manifest = Get-Content -LiteralPath $manifestPath -Raw | ConvertFrom-Json -AsHashtable
        if (-not $CleanupFirst) {
            $manifest.jsonrpc = @{ executable = (Get-Command dsctest).Source; args = @('jsonrpc') }
            $manifest.get = @{}
        }
        if ($CachedAdapter) {
            $manifest.kind = 'adapter'
            $manifest.adapter = @{
                inputKind = 'full'
                list = @{
                    executable = (Get-Command pwsh).Source
                    args = @('-NoProfile', '-NonInteractive', '-Command', @'
@{
    type = 'Test.Cache/Adapted'; version = '1.0.0'; kind = 'resource'
    capabilities = @('get'); requireAdapter = 'Test.Cache/Example'
    schema = @{ type = 'object'; properties = @{ version = @{ type = 'string' } } }
} | ConvertTo-Json -Depth 10 -Compress
'@)
                }
            }
            $adapterScript = Join-Path $directory 'adapter.ps1'
            @'
$configuration = $input | Out-String | ConvertFrom-Json
$resource = $configuration.resources[0]
@{
    result = @(@{ name = $resource.name; type = $resource.type; properties = @{ version = '1.0.0' } })
} | ConvertTo-Json -Depth 10 -Compress
'@ | Set-Content -LiteralPath $adapterScript
            $manifest.get = @{
                executable = (Get-Command pwsh).Source
                args = @('-NoProfile', '-NonInteractive', '-File', $adapterScript)
                input = 'stdin'
            }
        }
        $manifest | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $manifestPath
        $scriptPath = Join-Path $fixture 'cleanup.ps1'
        @'
param([string]$CacheTool, [string]$CacheRoot, [string]$VersionDirectory)
$ErrorActionPreference = 'Stop'
'{"removeAfterDaysLastUsed":0,"maxCacheSizeMB":1}' |
    Set-Content -LiteralPath (Join-Path (Split-Path $CacheRoot -Parent) 'Microsoft.DSC.Cache.settings.json')
$null = & $CacheTool discover
if ($LASTEXITCODE -ne 0) { throw 'Cache discovery failed' }
@{ protected = Test-Path -LiteralPath $VersionDirectory } | ConvertTo-Json -Compress
'@ | Set-Content -LiteralPath $scriptPath
        @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json'
            type = 'Test.Cache/Cleanup'
            version = '1.0.0'
            get = @{
                executable = (Get-Command pwsh).Source
                args = @('-NoProfile', '-NonInteractive', '-File', $scriptPath,
                    '-CacheTool', (Get-Command dsc_cache).Source, '-CacheRoot', $cache,
                    '-VersionDirectory', $directory)
            }
            schema = @{ embedded = @{ type = 'object'; properties = @{ protected = @{ type = 'boolean' } } } }
        } | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath (Join-Path $fixture 'cleanup.dsc.resource.json')
        $cachedResource = @{ name = 'Cached resource'; type = 'Test.Cache/Example' }
        if ($CachedAdapter) {
            $cachedResource.type = 'Test.Cache/Adapted'
            $cachedResource.directives = @{ requireAdapter = 'Test.Cache/Example' }
        }
        $cleanupResource = @{ name = 'Cleanup'; type = 'Test.Cache/Cleanup' }
        if ($CleanupFirst) {
            $cachedResource.dependsOn = @("[resourceId('Test.Cache/Cleanup', 'Cleanup')]")
        } else {
            $cleanupResource.dependsOn = @("[resourceId('Test.Cache/Example', 'Cached resource')]")
        }
        $configuration = @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
            resources = @($cachedResource, $cleanupResource)
        } | ConvertTo-Json -Depth 10
        $result = dsc config get --input $configuration 2>$TestDrive/error.log | ConvertFrom-Json -Depth 20
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.log -Raw)
        $result.hadErrors | Should -BeFalse
        ($result.results | Where-Object type -EQ 'Test.Cache/Cleanup').result.actualState.protected | Should -BeTrue
        $directory | Should -Exist
        dsc_cache discover 2>$TestDrive/error.log | Should -BeNullOrEmpty
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.log -Raw)
        $directory | Should -Not -Exist
    }

    It 'Defers cleanup across processes until a cached invocation releases its lease' {
        $directory = New-CachedVersion -Version 1.0.0 -Size 2000000
        $signal = Join-Path $fixture 'running'
        $release = Join-Path $fixture 'release'
        $scriptPath = Join-Path $directory 'get.ps1'
        @'
param([string]$SignalFile, [string]$ReleaseFile)
[IO.File]::WriteAllText($SignalFile, '')
$deadline = [datetime]::UtcNow.AddSeconds(60)
while (-not (Test-Path -LiteralPath $ReleaseFile) -and [datetime]::UtcNow -lt $deadline) {
    Start-Sleep -Milliseconds 50
}
'{"version":"1.0.0"}'
'@ | Set-Content -LiteralPath $scriptPath
        $manifestPath = Join-Path $directory 'example.dsc.resource.json'
        $manifest = Get-Content -LiteralPath $manifestPath -Raw | ConvertFrom-Json -AsHashtable
        $manifest.get.args = @('-NoProfile', '-NonInteractive', '-File', $scriptPath, '-SignalFile', $signal, '-ReleaseFile', $release)
        $manifest | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $manifestPath
        $process = Start-Process -FilePath (Get-Command dsc).Source `
            -ArgumentList @('resource', 'get', '-r', 'Test.Cache/Example') -PassThru `
            -RedirectStandardOutput (Join-Path $fixture 'result.json') `
            -RedirectStandardError (Join-Path $fixture 'invoke-error.log')
        try {
            $deadline = [datetime]::UtcNow.AddSeconds(30)
            while (-not (Test-Path -LiteralPath $signal) -and -not $process.HasExited -and [datetime]::UtcNow -lt $deadline) {
                Start-Sleep -Milliseconds 50
            }
            $signal | Should -Exist -Because (Get-Content (Join-Path $fixture 'invoke-error.log') -Raw)
            '{"removeAfterDaysLastUsed":0,"maxCacheSizeMB":1}' |
                Set-Content -LiteralPath (Join-Path (Split-Path $cache -Parent) 'Microsoft.DSC.Cache.settings.json')
            $result = dsc resource list Test.Cache/Example 2>$TestDrive/error.log | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.log -Raw)
            $result.version | Should -BeExactly '1.0.0'
            $directory | Should -Exist
            [IO.File]::WriteAllText($release, '')
            $process.WaitForExit(30000) | Should -BeTrue
            $process.ExitCode | Should -Be 0 -Because (Get-Content (Join-Path $fixture 'invoke-error.log') -Raw)
            dsc resource list Test.Cache/Example 2>$TestDrive/error.log | Should -BeNullOrEmpty
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.log -Raw)
            $directory | Should -Not -Exist
        } finally {
            [IO.File]::WriteAllText($release, '')
            if (-not $process.HasExited -and -not $process.WaitForExit(5000)) {
                Stop-Process -Id $process.Id
                $process.WaitForExit()
            }
            $process.Dispose()
        }
    }
}

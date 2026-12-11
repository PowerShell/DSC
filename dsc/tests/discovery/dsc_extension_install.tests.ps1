# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

Describe 'Install extensions' {
    BeforeAll {
        $savedEnvironment = @{}
        foreach ($name in 'APPDATA', 'HOME', 'DSC_RESOURCE_PATH', 'DSC_RESTRICTED_PATH', 'DSC_INSTALL_TEST_MODE') {
            $savedEnvironment[$name] = [Environment]::GetEnvironmentVariable($name)
        }
        $dscCommand = (Get-Command dsc).Source
    }

    BeforeEach {
        $fixture = Join-Path $TestDrive ([guid]::NewGuid().ToString())
        New-Item -ItemType Directory -Path $fixture | Out-Null
        $env:APPDATA = $fixture
        $env:HOME = $fixture
        $env:DSC_RESOURCE_PATH = $fixture
        $env:DSC_RESTRICTED_PATH = $null
        $env:DSC_INSTALL_TEST_MODE = $null
        $cache = if ($IsWindows) { Join-Path $fixture 'dsc\cache' } else { Join-Path $fixture '.config\dsc\cache' }

        @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/extension/manifest.json'
            type = 'Test/Remote'; version = '1.0.0'
            discover = @{
                network = $true
                executable = (Get-Command pwsh).Source
                args = @('-NoProfile', '-NonInteractive', '-Command', @'
@{
    resourceMetadata = @{
        type = 'Test.Install/Example'; version = '1.2.3'; kind = 'resource'; capabilities = @('get')
    }
    registry = 'install-test'
    installer = 'Test/Installer'
} | ConvertTo-Json -Depth 10 -Compress
'@)
            }
        } | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath (Join-Path $fixture 'remote.dsc.extension.json')

        @'
param([string]$InputJson, [string]$CacheRoot)
$ErrorActionPreference = 'Stop'
Add-Content -LiteralPath (Join-Path $PSScriptRoot 'install.log') -Value $InputJson
if ($env:DSC_INSTALL_TEST_MODE -eq 'fail') { exit 7 }
$request = $InputJson | ConvertFrom-Json
$directory = Join-Path $CacheRoot "resource\test-package\Test.Install\Example\$($request.version)"
if ($env:DSC_INSTALL_TEST_MODE -eq 'outside') { $directory = $PSScriptRoot }
New-Item -ItemType Directory -Path $directory -Force | Out-Null
$manifestPath = Join-Path $directory 'example.dsc.resource.json'
@{
    '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json'
    type = $request.type; version = $request.version
    get = @{
        executable = (Get-Command pwsh).Source
        args = @('-NoProfile', '-NonInteractive', '-Command', '''{"installed":true}''')
    }
    schema = @{ embedded = @{ type = 'object'; properties = @{ installed = @{ type = 'boolean' } } } }
} | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $manifestPath
@{ manifestPath = $manifestPath } | ConvertTo-Json -Compress
'@ | Set-Content -LiteralPath (Join-Path $fixture 'install.ps1')
        @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/extension/manifest.json'
            type = 'Test/Installer'; version = '1.0.0'
            install = @{
                executable = (Get-Command pwsh).Source
                args = @('-NoProfile', '-NonInteractive', '-File', (Join-Path $fixture 'install.ps1'),
                    @{ inputArg = '-InputJson' }, @{ cacheArg = '-CacheRoot' })
            }
        } | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath (Join-Path $fixture 'installer.dsc.extension.json')
        $configuration = @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
            resources = @(@{ name = 'Remote example'; type = 'Test.Install/Example'; requireVersion = '=1.2.3' })
        } | ConvertTo-Json -Depth 10 -Compress
    }

    AfterEach {
        $env:APPDATA = $savedEnvironment.APPDATA
        $env:HOME = $savedEnvironment.HOME
        $env:DSC_RESOURCE_PATH = $savedEnvironment.DSC_RESOURCE_PATH
        $env:DSC_RESTRICTED_PATH = $savedEnvironment.DSC_RESTRICTED_PATH
        $env:DSC_INSTALL_TEST_MODE = $savedEnvironment.DSC_INSTALL_TEST_MODE
    }

    It 'Lists install capabilities and remote metadata without installing' {
        $extension = & $dscCommand extension list 'Test/Installer' | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $extension.capabilities | Should -Be @('install')
        $resource = & $dscCommand resource list 'Test.Install/Example' | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $resource.installer | Should -BeExactly 'Test/Installer'
        Join-Path $fixture 'install.log' | Should -Not -Exist
        $cache | Should -Not -Exist
    }

    It 'Validates command and JSON-RPC installers with the <SchemaKind> schema' -ForEach @(
        @{ SchemaKind = 'engine' }
        @{ SchemaKind = 'published' }
        @{ SchemaKind = 'authoring' }
    ) {
        $schema = switch ($SchemaKind) {
            engine { & $dscCommand schema -t extension-manifest | Out-String }
            published { Get-Content "$PSScriptRoot\..\..\..\schemas\v3\bundled\extension\manifest.json" -Raw }
            authoring { Get-Content "$PSScriptRoot\..\..\..\schemas\v3\bundled\extension\manifest.vscode.json" -Raw }
        }
        $manifest = Get-Content (Join-Path $fixture 'installer.dsc.extension.json') -Raw | ConvertFrom-Json -AsHashtable
        $manifest | ConvertTo-Json -Depth 20 | Test-Json -Schema $schema | Should -BeTrue
        $manifest.install = @{ jsonrpc = @{ executable = 'oci_registry'; args = @('install') } }
        $manifest | ConvertTo-Json -Depth 20 | Test-Json -Schema $schema | Should -BeTrue
        foreach ($case in @(
            @{ args = @() }
            @{ args = @(@{ inputArg = '--input' }) }
            @{ args = @(@{ cacheArg = '--cache' }) }
            @{ args = @(@{ inputArg = '--input' }, @{ cacheArg = '--cache' }, @{ cacheArg = '--cache' }) }
            @{ args = @(@{ inputArg = '--input'; cacheArg = '--cache' }) }
        )) {
            $manifest.install = @{ executable = 'example'; args = $case.args }
            $manifest | ConvertTo-Json -Depth 20 |
                Test-Json -Schema $schema -ErrorAction SilentlyContinue | Should -BeFalse
        }
    }

    It 'Installs using <Transport> and reuses the cached resource without either extension' -ForEach @(
        @{ Transport = 'command' }
        @{ Transport = 'JSON-RPC' }
    ) {
        if ($Transport -eq 'JSON-RPC') {
            @'
$ErrorActionPreference = 'Stop'
while ($line = [Console]::ReadLine()) {
    $request = $line | ConvertFrom-Json
    switch ($request.method) {
        initialize { $result = @{ protocolVersion = 1; operations = @('install') } }
        dsc_invoke {
            if ($request.params.operation -ne 'install') { throw 'Unexpected operation' }
            $inputJson = $request.params.input | ConvertTo-Json -Compress
            $result = & "$PSScriptRoot\install.ps1" -InputJson $inputJson -CacheRoot $request.params.cache |
                ConvertFrom-Json
        }
        shutdown { $result = $null }
        exit { exit 0 }
        default { throw 'Unexpected method' }
    }
    if ($null -ne $request.id) {
        @{ jsonrpc = '2.0'; id = $request.id; result = $result } | ConvertTo-Json -Depth 20 -Compress
    }
}
'@ | Set-Content -LiteralPath (Join-Path $fixture 'install-rpc.ps1')
            $path = Join-Path $fixture 'installer.dsc.extension.json'
            $manifest = Get-Content -LiteralPath $path -Raw | ConvertFrom-Json -AsHashtable
            $manifest.install = @{
                jsonrpc = @{
                    executable = (Get-Command pwsh).Source
                    args = @('-NoProfile', '-NonInteractive', '-File', (Join-Path $fixture 'install-rpc.ps1'))
                }
            }
            $manifest | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $path
        }
        $result = & $dscCommand config get --input $configuration | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $result.results[0].result.actualState.installed | Should -BeTrue
        $request = Get-Content -LiteralPath (Join-Path $fixture 'install.log') | ConvertFrom-Json
        $request.type | Should -BeExactly 'Test.Install/Example'
        $request.version | Should -BeExactly '1.2.3'
        $request.registry | Should -BeExactly 'install-test'
        Join-Path $cache 'resource\test-package\Test.Install\Example\1.2.3\example.dsc.resource.json' | Should -Exist
        Remove-Item -LiteralPath (Join-Path $fixture 'remote.dsc.extension.json'), (Join-Path $fixture 'installer.dsc.extension.json')
        $result = & $dscCommand config get --input $configuration | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $result.results[0].result.actualState.installed | Should -BeTrue
        @(Get-Content -LiteralPath (Join-Path $fixture 'install.log')).Count | Should -Be 1
    }

    It 'Propagates installer failures rather than invoking remote metadata' {
        $env:DSC_INSTALL_TEST_MODE = 'fail'
        & $dscCommand config get --input $configuration 2> (Join-Path $fixture 'error.log')
        $LASTEXITCODE | Should -Not -Be 0
        Join-Path $fixture 'install.log' | Should -Exist
        Join-Path $cache 'resource' | Should -Not -Exist
    }

    It 'Rejects an installer result outside the cache' {
        $env:DSC_INSTALL_TEST_MODE = 'outside'
        & $dscCommand config get --input $configuration 2> (Join-Path $fixture 'error.log')
        $LASTEXITCODE | Should -Not -Be 0
        Get-Content -LiteralPath (Join-Path $fixture 'error.log') -Raw | Should -Match 'inside the resource cache'
    }

    It 'Honors restricted resource paths instead of extending them with installations' {
        $env:DSC_RESTRICTED_PATH = @($fixture, $PSHOME) -join [IO.Path]::PathSeparator
        & $dscCommand config get --input $configuration 2> (Join-Path $fixture 'error.log')
        $LASTEXITCODE | Should -Not -Be 0
        Join-Path $fixture 'install.log' | Should -Not -Exist
        $cache | Should -Not -Exist
    }
}

# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

Describe 'Install extensions' {
    BeforeAll {
        $savedEnvironment = @{}
        foreach ($name in 'APPDATA', 'HOME', 'DSC_RESOURCE_PATH', 'DSC_RESTRICTED_PATH', 'DSC_INSTALL_TEST_MODE') {
            $savedEnvironment[$name] = [Environment]::GetEnvironmentVariable($name)
        }
        $dscCommand = (Get-Command dsc).Source

        function Send-InstallMcpRequest {
            param($Process, [hashtable]$Request)
            $Process.StandardInput.WriteLine(($Request | ConvertTo-Json -Depth 20 -Compress))
            $read = $Process.StandardOutput.ReadLineAsync()
            if (-not $read.Wait(60000)) {
                Stop-Process -Id $Process.Id
                $Process.WaitForExit()
                throw "MCP request timed out: $($errors.GetAwaiter().GetResult())"
            }
            $response = $read.Result | ConvertFrom-Json -Depth 30
            $response.error | Should -BeNullOrEmpty -Because ($response | ConvertTo-Json -Depth 30)
            $response
        }

        function Invoke-InstallMcp {
            param([scriptblock]$Test)
            $start = [Diagnostics.ProcessStartInfo]::new($dscCommand)
            $start.ArgumentList.Add('server')
            $start.UseShellExecute = $false
            $start.RedirectStandardInput = $true
            $start.RedirectStandardOutput = $true
            $start.RedirectStandardError = $true
            $start.Environment['PATH'] = @($PSHOME, (Split-Path $dscCommand -Parent)) -join [IO.Path]::PathSeparator
            $start.Environment['PSModulePath'] = $fixture
            $process = [Diagnostics.Process]::Start($start)
            $errors = $process.StandardError.ReadToEndAsync()
            try {
                Send-InstallMcpRequest $process @{
                    jsonrpc = '2.0'; id = 1; method = 'initialize'
                    params = @{
                        protocolVersion = '2024-11-05'; capabilities = @{ tools = @{} }
                        clientInfo = @{ name = 'Install regression'; version = '1.0.0' }
                    }
                } | Out-Null
                $process.StandardInput.WriteLine('{"jsonrpc":"2.0","method":"notifications/initialized"}')
                & $Test $process
            } finally {
                $process.StandardInput.Close()
                if (-not $process.WaitForExit(10000)) { Stop-Process -Id $process.Id }
                $errors.GetAwaiter().GetResult() | Set-Content (Join-Path $fixture 'mcp-errors.log')
                $process.Dispose()
            }
        }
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
$manifest = @{
    '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json'
    type = $request.type; version = $request.version
    get = @{
        executable = (Get-Command pwsh).Source
        args = @('-NoProfile', '-NonInteractive', '-Command', '''{"installed":true}''')
    }
    schema = @{ embedded = @{ type = 'object'; properties = @{ installed = @{ type = 'boolean' } } } }
}
if ($env:DSC_INSTALL_TEST_MODE -eq 'local-binary') {
    $filename = if ($IsWindows) { 'pwsh.exe' } else { 'pwsh' }
    Copy-Item -LiteralPath (Get-Command dscecho).Source -Destination (Join-Path $directory $filename)
    $manifest.get = @{ executable = 'pwsh'; args = @('--input', '{"output":{"installed":true}}') }
    $manifest.schema.embedded = @{ type = 'object'; properties = @{ output = @{ type = 'object' } } }
}
$manifest | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $manifestPath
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

    It 'Resolves installer references within authoring output bundles' {
        foreach ($name in 'extension\stdout\discover', 'outputs\resource\list') {
            $schema = Get-Content "$PSScriptRoot\..\..\..\schemas\v3\bundled\$name.vscode.json" -Raw
            $instance = @{
                installer = 'Test/Installer'
                registry = 'install-test'
                resourceMetadata = @{ type = 'Test.Install/Example'; version = '1.2.3'; kind = 'resource'; capabilities = @('get') }
            }
            if ($name -eq 'outputs\resource\list') { $instance = @{ installer = 'Test/Installer' } }
            $instance | ConvertTo-Json -Depth 10 | Test-Json -Schema $schema | Should -BeTrue
            $instance.installer = 'invalid'
            $instance | ConvertTo-Json -Depth 10 | Test-Json -Schema $schema -ErrorAction SilentlyContinue | Should -BeFalse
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

    It 'Prefers the selected implementation over a same-named PATH binary after install and rediscovery' {
        $env:DSC_INSTALL_TEST_MODE = 'local-binary'
        $result = & $dscCommand config get --input $configuration | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $result.results[0].result.actualState.output.installed | Should -BeTrue
        Remove-Item -LiteralPath (Join-Path $fixture 'remote.dsc.extension.json'), (Join-Path $fixture 'installer.dsc.extension.json')
        $result = & $dscCommand config get --input $configuration | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $result.results[0].result.actualState.output.installed | Should -BeTrue
    }

    It 'Keeps MCP schema fallback and adapter-filtered listing installation-free' {
        $path = Join-Path $fixture 'remote.dsc.extension.json'
        $remote = Get-Content $path -Raw | ConvertFrom-Json -AsHashtable
        $remote.discover.args[-1] = $remote.discover.args[-1].Replace("kind = 'resource'", "kind = 'adapter'")
        $remote | ConvertTo-Json -Depth 10 | Set-Content $path
        Invoke-InstallMcp {
            param($process)
            foreach ($tool in 'show_dsc_resource', 'list_dsc_resources') {
                $arguments = if ($tool -eq 'show_dsc_resource') {
                    @{ type = 'Test.Install/Example' }
                } else { @{ adapter = 'Test.Install/Example' } }
                $response = Send-InstallMcpRequest $process @{
                    jsonrpc = '2.0'; id = 2; method = 'tools/call'
                    params = @{ name = $tool; arguments = $arguments }
                }
                $response.result.isError | Should -Not -BeTrue
                Join-Path $fixture 'install.log' | Should -Not -Exist
            }
        }
    }

    It 'Reacquires a cached version evicted between requests in the same MCP process' {
        Invoke-InstallMcp {
            param($process)
            foreach ($attempt in 1..2) {
                $response = Send-InstallMcpRequest $process @{
                    jsonrpc = '2.0'; id = $attempt + 1; method = 'tools/call'
                    params = @{
                        name = 'invoke_dsc_resource'
                        arguments = @{ type = 'Test.Install/Example'; operation = 'get'; properties_json = '{}' }
                    }
                }
                $response.result.isError | Should -Not -BeTrue -Because ($response | ConvertTo-Json -Depth 30)
                $response.result.structuredContent.result.actualState.installed | Should -BeTrue
                if ($attempt -eq 1) {
                    $directory = Join-Path $cache 'resource\test-package\Test.Install\Example\1.2.3'
                    Remove-Item -LiteralPath $directory -Recurse -Force
                }
            }
            @(Get-Content -LiteralPath (Join-Path $fixture 'install.log')).Count | Should -Be 2
        }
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

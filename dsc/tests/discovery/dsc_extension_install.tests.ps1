# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

Describe 'Install extensions' {
    BeforeAll {
        $savedEnvironment = @{}
        foreach ($name in 'PATH', 'APPDATA', 'HOME', 'DSC_RESOURCE_PATH', 'DSC_RESTRICTED_PATH', 'DSC_INSTALL_TEST_MODE') {
            $savedEnvironment[$name] = [Environment]::GetEnvironmentVariable($name)
        }
        . "$PSScriptRoot\..\..\..\schemas\test.helpers.ps1"
        $schemaDirectory = New-DscSchemaTestDirectory -Path (Join-Path $TestDrive 'schema-build')

        $source = Get-Item -LiteralPath (Get-Command dsc -CommandType Application -ErrorAction Stop |
            Select-Object -First 1).Source -ErrorAction Stop
        $source = $source.ResolveLinkTarget($true) ?? $source
        $dscHome = (New-Item -ItemType Directory -Path (Join-Path $TestDrive 'dsc') -ErrorAction Stop).FullName
        foreach ($name in $source.Name, "dscecho$($source.Extension)", "dsc_cache$($source.Extension)",
            'cache.dsc.extension.json', 'group.dsc.resource.json', 'dsc.settings.json', 'dsc_default.settings.json') {
            Copy-Item -LiteralPath (Join-Path $source.DirectoryName $name) -Destination $dscHome -ErrorAction Stop
        }
        $dscCommand = Join-Path $dscHome $source.Name
        $env:PATH = @($dscHome, $PSHOME) -join [IO.Path]::PathSeparator
        $env:DSC_RESOURCE_PATH = $dscHome
        $env:DSC_RESTRICTED_PATH = $null
        $extensions = & $dscCommand -p none extension list --output-format json
        if ($LASTEXITCODE -ne 0) {
            throw "Could not list the isolated DSC extensions (exit code $LASTEXITCODE)."
        }
        $extensionTypes = @(($extensions | ConvertFrom-Json -ErrorAction Stop).type | Select-Object -Unique)
        if ($extensionTypes.Count -ne 1 -or $extensionTypes[0] -ne 'Microsoft.DSC.Cache/Discover') {
            throw "Expected only the cache extension in the isolated DSC directory, but found: $($extensionTypes -join ', ')"
        }

        function Send-InstallMcpRequest {
            param($Process, [hashtable]$Request, [switch]$AllowError)
            $Process.StandardInput.WriteLine(($Request | ConvertTo-Json -Depth 20 -Compress))
            $read = $Process.StandardOutput.ReadLineAsync()
            if (-not $read.Wait(60000)) {
                Stop-Process -Id $Process.Id
                $Process.WaitForExit()
                throw "MCP request timed out: $($errors.GetAwaiter().GetResult())"
            }
            $response = $read.Result | ConvertFrom-Json -Depth 30
            if (-not $AllowError) {
                $response.error | Should -BeNullOrEmpty -Because ($response | ConvertTo-Json -Depth 30)
            }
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
$discovered = @{
    resourceMetadata = @{
        type = 'Test.Install/Example'; version = '1.2.3'; kind = 'resource'; capabilities = @('get')
    }
    registry = 'install-test'
    installer = 'Test/Installer'
}
if ($env:DSC_INSTALL_TEST_MODE -eq 'pin') {
    $discovered.installContext = 'opaque discovery context'
}
$discovered | ConvertTo-Json -Depth 10 -Compress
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

    AfterAll {
        $env:PATH = $savedEnvironment.PATH
        $env:DSC_RESOURCE_PATH = $savedEnvironment.DSC_RESOURCE_PATH
        $env:DSC_RESTRICTED_PATH = $savedEnvironment.DSC_RESTRICTED_PATH
    }

    It 'Quarantines adapter-mismatched installations across subsequent lookups' {
        $remote = Get-Content (Join-Path $fixture 'remote.dsc.extension.json') -Raw | ConvertFrom-Json -AsHashtable
        $remote.discover.args[-1] = $remote.discover.args[-1].Replace(
            "kind = 'resource';", "kind = 'resource'; requireAdapter = 'Test/Expected';")
        $remote | ConvertTo-Json -Depth 10 | Set-Content (Join-Path $fixture 'remote.dsc.extension.json')
        & $dscCommand resource get -r Test.Install/Example 2>$TestDrive/error.log | Out-Null
        $LASTEXITCODE | Should -Not -Be 0
        $failure = Get-Content $TestDrive/error.log -Raw
        Join-Path $fixture 'install.log' | Should -Exist
        Remove-Item -LiteralPath (Join-Path $fixture 'remote.dsc.extension.json'), (Join-Path $fixture 'installer.dsc.extension.json')
        $listed = & $dscCommand resource list Test.Install/Example 2>$TestDrive/error.log
        $LASTEXITCODE | Should -Be 0
        $listed | Should -BeNullOrEmpty
        & $dscCommand resource get -r Test.Install/Example 2>$TestDrive/error.log | Out-Null
        $LASTEXITCODE | Should -Not -Be 0
        $failure | Should -Match 'quarantined'
        Join-Path $cache 'resource\test-package\Test.Install\Example\1.2.3\.dsc-rejected' | Should -Exist
    }

    It 'Lists install capabilities and remote metadata without installing' {
        $extension = & $dscCommand extension list 'Test/Installer' | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $extension.capabilities | Should -Be @('install')
        $resource = & $dscCommand resource list 'Test.Install/Example' | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $resource.installer | Should -BeExactly 'Test/Installer'
        Join-Path $fixture 'install.log' | Should -Not -Exist
        Join-Path $cache 'resource' | Should -Not -Exist
    }

    It 'Validates command and JSON-RPC installers with the <SchemaKind> schema' -ForEach @(
        @{ SchemaKind = 'engine' }
        @{ SchemaKind = 'generated' }
        @{ SchemaKind = 'generated-editor' }
    ) {
        $schema = switch ($SchemaKind) {
            engine { & $dscCommand schema -t extension-manifest | Out-String }
            generated {
                Get-Content -LiteralPath (Join-Path $schemaDirectory 'bundled\extension\manifest.json') -Raw
            }
            generated-editor {
                Get-Content -LiteralPath (Join-Path $schemaDirectory 'bundled\extension\manifest.vscode.json') -Raw
            }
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

    It 'Validates installer identity in regenerated <SchemaPath> editor bundle' -ForEach @(
        @{ SchemaPath = 'extension\stdout\discover'; IsResourceList = $false }
        @{ SchemaPath = 'outputs\resource\list'; IsResourceList = $true }
    ) {
        $schema = Get-Content -LiteralPath (
            Join-Path $schemaDirectory "bundled\$SchemaPath.vscode.json"
        ) -Raw
        $instance = if ($IsResourceList) {
            @{
                type = 'Test.Install/Example'
                kind = 'resource'
                version = '1.2.3'
                capabilities = @('get')
                registry = 'install-test'
                installer = 'Test/Installer'
                deprecationMessage = $null
                path = $null
                description = $null
                directory = $null
                implementedAs = $null
                author = $null
                properties = $null
                requireAdapter = $null
                schema = $null
                manifest = $null
                adaptedManifest = $null
                adaptedContent = $null
            }
        } else {
            @{
                installer = 'Test/Installer'
                registry = 'install-test'
                resourceMetadata = @{
                    type = 'Test.Install/Example'
                    version = '1.2.3'
                    kind = 'resource'
                    capabilities = @('get')
                }
            }
        }
        $instance | ConvertTo-Json -Depth 10 |
            Test-Json -Schema $schema -ErrorAction Stop | Should -BeTrue
        $instance.installer = 'invalid'
        $instance | ConvertTo-Json -Depth 10 |
            Test-Json -Schema $schema -ErrorAction SilentlyContinue | Should -BeFalse
    }

    It 'Accepts resource version <Version> in the regenerated install request' -ForEach @(
        @{ Version = '1.2.3' }
        @{ Version = '2026-01-15' }
        @{ Version = '2026-01-15-preview' }
    ) {
        $null = Test-Json -Json '{}' -Schema '{}'
        $options = [Json.Schema.EvaluationOptions]::new()
        $options.SchemaRegistry.Fetch = {
            param($uri)
            throw "Unavailable offline schema reference: $uri"
        }

        foreach ($name in 'resourceType', 'resourceVersion', 'semver', 'dateVersion') {
            $text = Get-Content -LiteralPath (
                Join-Path $schemaDirectory "definitions\$name.json"
            ) -Raw
            $definition = [Json.Schema.JsonSchema]::FromText($text)
            $id = (ConvertFrom-Json -InputObject $text).'$id'
            $options.SchemaRegistry.Register([uri]$id, $definition)
        }

        $schema = [Json.Schema.JsonSchema]::FromText(
            (Get-Content -LiteralPath (
                Join-Path $schemaDirectory 'extension\input\install.json'
            ) -Raw)
        )
        $request = @{
            type = 'Test/Resource'
            version = $Version
            registry = 'test'
        }
        foreach ($case in @(
            @{ Valid = $true }
            @{ Value = 'opaque discovery context'; Valid = $true }
            @{ Value = 42; Valid = $false }
        )) {
            if ($case.ContainsKey('Value')) {
                $request.installContext = $case.Value
            }
            $instance = [System.Text.Json.Nodes.JsonNode]::Parse(($request | ConvertTo-Json))
            $schema.Evaluate($instance, $options).IsValid | Should -Be $case.Valid
        }
    }

    It 'Validates install context in the regenerated discovery schemas' {
        $forms = @{
            Canonical = 'extension/stdout/discover.json'
            Bundle = 'bundled/extension/stdout/discover.json'
            EditorBundle = 'bundled/extension/stdout/discover.vscode.json'
        }
        $sets = foreach ($form in $forms.Keys) {
            @{ Name = $form; Root = $schemaDirectory; Form = $form }
        }
        $cases = foreach ($case in @(
            @{ Id = 'omitted'; Valid = $true }
            @{ Id = 'string'; Value = 'opaque discovery context'; Valid = $true }
            @{ Id = 'number'; Value = 42; Valid = $false }
        )) {
            $record = @{
                registry = 'test'
                resourceMetadata = @{ type = 'Test/Resource'; version = '1.2.3'; kind = 'resource'; capabilities = @('get') }
            }
            if ($case.ContainsKey('Value')) {
                $record.installContext = $case.Value
            }
            $expect = @{}
            foreach ($form in $forms.Keys) {
                $expect[$form] = @{ valid = $case.Valid }
                if (!$case.Valid) {
                    $expect[$form].diagnostic = @{ instancePointer = '/installContext'; keyword = 'type' }
                }
            }
            @{ id = $case.Id; instance = $record; checks = @(@{ schema = $forms; expect = $expect }) }
        }
        $caseFile = Join-Path $TestDrive 'discover-install-context.json'
        @{ cases = $cases } | ConvertTo-Json -Depth 12 | Set-Content -LiteralPath $caseFile
        $result = & "$PSScriptRoot\..\..\..\.github\skills\update-schemas\tools\Test-DscSchemaCase.ps1" -CaseFile $caseFile -SchemaSet $sets
        $result.Outcome | Should -Be 'Passed' -Because ($result.Cases | ConvertTo-Json -Depth 12 -Compress)
    }

    It 'Reacquires a cached version evicted during adapter discovery before selection protection' {
        dsc resource get -r Test.Install/Example 2>(Join-Path $fixture 'error.log') | Out-Null
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content (Join-Path $fixture 'error.log') -Raw)
        $directory = Join-Path $cache 'resource\test-package\Test.Install\Example\1.2.3'
        @'
param([string]$VersionDirectory)
if (Test-Path -LiteralPath $VersionDirectory) {
    Remove-Item -LiteralPath $VersionDirectory -Recurse -Force
}
@{
    type = 'Test.Install/Trigger'; version = '1.0.0'; kind = 'resource'
    capabilities = @('get'); requireAdapter = 'Test/CacheEvictor'
    schema = @{ type = 'object' }
} | ConvertTo-Json -Depth 10 -Compress
'@ | Set-Content -LiteralPath (Join-Path $fixture 'evict.ps1')
        @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json'
            type = 'Test/CacheEvictor'; version = '1.0.0'; kind = 'adapter'
            adapter = @{
                inputKind = 'full'
                list = @{
                    executable = (Get-Command pwsh).Source
                    args = @('-NoProfile', '-File', (Join-Path $fixture 'evict.ps1'), $directory)
                }
            }
            get = @{
                executable = (Get-Command pwsh).Source
                args = @('-NoProfile', '-NonInteractive', '-Command', '''{"result":[{"name":"Trigger","type":"Test.Install/Trigger","properties":{}}]}''')
                input = 'stdin'
            }
            schema = @{ embedded = @{ type = 'object' } }
        } | ConvertTo-Json -Depth 15 | Set-Content -LiteralPath (Join-Path $fixture 'evictor.dsc.resource.json')
        $document = $configuration | ConvertFrom-Json -AsHashtable
        $document.resources += @{ name = 'Trigger'; type = 'Test.Install/Trigger' }
        $result = dsc config get --input ($document | ConvertTo-Json -Depth 15 -Compress) `
            2>(Join-Path $fixture 'error.log') | ConvertFrom-Json -Depth 20
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content (Join-Path $fixture 'error.log') -Raw)
        $result.hadErrors | Should -BeFalse
        $directory | Should -Exist
        @(Get-Content (Join-Path $fixture 'install.log')).Count | Should -Be 2
    }

    It 'Does not install uncached resources during <Mode> what-if' -ForEach @(
        @{ Mode = 'resource' }
        @{ Mode = 'config' }
        @{ Mode = 'grouped config' }
    ) {
        if ($Mode -eq 'grouped config') {
            $nested = $configuration | ConvertFrom-Json -AsHashtable
            $configuration = @{
                '$schema' = $nested.'$schema'
                resources = @(@{
                    name = 'Nested resources'
                    type = 'Microsoft.DSC/Group'
                    properties = $nested
                })
            } | ConvertTo-Json -Depth 20 -Compress
        }
        $arguments = if ($Mode -ne 'resource') {
            @('config', 'set', '--what-if', '--input', $configuration)
        } else {
            @('resource', 'set', '-r', 'Test.Install/Example', '--what-if', '--input', '{}')
        }
        & $dscCommand @arguments 2> (Join-Path $fixture 'error.log')
        $LASTEXITCODE | Should -Not -Be 0
        $expectedError = if ($Mode -eq 'grouped config') {
            'Resource validation failed; invocation details are redacted'
        } else {
            'cache it before running what-if'
        }
        Get-Content (Join-Path $fixture 'error.log') -Raw | Should -Match $expectedError
        Join-Path $fixture 'install.log' | Should -Not -Exist
    }

    It 'Preserves installer diagnostics in MCP and refuses uncached MCP previews' {
        Invoke-InstallMcp {
            param($process)
            $response = Send-InstallMcpRequest $process -AllowError -Request @{
                jsonrpc = '2.0'; id = 2; method = 'tools/call'
                params = @{
                    name = 'invoke_dsc_resource'
                    arguments = @{ type = 'Test.Install/Example'; operation = 'set'; what_if = $true; properties_json = '{}' }
                }
            }
            $response.error.code | Should -Be -32603
            $response.error.message | Should -Match 'cache it before running what-if'
            Join-Path $fixture 'install.log' | Should -Not -Exist
        }
        $env:DSC_INSTALL_TEST_MODE = 'fail'
        Invoke-InstallMcp {
            param($process)
            $response = Send-InstallMcpRequest $process -AllowError -Request @{
                jsonrpc = '2.0'; id = 2; method = 'tools/call'
                params = @{
                    name = 'invoke_dsc_resource'
                    arguments = @{ type = 'Test.Install/Example'; operation = 'get'; properties_json = '{}' }
                }
            }
            $response.error.code | Should -Be -32603
            $response.error.message | Should -Match '7'
        }
    }

    It 'Installs using <Transport> with context=<WithContext> and reuses the cached resource' -ForEach @(
        @{ Transport = 'command'; WithContext = $false }
        @{ Transport = 'command'; WithContext = $true }
        @{ Transport = 'JSON-RPC'; WithContext = $true }
    ) {
        if ($WithContext) {
            $env:DSC_INSTALL_TEST_MODE = 'pin'
        }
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
                    initializeTimeoutMS = 5000
                    shutdownTimeoutMS = 5000
                }
            }
            $manifest | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $path
        }
        $result = & $dscCommand config get --input $configuration 2> (Join-Path $fixture 'error.log') | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath (Join-Path $fixture 'error.log') -Raw)
        $result.results[0].result.actualState.installed | Should -BeTrue
        $request = Get-Content -LiteralPath (Join-Path $fixture 'install.log') | ConvertFrom-Json -AsHashtable
        $request.type | Should -BeExactly 'Test.Install/Example'
        $request.version | Should -BeExactly '1.2.3'
        $request.registry | Should -BeExactly 'install-test'
        if ($WithContext) {
            $request.installContext | Should -BeExactly 'opaque discovery context'
        } else {
            $request.ContainsKey('installContext') | Should -BeFalse
        }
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
        $directory = Join-Path $cache 'resource\test-package\Test.Install\Example\1.2.3'
        $env:DSC_RESTRICTED_PATH = @($directory, (Split-Path $dscCommand -Parent), $PSHOME) -join [IO.Path]::PathSeparator
        $result = & $dscCommand config get --input $configuration 2> (Join-Path $fixture 'error.log') | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content (Join-Path $fixture 'error.log') -Raw)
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

    It 'Keeps MCP action inspection installation-free for advertised non-actions' {
        Invoke-InstallMcp {
            param($process)
            $response = Send-InstallMcpRequest $process @{
                jsonrpc = '2.0'; id = 2; method = 'tools/call'
                params = @{ name = 'show_dsc_action'; arguments = @{ type = 'Test.Install/Example' } }
            } -AllowError
            ($null -ne $response.error -or $response.result.isError) | Should -BeTrue
            Join-Path $fixture 'install.log' | Should -Not -Exist
            Join-Path $cache 'resource' | Should -Not -Exist
        }
    }

    It 'Rejects advertised non-actions without installing with what-if <WhatIf>' -ForEach @(
        @{ WhatIf = $false }
        @{ WhatIf = $true }
    ) {
        Invoke-InstallMcp {
            param($process)
            $response = Send-InstallMcpRequest $process -AllowError -Request @{
                jsonrpc = '2.0'; id = 2; method = 'tools/call'
                params = @{
                    name = 'invoke_dsc_action'
                    arguments = @{ type = 'Test.Install/Example'; what_if = $WhatIf; properties_json = '{}' }
                }
            }
            ($null -ne $response.error -or $response.result.isError) | Should -BeTrue
            Join-Path $fixture 'install.log' | Should -Not -Exist
            Join-Path $cache 'resource' | Should -Not -Exist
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

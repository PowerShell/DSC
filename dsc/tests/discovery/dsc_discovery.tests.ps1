# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

Describe 'Persistent discovery cache' {
    BeforeDiscovery {
        $isElevated = if ($IsWindows) {
            ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole(
                [Security.Principal.WindowsBuiltInRole]::Administrator)
        } else {
            (id -u) -eq 0
        }
    }

    BeforeAll {
        $originalHome = $env:HOME
        $originalLocalAppData = $env:LOCALAPPDATA
        $originalResourcePath = $env:DSC_RESOURCE_PATH
        $originalRestrictedPath = $env:DSC_RESTRICTED_PATH
        $originalPath = $env:PATH
        $source = Get-Item -LiteralPath (Get-Command dsc -CommandType Application -ErrorAction Stop).Source
        $source = $source.ResolveLinkTarget($true) ?? $source
        $dscPath = Join-Path $TestDrive $source.Name
        Copy-Item -LiteralPath $source.FullName -Destination $dscPath

        function Get-CachedDiscoveryList {
            $output = & $dscPath -p none resource list 'TestCache/*' --output-format json
            $LASTEXITCODE | Should -Be 0
            $output
        }

        function Get-DiscoveryCacheRevision {
            (Get-FileHash -LiteralPath (Join-Path $cacheDirectory 'lock')).Hash
        }
    }

    BeforeEach {
        $fixture = (New-Item -ItemType Directory -Path (Join-Path $TestDrive ([guid]::NewGuid().ToString()))).FullName
        $env:HOME = $fixture
        $env:LOCALAPPDATA = $fixture
        $env:DSC_RESOURCE_PATH = $fixture
        $env:DSC_RESTRICTED_PATH = $null
        $env:PATH = $fixture
        $cacheDirectory = Join-Path $fixture $(if ($IsWindows) { 'dsc' } else { '.dsc' }) 'discovery-cache'
        $snapshotPath = Join-Path $cacheDirectory 'manifests.json'
    }

    AfterAll {
        $env:HOME = $originalHome
        $env:LOCALAPPDATA = $originalLocalAppData
        $env:DSC_RESOURCE_PATH = $originalResourcePath
        $env:DSC_RESTRICTED_PATH = $originalRestrictedPath
        $env:PATH = $originalPath
    }

    It 'Reopens parsed JSON and YAML manifests and invalidates only the requested entries' -Skip:$isElevated {
        $jsonPath = Join-Path $fixture 'json.dsc.resource.json'
        $yamlPath = Join-Path $fixture 'yaml.dsc.resource.yaml'
        $bundlePath = Join-Path $fixture 'bundle.dsc.manifests.json'
        $dependency = "discovery-cache-condition$([IO.Path]::GetExtension($dscPath))"
        $resource = @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json'
            type = 'TestCache/Json'
            version = '1.0.0'
            get = @{ executable = 'unused' }
        }
        $resource | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $jsonPath
        @'
$schema: https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json
type: TestCache/Yaml
version: 1.0.0
get:
  executable: unused
'@ | Set-Content -LiteralPath $yamlPath
        $bundledResource = $resource.Clone()
        $bundledResource.type = 'TestCache/Bundled'
        $bundledResource.condition = "[not(equals(tryWhich('$dependency'), null()))]"
        @{ resources = @($bundledResource) } | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $bundlePath

        $coldDay = [DateTime]::UtcNow.Date
        $cold = Get-CachedDiscoveryList
        ($cold | ConvertFrom-Json).type | Should -HaveCount 2
        ((Get-Content -LiteralPath $snapshotPath -Raw | ConvertFrom-Json -AsHashtable).entries).Count | Should -Be 3
        $coldRevision = Get-DiscoveryCacheRevision
        ((Get-CachedDiscoveryList) -join "`n") | Should -BeExactly ($cold -join "`n")
        if ([DateTime]::UtcNow.Date -eq $coldDay) {
            Get-DiscoveryCacheRevision | Should -BeExactly $coldRevision
        }

        Copy-Item -LiteralPath $dscPath -Destination (Join-Path $fixture $dependency)
        ((Get-CachedDiscoveryList) | ConvertFrom-Json).type | Should -Contain 'TestCache/Bundled'
        $resource.version = '2.0.0'
        $resource | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $jsonPath
        Remove-Item -LiteralPath $yamlPath
        $updated = Get-CachedDiscoveryList | ConvertFrom-Json
        ($updated | Where-Object type -eq 'TestCache/Json').version | Should -BeExactly '2.0.0'
        $updated.type | Should -Not -Contain 'TestCache/Yaml'

        & $dscPath discovery invalidate --path $jsonPath
        $LASTEXITCODE | Should -Be 0
        $remaining = (Get-Content -LiteralPath $snapshotPath -Raw | ConvertFrom-Json -AsHashtable).entries
        @($remaining.Keys -like '*json.dsc.resource.json') | Should -HaveCount 0
        @($remaining.Keys -like '*bundle.dsc.manifests.json') | Should -HaveCount 1
        & $dscPath discovery invalidate
        $LASTEXITCODE | Should -Be 0
        ((Get-Content -LiteralPath $snapshotPath -Raw | ConvertFrom-Json -AsHashtable).entries).Count | Should -Be 0
    }

    It 'Reuses cached paths from multiple local providers without retaining configuration resources' -Skip:$isElevated {
        $manifestDirectory = (New-Item -ItemType Directory -Path (Join-Path $fixture 'provider-manifests')).FullName
        $dependency = "discovery-cache-condition$([IO.Path]::GetExtension($dscPath))"
        $dependencyPath = Join-Path $fixture $dependency
        Copy-Item -LiteralPath $dscPath -Destination $dependencyPath
        $pwshPath = [Environment]::ProcessPath
        $providerScript = Join-Path $fixture 'discover.ps1'
        @'
foreach ($path in $args) {
    @{ manifestPath = $path } | ConvertTo-Json -Compress
}
'@ | Set-Content -LiteralPath $providerScript

        $jsonPath = Join-Path $manifestDirectory 'provider.dsc.resource.json'
        $yamlPath = Join-Path $manifestDirectory 'provider.dsc.resource.yaml'
        $configPath = Join-Path $manifestDirectory 'provider.dsc.configresource.json'
        @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json'
            type = 'TestCache/ProviderJson'
            version = '1.0.0'
            get = @{ executable = 'unused' }
        } | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $jsonPath
        @"
`$schema: https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json
type: TestCache/ProviderYaml
version: 1.0.0
condition: "[not(equals(tryWhich('$dependency'), null()))]"
get:
  executable: unused
"@ | Set-Content -LiteralPath $yamlPath
        $secureDefault = 'discovery-test-secure-default'
        @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/configResource/configResource.json'
            manifest = @{ type = 'TestCache/ProviderConfig'; version = '1.0.0'; operations = @('get') }
            parameters = @{ secureInput = @{ type = 'secureString'; defaultValue = $secureDefault } }
            resources = @()
            outputs = @{ value = @{ type = 'string'; value = 'public' } }
        } | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $configPath

        foreach ($provider in @(
            @{ name = 'ProviderOne'; paths = @($jsonPath, $configPath) }
            @{ name = 'ProviderTwo'; paths = @($yamlPath) }
        )) {
            @{
                '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/extension/manifest.json'
                type = "TestCache/$($provider.name)"
                version = '1.0.0'
                discover = @{ executable = $pwshPath; args = @('-NoProfile', '-File', $providerScript) + $provider.paths }
            } | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath (Join-Path $fixture "$($provider.name).dsc.extension.json")
        }

        $coldDay = [DateTime]::UtcNow.Date
        $cold = Get-CachedDiscoveryList
        ($cold | ConvertFrom-Json).type | Should -Be @('TestCache/ProviderConfig', 'TestCache/ProviderJson', 'TestCache/ProviderYaml')
        $snapshot = Get-Content -LiteralPath $snapshotPath -Raw
        $snapshot | Should -Not -Match $secureDefault
        $entries = ($snapshot | ConvertFrom-Json -AsHashtable).entries
        @($entries.Keys -like '*provider.dsc.resource.json') | Should -HaveCount 1
        @($entries.Keys -like '*provider.dsc.resource.yaml') | Should -HaveCount 1
        @($entries.Keys -like '*provider.dsc.configresource.json') | Should -HaveCount 0
        $coldRevision = Get-DiscoveryCacheRevision
        ((Get-CachedDiscoveryList) -join "`n") | Should -BeExactly ($cold -join "`n")
        if ([DateTime]::UtcNow.Date -eq $coldDay) {
            Get-DiscoveryCacheRevision | Should -BeExactly $coldRevision
        }

        Remove-Item -LiteralPath $dependencyPath
        (Get-CachedDiscoveryList | ConvertFrom-Json).type | Should -Not -Contain 'TestCache/ProviderYaml'
        Copy-Item -LiteralPath $dscPath -Destination $dependencyPath
        ((Get-CachedDiscoveryList) -join "`n") | Should -BeExactly ($cold -join "`n")
    }

    It 'Discovers inline adapted manifests without persisting their content' -Skip:$isElevated {
        $adapted = @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/resource/adapted/manifest.json'
            type = 'TestCache/FileBacked'
            kind = 'resource'
            version = '1.0.0'
            capabilities = @('get')
            requireAdapter = 'TestCache/Adapter'
            schema = @{ type = 'object' }
        }
        $fileBacked = $adapted.Clone()
        $fileBacked.path = 'payload.json'
        '{}' | Set-Content -LiteralPath (Join-Path $fixture $fileBacked.path)
        $fileBacked | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath (Join-Path $fixture 'file.dsc.adaptedresource.json')
        $null = Get-CachedDiscoveryList

        $legacy = Get-Content -LiteralPath $snapshotPath -Raw | ConvertFrom-Json -AsHashtable
        $legacy.format = 3
        $legacyEntry = $legacy.entries.Values | Select-Object -First 1
        $legacy.entries.Clear()
        $legacyEntry.parsed = $adapted.Clone()
        $legacyEntry.parsed.content = @{ value = 'fixture-legacy-inline-value' }
        $legacy.entries[(Join-Path $fixture 'removed.dsc.adaptedresource.json')] = $legacyEntry
        $legacy | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $snapshotPath

        $inline = $adapted.Clone()
        $inline.type = 'TestCache/Inline'
        $inline.content = @{ value = 'fixture-current-inline-value' }
        $inline | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath (Join-Path $fixture 'inline.dsc.adaptedresource.json')
        $bundledInline = $inline.Clone()
        $bundledInline.type = 'TestCache/BundledInline'
        $bundledFile = $fileBacked.Clone()
        $bundledFile.type = 'TestCache/BundledFile'
        @{ adaptedResources = @($bundledFile, $bundledInline) } | ConvertTo-Json -Depth 10 |
            Set-Content -LiteralPath (Join-Path $fixture 'mixed.dsc.manifests.json')

        (Get-CachedDiscoveryList | ConvertFrom-Json).type | Should -Be @(
            'TestCache/BundledFile', 'TestCache/BundledInline', 'TestCache/FileBacked', 'TestCache/Inline'
        )
        $snapshot = Get-Content -LiteralPath $snapshotPath -Raw
        $snapshot | Should -Not -Match 'fixture-(current|legacy)-inline-value'
        $entries = ($snapshot | ConvertFrom-Json -AsHashtable).entries
        $entries.Count | Should -Be 1
        @($entries.Keys -like '*file.dsc.adaptedresource.json') | Should -HaveCount 1
    }

    It 'Reports an unusable discovery cache directory as an error' {
        $null = New-Item -ItemType Directory -Path (Split-Path -Parent $cacheDirectory)
        Set-Content -LiteralPath $cacheDirectory -Value 'not a directory'
        $errorLog = Join-Path $fixture 'error.log'
        $output = & $dscPath --trace-format plaintext discovery invalidate 2> $errorLog
        $LASTEXITCODE | Should -Be 2
        $output | Should -BeNullOrEmpty
        Get-Content -LiteralPath $errorLog -Raw |
            Should -Match ([regex]::Escape("Unsafe or invalid DSC cache path: $cacheDirectory"))
    }
}

Describe 'tests for resource discovery' {
    BeforeAll {
        $script:lookupTableFilePath = if ($IsWindows) {
            Join-Path $env:LocalAppData "dsc\AdaptedResourcesLookupTable.json"
        } else {
            Join-Path $env:HOME ".dsc" "AdaptedResourcesLookupTable.json"
        }
    }

    AfterEach {
        Remove-Item -Path "$testdrive/test.dsc.resource.*" -ErrorAction SilentlyContinue
    }

    It 'Use DSC_RESTRICTED_PATH instead of PATH when defined' {
        $resourceJson = @'
        {
            "$schema": "https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json",
            "type": "DSC/TestPathResource",
            "version": "0.1.0",
            "get": {
              "executable": "dsc"
            }
          }
'@
        try {
            $oldPath = $env:PATH
            $env:DSC_RESTRICTED_PATH = $testdrive
            Set-Content -Path "$testdrive/test.dsc.resource.json" -Value $resourceJson
            $resources = dsc resource list | ConvertFrom-Json
            $resources.Count | Should -Be 1
            $resources.type | Should -BeExactly 'DSC/TestPathResource'
        }
        finally {
            $env:PATH = $oldPath
            $env:DSC_RESTRICTED_PATH = $null
        }
    }

    Context 'Forced discovery using $testdrive' {
        BeforeAll {
            $env:DSC_RESTRICTED_PATH = $testdrive
        }

        AfterAll {
            $env:DSC_RESTRICTED_PATH = $null
        }

        It 'support discovering <extension>' -TestCases @(
            @{ extension = 'yaml' }
            @{ extension = 'yml' }
        ) {
            param($extension)

            $resourceYaml = @'
            $schema: https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json
            type: DSC/TestYamlResource
            version: 0.1.0
            get:
              executable: dsc
'@

            Set-Content -Path "$testdrive/test.dsc.resource.$extension" -Value $resourceYaml
            $resources = dsc resource list | ConvertFrom-Json
            $resources.Count | Should -Be 1
            $resources.type | Should -BeExactly 'DSC/TestYamlResource'
        }

        It 'does not support discovering a file with an extension that is not json or yaml' {
            param($extension)

            $resourceInput = @'
            $schema: https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json
            type: DSC/TestYamlResource
            version: 0.1.0
            get:
              executable: dsc
'@

            Set-Content -Path "$testdrive/test.dsc.resource.txt" -Value $resourceInput
            $resources = dsc resource list | ConvertFrom-Json
            $resources.Count | Should -Be 0
        }

        It 'info on invalid semver' {
            $manifest = @'
            {
                "$schema": "https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json",
                "type": "Test/InvalidSemver",
                "version": "1.1.0..1",
                "get": {
                    "executable": "dsctest"
                },
                "schema": {
                    "command": {
                        "executable": "dsctest"
                    }
                }
            }
'@
            Set-Content -Path "$testdrive/test.dsc.resource.json" -Value $manifest
            $null = dsc -l info resource list 2> "$testdrive/error.txt"
            $LASTEXITCODE | Should -Be 0
            $errorTxt = Get-Content -Raw "$testdrive/error.txt"
            $errorTxt | Should -Match 'WARN.*?invalid semantic version' -Because $errorTxt
        }
    }

    It 'Ensure List operation populates adapter lookup table' {
        # remove adapter lookup table file
        Remove-Item -Force -Path $script:lookupTableFilePath -ErrorAction SilentlyContinue
        Test-Path $script:lookupTableFilePath -PathType Leaf | Should -BeFalse

        # perform List on an adapter - this should create adapter lookup table file
        $oldPSModulePath = $env:PSModulePath
        $TestClassResourcePath = Resolve-Path "$PSScriptRoot/../../../adapters/powershell/Tests"
        $env:DSC_RESTRICTED_PATH = $null
        $env:PSModulePath += [System.IO.Path]::PathSeparator + $TestClassResourcePath
        dsc resource list -a Microsoft.DSC/PowerShell | Out-Null
        $script:lookupTableFilePath | Should -FileContentMatchExactly 'Microsoft.DSC/PowerShell'
        Test-Path $script:lookupTableFilePath -PathType Leaf | Should -BeTrue
        $env:PSModulePath = $oldPSModulePath
    }

    It 'Ensure non-List operation populates adapter lookup table' {

        # remove adapter lookup table file
        Remove-Item -Force -Path $script:lookupTableFilePath -ErrorAction SilentlyContinue
        Test-Path $script:lookupTableFilePath -PathType Leaf | Should -BeFalse

        # perform Get on an adapter - this should create adapter lookup table file
        $oldPSModulePath = $env:PSModulePath
        $TestClassResourcePath = Resolve-Path "$PSScriptRoot/../../../adapters/powershell/Tests"
        $env:DSC_RESTRICTED_PATH = $null
        $env:PSModulePath += [System.IO.Path]::PathSeparator + $TestClassResourcePath
        "{'name':'TestClassResource1'}" | dsc resource get -r 'TestClassResource/TestClassResource' -f - | Out-Null
        $LASTEXITCODE | Should -Be 0

        Test-Path $script:lookupTableFilePath -PathType Leaf | Should -BeTrue
        $script:lookupTableFilePath | Should -FileContentMatchExactly 'testclassresource/testclassresource'
        $env:PSModulePath = $oldPSModulePath
    }

    It 'Verify adapter lookup table is used on repeat invocations' {

        $oldPSModulePath = $env:PSModulePath
        $TestClassResourcePath = Resolve-Path "$PSScriptRoot/../../../adapters/powershell/Tests"
        $env:DSC_RESTRICTED_PATH = $null
        $env:PSModulePath += [System.IO.Path]::PathSeparator + $TestClassResourcePath

        # remove adapter lookup table file
        Remove-Item -Force -Path $script:lookupTableFilePath -ErrorAction Stop
        Test-Path $script:lookupTableFilePath -PathType Leaf | Should -BeFalse

        # initial invocation should populate and save adapter lookup table
        $null = dsc -l trace resource list -a 'Microsoft.*/*' 2> $TestDrive/tracing.txt
        "$TestDrive/tracing.txt" | Should -FileContentMatchExactly "Read 0 items into lookup table"
        "$TestDrive/tracing.txt" | Should -FileContentMatchExactly "Saving lookup table" -Because (Get-Content -Raw "$TestDrive/tracing.txt")

        # second invocation (without an update) should use but not save adapter lookup table
        "{'name':'TestClassResource1'}" | dsc -l trace resource get -r 'TestClassResource/TestClassResource' -f - 2> $TestDrive/tracing.txt
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw "$TestDrive/tracing.txt")
        "$TestDrive/tracing.txt" | Should -Not -FileContentMatchExactly "Saving lookup table" -Because (Get-Content -Raw "$TestDrive/tracing.txt")

        # third invocation (with an update) should save updated adapter lookup table
        $null = dsc -l trace resource list -a Test/TestGroup 2> $TestDrive/tracing.txt
        "$TestDrive/tracing.txt" | Should -FileContentMatchExactly "Saving lookup table"

        $env:PSModulePath = $oldPSModulePath
    }

    It 'Verify non-zero exit code when resource not found: <cmdline>' -TestCases @(
        @{ cmdline = "dsc resource get -r abc/def" }
        @{ cmdline = "dsc resource get --all -r abc/def" }
        @{ cmdline = "dsc resource set -r abc/def -i 'abc'" }
        @{ cmdline = "dsc resource test -r abc/def -i 'abc'" }
        @{ cmdline = "dsc resource delete -r abc/def -i 'abc'" }
        @{ cmdline = "dsc resource export -r abc/def" }
        @{ cmdline = "dsc resource schema -r abc/def" }
    ) {
        param($cmdline)

        Invoke-Expression $cmdline 2>$null
        $LASTEXITCODE | Should -Be 7
    }

    It 'Verify warning message when executable not found for: <operation>' -TestCases @(
        @{ operation = 'get' }
        @{ operation = 'set' }
        @{ operation = 'test' }
        @{ operation = 'delete' }
        @{ operation = 'export' }
        @{ operation = 'resolve' }
    ) {
        param($operation)

        $manifest = @"
        {
            "`$schema": "https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json",
            "type": "Test/ExecutableNotFound",
            "version": "0.1.0",
            "$operation": {
                "executable": "doesNotExist"
            }
        }
"@
        $oldPath = $env:DSC_RESTRICTED_PATH
        try {
            $env:DSC_RESTRICTED_PATH = $testdrive
            Set-Content -Path "$testdrive/test.dsc.resource.json" -Value $manifest
            $out = dsc -l info resource list 'Test/ExecutableNotFound' 2> "$testdrive/error.txt" | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0
            $out.Count | Should -Be 1
            $out.Type | Should -BeExactly 'Test/ExecutableNotFound'
            $out.Kind | Should -BeExactly 'resource'
            (Get-Content -Path "$testdrive/error.txt" -Raw)
            (Get-Content -Path "$testdrive/error.txt" -Raw) | Should -Match "INFO.*?Executable 'doesNotExist' not found"
        }
        finally {
            $env:DSC_RESTRICTED_PATH = $oldPath
        }
    }

    It 'DSC_RESTRICTED_PATH should be used for executable lookup' {
        $dscTest = Get-Command dscecho -ErrorAction Stop
        $target = if ($IsWindows) {
            'echoIt.exe'
        } else {
            'echoIt'
        }
        Copy-Item -Path "$($dscTest.Source)" -Destination "$testdrive\$target"
        $manifest = Get-Content -Raw -Path "$(Split-Path -Path $dscTest.Source -Parent)\echo.dsc.resource.json" | ConvertFrom-Json
        $manifest.PSObject.Properties.Remove('jsonrpc')
        $manifest.type = 'Test/MyEcho'
        $manifest.get.executable = $target
        $manifest.set = $null
        $manifest.test = $null
        $manifest.schema.command.executable = $target
        Set-Content -Path "$testdrive/test.dsc.resource.json" -Value ($manifest | ConvertTo-Json -Depth 10)

        $oldPath = $env:DSC_RESTRICTED_PATH
        try {
            $env:DSC_RESTRICTED_PATH = $testdrive
            $out = dsc --trace-level info resource get -r 'Test/MyEcho' -i '{"output":"Custom"}' 2> "$testdrive/error.txt" | ConvertFrom-Json
            $traceMessages = Get-Content -Raw -Path "$testdrive/error.txt"
            $LASTEXITCODE | Should -Be 0 -Because $traceMessages
            $out.actualState.output | Should -BeExactly 'Custom' -Because $traceMessages
            dsc --trace-level info resource get -r 'Microsoft.DSC.Debug/Echo' -i '{"output":"Custom"}' 2> "$testdrive/error.txt" | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 7 -Because $traceMessages
            Get-Content -Raw -Path "$testdrive/error.txt" | Should -Match "ERROR.*?Resource not found"
        }
        finally {
            $env:DSC_RESTRICTED_PATH = $oldPath
        }
    }

    It 'Resource manifest using relative path to exe: <path>' -TestCases @(
        @{ path = '../dscecho'; success = $false }
        @{ path = '../foo/dscecho'; success = $true }
    ) {
        param($path, $success)
        $manifest = @"
{
    "`$schema": "https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json",
    "type": "Microsoft.DSC.Debug/Echo",
    "version": "1.0.0",
    "description": "Echo resource for testing and debugging purposes",
    "get": {
        "executable": "$path",
        "args": [
            {
                "jsonInputArg": "--input",
                "mandatory": true
            }
        ]
    },
    "schema": {
        "command": {
            "executable": "$path"
        }
    }
}
"@
        $dscEcho = Get-Command dscecho -ErrorAction Stop
        # copy to testdrive
        $fooFolder = Join-Path -Path $testdrive -ChildPath 'foo'
        New-Item -Path $fooFolder -ItemType Directory -Force | Out-Null
        Copy-Item -Path "$($dscEcho.Source)" -Destination $fooFolder -Force
        # create manifest in subfolder
        $subfolder = Join-Path $testdrive 'subfolder'
        New-Item -Path $subfolder -ItemType Directory -Force | Out-Null
        Set-Content -Path (Join-Path $subfolder 'test.dsc.resource.json') -Value $manifest

        try {
            $env:DSC_RESTRICTED_PATH = @($subfolder, $fooFolder) -join [System.IO.Path]::PathSeparator
            $out = dsc resource get -r 'Microsoft.DSC.Debug/Echo' -i '{"output":"RelativePathTest"}' 2> "$testdrive/error.txt" | ConvertFrom-Json
            if ($success) {
                $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw -Path "$testdrive/error.txt")
                $out.actualState.output | Should -BeExactly 'RelativePathTest'
            } else {
                $LASTEXITCODE | Should -Be 2 -Because (Get-Content -Raw -Path "$testdrive/error.txt")
                (Get-Content -Raw -Path "$testdrive/error.txt") | Should -Match "ERROR.*?Executable '\.\./dscecho(\.exe)?' not found"
            }
        }
        finally {
            $env:DSC_RESTRICTED_PATH = $null
        }
    }

    It 'Resource discovery directive can be set to <mode>' -TestCases @(
        @{ mode = 'resourceDiscovery: preDeployment' }
        @{ mode = 'resourceDiscovery: duringDeployment' }
        @{ mode = '' }
    ) {
        param($mode)

        $guid = (New-Guid).Guid.Replace('-', '')
        $sourceManifestPath = Join-Path (Split-Path (Get-Command dscecho -ErrorAction Stop).Source -Parent) echo.dsc.resource.json
        $manifest = Get-Content -Raw -Path $sourceManifestPath | ConvertFrom-Json -AsHashtable
        $manifest.Remove('jsonrpc')
        $manifestPath = Join-Path $testdrive 'echo.dsc.resource.json'
        Set-Content -Path $manifestPath -Value ($manifest | ConvertTo-Json -Depth 10)

        $config_yaml = @"
        `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/manifest.json
        directives:
          $mode
        resources:
        - type: Test/CopyResource
          name: This should be found and executed
          properties:
            sourceFile: $manifestPath
            typeName: "Test/$guid"
        - type: Test/$guid
          name: This is the new resource
          properties:
            output: Hello World
"@
        $out = dsc -l trace config get -i $config_yaml 2> "$testdrive/tracing.txt"
        $traceLog = Get-Content -Raw -Path "$testdrive/tracing.txt"
        if ($mode -notlike '*duringDeployment') {
            $LASTEXITCODE | Should -Be 2
            $out | Should -BeNullOrEmpty
            $traceLog | Should -Match "ERROR.*?Resource not found: Test/$guid"
            $traceLog | Should -Not -Match "Invoking get for 'Test/CopyResource'"
        } else {
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw -Path "$testdrive/tracing.txt")
            $output = $out | ConvertFrom-Json
            $output.results[0].result.actualState.typeName | Should -BeExactly "Test/$guid" -Because $out
            $output.results[1].result.actualState.output | Should -BeExactly 'Hello World' -Because $out
            $traceLog | Should -Match "Invoking get for 'Test/$guid'"
            $traceLog | Should -Match "Skipping resource discovery due to 'resourceDiscovery' mode set to 'DuringDeployment'"
        }
    }

    It 'Invalid resource manifest will generate info message' {
        $invalidManifest = @'
        {
            "$schema": "https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json",
            "type": "Test/InvalidManifest",
            "version": "0.1.0",
            "get": {
                "executable": "dsctest",
                "unexpectedField": "This field is not expected in the get section and should be ignored by the discovery process"
            },
            "newProperty": "This property is not expected in the manifest and should be ignored by the discovery process"
        }
'@
        Set-Content -Path "$testdrive/test.dsc.resource.json" -Value $invalidManifest
        try {
            $env:DSC_RESTRICTED_PATH = $testdrive + [System.IO.Path]::PathSeparator + $env:PATH

            $out = dsc -l info resource list 'Test/InvalidManifest' 2> "$testdrive/error.txt" | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0
            $out | Should -BeNullOrEmpty -Because (Get-Content -Raw -Path "$testdrive/error.txt")
            $errorLog = Get-Content -Raw -Path "$testdrive/error.txt"
            $errorLog | Should -BeLike "*WARN Failed to load manifest: Invalid manifest for resource '*test.dsc.resource.json'*" -Because $errorLog
        } finally {
            $env:DSC_RESTRICTED_PATH = $null
        }
    }

    It 'Should return results where manifest and exe are found in DSC_RESTRICTED_PATH' {
        $dscEcho = Get-Command dscecho -ErrorAction Stop
        $exePath1 = Join-Path $testdrive 'restricted1'
        $exePath2 = Join-Path $testdrive 'restricted2'
        New-Item -Path $exePath1 -ItemType Directory -Force | Out-Null
        New-Item -Path $exePath2 -ItemType Directory -Force | Out-Null
        Copy-Item -Path "$($dscEcho.Source)" -Destination $exePath1
        Copy-Item -Path "$($dscEcho.Source)" -Destination $exePath2
        $manifest1 = Get-Content -Raw -Path "$(Split-Path -Path $dscEcho.Source -Parent)/echo.dsc.resource.json" | ConvertFrom-Json -AsHashtable
        $manifest1.type = 'Test/RestrictedPathResource1'
        $manifest1.condition = "[not(equals(tryWhich('dscecho'), null()))]"
        Set-Content -Path (Join-Path $exePath1 'test.dsc.resource.json') -Value ($manifest1 | ConvertTo-Json -Depth 10)
        $manifest2 = Get-Content -Raw -Path "$(Split-Path -Path $dscEcho.Source -Parent)/echo.dsc.resource.json" | ConvertFrom-Json -AsHashtable
        $manifest2.type = 'Test/RestrictedPathResource2'
        $manifest2.condition = "[not(equals(tryWhich('dscecho'), null()))]"
        Set-Content -Path (Join-Path $exePath2 'test.dsc.resource.json') -Value ($manifest2 | ConvertTo-Json -Depth 10)

        $oldPath = $env:DSC_RESTRICTED_PATH
        try {
            $env:DSC_RESTRICTED_PATH = "$exePath1" + [System.IO.Path]::PathSeparator + "$exePath2"

            $out = dsc resource list 2> "$testdrive/error.txt" | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw -Path "$testdrive/error.txt")
            $out.Count | Should -Be 2
            $out[0].type | Should -BeExactly 'Test/RestrictedPathResource1'
            $out[1].type | Should -BeExactly 'Test/RestrictedPathResource2'
        }
        finally {
            $env:DSC_RESTRICTED_PATH = $oldPath
        }
    }

    It 'Should not return results where the exe is not found in DSC_RESTRICTED_PATH' {
        # For this test we copy the PSScript resource to $TestDrive and then set DSC_RESTRICTED_PATH to that folder
        # Since that resource conditionally requires `pwsh` and that exe won't be there, that resource should not be returned in the list results
        $dscHome = Split-Path -Path (Get-Command dsc -ErrorAction Stop).Source -Parent
        Copy-Item -Path "$dscHome/psscript.dsc.resource.json" -Destination "$testdrive"
        Copy-Item -Path "$dscHome/echo.dsc.resource.json" -Destination "$testdrive"
        Copy-Item -Path "$dscHome/dscecho*" -Destination "$testdrive"
        $oldRestrictedPath = $env:DSC_RESTRICTED_PATH
        try {
            $env:DSC_RESTRICTED_PATH = $testdrive
            $out = dsc -l trace resource list 2> "$testdrive/error.txt" | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw -Path "$testdrive/error.txt")
            $out.Count | Should -Be 1
            $out[0].type | Should -BeExactly 'Microsoft.DSC.Debug/Echo'
        }
        finally {
            $env:DSC_RESTRICTED_PATH = $oldRestrictedPath
        }
    }

    It 'Should return result where the exe is not found in DSC_RESOURCE_PATH' {
        $dscHome = Split-Path -Path (Get-Command dsc -ErrorAction Stop).Source -Parent
        $oldResourcePath = $env:DSC_RESOURCE_PATH
        $oldRestrictedPath = $env:DSC_RESTRICTED_PATH
        try {
            $env:DSC_RESTRICTED_PATH = $null
            $env:DSC_RESOURCE_PATH = $dscHome
            $out = dsc -l trace resource list Microsoft.Adapter/PowerShell 2> "$testdrive/error.txt" | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw -Path "$testdrive/error.txt")
            $out.Count | Should -Be 1 -Because (Get-Content -Raw -Path "$testdrive/error.txt")
            $out[0].type | Should -BeExactly 'Microsoft.Adapter/PowerShell'
        }
        finally {
            $env:DSC_RESOURCE_PATH = $oldResourcePath
            $env:DSC_RESTRICTED_PATH = $oldRestrictedPath
        }
    }

    It 'Should return result where the exe is not found in DSC_RESOURCE_PATH but is in dsc home' {
        $dscHome = Split-Path -Path (Get-Command dsc -ErrorAction Stop).Source -Parent
        $echoResourcePath = Join-Path $dscHome 'echo.dsc.resource.json'
        $echoResource = Get-Content -Raw -Path $echoResourcePath | ConvertFrom-Json -AsHashtable
        $echoResource.type = 'Test/MyEcho'
        $echoResource | ConvertTo-Json -Depth 10 | Set-Content -Path (Join-Path $TestDrive 'myecho.dsc.resource.json') -Force
        $oldResourcePath = $env:DSC_RESOURCE_PATH
        $oldRestrictedPath = $env:DSC_RESTRICTED_PATH
        try {
            $env:DSC_RESTRICTED_PATH = $null
            $env:DSC_RESOURCE_PATH = "$testdrive"
            $out = dsc -l trace resource list Test/MyEcho 2> "$testdrive/error.txt" | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw -Path "$testdrive/error.txt")
            $out.Count | Should -Be 1 -Because (Get-Content -Raw -Path "$testdrive/error.txt")
            $out[0].type | Should -BeExactly 'Test/MyEcho'
        }
        finally {
            $env:DSC_RESOURCE_PATH = $oldResourcePath
            $env:DSC_RESTRICTED_PATH = $oldRestrictedPath
        }
    }

    It 'DSC_RESTRICTED_PATH takes precedence over DSC_RESOURCE_PATH' {
        $dscHome = Split-Path -Path (Get-Command dsc -ErrorAction Stop).Source -Parent
        $oldResourcePath = $env:DSC_RESOURCE_PATH
        $oldRestrictedPath = $env:DSC_RESTRICTED_PATH
        try {
            $env:DSC_RESOURCE_PATH = $dscHome
            $env:DSC_RESTRICTED_PATH = $testdrive
            $out = dsc -l trace resource list Microsoft.Adapter/PowerShell 2> "$testdrive/error.txt" | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw -Path "$testdrive/error.txt")
            $out.Count | Should -Be 0 -Because (Get-Content -Raw -Path "$testdrive/error.txt")
        }
        finally {
            $env:DSC_RESOURCE_PATH = $oldResourcePath
            $env:DSC_RESTRICTED_PATH = $oldRestrictedPath
        }
    }
}

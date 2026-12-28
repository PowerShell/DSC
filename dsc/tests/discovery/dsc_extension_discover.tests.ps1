# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

BeforeDiscovery {
    try {
        $windowWidth = [Console]::WindowWidth
    } catch {
        $consoleUnavailable = $true
    }
}

Describe 'Discover extension tests' {
    BeforeAll {
        $oldPath = $env:PATH
        $toolPath = Resolve-Path -Path "$PSScriptRoot/../../../extensions/test/discover"
        $env:PATH = "$toolPath" + [System.IO.Path]::PathSeparator + $oldPath
    }

    AfterAll {
        $env:PATH = $oldPath
    }

    It 'Discover extensions' {
        $out = dsc extension list | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $expected = @(
            @{ type = 'Microsoft.DSC.Cache/Discover'; version = '0.1.0' }
            @{ type = 'Microsoft.PowerShell/Discover'; version = '0.1.1' }
            @{ type = 'Microsoft.Registry.OpenContainerInitiative/Discover'; version = '0.6.0' }
            @{ type = 'Microsoft.Registry.OpenContainerInitiative/Installer'; version = '0.6.0' }
            if ($IsWindows) {
                @{ type = 'Microsoft.Windows.Appx/Discover'; version = '0.1.0' }
            }
            @{ type = 'Test/Discover'; version = '0.1.0' }
        )
        $out.Count | Should -Be $expected.Count -Because ($out | Out-String)
        for ($index = 0; $index -lt $expected.Count; $index++) {
            $out[$index].type | Should -BeExactly $expected[$index].type
            $out[$index].version | Should -BeExactly $expected[$index].version
            $capability = if ($expected[$index].type -like '*/Installer') { 'install' } else { 'discover' }
            $out[$index].capabilities | Should -BeExactly @($capability)
            $out[$index].manifest | Should -Not -BeNullOrEmpty
        }
    }

    It 'Filtering works for extension discovered resources' {
        $out = dsc resource list '*Discovered*' | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $out.Count | Should -Be 2
        $out[0].type | Should -Be 'Test/DiscoveredOne'
        $out[1].type | Should -Be 'Test/DiscoveredTwo'
        $out[0].kind | Should -Be 'Resource'
        $out[1].kind | Should -Be 'Resource'
    }

    It 'Extension resources can be used in config' {
        $config_yaml = @"
            `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            contentVersion: 1.0.0.0
            resources:
            - name: One
              type: Test/DiscoveredOne
            - name: Two
              type: Test/DiscoveredTwo
"@
        $out = dsc config get -i $config_yaml | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $out.results.Count | Should -Be 2
        $out.results[0].type | Should -BeExactly 'Test/DiscoveredOne'
        $out.results[0].result.actualState.Output | Should -BeExactly 'Hello One'
        $out.results[1].type | Should -BeExactly 'Test/DiscoveredTwo'
        $out.results[1].result.actualState.Output | Should -BeExactly 'Hello Two'
    }

    It 'Extension discovered actions are listed by path' {
        $out = dsc action list '*Discovered*' | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $out.Count | Should -Be 1 -Because ($out | Out-String)
        $out[0].type | Should -BeExactly 'Test/DiscoveredAction'
        $out[0].supportedOperations | Should -Be @('get')
    }

    It 'Extension discovered actions can be used in config' {
        $config_yaml = @"
            `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            contentVersion: 1.0.0.0
            resources:
            - name: Action
              type: Test/DiscoveredAction
"@
        $out = dsc config get -i $config_yaml | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $out.results.Count | Should -Be 1
        $out.results[0].type | Should -BeExactly 'Test/DiscoveredAction'
        $out.results[0].result.actualState.Output | Should -BeExactly 'Hello Action'
    }

    It 'Extension discovered actions are not listed as resources' {
        $out = dsc resource list 'Test/DiscoveredAction' | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $out | Should -BeNullOrEmpty
    }

    It 'Extension can return action manifest content' {
        $extension_json = @'
{
    "$schema": "https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json",
    "type": "Test/DiscoverActionContent",
    "version": "0.1.0",
    "description": "Test discover action content",
    "discover": {
        "executable": "pwsh",
        "args": [
            "-NoLogo",
            "-NonInteractive",
            "-NoProfile",
            "-Command",
            "./discover.ps1"
            ]
    }
}
'@
        $discoverScript = @'
$action = @{
    manifestContent = @{
        '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/action/manifest.json'
        type = 'Test/ContentAction'
        version = '1.2.3'
        description = 'Action from manifest content'
        supportedOperations = @('get')
        invoke = @{
            executable = 'pwsh'
            args = @('-NoLogo', '-NonInteractive', '-NoProfile', '-Command', '''{"Output": "From content"}''')
        }
    }
}
$action | ConvertTo-Json -Compress -Depth 10
'@
        Set-Content -Path "$TestDrive/test.dsc.extension.json" -Value $extension_json
        Set-Content -Path "$TestDrive/discover.ps1" -Value $discoverScript
        $env:DSC_RESTRICTED_PATH = "$TestDrive" + [System.IO.Path]::PathSeparator + (Split-Path (Get-Command pwsh).Source -Parent)
        try {
            $out = dsc action list | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0
            $out.Count | Should -Be 1 -Because ($out | Out-String)
            $out[0].type | Should -BeExactly 'Test/ContentAction'
            $out[0].version | Should -BeExactly '1.2.3'
        } finally {
            $env:DSC_RESTRICTED_PATH = $null
        }
    }

    It 'Extension can return an action manifest list as content' {
        $extension_json = @'
{
    "$schema": "https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json",
    "type": "Test/DiscoverActionList",
    "version": "0.1.0",
    "description": "Test discover action list",
    "discover": {
        "executable": "pwsh",
        "args": ["-NoLogo", "-NonInteractive", "-NoProfile", "-Command", "./discover.ps1"]
    }
}
'@
        $discoverScript = @'
@{
    manifestContent = @{
        actions = @(
            @{
                '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/action/manifest.json'
                type = 'Test/ListAction'
                version = '1.0.0'
                supportedOperations = @('get')
                invoke = @{
                    executable = 'pwsh'
                    args = @('-NoLogo', '-NonInteractive', '-NoProfile', '-Command', '''{"Output": "From list"}''')
                    outputSchema = @{ embedded = @{ type = 'object' } }
                }
            }
        )
    }
} | ConvertTo-Json -Compress -Depth 10
'@
        Set-Content -Path "$TestDrive/test.dsc.extension.json" -Value $extension_json
        Set-Content -Path "$TestDrive/discover.ps1" -Value $discoverScript
        $env:DSC_RESTRICTED_PATH = "$TestDrive" + [System.IO.Path]::PathSeparator + (Split-Path (Get-Command pwsh).Source -Parent)
        try {
            $out = dsc action list | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0
            $out.Count | Should -Be 1 -Because ($out | Out-String)
            $out[0].type | Should -BeExactly 'Test/ListAction'
            $out[0].outputSchema | Should -Not -BeNullOrEmpty
            $config = '{"$schema":"https://aka.ms/dsc/schemas/v3/bundled/config/document.json","resources":[{"name":"a","type":"Test/ListAction"}]}'
            $result = dsc config get -i $config | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0
            $result.results[0].result.actualState.Output | Should -BeExactly 'From list'
        } finally {
            $env:DSC_RESTRICTED_PATH = $null
        }
    }

    It 'Relative path from discovery will fail' {
        $extension_json = @'
{
    "$schema": "https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json",
    "type": "Test/DiscoverRelative",
    "version": "0.1.0",
    "description": "Test discover resource",
    "discover": {
        "executable": "pwsh",
        "args": [
            "-NoLogo",
            "-NonInteractive",
            "-NoProfile",
            "-Command",
            "./discover.ps1",
            "-RelativePath"
            ]
    }
}
'@
        Set-Content -Path "$TestDrive/test.dsc.extension.json" -Value $extension_json
        Copy-Item -Path "$toolPath/discover.ps1" -Destination $TestDrive | Out-Null
        Copy-Item -Path "$toolPath/resources" -Destination $TestDrive -Recurse | Out-Null
        $env:DSC_RESTRICTED_PATH = "$TestDrive" + [System.IO.Path]::PathSeparator + (Split-Path (Get-Command pwsh).Source -Parent)
        try {
            $out = dsc extension list | ConvertFrom-Json
            $out.Count | Should -Be 1 -Because ($out | Out-String)
            $out.type | Should -Be 'Test/DiscoverRelative'
            $null = dsc resource list 2> $TestDrive/error.log
            $LASTEXITCODE | Should -Be 0
            $errorMessage = Get-Content -Path "$TestDrive/error.log" -Raw
            $errorMessage | Should -BeLike '*is not an absolute path*'
        } finally {
            $env:DSC_RESTRICTED_PATH = $null
        }
    }

    It 'Table can be not truncated' -Skip:($consoleUnavailable) {
        $output = dsc extension list --output-format table-no-truncate
        $LASTEXITCODE | Should -Be 0
        $foundWideLine = $false
        foreach ($line in $output) {
            if ($line.Length -gt $windowWidth) {
                $foundWideLine = $true
            }
        }
        $foundWideLine | Should -BeTrue
    }

    It 'Failed extension discovery should not fail overall discovery' {
        try {
            $oldPath = $env:PATH
            $oldRestrictedPath = $env:DSC_RESTRICTED_PATH
            $env:DSC_RESTRICTED_PATH = $null
            $extensionManifest = @{
                '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/extension/manifest.json'
                type = 'Test/MissingExecutable'
                version = '0.1.0'
                discover = @{
                    executable = 'dsc-test-missing-discover-executable'
                }
            }
            $extensionManifest | ConvertTo-Json -Depth 5 | Set-Content -Path "$TestDrive/missing.dsc.extension.json"
            $env:PATH = "$TestDrive" + [System.IO.Path]::PathSeparator + $oldPath
            $out = dsc -l warn resource list 2> $TestDrive/error.log | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0
            $out.Count | Should -BeGreaterThan 0
            (Get-Content -Path "$TestDrive/error.log" -Raw) | Should -BeLike "*WARN Extension 'Test/MissingExecutable' failed to discover resources: Command: Operation Executable 'dsc-test-missing-discover-executable' not found*" -Because (Get-Content -Path "$TestDrive/error.log" -Raw | Out-String)
        } finally {
            $env:PATH = $oldPath
            $env:DSC_RESTRICTED_PATH = $oldRestrictedPath
        }
    }

    It 'Deprecated extension shows message' {
        try {
            $dscHome = Split-Path (Get-Command dsc).Source -Parent
            $env:DSC_RESTRICTED_PATH = (Join-Path -Path $dscHome -ChildPath 'deprecated') + [System.IO.Path]::PathSeparator + $dscHome

            $null = dsc resource list 2> $TestDrive/error.log
            $LASTEXITCODE | Should -Be 0
            (Get-Content -Path "$TestDrive/error.log" -Raw) | Should -Match "Extension 'Test/ExtensionDeprecated' is deprecated: This extension is deprecated" -Because (Get-Content -Path "$TestDrive/error.log" -Raw | Out-String)
        } finally {
            $env:DSC_RESTRICTED_PATH = $null
        }
    }

    It 'Invalid manifest from extension discovery should not fail overall discovery' {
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
        $resourceScript = @'
        $resource = @{
            manifestPath = "$env:TestDrive" + [System.IO.Path]::DirectorySeparatorChar + 'invalidManifest.dsc.resource.json'
        }
        $resource | ConvertTo-Json -Compress
'@
        $extensionManifest = @'
{
    "$schema": "https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json",
    "type": "Test/DiscoverInvalid",
    "version": "0.1.0",
    "description": "Test discover resource, this is a really long description to test that the table can be rendered without truncating the description text from this extension.",
    "discover": {
        "executable": "pwsh",
        "args": [
            "-NoLogo",
            "-NonInteractive",
            "-NoProfile",
            "-Command",
            "./discover.ps1"
            ]
    }
}
'@

        Set-Content -Path "$TestDrive/invalidManifest.dsc.resource.json" -Value $invalidManifest
        Set-Content -Path "$TestDrive/discover.ps1" -Value $resourceScript
        Set-Content -Path "$TestDrive/extension.dsc.extension.json" -Value $extensionManifest
        try {
            $env:DSC_RESTRICTED_PATH = $TestDrive + [System.IO.Path]::PathSeparator + $env:PATH
            $env:TestDrive = $TestDrive
            $out = dsc -l info resource list 2> $TestDrive/error.log | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Path "$TestDrive/error.log" -Raw | Out-String)
            # The invalid manifest should be skipped and not included in the discovered resources
            foreach ($resource in $out) {
                $resource.type | Should -Not -Be 'Test/InvalidManifest'
            }
            (Get-Content -Path "$TestDrive/error.log" -Raw) | Should -BeLike "*INFO Extension 'Test/DiscoverInvalid' failed to load manifest: Invalid manifest for resource '*invalidManifest.dsc.resource.json'*" -Because (Get-Content -Path "$TestDrive/error.log" -Raw | Out-String)
        } finally {
            $env:DSC_RESTRICTED_PATH = $null
            $env:TestDrive = $null
        }
    }

    It 'ExtensionsArg is received correctly' {
        $extension_json = @'
{
    "$schema": "https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json",
    "type": "Test/DiscoverExtensions",
    "version": "0.1.0",
    "description": "Test discover resource",
    "discover": {
        "executable": "pwsh",
        "args": [
            "-NoLogo",
            "-NonInteractive",
            "-NoProfile",
            "-Command",
            "./discover.ps1",
            {
                "extensionsArg": "-Extensions",
                "includeQuotes": true
            }
        ]
    }
}
'@

        $extensions = @{
            '.dsc.action.yml' = $false
            '.dsc.action.yaml' = $false
            '.dsc.action.json' = $false
            '.dsc.manifests.yml' = $false
            '.dsc.manifests.yaml' = $false
            '.dsc.manifests.json' = $false
            '.dsc.extension.yml' = $false
            '.dsc.extension.yaml' = $false
            '.dsc.extension.json' = $false
            '.dsc.adaptedresource.yml' = $false
            '.dsc.adaptedresource.yaml' = $false
            '.dsc.adaptedresource.json' = $false
            '.dsc.resource.yml' = $false
            '.dsc.resource.yaml' = $false
            '.dsc.resource.json' = $false
        }

        Set-Content -Path "$TestDrive/test.dsc.extension.json" -Value $extension_json
        Copy-Item -Path "$toolPath/discover.ps1" -Destination $TestDrive | Out-Null
        $env:DSC_RESTRICTED_PATH = "$TestDrive" + [System.IO.Path]::PathSeparator + (Split-Path (Get-Command pwsh).Source -Parent)
        try {
            $out = dsc resource list 2> $TestDrive/error.log | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.log)
            foreach ($resource in $out) {
                if ($resource.type.startsWith('TestDiscover/')) {
                    $extensions[$resource.adaptedContent.extension] = $true
                }
            }
        } finally {
            $env:DSC_RESTRICTED_PATH = $null
        }

        foreach ($key in $extensions.Keys) {
            $extensions[$key] | Should -BeTrue -Because "Extension $key was not found"
        }
    }
}

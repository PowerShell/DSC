# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

#requires -Modules yayaml

Describe 'Extension schema source generation' {
    BeforeAll {
        . "$PSScriptRoot\test.helpers.ps1"
        $schemaDirectory = New-DscSchemaTestDirectory -Path (Join-Path $TestDrive 'schema-build')
    }

    It 'preserves <Operation> transport selection in regenerated <SchemaFile>' -ForEach @(
        @{ Operation = 'discover'; SchemaFile = 'manifest.json' }
        @{ Operation = 'secret'; SchemaFile = 'manifest.json' }
        @{ Operation = 'discover'; SchemaFile = 'manifest.vscode.json' }
        @{ Operation = 'secret'; SchemaFile = 'manifest.vscode.json' }
    ) {
        $schema = Get-Content -LiteralPath (Join-Path $schemaDirectory "bundled\extension\$SchemaFile") -Raw
        $manifest = Get-Content -LiteralPath "$PSScriptRoot/../extensions/test/jsonrpc/$Operation/$Operation.dsc.extension.json" -Raw |
            ConvertFrom-Json -AsHashtable
        $manifest | ConvertTo-Json -Depth 30 | Test-Json -Schema $schema -ErrorAction Stop |
            Should -BeTrue
        $manifest[$Operation].executable = 'pwsh'
        $manifest[$Operation].args = @(if ($Operation -eq 'secret') {
            @{ nameArg = '--name' }
        } else {
            '--discover'
        })
        $manifest | ConvertTo-Json -Depth 30 | Test-Json -Schema $schema -ErrorAction SilentlyContinue |
            Should -BeFalse
        $manifest[$Operation].Remove('jsonrpc')
        $manifest | ConvertTo-Json -Depth 30 | Test-Json -Schema $schema -ErrorAction Stop |
            Should -BeTrue
    }

    It 'validates <Operation> manifests in regenerated extension-list <SchemaFile>' -ForEach @(
        @{ Operation = 'discover'; SchemaFile = 'list.json' }
        @{ Operation = 'secret'; SchemaFile = 'list.json' }
        @{ Operation = 'discover'; SchemaFile = 'list.vscode.json' }
        @{ Operation = 'secret'; SchemaFile = 'list.vscode.json' }
    ) {
        $schema = Get-Content -LiteralPath (Join-Path $schemaDirectory "bundled\outputs\extension\$SchemaFile") -Raw
        $manifest = Get-Content -LiteralPath "$PSScriptRoot/../extensions/test/jsonrpc/$Operation/$Operation.dsc.extension.json" -Raw |
            ConvertFrom-Json -AsHashtable
        $result = New-DscExtensionListTestRecord -Manifest $manifest -Operation $Operation
        $result | ConvertTo-Json -Depth 30 | Test-Json -Schema $schema -ErrorAction Stop |
            Should -BeTrue
        $result.manifest[$Operation].jsonrpc.args = @(@{ extensionsArg = '--extensions' })
        $result | ConvertTo-Json -Depth 30 | Test-Json -Schema $schema -ErrorAction SilentlyContinue |
            Should -BeFalse
    }

    It 'preserves Discover extensionsArg objects in regenerated <SchemaPath>' -ForEach @(
        @{ SchemaPath = 'extension/manifest.json'; IsList = $false }
        @{ SchemaPath = 'extension/manifest.vscode.json'; IsList = $false }
        @{ SchemaPath = 'outputs/extension/list.json'; IsList = $true }
        @{ SchemaPath = 'outputs/extension/list.vscode.json'; IsList = $true }
    ) {
        $schema = Get-Content -LiteralPath (Join-Path $schemaDirectory "bundled\$SchemaPath") -Raw
        $manifest = Get-Content -LiteralPath "$PSScriptRoot/../extensions/test/jsonrpc/discover/discover.dsc.extension.json" -Raw |
            ConvertFrom-Json -AsHashtable
        $powerShellManifest = Get-Content -LiteralPath "$PSScriptRoot/../extensions/powershell/powershell.dsc.extension.json" -Raw |
            ConvertFrom-Json -AsHashtable
        $manifest.discover = $powerShellManifest.discover
        $value = if ($IsList) {
            New-DscExtensionListTestRecord -Manifest $manifest -Operation 'discover'
        } else {
            $manifest
        }
        $value | ConvertTo-Json -Depth 30 | Test-Json -Schema $schema -ErrorAction Stop |
            Should -BeTrue
        $discover = if ($IsList) { $value.manifest.discover } else { $value.discover }
        $discover.args = @(@{ jsonInputArg = '--input' })
        $value | ConvertTo-Json -Depth 30 | Test-Json -Schema $schema -ErrorAction SilentlyContinue |
            Should -BeFalse
    }
}

Describe 'Parameters input schema source generation' {
    BeforeAll {
        . "$PSScriptRoot\test.helpers.ps1"
        $schemaDirectory = New-DscSchemaTestDirectory -Path (Join-Path $TestDrive 'schema-build')
        $schemas = foreach ($path in 'config\parameters.json', 'bundled\config\parameters.json', 'bundled\config\parameters.vscode.json') {
            Get-Content -LiteralPath (Join-Path $schemaDirectory $path) -Raw
        }
    }

    It 'accepts <Name>' -ForEach @(
        @{ Name = 'no parameters'; Json = '{"parameters":{}}' }
        @{ Name = 'simple values'; Json = '{"parameters":{"region":"fr","count":1,"items":[1],"empty":null}}' }
        @{ Name = 'a $schema property'; Json = '{"$schema":"https://example.test","parameters":{"region":"fr"}}' }
        @{ Name = 'wrapped values'; Json = '{"parameters":{"region":{"value":"fr"},"empty":{"value":null}}}' }
        @{ Name = 'a reference next to a wrapped value'; Json = '{"parameters":{"region":{"value":"fr"},"token":{"reference":{"secretName":"one","vault":"prod"}}}}' }
        @{ Name = 'a reference without a vault'; Json = '{"parameters":{"token":{"reference":{"secretName":"one"}}}}' }
        @{ Name = 'a reference with a null vault'; Json = '{"parameters":{"token":{"reference":{"secretName":"one","vault":null}}}}' }
        @{ Name = 'reference-shaped literals in the simple format'; Json = '{"parameters":{"region":"fr","settings":{"value":1,"reference":"literal"}}}' }
    ) {
        foreach ($schema in $schemas) {
            Test-Json -Json $Json -Schema $schema -ErrorAction Stop | Should -BeTrue
        }
    }

    It 'rejects <Name>' -ForEach @(
        @{ Name = 'a missing parameters property'; Json = '{}' }
        @{ Name = 'parameters that are not an object'; Json = '{"parameters":[]}' }
        @{ Name = 'both a value and a reference'; Json = '{"parameters":{"token":{"value":"a","reference":{"secretName":"one"}}}}' }
        @{ Name = 'a reference that is not an object'; Json = '{"parameters":{"token":{"reference":"one"}}}' }
        @{ Name = 'a reference without a secret name'; Json = '{"parameters":{"token":{"reference":{"vault":"prod"}}}}' }
        @{ Name = 'an empty secret name'; Json = '{"parameters":{"token":{"reference":{"secretName":""}}}}' }
        @{ Name = 'an unknown reference property'; Json = '{"parameters":{"token":{"reference":{"secretName":"one","secretVersion":"2"}}}}' }
    ) {
        foreach ($schema in $schemas) {
            Test-Json -Json $Json -Schema $schema -ErrorAction SilentlyContinue | Should -BeFalse
        }
    }
}

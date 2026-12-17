# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

#requires -Modules yayaml

<#
.SYNOPSIS
Validates generated schema bundles against their declared standard meta-schemas.
.DESCRIPTION
Checks fresh authored-source output and every checked-in stable version folder, including
major and minor aliases.
.EXAMPLE
.\build.ps1 -SkipBuild -Test -ExcludeRustTests -PesterTestGroup 'schemas'
#>

BeforeDiscovery {
    $ErrorActionPreference = 'Stop'
    $versionDirectories = @(
        Get-ChildItem -LiteralPath (Join-Path $PSScriptRoot '..') -Directory |
            Where-Object { $_.Name -cmatch '^v[0-9]+(?:\.[0-9]+){0,2}$' } |
            Sort-Object Name
    )
    if ($versionDirectories.Count -eq 0) {
        throw 'No published stable schema version directories were found.'
    }
    $schemaSets = @(
        $configPath = Join-Path $PSScriptRoot '..\schemas.config.yaml'
        $config = Get-Content -LiteralPath $configPath -Raw | yayaml\ConvertFrom-Yaml
        $sourceBundles = @(
            foreach ($bundle in $config.bundle_schemas) {
                foreach ($format in $bundle.OutputFormat) {
                    $suffix = switch -CaseSensitive ($format) {
                        'Json' { '.json' }
                        'JsonVSCode' { '.vscode.json' }
                        default { throw "Unsupported configured bundle format '$format'." }
                    }
                    @{
                        RelativePath = (Join-Path $bundle.OutputDirectory "$($bundle.Name)$suffix").
                            Replace('\', '/')
                        Editor = $format -ceq 'JsonVSCode'
                    }
                }
            }
        )
        @{
            Label = 'Current sources'
            IsSource = $true
            Directory = $null
            BundleCases = $sourceBundles
            InventoryCases = @(
                @{
                    Form = 'ordinary'
                    Editor = $false
                    ExpectedPaths = @($sourceBundles | Where-Object { !$_.Editor } |
                        ForEach-Object RelativePath)
                }
                @{
                    Form = 'editor'
                    Editor = $true
                    ExpectedPaths = @($sourceBundles | Where-Object Editor |
                        ForEach-Object RelativePath)
                }
            )
        }

        foreach ($directory in $versionDirectories) {
            $bundleDirectory = Join-Path $directory.FullName 'bundled'
            $bundleCases = @(
                if (Test-Path -LiteralPath $bundleDirectory -PathType Container) {
                    Get-ChildItem -LiteralPath $bundleDirectory -File -Recurse -Filter '*.json' |
                        Sort-Object FullName | ForEach-Object {
                            @{
                                RelativePath = [IO.Path]::GetRelativePath($directory.FullName, $_.FullName).
                                    Replace('\', '/')
                                Editor = $_.Name.EndsWith('.vscode.json', [StringComparison]::Ordinal)
                            }
                        }
                }
            )
            @{
                Label = "Published $($directory.FullName)"
                IsSource = $false
                Directory = $directory.FullName
                BundleCases = $bundleCases
                InventoryCases = @()
            }
        }
    )
}

Describe 'Schema meta-schema validator controls' {
    BeforeAll {
        . "$PSScriptRoot\..\test.helpers.ps1"
    }

    BeforeEach {
        $schemaPath = Join-Path $TestDrive 'schema.json'
    }

    It 'accepts a valid schema without resolving its unavailable instance reference' {
        @'
{
    "$schema": "https://json-schema.org/draft/2020-12/schema",
    "$ref": "https://example.invalid/unavailable"
}
'@ | Set-Content -LiteralPath $schemaPath

        $report = Test-DscSchemaMetaSchema -Path $schemaPath

        $report.IsValid | Should -BeTrue
        $report.Diagnostics | Should -BeNullOrEmpty
    }

    It 'reports independent keyword failures with schema pointers and evaluator context' {
        @'
{
    "$schema": "https://json-schema.org/draft/2020-12/schema",
    "required": ["x", "x"],
    "properties": {
        "count": {
            "type": "nonsense"
        }
    }
}
'@ | Set-Content -LiteralPath $schemaPath

        $report = Test-DscSchemaMetaSchema -Path $schemaPath

        $report.IsValid | Should -BeFalse
        $requiredErrors = @($report.Diagnostics | Where-Object InstancePointer -EQ '/required')
        $typeErrors = @($report.Diagnostics | Where-Object InstancePointer -EQ '/properties/count/type')
        $requiredErrors.Keyword | Should -Contain 'uniqueItems'
        $typeErrors.Keyword | Should -Contain 'enum'
        $report.Path | Should -BeExactly $schemaPath
        $report.Dialect | Should -BeExactly 'https://json-schema.org/draft/2020-12/schema'
        $report.Validator | Should -Not -BeNullOrEmpty
        foreach ($diagnostic in $report.Diagnostics) {
            $diagnostic.Message | Should -Not -BeNullOrEmpty
            $diagnostic.EvaluationPath | Should -Not -BeNullOrEmpty
            $diagnostic.MetaSchemaLocation | Should -Match '^https://json-schema.org/draft/2020-12/meta/'
        }
    }

    It 'rejects malformed JSON with file and parsing-phase context' {
        '{"$schema":' | Set-Content -LiteralPath $schemaPath

        { Test-DscSchemaMetaSchema -Path $schemaPath } |
            Should -Throw "*Failed while parsing JSON for '$schemaPath':*"
    }

    It 'rejects a missing dialect declaration with file and selection-phase context' {
        '{"type":"object"}' | Set-Content -LiteralPath $schemaPath

        { Test-DscSchemaMetaSchema -Path $schemaPath } |
            Should -Throw "*Failed while selecting the declared dialect for '$schemaPath':*must declare*"
    }

    It 'rejects an unsupported dialect explicitly instead of fetching it' {
        '{"$schema":"https://example.invalid/unsupported-dialect"}' |
            Set-Content -LiteralPath $schemaPath

        { Test-DscSchemaMetaSchema -Path $schemaPath } |
            Should -Throw "*Failed while selecting the declared dialect for '$schemaPath':*Unsupported schema dialect*"
    }
}

Describe 'Schema meta-schema conformance: <Label>' -ForEach $schemaSets {
    BeforeAll {
        . "$PSScriptRoot\..\test.helpers.ps1"
        $checkedDirectory = if ($IsSource) {
            New-DscSchemaTestDirectory -Path (Join-Path $TestDrive 'schema-build')
        } else {
            $Directory
        }
        $bundleDirectory = Join-Path $checkedDirectory 'bundled'
        $bundleDirectoryExists = Test-Path -LiteralPath $bundleDirectory -PathType Container
        $actualBundlePaths = @(
            if ($bundleDirectoryExists) {
                Get-ChildItem -LiteralPath $bundleDirectory -File -Recurse -Filter '*.json' |
                    ForEach-Object {
                        [IO.Path]::GetRelativePath($checkedDirectory, $_.FullName).Replace('\', '/')
                    }
            }
        )
    }

    It 'contains a nonempty bundle inventory' {
        $bundleDirectoryExists | Should -BeTrue -Because "the selected set needs '$bundleDirectory'"
        $actualBundlePaths.Count | Should -BeGreaterThan 0 -Because "the selected set is '$checkedDirectory'"
    }

    if ($InventoryCases.Count -gt 0) {
        It 'matches the configured <Form> bundle inventory' -ForEach $InventoryCases {
            $actualPaths = @($actualBundlePaths | Where-Object {
                $_.EndsWith('.vscode.json', [StringComparison]::Ordinal) -eq $Editor
            })
            (($actualPaths | Sort-Object) -join "`n") |
                Should -BeExactly (($ExpectedPaths | Sort-Object) -join "`n")
        }
    }

    if ($BundleCases.Count -gt 0) {
        It '<RelativePath> conforms to its declared meta-schema' -ForEach $BundleCases {
            $path = Join-Path $checkedDirectory $RelativePath
            $report = Test-DscSchemaMetaSchema -Path $path
            $because = 'the schema must conform to its declared meta-schema'

            if (!$report.IsValid) {
                $failure = [ordered]@{
                    SchemaSet = $Label
                    File = $report.Path
                    Dialect = $report.Dialect
                    Validator = $report.Validator
                    Diagnostics = @($report.Diagnostics)
                }
                $yaml = $failure | yayaml\ConvertTo-Yaml -Depth 10
                $because = @(
                    'schema conformance failed. YAML diagnostics:'
                    '---'
                    $yaml.TrimEnd()
                    '---'
                    'End of YAML diagnostics'
                ) -join [Environment]::NewLine
            }

            $report.IsValid | Should -BeTrue -Because $because
        }
    }
}

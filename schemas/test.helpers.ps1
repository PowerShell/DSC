# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

#requires -Modules yayaml

function New-DscSchemaTestDirectory {
    <#
    .SYNOPSIS
    Generates current authored schemas in a temporary directory.
    .DESCRIPTION
    Copies the publisher and its inputs before generating schemas. Preserves the configured
    version without changing published release artifacts in the repository.
    .PARAMETER Path
    New directory under the caller's TestDrive for the copied inputs and generated schemas.
    .OUTPUTS
    The generated version directory.
    #>
    [CmdletBinding()]
    [OutputType([string])]
    param(
        [Parameter(Mandatory)]
        [string]$Path
    )

    $ErrorActionPreference = 'Stop'
    $buildDirectory = (New-Item -ItemType Directory -Path $Path -ErrorAction Stop).FullName
    foreach ($name in 'src', 'build.ps1', 'schemas.config.yaml') {
        Copy-Item -LiteralPath (Join-Path $PSScriptRoot $name) -Destination $buildDirectory -Recurse
    }
    $config = Get-Content -LiteralPath (Join-Path $buildDirectory 'schemas.config.yaml') -Raw |
        yayaml\ConvertFrom-Yaml
    & (Join-Path $buildDirectory 'build.ps1') -OutputFormat Json,JsonVSCode -ErrorAction Stop | Out-Null
    Join-Path $buildDirectory $config.version
}

function New-DscExtensionListTestRecord {
    <#
    .SYNOPSIS
    Creates a serialized list fixture for a discover, install, or secret extension.
    .PARAMETER Manifest
    Authored manifest to copy into the fixture with serialized defaults.
    .PARAMETER Operation
    The operation advertised by this single-operation fixture.
    .OUTPUTS
    A complete extension-list record with no manifest file path.
    #>
    [CmdletBinding()]
    [OutputType([hashtable])]
    param(
        [Parameter(Mandatory)]
        [hashtable]$Manifest,

        [Parameter(Mandatory)]
        [ValidateSet('discover', 'install', 'secret')]
        [string]$Operation
    )

    $serializedManifest = $Manifest | ConvertTo-Json -Depth 100 | ConvertFrom-Json -AsHashtable
    foreach ($field in 'description', 'discover', 'install', 'import', 'importParameters', 'secret') {
        if (!$serializedManifest.ContainsKey($field)) {
            $serializedManifest[$field] = $null
        }
    }

    if ($serializedManifest.discover) {
        if (!$serializedManifest.discover.ContainsKey('network')) {
            $serializedManifest.discover.network = $false
        }
        if ($serializedManifest.discover.ContainsKey('executable') -and
            !$serializedManifest.discover.ContainsKey('args')) {
            $serializedManifest.discover.args = $null
        }
    }
    @{
        type = $serializedManifest.type
        version = $serializedManifest.version
        capabilities = @($Operation)
        import = $null
        path = $null
        deprecation_message = $serializedManifest.deprecationMessage
        description = $serializedManifest.description
        directory = ''
        author = $null
        manifest = $serializedManifest
    }
}

function Test-DscSchemaMetaSchema {
    <#
    .SYNOPSIS
    Checks a generated schema against its declared standard meta-schema offline.
    .DESCRIPTION
    Uses flag output first and collects detailed diagnostics only after conformance fails.
    Does not resolve the generated document's instance references or change the global registry.
    .PARAMETER Path
    Generated JSON schema file with an explicit, supported $schema declaration.
    .OUTPUTS
    The file path, dialect, validator identity, validity, and detailed conformance diagnostics.
    Unreadable files, malformed JSON, unsupported dialects, and evaluator failures throw.
    #>
    [CmdletBinding()]
    [OutputType([pscustomobject])]
    param(
        [Parameter(Mandatory)]
        [string]$Path
    )

    $ErrorActionPreference = 'Stop'
    $phase = 'reading the schema'

    try {
        $file = Get-Item -LiteralPath $Path
        if ($file -isnot [IO.FileInfo]) {
            throw 'Expected a schema file.'
        }

        $phase = 'parsing JSON'
        $document = [Text.Json.Nodes.JsonNode]::Parse(
            [IO.File]::ReadAllText($file.FullName)
        )

        $phase = 'selecting the declared dialect'
        if ($document -isnot [Text.Json.Nodes.JsonObject] -or
            !$document.ContainsKey('$schema')) {
            throw 'The generated schema must declare $schema.'
        }

        $dialect = $document['$schema'].GetValue[string]()
        $null = Test-Json -Json '{}' -Schema '{}'
        $metaSchema = $null

        foreach ($draft in 'Draft6', 'Draft7', 'Draft201909', 'Draft202012') {
            $id = [Json.Schema.MetaSchemas]::("${draft}Id")
            if ($id.AbsoluteUri.TrimEnd('#') -ceq $dialect.TrimEnd('#')) {
                $metaSchema = [Json.Schema.MetaSchemas]::$draft
                break
            }
        }

        if (!$metaSchema) {
            throw "Unsupported schema dialect '$dialect'."
        }

        $options = [Json.Schema.EvaluationOptions]::new()
        $options.SchemaRegistry.Fetch = {
            param($uri)
            throw "Unavailable offline meta-schema reference: $uri"
        }

        $phase = 'checking meta-schema conformance'
        $options.OutputFormat = [Json.Schema.OutputFormat]::Flag
        $quick = $metaSchema.Evaluate($document, $options)
        $diagnostics = @()

        if (!$quick.IsValid) {
            $phase = 'collecting diagnostics after failed conformance'
            $options.OutputFormat = [Json.Schema.OutputFormat]::List
            $detailed = $metaSchema.Evaluate($document, $options)

            if ($detailed.IsValid) {
                throw 'Detailed evaluation disagreed with the failed quick check.'
            }

            $diagnostics = @(
                foreach ($entry in @($detailed) + @($detailed.Details)) {
                    if (!$entry.HasErrors) {
                        continue
                    }

                    foreach ($keyword in $entry.Errors.psbase.Keys) {
                        [pscustomobject]@{
                            InstancePointer = $entry.InstanceLocation.ToString()
                            EvaluationPath = $entry.EvaluationPath.ToString()
                            MetaSchemaLocation = $entry.SchemaLocation.AbsoluteUri
                            Keyword = $keyword
                            Message = $entry.Errors[$keyword]
                        }
                    }
                }
            )

            if ($diagnostics.Count -eq 0) {
                throw 'Conformance failed, but detailed evaluation returned no errors.'
            }
        }

        [pscustomobject]@{
            Path = $file.FullName
            Dialect = $dialect
            Validator = [Json.Schema.JsonSchema].Assembly.FullName
            IsValid = $quick.IsValid
            Diagnostics = $diagnostics
        }
    } catch {
        throw [InvalidOperationException]::new(
            "Failed while $phase for '$Path': $($_.Exception.Message)",
            $_.Exception
        )
    }
}

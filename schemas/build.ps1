#requires -Modules yayaml
using namespace System.Collections

<#
    .SYNOPSIS
        Build the DSC schema files from the source YAML files.

    .DESCRIPTION
        This build script composes JSON Schemas from the source YAML files and writes them to a
        version folder. It creates a schema registry to resolve references for bundling.

    .PARAMETER OutputDirectory
        Parent directory for the configured version folder. Defaults to the directory containing
        this script. For version v3.2.0, -OutputDirectory C:\temp\dsc-preview writes canonical
        schemas and bundles under C:\temp\dsc-preview\v3.2.0.
#>

[cmdletbinding(DefaultParameterSetName='ByConfig')]
param(
    [string]
    $OutputDirectory = "$PSScriptRoot",

    [Parameter(ParameterSetName='ByPath')]
    [string[]]
    $ConfigFilePath,

    [string[]]
    [ValidateSet('Json', 'JsonVSCode', 'Yaml', 'YamlVSCode')]
    $OutputFormat = @(
        'Json'
        'JsonVSCode'
        'Yaml'
        'YamlVSCode'
    ),

    [switch]
    $NoBundle
)

begin {
    class LocalJsonSchemaRegistry {
        [Specialized.OrderedDictionary]
        $FileMap

        [Specialized.OrderedDictionary]
        $Map

        [Generic.List[Specialized.OrderedDictionary]]
        $List

        [Generic.Dictionary[string,object]]$ResourceLocations

        [string]$SchemaHost
        [string]$SchemaPrefix
        [string]$SchemaVersion
        [string]$DocsBaseUrl
        [string]$DocsVersionPin

        LocalJsonSchemaRegistry() {
            $this.FileMap = [Specialized.OrderedDictionary]::new()
            $this.Map     = [Specialized.OrderedDictionary]::new()
            $this.List    = [Generic.List[Specialized.OrderedDictionary]]::new()
        }

        LocalJsonSchemaRegistry(
            [string]$SchemaHost,
            [string]$SchemaPrefix,
            [string]$SchemaVersion,
            [string]$DocsBaseUrl,
            [string]$DocsVersionPin
        ) {
            $this.SchemaHost     = $SchemaHost
            $this.SchemaPrefix   = $SchemaPrefix
            $this.SchemaVersion  = $SchemaVersion
            $this.DocsBaseUrl    = $DocsBaseUrl
            $this.DocsVersionPin = $DocsVersionPin
            $this.FileMap        = [Specialized.OrderedDictionary]::new()
            $this.Map            = [Specialized.OrderedDictionary]::new()
            $this.List           = [Generic.List[Specialized.OrderedDictionary]]::new()
        }

    }

    function Copy-JsonSchemaValue {
        param([object]$Value)

        if ($Value -is [IDictionary]) {
            $copy = [Specialized.OrderedDictionary]::new()
            foreach ($entry in $Value.psbase.GetEnumerator()) {
                $copy.Add($entry.Key, (Copy-JsonSchemaValue -Value $entry.Value))
            }
            return $copy
        }
        if ($Value -is [object[]]) {
            $copy = [object[]]::new($Value.Length)
            for ($i = 0; $i -lt $Value.Length; $i++) {
                $copy[$i] = Copy-JsonSchemaValue -Value $Value[$i]
            }
            return ,$copy
        }
        return $Value
    }

    function Remove-JsonSchemaKey {
        param([IDictionary]$Schema, [string[]]$KeyName)

        # Bundles can share registry objects. Strip only schema keywords on a private copy.
        $copy = Copy-JsonSchemaValue -Value $Schema
        foreach ($node in (Get-JsonSchemaNode -Node $copy)) {
            foreach ($key in $KeyName) {
                $node.psbase.Remove($key)
            }
        }
        return $copy
    }

    function Get-LocalJsonSchemaRegistry {
        [CmdletBinding()]
        [OutputType([LocalJsonSchemaRegistry])]
        param(
            [switch]$WithoutExamples,
            [switch]$WithoutComments,
            [string[]]$SchemaFilePath    = @(),
            [string]$SchemaHost          = 'https://raw.githubusercontent.com',
            [string]$SchemaPrefix        = 'PowerShell/DSC/main',
            [string]$SchemaVersion       = '2023/08',
            [string]$DocsBaseUrl         = 'https://learn.microsoft.com/powershell/dsc',
            [string]$DocsVersionPin      = 'view=dsc-3.0&preserve-view=true'
        )

        begin {
            $Info = [LocalJsonSchemaRegistry]::new(
                $SchemaHost,
                $SchemaPrefix,
                $SchemaVersion,
                $DocsBaseUrl,
                $DocsVersionPin
            )
        }

        process {
            foreach ($path in $SchemaFilePath) {
                $Schema = Get-Content -LiteralPath $path -Raw -ErrorAction Stop |
                    yayaml\ConvertFrom-Yaml -ErrorAction Stop
                if ($AddDocsUrl) {
                    Write-Warning 'Not implemented yet'
                }
                if ($MakeStrict) {
                    Write-Warning 'Not implemented yet'
                }
                if ($WithoutComments) {
                    $Schema = Remove-JsonSchemaKey -Schema $Schema -KeyName '$comment'
                }
                if ($WithoutExamples) {
                    $Schema = Remove-JsonSchemaKey -Schema $Schema -KeyName 'examples'
                }
                $SchemaID = $Schema.'$id'
                if ([string]::IsNullOrWhiteSpace($SchemaID)) {
                    throw "Cannot register canonical schema '$path': missing `$id."
                }
                $SchemaRefID = $SchemaID -replace $SchemaHost, ''
                $Info.List.Add($Schema)
                $Info.Map.Add($SchemaID, $Schema)
                $Info.Map.Add($SchemaRefID, $Schema)
                $Info.FileMap.Add($path, $Schema)
            }

            $Info
        }
    }

    function Get-JsonSchemaReference {
        <#
        #>
        [cmdletbinding(DefaultParameterSetName='SchemaObject')]
        [OutputType([Generic.List[string]])]
        param(
            [parameter(ParameterSetName='SchemaObject')]
            [Specialized.OrderedDictionary]
            $Schema,

            [parameter(ParameterSetName='SchemaList', DontShow)]
            [Object[]]
            $SchemaList,

            [LocalJsonSchemaRegistry]
            $SchemaRegistry,

            [Generic.List[string]]
            $ResolvedReferences = [Generic.List[string]]::new()
        )

        begin {
            $References = [Generic.List[string]]::new()
            $AddNestedReference = {
                if ($_ -notin $References) {
                    $References.Add($_)
                }
            }
            $AddResolvedReference = {
                if ($_ -notin $ResolvedReferences) {
                    $ResolvedReferences.Add($_)
                }
            }
        }

        process {
            if ($PSCmdlet.ParameterSetName -eq 'SchemaObject') {
                # Save the schema ID for later comparison
                $id = $Schema.'$id'

                $Schema.GetEnumerator().ForEach({
                    if ($_.Key -eq '$ref' -and $_.Value -is [string]) {
                        # Bundle the document; leave the fragment on the schema's $ref.
                        $documentRef = ($_.Value -split '#', 2)[0]
                        if ($documentRef -and $documentRef -notin $References) {
                            $References.Add($documentRef)
                        }
                    } elseif ($_.Value -is [Object[]]) {
                        $RecursiveParameters = @{
                            ResolvedReferences = $ResolvedReferences
                            SchemaList         = $_.Value
                        }
                        $NestedReferences = Get-JsonSchemaReference @RecursiveParameters
                        $NestedReferences.ForEach($AddNestedReference)
                    } elseif ($_.Value -is [Specialized.OrderedDictionary]) {
                        $RecursiveParameters = @{
                            ResolvedReferences = $ResolvedReferences
                            Schema             = $_.Value
                        }
                        $NestedReferences = Get-JsonSchemaReference @RecursiveParameters
                        $NestedReferences.ForEach($AddNestedReference)
                    }
                })
            }

            if ($PSCmdlet.ParameterSetName -eq 'SchemaList') {
                $SchemaList.ForEach({
                    if ($_ -is [Object[]]) {
                        $NestedReferences = Get-JsonSchemaReference -SchemaList $_
                        $NestedReferences.ForEach($AddNestedReference)
                    } elseif ($_ -is [Specialized.OrderedDictionary]) {
                        $NestedReferences = Get-JsonSchemaReference -Schema $_
                        $NestedReferences.ForEach($AddNestedReference)
                    }
                })
            }

            if ($null -ne $SchemaRegistry -and $References.Count -gt 0) {
                foreach ($Reference in $References.Clone()) {
                    # Avoid infinite recursion
                    if ($Reference -eq $id -or $Reference -in $ResolvedReferences) {
                        continue
                    }

                    if ($Reference -in $SchemaRegistry.Map.Keys) {
                        # Add current reference to the resolved list to avoid infinite recursion
                        $ResolvedReferences.Add($Reference)
                        # Resolve nested references with the schema registry
                        $Resolving = @{
                            Schema             = $SchemaRegistry.Map.$Reference
                            SchemaRegistry     = $SchemaRegistry
                            ResolvedReferences = $ResolvedReferences
                        }
                        $NestedReferences = Get-JsonSchemaReference @Resolving
                        # Add resolved references to the lists of returning references
                        $NestedReferences.ForEach($AddNestedReference)
                        # Also to resolved, to avoid re-resolving
                        $NestedReferences.ForEach($AddResolvedReference)
                    }
                }
            }

            $References
        }
    }

    function Get-JsonSchemaNode {
        # With a base URI, also report each node's original resolution scope and its pointer
        # within the source document. A nested $id changes the former, not the latter.
        param([object]$Node, [uri]$BaseUri, [string]$Pointer)

        # Boolean schemas have no children. Other non-objects are not schemas.
        if ($Node -isnot [IDictionary]) {
            return
        }
        if ($BaseUri) {
            if ($Node.Contains('$id')) {
                $BaseUri = [uri]::new($BaseUri, [string]$Node['$id'])
            }
            @{ Node = $Node; BaseUri = $BaseUri; Pointer = $Pointer }
        } else {
            $Node
        }

        # Each value in these maps is a schema; the map keys are names, not keywords.
        foreach ($key in '$defs', 'definitions', 'properties', 'patternProperties', 'dependentSchemas') {
            if ($Node[$key] -is [IDictionary]) {
                foreach ($entry in $Node[$key].psbase.GetEnumerator()) {
                    $token = [uri]::EscapeDataString($entry.Key.Replace('~', '~0').Replace('/', '~1'))
                    Get-JsonSchemaNode -Node $entry.Value -BaseUri $BaseUri -Pointer "$Pointer/$key/$token"
                }
            }
        }

        foreach ($key in 'allOf', 'anyOf', 'oneOf', 'prefixItems') {
            for ($i = 0; $i -lt $Node[$key].Length; $i++) {
                Get-JsonSchemaNode -Node $Node[$key][$i] -BaseUri $BaseUri -Pointer "$Pointer/$key/$i"
            }
        }

        foreach ($key in @(
            'items', 'contains', 'additionalProperties', 'propertyNames', 'not',
            'if', 'then', 'else', 'unevaluatedItems', 'unevaluatedProperties', 'contentSchema'
        )) {
            Get-JsonSchemaNode -Node $Node[$key] -BaseUri $BaseUri -Pointer "$Pointer/$key"
        }
    }

    function Merge-JsonSchema {
        <#
        #>
        [cmdletbinding(DefaultParameterSetName='FromPreset')]
        [OutputType([Specialized.OrderedDictionary])]
        param(
            [Parameter(ParameterSetName='FromPath', Mandatory)]
            [string]
            $Path,

            [Parameter(ParameterSetName='FromSchema', Mandatory)]
            [Specialized.OrderedDictionary]
            $Schema,

            [Parameter(ParameterSetName='FromPreset', Mandatory)]
            [ValidateSet('ConfigDocument', 'ResourceManifest')]
            [string]
            $Preset,

            [LocalJsonSchemaRegistry] $SchemaRegistry,

            [switch]$ForVSCode,
            [switch]$WithoutComments,
            [switch]$WithoutExamples
        )

        begin {
            if ($null -eq $SchemaRegistry) {
                $SchemaRegistry = Get-LocalJsonSchemaRegistry
            }

            $Schema = [Specialized.OrderedDictionary]::new()
        }

        process {
            if ($PSCmdlet.ParameterSetName -eq 'FromPath') {
                $Schema = Get-Content -Path $Path -Raw | yayaml\ConvertFrom-Yaml
            }
            if ($PSCmdlet.ParameterSetName -eq 'FromPreset') {
                switch ($Preset) {
                    'ConfigDocument'    {
                        $Schema = $SchemaRegistry.Map.'/dsc/2023/07/config/document.yaml'
                    }
                    'ResourceManifest'  {
                        $Schema = $SchemaRegistry.Map.'/dsc/2023/07/resource/manifest.yaml'
                    }
                }
            }

            $ID = $Schema.'$id'

            $MergedSchema = $Schema | yayaml\ConvertTo-Yaml -Depth 99 | yayaml\ConvertFrom-Yaml

            if ($ForVSCode) {
                if ('$defs' -notin $MergedSchema.Keys) {
                    $MergedSchema.Add('$defs', [Specialized.OrderedDictionary]::new())
                }

                $pending = [Generic.Queue[object]]::new()
                $pointers = [Generic.Dictionary[string,string]]::new([StringComparer]::Ordinal)
                if ($null -eq $SchemaRegistry.ResourceLocations) {
                    # Index the unmodified sources once. A reference can name an inline resource
                    # (such as a user-function parameter) before its containing file is embedded.
                    $locations = [Generic.Dictionary[string,object]]::new([StringComparer]::Ordinal)
                    foreach ($document in $SchemaRegistry.List) {
                        $owner = $document['$id']
                        foreach ($location in (Get-JsonSchemaNode -Node $document -BaseUri $owner)) {
                            if ($location.Node.Contains('$id')) {
                                $locations.Add($location.BaseUri.AbsoluteUri, @{
                                    Owner = $owner; Pointer = $location.Pointer
                                })
                            }
                        }
                    }
                    $SchemaRegistry.ResourceLocations = $locations
                }
                $pointers.Add($ID, '#')
                $pending.Enqueue(@{ Schema = $MergedSchema; Owner = $ID })

                while ($pending.Count -gt 0) {
                    $current = $pending.Dequeue()
                    # Snapshot original scopes before removing IDs or adding dependencies. In
                    # VS Code output only the bundle root keeps its ID, so every rewritten local
                    # fragment starts there. Example data and property names are not schema nodes.
                    $nodes = @(Get-JsonSchemaNode -Node $current.Schema -BaseUri $current.Owner)
                    foreach ($location in $nodes) {
                        $node = $location.Node
                        if ($node -ne $MergedSchema) {
                            $node.psbase.Remove('$id')
                        }
                        $ref = $node['$ref']
                        if ($ref -isnot [string]) {
                            continue
                        }
                        $resolved = [uri]::new($location.BaseUri, $ref)
                        $resourceUri, $fragment = $resolved.AbsoluteUri -split '#', 2
                        $target = $SchemaRegistry.ResourceLocations[$resourceUri]
                        if ($null -eq $target) {
                            $publishedRoot = "$($SchemaRegistry.SchemaHost)/$($SchemaRegistry.SchemaPrefix)/$($SchemaRegistry.SchemaVersion)/"
                            if ($resourceUri.StartsWith($publishedRoot, [StringComparison]::Ordinal)) {
                                throw "Cannot bundle '$ID': schema reference '$ref' is not registered."
                            }
                            $node['$ref'] = $resolved.AbsoluteUri
                            continue
                        }

                        if (-not $pointers.ContainsKey($target.Owner)) {
                            $source = $SchemaRegistry.Map[$target.Owner]
                            $path = ([uri]$target.Owner).AbsolutePath
                            $segments = $path.Substring(1).Split('/')
                            $tokens = foreach ($segment in $segments) {
                                $segment.Replace('~', '~0').Replace('/', '~1')
                            }
                            $pointer = '#/$defs/' + ($tokens -join '/')
                            $parent = $MergedSchema['$defs']
                            for ($i = 0; $i -lt $segments.Length - 1; $i++) {
                                $segment = $segments[$i]
                                if (-not $parent.Contains($segment)) {
                                    $parent.Add($segment, [Specialized.OrderedDictionary]::new())
                                }
                                $parent = $parent[$segment]
                            }

                            $copy = Copy-JsonSchemaValue -Value $source
                            $parent.Add($segments[-1], $copy)
                            $pointers.Add($target.Owner, $pointer)
                            $pending.Enqueue(@{ Schema = $copy; Owner = $target.Owner })
                        }

                        if ($fragment -and -not $fragment.StartsWith('/')) {
                            throw "Cannot rebase named fragment in schema reference '$ref'."
                        }
                        # Bundle -> owning file -> nested resource -> fragment inside that resource.
                        $node['$ref'] = $pointers[$target.Owner] + $target.Pointer + $fragment
                    }
                }
            } else {
                $References = Get-JsonSchemaReference -Schema $Schema -SchemaRegistry $SchemaRegistry
                if ('$defs' -notin $MergedSchema.Keys) {
                    $MergedSchema.Add('$defs', [Specialized.OrderedDictionary]::new())
                }

                foreach ($Reference in $References) {
                    $ReferenceSchema = $SchemaRegistry.Map[$Reference]
                    if ($null -eq $ReferenceSchema) {
                        Write-Verbose "$ID`n`tSkipping apparent remote reference: '$Reference'"
                        continue
                    }

                    $referenceId = $ReferenceSchema['$id']
                    if ($referenceId -ceq $ID) {
                        Write-Verbose "$ID`n`tSkipping adding self ($referenceId) to `$defs"
                        continue
                    }

                    if (-not $MergedSchema['$defs'].Contains($referenceId)) {
                        Write-Verbose "$ID`n`tAdding reference to `$defs: '$referenceId'"
                        $MergedSchema['$defs'].Add($referenceId, $ReferenceSchema)
                    }
                }
            }

            if ($WithoutComments) {
                $MergedSchema = Remove-JsonSchemaKey -Schema $MergedSchema -KeyName '$comment'
            }
            if ($WithoutExamples) {
                $MergedSchema = Remove-JsonSchemaKey -Schema $MergedSchema -KeyName 'examples'
            }

            $MergedSchema
        }
    }

    function Set-PublishedSchemaUri {
        param([IDictionary]$Schema, [regex]$UriPattern)

        foreach ($node in (Get-JsonSchemaNode -Node $Schema)) {
            foreach ($key in '$id', '$ref') {
                if ($node[$key] -is [string]) {
                    $node[$key] = $UriPattern.Replace($node[$key], '${uri}.json')
                }
            }
            foreach ($snippet in $node['defaultSnippets']) {
                $body = $snippet['body']
                if ($body -is [IDictionary]) {
                    foreach ($key in '$schema', '${escape_dollar:$}schema') {
                        if ($body[$key] -is [string]) {
                            $body[$key] = $UriPattern.Replace($body[$key], '${uri}.json')
                        }
                    }
                }
            }
        }
    }

    function Set-BundledSchemaID {
        [CmdletBinding()]
        [OutputType([Specialized.OrderedDictionary])]
        param(
            [Parameter(Mandatory, ValueFromPipeline)]
            [Specialized.OrderedDictionary]
            $InputObject,
            [Parameter(Mandatory)]
            [string]
            $BundledName,
            [string]
            $SchemaHost = 'https://raw.githubusercontent.com',
            [string]
            $SchemaPrefix = 'PowerShell/DSC/main'
        )

        begin {
            $ReplaceIDPattern = @(
                '^'
                '('
                    [regex]::Escape("$SchemaHost/$SchemaPrefix")
                    '\d+\/\d+\/'
                ')'
                '.+\.yaml'
                '$'
            ) -join ''
            $ReplaceIDValue = "`$1bundled/$BundledName.yaml"
        }
        process {
            $ID = $InputObject.'$id' -replace $ReplaceIDPattern, $ReplaceIDValue
            $InputObject.'$id' = $ID
            $InputObject
        }
    }

    function Export-MergedJsonSchema {
        param (
            [Parameter(Mandatory)]
            [string]
            $ConfigFilePath,

            [string]
            $Name,

            [string]
            $OutputDirectory = $PWD,

            [string[]]
            [ValidateSet('Json', 'JsonVSCode', 'Yaml', 'YamlVSCode')]
            $OutputFormat = @(
                'Json'
            ),

            [LocalJsonSchemaRegistry] $SchemaRegistry
        )

        begin {
            $MergeForNormal = $OutputFormat.Where({$_ -notmatch 'VSCode'}).Count -gt 0
            $MergeForVSCode = $OutputFormat.Where({$_ -match 'VSCode'}).Count -gt 0
            if (-not (Test-Path -Path $OutputDirectory)) {
                $null = New-Item -Path $OutputDirectory -ItemType Directory -Force
            }
            $VSCodeKeywords = @(
                'defaultSnippets'
                'errorMessage'
                'patternErrorMessage'
                'deprecationMessage'
                'enumDescriptions'
                'markdownEnumDescriptions'
                'markdownDescription'
                'doNotSuggest'
                'suggestSortText'
                'allowComments'
                'allowTrailingCommas'
            )
        }

        process {
            if ([string]::IsNullOrEmpty($Name)) {
                $ConfigFileInfo = Get-Item -Path $ConfigFilePath
                $Name = $ConfigFileInfo.BaseName
            }

            $OutputPathPrefix = "$OutputDirectory/$Name"

            $SharedMergeParams = @{
                Path           = $ConfigFilePath
                SchemaRegistry = $SchemaRegistry
            }

            if ($MergeForNormal) {
                $Bundled = Merge-JsonSchema @SharedMergeParams
                | Set-BundledSchemaID -BundledName $Name

                $Bundled = Remove-JsonSchemaKey -Schema $Bundled -KeyName $VSCodeKeywords

                if ($OutputFormat -contains 'json') {
                    $Bundled
                    | ConvertTo-Json -Depth 99
                    | ForEach-Object { $_ -replace '\r\n', "`n" }
                    | Out-File -FilePath "$OutputPathPrefix.json"
                }

                if ($OutputFormat -contains 'yaml') {
                    $Bundled
                    | yayaml\ConvertTo-Yaml -Depth 99
                    | ForEach-Object { $_ -replace '\r\n', "`n" }
                    | Out-File -FilePath "$OutputPathPrefix.yaml"
                }
            }
            if ($MergeForVSCode) {
                $Bundled = Merge-JsonSchema @SharedMergeParams -ForVSCode
                | Set-BundledSchemaID -BundledName $Name

                if ($OutputFormat -contains 'jsonVSCode') {
                    $Bundled
                    | ConvertTo-Json -Depth 99
                    | ForEach-Object { $_ -replace '\r\n', "`n" }
                    | Out-File -FilePath "$OutputPathPrefix.vscode.json"
                }

                if ($OutputFormat -contains 'yamlVSCode') {
                    $Bundled
                    | yayaml\ConvertTo-Yaml -Depth 99
                    | ForEach-Object { $_ -replace '\r\n', "`n" }
                    | Out-File -FilePath "$OutputPathPrefix.vscode.yaml" -Force:$Force
                }
            }
        }
    }

    $VSCodeKeywords = @(
        'defaultSnippets'
        'errorMessage'
        'patternErrorMessage'
        'deprecationMessage'
        'enumDescriptions'
        'markdownEnumDescriptions'
        'markdownDescription'
        'doNotSuggest'
        'suggestSortText'
        'allowComments'
        'allowTrailingCommas'
    )
}

process {
    $Config  = Get-Content -Path $PSScriptRoot/schemas.config.yaml | yayaml\ConvertFrom-Yaml

    $outputParent = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath(
        $OutputDirectory
    )
    $versionDirectory = Join-Path -Path $outputParent -ChildPath $Config.version
    $sourceRoot = Join-Path -Path $PSScriptRoot -ChildPath 'src'

    Write-Verbose "Writing schemas to: $versionDirectory"
    $null = [IO.Directory]::CreateDirectory($versionDirectory)

    Write-Verbose "Converting source schemas to JSON with interpolated values..."
    $canonicalSchemaPaths = [Generic.List[string]]::new()
    $hostPattern = [regex]::Escape($Config.host)
    $schemaPathPattern = [regex]::Escape("/$($Config.prefix)/$($Config.version)/")
    $uriPattern = [regex]"^(?<uri>(?:$hostPattern)?$schemaPathPattern[^?#]+)\.yaml(?=[?#]|$)"
    Get-ChildItem -LiteralPath $sourceRoot -Filter *.yaml -File -Recurse | ForEach-Object -Process {
        $SchemaContent = Get-Content -Path $_.FullName -Raw
        $SchemaContent = $SchemaContent -replace '<HOST>',             $Config.host
        $SchemaContent = $SchemaContent -replace '<PREFIX>',           $Config.prefix
        $SchemaContent = $SchemaContent -replace '<VERSION>',          $Config.version
        $SchemaContent = $SchemaContent -replace '<DOCS_BASE_URL>',    $Config.docs_base_url
        $SchemaContent = $SchemaContent -replace '<DOCS_VERSION_PIN>', $Config.docs_version_pin
        $relativePath  = [IO.Path]::GetRelativePath($sourceRoot, $_.FullName)
        $jsonPath      = [IO.Path]::ChangeExtension($relativePath, '.json')
        $SchemaPath    = Join-Path -Path $versionDirectory -ChildPath $jsonPath
        $SchemaFolder  = Split-Path -Parent $SchemaPath
        $null = [IO.Directory]::CreateDirectory($SchemaFolder)

        $schema = $SchemaContent | yayaml\ConvertFrom-Yaml -ErrorAction Stop
        Set-PublishedSchemaUri -Schema $schema -UriPattern $uriPattern
        $schema | ConvertTo-Json -Depth 99
        | ForEach-Object { $_ -replace '\r\n', "`n" }
        | Out-File -LiteralPath $SchemaPath -Force -ErrorAction Stop

        $canonicalSchemaPaths.Add($SchemaPath)
    }

    Write-Verbose "Building schema registry..."
    $RegistryParameters = @{
        SchemaFilePath   = $canonicalSchemaPaths.ToArray()
        SchemaHost       = $Config.host
        SchemaPrefix     = $Config.prefix
        SchemaVersion    = $Config.version
        # WithoutExamples  = $true
        # WithoutComments  = $true
    }
    $SchemaRegistry = Get-LocalJsonSchemaRegistry @RegistryParameters

    $SchemaRegistry

    if ($NoBundle) {
        return
    }

    $Bundles = $Config.bundle_schemas | ForEach-Object -Process {
        [hashtable]$Bundle     = $_
        $Bundle.ConfigFilePath = Join-Path $versionDirectory $Bundle.ConfigFilePath
        $Bundle
    }

    if ($Bundles.Count -eq 0) {
        $Bundles = @(
            @{ ConfigFilePath = Join-Path $versionDirectory 'config/document.json' }
            @{ ConfigFilePath = Join-Path $versionDirectory 'resource/manifest.json' }
        )
    }

    Write-Verbose "Processing schema bundles: $($Bundles | ConvertTo-Json -Depth 99)"
    foreach ($BundleToExport in $Bundles) {
        if ($null -eq $BundleToExport.OutputDirectory) {
            $BundleToExport.OutputDirectory = Join-Path $versionDirectory 'bundled'
        } else {
            $BundleToExport.OutputDirectory = Join-Path $versionDirectory $BundleToExport.OutputDirectory
        }
        if ($null -eq $BundleToExport.OutputFormat) {
            $BundleToExport.OutputFormat = $OutputFormat
        }
        Write-Verbose "Exporting bundled schema: $($BundleToExport | ConvertTo-Json)"
        Export-MergedJsonSchema @BundleToExport -SchemaRegistry $SchemaRegistry -ErrorAction Stop
    }

    Write-Verbose "Removing VS Code keywords from non-bundled schemas..."
    $SchemaRegistry.FileMap.GetEnumerator() | ForEach-Object -Process {
        $SchemaPath = $_.Key
        $SchemaData = $_.Value
        $SchemaData = Remove-JsonSchemaKey -Schema $SchemaData -KeyName $VSCodeKeywords

        $SchemaData
        | ConvertTo-Json -Depth 99
        | ForEach-Object { $_ -replace '\r\n', "`n" }
        | Out-File -FilePath $SchemaPath -Force
    }
}

end {

}

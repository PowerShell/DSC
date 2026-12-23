# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.
#requires -Version 7.5
#requires -Modules yayaml

<#
.SYNOPSIS
Checks the paths a configured DSC JSON schema publication should contain, without building it.
.DESCRIPTION
Projects canonical JSON paths from src/*.yaml recursively. For each explicit release bundle,
requires a distinct canonical root and the Json and JsonVSCode formats. Checks output paths
for collisions, including case-only differences on case-insensitive filesystems.
.PARAMETER SchemaRoot
Directory containing schemas.config.yaml and src. May be an isolated publication input directory.
.PARAMETER Revision
Local Git revision from which to read both inputs instead of using the working files.
.PARAMETER ReferenceRevision
Optional local revision whose source path inventory must match. Does not compare file contents.
.PARAMETER ExpectedVersion
Optional expected version pin. VersionDirectory's name is not used to infer the pin.
.PARAMETER VersionDirectory
Optional existing patch, alias or preview folder (not its parent). Compare all its relative file
paths with the projected inventory. Omit for a pre-build check.
.OUTPUTS
One object with Outcome, pin, counts, expected paths and specific findings. Inventory mismatches
return Failed. Malformed or unreadable inputs throw. Does not validate IDs, references or bytes.
.EXAMPLE
$inventoryParams = @{
    SchemaRoot        = '.\schemas'
    Revision          = '9f2ca978'
    ReferenceRevision = '9f2ca978^'
    ExpectedVersion   = 'v3.2.1'
}
& '.\.github\skills\update-schemas\tools\Test-DscSchemaInventory.ps1' @inventoryParams
.EXAMPLE
.\Test-DscSchemaInventory.ps1 -SchemaRoot 'C:\code\DSC\schemas' -Revision '92613b94' -ExpectedVersion 'v3.2.3' -VersionDirectory 'C:\code\DSC\schemas\v3.2.3'
.NOTES
Read-only and offline. Checks the explicit stable-release configuration, not the publisher's
fallback settings for ad hoc exports. Does not require a Git checkout unless a revision is used.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateNotNullOrEmpty()][string]$SchemaRoot,
    [ValidateNotNullOrEmpty()][string]$Revision,
    [ValidateNotNullOrEmpty()][string]$ReferenceRevision,
    [ValidateNotNullOrEmpty()][string]$ExpectedVersion,
    [ValidateNotNullOrEmpty()][string]$VersionDirectory
)

$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\private\SourceEndpoint.ps1"
. "$PSScriptRoot\private\CaseData.ps1"

function Add-InventoryFinding {
    param([string]$Check, [string]$Path, [string]$Detail)
    $findings.Add([pscustomobject]@{Check=$Check; Path=$Path; Detail=$Detail})
}

function Add-InventoryPath {
    param([string]$Path, [string]$Producer)
    if (!$producers.TryAdd($Path,$Producer)) {
        Add-InventoryFinding 'OutputCollision' $Path "Produced by '$($producers[$Path])' and '$Producer'."
    }
    $null = $expected.Add($Path)
}

function Get-InventoryFieldPath {
    param([System.Text.Json.JsonElement]$Bundle, [string]$Key)
    $path = $Bundle.GetProperty($Key).GetString()
    if (!(Test-SourceRelativePath $path)) { throw "Expected a literal relative $Key, got '$path'." }
    $path.Replace('\','/')
}

function Compare-InventoryPathSet {
    param($Required, $Found, [string]$Missing, [string]$Extra)
    foreach ($path in $Required) {
        if (!$Found.Contains($path)) { Add-InventoryFinding $Missing $path 'Expected path not found.' }
    }
    foreach ($path in $Found) {
        if (!$Required.Contains($path)) { Add-InventoryFinding $Extra $path 'Path not in expected inventory.' }
    }
}

$configRoot = Resolve-SourceEndpoint $SchemaRoot $Revision
$configFile = Read-SourceFile $configRoot 'schemas.config.yaml'
if (!$configFile.Present) { throw "Missing publication configuration: '$($configFile.Label)'." }
$config = Read-CaseElement $configFile.Text $configFile.Label
$pin = $config.GetProperty('version').GetString()
if ([string]::IsNullOrWhiteSpace($pin)) { throw "Missing version pin in '$($configFile.Label)'." }
$src = Join-Path $configRoot.Directory 'src'
if ([IO.File]::GetAttributes($src) -band [IO.FileAttributes]::ReparsePoint) { throw "Unexpected source link: '$src'." }
$source = Resolve-SourceEndpoint $src $configRoot.Info.Commit
$sources = [Collections.Generic.SortedSet[string]]::new([StringComparer]::Ordinal)
$sources.UnionWith([string[]]@(Get-SourceTreePath $source '\.yaml\z' -SkipHidden))
if (!$sources.Count) { throw "No canonical YAML sources in '$src' for '$pin'." }

$findings = [Collections.Generic.List[object]]::new()
$expected = [Collections.Generic.SortedSet[string]]::new([StringComparer]::Ordinal)
$producers = [Collections.Generic.Dictionary[string,string]]::new([StringComparer]::OrdinalIgnoreCase)
$canonicals = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
foreach ($path in $sources) {
    $json = [IO.Path]::ChangeExtension($path,'.json')
    $null = $canonicals.Add($json)
    Add-InventoryPath $json $path
}
if ($ExpectedVersion -and $pin -cne $ExpectedVersion) {
    Add-InventoryFinding 'VersionMismatch' 'schemas.config.yaml' "Expected '$ExpectedVersion', got '$pin'."
}

$reference = if ($ReferenceRevision) {
    $baseline = Resolve-SourceEndpoint $src $ReferenceRevision
    $prior = [Collections.Generic.SortedSet[string]]::new([StringComparer]::Ordinal)
    $prior.UnionWith([string[]]@(Get-SourceTreePath $baseline '\.yaml\z' -SkipHidden))
    if (!$prior.Count) { throw "No canonical YAML sources at '$ReferenceRevision' under '$src'." }
    Compare-InventoryPathSet $prior $sources 'MissingSource' 'UnexpectedSource'
    $baseline.Info
}

$roots = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
$bundles = @(Get-CaseArray $config 'bundle_schemas')
$ordinary = $editor = 0
foreach ($bundle in $bundles) {
    $root = Get-InventoryFieldPath $bundle 'ConfigFilePath'
    $directory = Get-InventoryFieldPath $bundle 'OutputDirectory'
    $name = Get-InventoryFieldPath $bundle 'Name'
    if ($name.Contains('/')) { throw "Expected a bundle base name, got '$name'." }
    if (!$canonicals.Contains($root)) { Add-InventoryFinding 'MissingBundleRoot' $root 'No corresponding canonical source.' }
    if (!$roots.Add($root)) { Add-InventoryFinding 'DuplicateBundleRoot' $root 'Configured more than once.' }
    $formats = @(foreach ($format in (Get-CaseArray $bundle 'OutputFormat')) { $format.GetString() })
    if ($formats.Count -ne 2 -or $formats[0] -cne 'Json' -or $formats[1] -cne 'JsonVSCode') {
        Add-InventoryFinding 'UnexpectedFormats' $root "Expected [Json, JsonVSCode], got [$($formats -join ', ')]."
    }
    if ('Json' -cin $formats) { Add-InventoryPath "$directory/$name.json" $root; $ordinary++ }
    if ('JsonVSCode' -cin $formats) { Add-InventoryPath "$directory/$name.vscode.json" $root; $editor++ }
}
foreach ($path in $expected) {
    $parent = $path
    while (($slash = $parent.LastIndexOf('/')) -ge 0) {
        $parent = $parent.Substring(0,$slash)
        if ($producers.ContainsKey($parent)) {
            Add-InventoryFinding 'OutputCollision' $path "Output file '$parent' would also be a directory."
            break
        }
    }
}

$actualCount = $null
if ($VersionDirectory) {
    $folder = Resolve-SourceEndpoint $VersionDirectory
    $actual = [Collections.Generic.SortedSet[string]]::new([StringComparer]::Ordinal)
    $actual.UnionWith([string[]]@(Get-SourceTreePath $folder))
    Compare-InventoryPathSet $expected $actual 'MissingOutput' 'UnexpectedOutput'
    $actualCount = $actual.Count
}

[pscustomobject]@{
    Outcome = if ($findings.Count) { 'Failed' } else { 'Passed' }
    Version = $pin
    Summary = [pscustomobject]@{
        CanonicalSources=$sources.Count; BundleRoots=$roots.Count; OrdinaryBundles=$ordinary
        EditorBundles=$editor; ExpectedFiles=$expected.Count; ActualFiles=$actualCount
    }
    Findings = $findings.ToArray()
    ExpectedPaths = [string[]]$expected
    Inputs = $configRoot.Info
    Reference = $reference
    VersionDirectory = if ($VersionDirectory) { $folder.Directory }
}

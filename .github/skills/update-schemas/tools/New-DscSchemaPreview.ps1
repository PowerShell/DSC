# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.
#requires -Version 7.5
#requires -Modules yayaml

<#
.SYNOPSIS
Builds a DSC schema preview from a separate copy of the working publication inputs.
.DESCRIPTION
Creates a new directory under SessionDirectory, copies src, build.ps1 and schemas.config.yaml
into inputs, checks the pin and inventory, and runs the copied publisher there. Checks the
actual output inventory before returning. Does not change a pin, publish, or reuse a preview.
.PARAMETER SchemaRoot
Directory containing the trusted, reviewed publisher, config and source tree. This command runs
that publisher as the current user; directory isolation is not a security sandbox.
.PARAMETER ExpectedVersion
Required pin, such as v3.3.0. A mismatch stops the build rather than changing the copy.
.PARAMETER SessionDirectory
Existing filesystem directory outside SchemaRoot in which to create a unique preview. Defaults
to the user's temporary directory. Supply physical paths rather than links or junctions.
.OUTPUTS
One object with the preview, input and version directories and the checked inventory. A failed
build or inventory check throws. A created preview is retained for inspection even on failure.
.EXAMPLE
.\New-DscSchemaPreview.ps1 -SchemaRoot 'C:\code\DSC\schemas' -ExpectedVersion 'v3.3.0'
.NOTES
Builds from working files (including uncommitted changes), not a Git revision. Does not check
schema contents, references, examples, compatibility, or byte identity with an approved build.
#>
[CmdletBinding(SupportsShouldProcess)]
param(
    [Parameter(Mandatory)][ValidateNotNullOrEmpty()][string]$SchemaRoot,
    [Parameter(Mandatory)][ValidatePattern('^v(?:Next|[0-9]+(?:\.[0-9]+){0,2})\z')][string]$ExpectedVersion,
    [ValidateNotNullOrEmpty()][string]$SessionDirectory = [IO.Path]::GetTempPath()
)

$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\private\SourceEndpoint.ps1"

$root = Get-PhysicalSourceDirectory $SchemaRoot
$session = Get-PhysicalSourceDirectory $SessionDirectory
$relative = [IO.Path]::GetRelativePath($root,$session)
if (![IO.Path]::IsPathRooted($relative) -and $relative -ne '..' -and
    !$relative.StartsWith('..' + [IO.Path]::DirectorySeparatorChar)) {
    throw "SessionDirectory must be outside the input schema tree '$root'."
}
$src = Get-PhysicalSourceDirectory (Join-Path $root 'src')
$publisherFiles = foreach ($name in 'build.ps1','schemas.config.yaml') {
    $file = Get-Item -LiteralPath (Join-Path $root $name)
    if ($file -isnot [IO.FileInfo] -or $file.Attributes -band [IO.FileAttributes]::ReparsePoint) {
        throw "Expected a regular publication input: '$($file.FullName)'."
    }
    $file
}
$preview = Join-Path $session "dsc-preview-$ExpectedVersion-$([guid]::NewGuid())"
if (!$PSCmdlet.ShouldProcess($preview,'Snapshot publication inputs and run the copied schema publisher')) { return }
$null = New-Item -ItemType Directory -Path $preview
$inputs = [IO.Directory]::CreateDirectory((Join-Path $preview 'inputs')).FullName
$out = Join-Path $preview 'out'
$versionDirectory = Join-Path $out $ExpectedVersion
try {
    foreach ($file in $publisherFiles) { $file.CopyTo((Join-Path $inputs $file.Name)) | Out-Null }
    $snapshot = [IO.Directory]::CreateDirectory((Join-Path $inputs 'src')).FullName
    Copy-SchemaSourceTree $src $snapshot

    $check = @{ SchemaRoot=$inputs; ExpectedVersion=$ExpectedVersion }
    $inventoryTool = Join-Path $PSScriptRoot 'Test-DscSchemaInventory.ps1'
    $before = & $inventoryTool @check
    if ($before.Outcome -cne 'Passed') { throw "Input inventory failed: $($before.Findings | ConvertTo-Json -Compress -AsArray)." }

    $shell = Join-Path $PSHOME $(if ($IsWindows) { 'pwsh.exe' } else { 'pwsh' })
    Push-Location -LiteralPath $inputs
    try {
        & $shell -NoLogo -NoProfile -NonInteractive -File (Join-Path $inputs 'build.ps1') -OutputDirectory $out -ErrorAction Stop | Out-Null
        if ($LASTEXITCODE -ne 0) { throw "Schema publisher exited with code $LASTEXITCODE." }
    } finally { Pop-Location }

    $inventory = & $inventoryTool @check -VersionDirectory $versionDirectory
    if ($inventory.Outcome -cne 'Passed') { throw "Output inventory failed: $($inventory.Findings | ConvertTo-Json -Compress -AsArray)." }
} catch {
    throw "Preview failed in '$preview': $_"
}
[pscustomobject]@{
    Version = $ExpectedVersion
    PreviewDirectory = $preview
    InputDirectory = $inputs
    VersionDirectory = $versionDirectory
    Inventory = $inventory
}

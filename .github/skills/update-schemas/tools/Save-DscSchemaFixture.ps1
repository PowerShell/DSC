# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.
#requires -Version 7.5

<#
.SYNOPSIS
Archives a local DSC release tag and downloads its six official portable archives for inspection.
.DESCRIPTION
Requires git and gh. Verifies each download against the size and SHA-256 from PowerShell/DSC
release metadata. Never extracts or executes a release artifact. Writes only to a new directory.
.PARAMETER RepositoryRoot
DSC checkout with the release tag already present.
.PARAMETER Version
Exact stable release tag, including the v prefix.
.PARAMETER Destination
New, previously nonexistent directory for the tag archive, portable archives and receipt.
.OUTPUTS
Fixture directory, tag commit and archive count. On failure, a partial directory is not reused.
.EXAMPLE
.\Save-DscSchemaFixture.ps1 -RepositoryRoot 'C:\code\DSC' -Version 'v3.3.0' -Destination 'C:\temp\fixtures-330'
#>
[CmdletBinding(SupportsShouldProcess)]
param(
    [Parameter(Mandatory)][string]$RepositoryRoot,
    [Parameter(Mandatory)][ValidatePattern('^v[0-9]+\.[0-9]+\.[0-9]+\z')][string]$Version,
    [Parameter(Mandatory)][string]$Destination
)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
if (Test-Path -LiteralPath $Destination) { throw "Fixture destination already exists: '$Destination'." }
if (!$PSCmdlet.ShouldProcess($Destination,"Archive $Version and download six PowerShell/DSC portable release assets")) { return }
$commit = git --no-pager -C $RepositoryRoot rev-parse --verify "refs/tags/${Version}^{commit}"
$dir = (New-Item -ItemType Directory -Path $Destination).FullName
$tag = Join-Path $dir 'tag.tar'
git --no-pager -C $RepositoryRoot archive --format=tar "--output=$tag" $commit
$assets = (gh release view $Version --repo 'PowerShell/DSC' --json 'assets' | ConvertFrom-Json).assets
$prefix = "DSC-$($Version.Substring(1))-"
$files = @(foreach ($arch in 'aarch64','x86_64') {
    foreach ($platform in 'apple-darwin.tar.gz','linux.tar.gz','pc-windows-msvc.zip') {
        $name = "$prefix$arch-$platform"
        $asset = @($assets | Where-Object name -CEQ $name)
        if ($asset.Count -ne 1 -or $asset[0].digest -cnotmatch '^sha256:[0-9a-f]{64}$') {
            throw "Expected one official release asset with a SHA-256 digest: $name"
        }
        gh release download $Version --repo 'PowerShell/DSC' --dir $dir --pattern $name
        $file = Get-Item -LiteralPath (Join-Path $dir $name)
        $hash = (Get-FileHash -LiteralPath $file.FullName).Hash.ToLowerInvariant()
        if ($file.Length -ne $asset[0].size -or "sha256:$hash" -cne $asset[0].digest) { throw "Invalid release asset: $name" }
        @{name=$name; sha256=$hash}
    }
})
$receipt = @{version=$Version; commit=$commit; tagSha256=(Get-FileHash -LiteralPath $tag).Hash; packages=$files}
[IO.File]::WriteAllText((Join-Path $dir 'receipt.json'),(ConvertTo-Json $receipt -Depth 4))
[pscustomobject]@{Version=$Version; Commit=$commit; Directory=$dir; VerifiedPackages=$files.Count}

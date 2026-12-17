# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.
#requires -Version 7.5

<#
.SYNOPSIS
Records a trusted local DSC executable for human confirmation without running it.
.DESCRIPTION
Hashes the executable and creates a new JSON receipt. Source, Revision and ArchiveSha256 are
caller-supplied evidence from a build or acquisition, not independently verified by this command.
.PARAMETER Executable
Literal path to the executable to pin. Use the actual file rather than a symlink or CLI wrapper.
.PARAMETER Destination
New receipt file in an existing directory. An existing receipt is never overwritten.
.PARAMETER Source
Description of the origin, such as a build worktree and its state, or an artifact permalink.
Do not include credentials. Defaults to Unknown.
.PARAMETER Revision
Full source commit ID, if known. This is not inferred from a version string or nearby checkout.
.PARAMETER ArchiveSha256
Verified archive digest, if the executable was extracted from a pinned artifact.
.OUTPUTS
Receipt path and digest, executable path and digest, and the supplied provenance. Show these to
the reviewer before using the receipt. The receipt digest binds the path and origin as well as
the executable hash. No executable, including DSC --version, is invoked.
.EXAMPLE
.\New-DscSchemaRuntimeReceipt.ps1 -Executable 'C:\review\dsc.exe' -Destination 'C:\review\runtime.json'
#>
[CmdletBinding(SupportsShouldProcess)]
param(
    [Parameter(Mandatory)][ValidateNotNullOrEmpty()][string]$Executable,
    [Parameter(Mandatory)][ValidateNotNullOrEmpty()][string]$Destination,
    [ValidateNotNullOrEmpty()][string]$Source = 'Unknown',
    [ValidatePattern('^(?:[0-9a-fA-F]{40}|[0-9a-fA-F]{64})\z')][string]$Revision,
    [ValidatePattern('^[0-9a-fA-F]{64}\z')][string]$ArchiveSha256
)
$ErrorActionPreference = 'Stop'
$file = Get-Item -LiteralPath $Executable
if ($file -isnot [IO.FileInfo] -or $file.Attributes -band [IO.FileAttributes]::ReparsePoint -or
    ($IsWindows -and $file.Extension -ine '.exe')) { throw 'Expected a regular DSC executable, not a link or wrapper.' }
if (($Revision -or $ArchiveSha256) -and $Source -eq 'Unknown') { throw 'Identify the source of the supplied provenance.' }
$path = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Destination)
if (Test-Path -LiteralPath $path) { throw "Receipt destination already exists: '$path'." }
if (!$PSCmdlet.ShouldProcess($path, 'Hash the executable and create a receipt for review')) { return }
$receipt = [ordered]@{
    executable = $file.FullName; sha256 = (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash
    source = $Source
}
if ($Revision) { $receipt.revision = $Revision.ToLowerInvariant() }
if ($ArchiveSha256) { $receipt.archiveSha256 = $ArchiveSha256.ToLowerInvariant() }
$bytes = [Text.Encoding]::UTF8.GetBytes((ConvertTo-Json $receipt))
$stream = [IO.File]::Open($path, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
try { $stream.Write($bytes) } finally { $stream.Dispose() }
[pscustomobject]([ordered]@{
    ReceiptFile = $path; ReceiptSha256 = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($bytes))
} + $receipt)

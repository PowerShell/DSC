# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.
#requires -Version 7.5
#requires -Modules yayaml

<#
.SYNOPSIS
Compares authored DSC schema YAML, including the source locations of parsed differences.
.DESCRIPTION
Reads each side from disk, a local Git commit, or an explicitly fetched remote branch.
Does not check out files, expand publisher tokens, dereference schemas, or validate instances.
.PARAMETER ReferenceRoot
Directory relative to which Path is resolved (usually the repository's schemas\src).
.PARAMETER DifferenceRoot
Second source directory. Defaults to ReferenceRoot. A filesystem snapshot need not be a repository.
.PARAMETER ReferenceRevision
A locally resolvable commit-ish for the reference. Omit for filesystem input.
.PARAMETER DifferenceRevision
A locally resolvable commit-ish for the difference. Omit for filesystem input.
.PARAMETER ReferenceRemoteBranch
Fetch a configured remote/branch, e.g. upstream/main, into a private temporary Git store.
Exclusive with ReferenceRevision. Never falls back to a cached ref.
.PARAMETER DifferenceRemoteBranch
Fresh remote/branch for the difference side. Exclusive with DifferenceRevision.
.PARAMETER Path
Literal relative YAML paths common to both source roots, or the single old path for a move.
.PARAMETER DifferencePath
For a move, compare Path with this new relative YAML path. Both documents must exist.
.PARAMETER ReferenceId
Expected literal root $id of the old document. No other parsed keyword may change.
.PARAMETER DifferenceId
Expected literal root $id of the moved document.
.PARAMETER Pointer
RFC 6901 pointer, e.g. /properties/manifest. Report mode only; requires exactly one file.
.PARAMETER Mode
Report (default) reports differences; RequireEqual checks whole parsed documents, not bytes.
.PARAMETER AllowedAnnotationPointer
Exact schema annotation pointers allowed to change in one whole file. Exclusive with Mode and
Pointer. An allowlist permits changes; it does not assert that a particular edit occurred.
.OUTPUTS
One object with Check, Outcome, Reference, Difference and Files. Per-file results include byte
and parsed equality, changes with present/absent sides, source hunks, and enum/hover findings.
A failed comparison returns Outcome=Failed. Invalid input or an unsuccessful read throws.
.EXAMPLE
$params = @{ ReferenceRoot = 'C:\code\DSC\schemas\src'; ReferenceRevision = 'HEAD'
    Path = 'resource\manifest.yaml'; AllowedAnnotationPointer = '/properties/get/markdownDescription' }
.\Compare-DscSchemaSource.ps1 @params | ConvertTo-Yaml -Depth 99
.EXAMPLE
.\Compare-DscSchemaSource.ps1 -ReferenceRoot .\schemas\src -ReferenceRemoteBranch upstream/main `
    -Path definitions\resourceCapabilities.yaml -Pointer /items
.NOTES
Reads UTF-8, single-document schema YAML with JSON object keys. Source spans use yayaml's bundled
YamlDotNet library. Anchors are rejected rather than attributing an alias to the wrong source line.
Local comparisons are offline. Remote comparisons require Git access to the named remote.
#>
[CmdletBinding(DefaultParameterSetName = 'Compare')]
param(
    [Parameter(Mandatory)][ValidateNotNullOrEmpty()][string]$ReferenceRoot,
    [ValidateNotNullOrEmpty()][string]$DifferenceRoot = $ReferenceRoot,
    [ValidateNotNullOrEmpty()][string]$ReferenceRevision,
    [ValidateNotNullOrEmpty()][string]$DifferenceRevision,
    [ValidateNotNullOrEmpty()][string]$ReferenceRemoteBranch,
    [ValidateNotNullOrEmpty()][string]$DifferenceRemoteBranch,
    [Parameter(Mandatory)][ValidateNotNullOrEmpty()][string[]]$Path,
    [Parameter(ParameterSetName = 'Compare')][AllowEmptyString()][string]$Pointer = '',
    [Parameter(ParameterSetName = 'Compare')][ValidateSet('Report', 'RequireEqual')][string]$Mode = 'Report',
    [Parameter(Mandatory, ParameterSetName = 'Annotations')][ValidateNotNullOrEmpty()][string[]]$AllowedAnnotationPointer,
    [Parameter(Mandatory, ParameterSetName = 'Move')][ValidateNotNullOrEmpty()][string]$DifferencePath,
    [Parameter(Mandatory, ParameterSetName = 'Move')][ValidateNotNullOrEmpty()][string]$ReferenceId,
    [Parameter(Mandatory, ParameterSetName = 'Move')][ValidateNotNullOrEmpty()][string]$DifferenceId
)

$ErrorActionPreference = 'Stop'
$allow = $PSCmdlet.ParameterSetName -eq 'Annotations'
$move = $PSCmdlet.ParameterSetName -eq 'Move'
if ($PSBoundParameters.ContainsKey('Pointer') -and ($Path.Count -ne 1 -or $Mode -ne 'Report')) {
    throw '-Pointer requires exactly one -Path and Report mode.'
}
if ($allow -and $Path.Count -ne 1) { throw '-AllowedAnnotationPointer requires exactly one -Path.' }
foreach ($p in @($AllowedAnnotationPointer) + @($Pointer)) {
    if ($p -and $p -cnotmatch '^(?:/(?:[^~/]|~[01])*)+\z') { throw "Invalid JSON Pointer: '$p'." }
}
if (($ReferenceRevision -and $ReferenceRemoteBranch) -or ($DifferenceRevision -and $DifferenceRemoteBranch)) {
    throw 'Choose a local revision or a fresh remote branch, not both on the same side.'
}
foreach ($remoteBranch in $ReferenceRemoteBranch, $DifferenceRemoteBranch) {
    if ($remoteBranch -and $remoteBranch -cnotmatch '^[A-Za-z0-9][A-Za-z0-9._-]*/[^/].*\z') {
        throw "Expected a configured remote/branch: '$remoteBranch'."
    }
}
. "$PSScriptRoot\private\SourceEndpoint.ps1"
if ($move) {
    $DifferencePath = $DifferencePath.Replace('\','/')
    if ($Path.Count -ne 1 -or $DifferencePath -notmatch '\.ya?ml\z' -or !(Test-SourceRelativePath $DifferencePath)) {
        throw 'A move requires a single reference path and a literal relative YAML difference path.'
    }
    if ($Path[0].Replace('\','/') -ceq $DifferencePath -or $ReferenceId -ceq $DifferenceId) {
        throw 'A move requires distinct paths and distinct expected IDs.'
    }
}
$paths = [Collections.Generic.SortedSet[string]]::new([StringComparer]::Ordinal)
foreach ($item in $Path) {
    $item = $item.Replace('\', '/')
    if ($item -notmatch '\.ya?ml\z' -or !(Test-SourceRelativePath $item)) {
        throw "Expected a literal relative YAML path: '$item'."
    }
    if (!$paths.Add($item)) { throw "Duplicate path: '$item'." }
}

. "$PSScriptRoot\private\SchemaRole.ps1"
. "$PSScriptRoot\private\SchemaNode.ps1"
. "$PSScriptRoot\private\SourceHunk.ps1"

$temporaryStores = [Collections.Generic.List[IO.DirectoryInfo]]::new()
try {
    $reference = Resolve-SourceEndpoint $ReferenceRoot $ReferenceRevision $ReferenceRemoteBranch
    $difference = if ($ReferenceRemoteBranch -and $ReferenceRemoteBranch -ceq $DifferenceRemoteBranch -and
        $ReferenceRoot -ceq $DifferenceRoot) { $reference }
        else { Resolve-SourceEndpoint $DifferenceRoot $DifferenceRevision $DifferenceRemoteBranch }
    $files = [Collections.Generic.List[object]]::new()
    $failed = $false
    foreach ($item in $paths) {
        $left = Read-SourceFile $reference $item
        $rightPath = if ($move) { $DifferencePath } else { $item }
        $right = Read-SourceFile $difference $rightPath
        if ($move -and (!$left.Present -or !$right.Present)) {
            throw "Move requires both files: '$($left.Label)' and '$($right.Label)'."
        }
        if (!$left.Present -and !$right.Present) { throw "File absent on both sides: '$item'." }
        Initialize-SourceDocument $left
        Initialize-SourceDocument $right
        if (!$left.Nodes.ContainsKey($Pointer) -and !$right.Nodes.ContainsKey($Pointer)) {
            throw "Pointer '$Pointer' absent on both sides of '$item'."
        }
        foreach ($p in $AllowedAnnotationPointer) {
            if (!($left.Nodes[$p].IsAnnotation -or $right.Nodes[$p].IsAnnotation)) {
                throw "'$p' is not a named schema annotation in '$item'."
            }
        }
        $changes = [Collections.Generic.List[object]]::new()
        $findings = [Collections.Generic.List[object]]::new()
        Compare-SourceNode $Pointer
        $unexpected = @(
            if ($allow) {
                foreach ($change in $changes) {
                    if ($change.Change -eq 'ScalarStyle') { continue }
                    $permitted = $false
                    foreach ($p in $AllowedAnnotationPointer) {
                        if ([string]::Equals($change.Pointer, $p, [StringComparison]::Ordinal) -or
                            $change.Pointer.StartsWith("$p/", [StringComparison]::Ordinal)) {
                            $permitted = $true; break
                        }
                    }
                    if (!$permitted) { $change.Pointer }
                }
            } elseif ($move) {
                foreach ($change in $changes) {
                    if ($change.Change -ne 'ScalarStyle' -and $change.Pointer -cne '/$id') { $change.Pointer }
                }
                $oldId = $left.Nodes['/$id'].Value
                $newId = $right.Nodes['/$id'].Value
                if ($oldId -isnot [string] -or $newId -isnot [string] -or
                    ![string]::Equals($oldId,$ReferenceId,[StringComparison]::Ordinal) -or
                    ![string]::Equals($newId,$DifferenceId,[StringComparison]::Ordinal)) { '/$id' }
            }
        )
        $parsedEqual = [string]::Equals($left.Nodes[$Pointer].Identity, $right.Nodes[$Pointer].Identity, [StringComparison]::Ordinal)
        $bytesEqual = $left.Hash -ceq $right.Hash
        $result = [ordered]@{
            Path = $item.Replace('/', [IO.Path]::DirectorySeparatorChar); ScopePointer = $Pointer
            SourceBytesEqual = $bytesEqual; ParsedEqual = $parsedEqual; Changes = $changes.ToArray()
            EnumHoverFindings = $findings.ToArray()
            SourceHunks = @(if (!$bytesEqual) { Get-SourceHunk $left $right $Pointer $changes })
        }
        if ($allow -or $move) { $result.UnexpectedPointers = $unexpected }
        if ($move) {
            $result.DifferencePath = $DifferencePath.Replace('/', [IO.Path]::DirectorySeparatorChar)
            $result.ReferenceId = @{Expected=$ReferenceId; Actual=$oldId}
            $result.DifferenceId = @{Expected=$DifferenceId; Actual=$newId}
        }
        $files.Add([pscustomobject]$result)
        if ($unexpected.Count -or ($Mode -eq 'RequireEqual' -and !$parsedEqual)) { $failed = $true }
    }
    $report = [ordered]@{
        Check = if ($allow) { 'AllowedAnnotations' } elseif ($move) { 'Move' } else { $Mode }
        Outcome = if ($failed) { 'Failed' } elseif ($allow -or $move -or $Mode -eq 'RequireEqual') { 'Passed' } else { 'Reported' }
        Reference = $reference.Info; Difference = $difference.Info; Files = $files.ToArray()
    }
    if ($allow) { $report.AllowedAnnotationPointers = $AllowedAnnotationPointer }
    [pscustomobject]$report
} finally {
    # Git object files can be read-only on Windows. Only remove stores created by this invocation.
    foreach ($store in $temporaryStores) { Remove-Item -LiteralPath $store.FullName -Recurse -Force -ErrorAction Stop }
}

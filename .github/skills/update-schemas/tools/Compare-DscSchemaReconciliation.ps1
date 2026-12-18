# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.
#requires -Version 7.5
#requires -Modules yayaml

<#
.SYNOPSIS
Classifies replay and reviewed schema changes against their common authored baseline.
.DESCRIPTION
Reads the union of YAML paths at three local endpoints. Compares shared mappings by JSON Pointer;
arrays, additions, deletions and replacements of a node's kind are compared as units. A missing
node is distinct from an explicit null. No merge base is inferred and no changes are applied.
.PARAMETER BaselineRoot
Source directory for the common authored baseline, not necessarily the Git merge base.
.PARAMETER ReplayRoot
Source directory for the completed historical replay.
.PARAMETER ReviewedRoot
Source directory for the reviewed post-release work. Without a revision, reads working files.
.PARAMETER BaselineRevision
Optional local commit-ish for BaselineRoot. Without it, reads the directory from disk.
.PARAMETER ReplayRevision
Optional local commit-ish for ReplayRoot. Without it, reads the directory from disk.
.PARAMETER ReviewedRevision
Optional local commit-ish for ReviewedRoot. Without it, reads the directory from disk.
.OUTPUTS
One report with named endpoints, Summary and Files. Changes have a Pointer, Verdict and three
source locations and values. Verdicts are ReplayOnly, ReviewedOnly, SameChange and NeedsReview.
TextOnlyPairs names pairs with different file bytes but identical parsed YAML. Unchanged files
are counted, not listed. Outcome is Reported, not a validation verdict. Unreadable inputs throw.
.EXAMPLE
.\Compare-DscSchemaReconciliation.ps1 -BaselineRoot 'C:\review\original\src' -ReplayRoot 'C:\review\replay\schemas\src' -ReplayRevision HEAD -ReviewedRoot 'C:\review\current\schemas\src'
.NOTES
Read-only and offline. Does not resolve schema references or infer behavior from array ordering.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateNotNullOrEmpty()][string]$BaselineRoot,
    [Parameter(Mandatory)][ValidateNotNullOrEmpty()][string]$ReplayRoot,
    [Parameter(Mandatory)][ValidateNotNullOrEmpty()][string]$ReviewedRoot,
    [ValidateNotNullOrEmpty()][string]$BaselineRevision,
    [ValidateNotNullOrEmpty()][string]$ReplayRevision,
    [ValidateNotNullOrEmpty()][string]$ReviewedRevision
)

$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\private\SourceEndpoint.ps1"
. "$PSScriptRoot\private\SchemaRole.ps1"
. "$PSScriptRoot\private\SchemaNode.ps1"

function Compare-ReconciliationNode ($Baseline, $Replay, $Reviewed, [string]$Pointer) {
    $b = $Baseline.Nodes[$Pointer]
    $r = $Replay.Nodes[$Pointer]
    $w = $Reviewed.Nodes[$Pointer]
    $replayUnchanged = [string]::Equals($b.Identity, $r.Identity, [StringComparison]::Ordinal)
    $reviewedUnchanged = [string]::Equals($b.Identity, $w.Identity, [StringComparison]::Ordinal)
    if ($replayUnchanged -and $reviewedUnchanged) { return }

    if ($b.Kind -ceq 'Mapping' -and $r.Kind -ceq 'Mapping' -and $w.Kind -ceq 'Mapping') {
        $children = [Collections.Generic.SortedSet[string]]::new([StringComparer]::Ordinal)
        foreach ($node in $b, $r, $w) { $children.UnionWith($node.Children) }
        foreach ($child in $children) { Compare-ReconciliationNode $Baseline $Replay $Reviewed $child }
        return
    }

    $verdict = if ($replayUnchanged) { 'ReviewedOnly' }
        elseif ($reviewedUnchanged) { 'ReplayOnly' }
        elseif ([string]::Equals($r.Identity, $w.Identity, [StringComparison]::Ordinal)) { 'SameChange' }
        else { 'NeedsReview' }
    [pscustomobject]@{
        Pointer = $Pointer; Verdict = $verdict
        Baseline = Get-NodeSide $b; Replay = Get-NodeSide $r; Reviewed = Get-NodeSide $w
    }
}

function Test-TextOnlyPair ($Left, $Right) {
    $Left.Present -and $Right.Present -and $Left.Hash -cne $Right.Hash -and
        [string]::Equals($Left.Nodes[''].Identity, $Right.Nodes[''].Identity, [StringComparison]::Ordinal)
}

$endpoints = @(
    Resolve-SourceEndpoint $BaselineRoot $BaselineRevision
    Resolve-SourceEndpoint $ReplayRoot $ReplayRevision
    Resolve-SourceEndpoint $ReviewedRoot $ReviewedRevision
)
$paths = [Collections.Generic.SortedSet[string]]::new([StringComparer]::Ordinal)
$inventories = @(foreach ($endpoint in $endpoints) {
    $inventory = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($path in (Get-SourceTreePath $endpoint '\.ya?ml\z')) { $null = $inventory.Add($path) }
    $paths.UnionWith($inventory)
    ,$inventory
})
if (!$paths.Count) { throw 'No YAML schema files found in the selected source trees.' }

$summary = [ordered]@{
    FilesCompared = $paths.Count; FilesReported = 0; TextOnlyFiles = 0
    ReplayOnly = 0; ReviewedOnly = 0; SameChange = 0; NeedsReview = 0
}
$files = @(foreach ($path in $paths) {
    $docs = @(for ($i = 0; $i -lt $endpoints.Count; $i++) {
        if ($inventories[$i].Contains($path)) {
            $doc = Read-SourceFile $endpoints[$i] $path
            if (!$doc.Present) { throw "Inventoried source disappeared: '$($doc.Label)'." }
        } else { $doc = @{ Present = $false } }
        Initialize-SourceDocument $doc
        $doc
    })
    $b, $r, $w = $docs
    $changes = @(Compare-ReconciliationNode $b $r $w '')
    $textOnly = @(
        if (Test-TextOnlyPair $b $r) { 'Baseline/Replay' }
        if (Test-TextOnlyPair $b $w) { 'Baseline/Reviewed' }
        if (Test-TextOnlyPair $r $w) { 'Replay/Reviewed' }
    )
    if ($changes.Count -or $textOnly.Count) {
        $summary.FilesReported++
        if (!$changes.Count) { $summary.TextOnlyFiles++ }
        foreach ($change in $changes) { $summary[$change.Verdict]++ }
        [pscustomobject]@{
            Path = $path.Replace('/', [IO.Path]::DirectorySeparatorChar)
            Changes = $changes; TextOnlyPairs = $textOnly
        }
    }
})
[pscustomobject]@{
    Outcome = 'Reported'
    Baseline = $endpoints[0].Info; Replay = $endpoints[1].Info; Reviewed = $endpoints[2].Info
    Summary = [pscustomobject]$summary
    Files = $files
}

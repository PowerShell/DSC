# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.
#requires -Version 7.5

<#
.SYNOPSIS
Checks that a source-only staged commit contains exactly the tested schema sources.
.DESCRIPTION
Reads the entire staged diff from the expected parent. Only regular YAML additions and
modifications under schemas/src are permitted. Checks the complete resulting source inventory
and blob contents against a separate filesystem snapshot, not against unstaged working files.
.PARAMETER RepositoryRoot
Root of the checkout whose Git index will be committed.
.PARAMETER ExpectedParent
Full SHA-1 or SHA-256 commit ID that must still be HEAD. A branch name is not a pin.
.PARAMETER TestedSourceRoot
Complete separate source snapshot, for example a tested preview's inputs\src directory.
.OUTPUTS
Outcome (Passed or Failed), parent IDs, repository and snapshot paths, summary and findings.
Invalid inputs, an unreadable snapshot or Git errors throw; they are not passing comparisons.
.EXAMPLE
.\Test-DscSchemaStagedSource.ps1 -RepositoryRoot $pr -ExpectedParent $parent -TestedSourceRoot $testedSrc
.NOTES
Read-only and offline. Does not stage files, create Git objects, execute clean filters, or run
schema tests. Accepts ordinary text CRLF-to-LF normalization, not other content transformations.
A pass is about the staged commit, not whether the worktree is clean or the snapshot was tested.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateNotNullOrEmpty()][string]$RepositoryRoot,
    [Parameter(Mandatory)][ValidatePattern('^(?:[0-9a-fA-F]{40}|[0-9a-fA-F]{64})\z')][string]$ExpectedParent,
    [Parameter(Mandatory)][ValidateNotNullOrEmpty()][string]$TestedSourceRoot
)
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\private\SourceEndpoint.ps1"

function Test-NormalizedSource ([byte[]]$Tested, [byte[]]$Staged, [string]$Path) {
    $utf8 = [Text.UTF8Encoding]::new($false,$true)
    $text = $utf8.GetString($Tested)
    if (!$text.Contains("`r`n") -or $text -match '[\x00-\x08\x0e-\x1f\x7f]|\r(?!\n)') { return $false }
    if (![Linq.Enumerable]::SequenceEqual[byte]($utf8.GetBytes($text.Replace("`r`n","`n")),$Staged)) { return $false }

    $fields = (Get-GitText $repo.Directory @('check-attr','--cached','-z','text','eol','crlf',
        'working-tree-encoding','filter','ident','--',$Path)).Split([char]0)
    $attr = @{}
    for ($i=0; $i -lt $fields.Length-1; $i+=3) { $attr[$fields[$i+1]]=$fields[$i+2] }
    if ($attr.filter -notin 'unset','unspecified' -or $attr.ident -notin 'unset','unspecified' -or
        $attr.'working-tree-encoding' -notin 'unset','unspecified') { return $false }
    $textAttr = $attr.text
    if ($textAttr -ceq 'unspecified') { $textAttr=$attr.crlf }
    if ($textAttr -ceq 'unset') { return $false }
    return ($textAttr -cin 'set','auto','input' -or $attr.eol -cin 'lf','crlf' -or $autoCrlf -in 'true','input','yes','on','1')
}

$repo = Resolve-SourceEndpoint (Get-PhysicalSourceDirectory $RepositoryRoot) 'HEAD'
if ($repo.Prefix -or (Get-GitText $repo.Directory @('rev-parse','--is-inside-work-tree')) -cne 'true') {
    throw 'Expected the root of a Git worktree.'
}
$snapshot = Resolve-SourceEndpoint (Get-PhysicalSourceDirectory $TestedSourceRoot)
foreach ($relative in [IO.Path]::GetRelativePath($repo.Directory,$snapshot.Directory),
                      [IO.Path]::GetRelativePath($snapshot.Directory,$repo.Directory)) {
    if (![IO.Path]::IsPathRooted($relative) -and $relative -ne '..' -and
        !$relative.StartsWith('..'+[IO.Path]::DirectorySeparatorChar)) {
        throw 'Use a separate tested source snapshot outside the target checkout.'
    }
}
$commit = $repo.Info.Commit
$findings = [Collections.Generic.List[object]]::new()
function Add-SourceFinding ([string]$Check, [string]$Path, [string]$Detail) {
    $findings.Add([pscustomobject]@{Check=$Check;Path=$Path;Detail=$Detail})
}
$summary = [ordered]@{TestedSources=0; IndexedSources=0; Staged=0; Additions=0; Modifications=0; Normalized=0}
if ($commit -ine $ExpectedParent) {
    Add-SourceFinding 'ParentMismatch' 'HEAD' "Expected $ExpectedParent, found $commit. Index not checked."
} else {
    $mergeHead = Get-GitText $repo.Directory @('rev-parse','--path-format=absolute','--git-path','MERGE_HEAD')
    if (Test-Path -LiteralPath $mergeHead) {
        Add-SourceFinding 'PendingMerge' 'MERGE_HEAD' 'A merge is in progress; this check expects a single-parent source commit.'
    }
    $changes = @(Get-StagedGitChange $repo.Directory $commit)
    $summary.Staged = $changes.Count
    if (!$changes.Count) { Add-SourceFinding 'EmptyStage' '' 'No staged source changes.' }
    # Reconstruct the committable tree from immutable blobs. An intent-to-add entry alone
    # is not in this diff and must not be mistaken for an addition to the commit.
    $index = [Collections.Generic.Dictionary[string,string]]::new([StringComparer]::Ordinal)
    $base = Get-GitText $repo.Directory @('ls-tree','-r','--full-tree','-z',$commit,'--','schemas/src')
    foreach ($entry in $base.Split([char]0,[StringSplitOptions]::RemoveEmptyEntries)) {
        $header,$path = $entry -split "`t",2
        if ($header -cnotmatch '^100(?:644|755) blob ([0-9a-f]+)\z') {
            Add-SourceFinding 'NotRegularFile' $path 'Source tree contains a non-regular entry.'
        } else { $index.Add($path,$Matches[1]) }
    }
    foreach ($change in $changes) {
        $path=$change.Path
        if (!$path.StartsWith('schemas/src/',[StringComparison]::Ordinal) -or $path -notmatch '\.ya?ml\z') {
            Add-SourceFinding 'UnexpectedStagedPath' $path "Staged as '$($change.Status)' outside the allowed YAML sources."
        } elseif ($change.Status -cnotin 'A','M') {
            Add-SourceFinding 'UnsupportedChange' $path "Staged as '$($change.Status)'; expected addition or modification."
            if ($change.Status -ceq 'D') { $null=$index.Remove($path) }
        } elseif ($change.Mode -notin '100644','100755' -or
                 ($change.Status -ceq 'M' -and $change.OldMode -cne $change.Mode)) {
            Add-SourceFinding 'UnexpectedMode' $path "Unsupported Git mode transition $($change.OldMode) -> $($change.Mode)."
        } else {
            $index[$path]=$change.Blob
            if ($change.Status -ceq 'A') { $summary.Additions++ } else { $summary.Modifications++ }
        }
    }
    $summary.IndexedSources = $index.Count
    $autoCrlf = Get-GitText $repo.Directory @('config','--default','false','--get','core.autocrlf')
    foreach ($relative in (Get-SourceTreePath $snapshot)) {
        if ($relative -notmatch '\.ya?ml\z') { throw "Unexpected non-YAML file in tested source snapshot: '$relative'." }
        $summary.TestedSources++
        $path='schemas/src/'+$relative
        if (!$index.ContainsKey($path)) {
            Add-SourceFinding 'MissingIndexedPath' $path 'Tested source missing from the staged tree.'
            continue
        }
        $staged=Invoke-SourceGit $repo.Directory @('cat-file','blob',$index[$path])
        $tested=[IO.File]::ReadAllBytes((Join-Path $snapshot.Directory $relative))
        if (![Linq.Enumerable]::SequenceEqual[byte]($tested,$staged)) {
            if (Test-NormalizedSource $tested $staged $path) { $summary.Normalized++ }
            else { Add-SourceFinding 'ContentMismatch' $path 'Indexed contents differ from the tested source.' }
        }
        $null=$index.Remove($path)
    }
    if (!$summary.TestedSources) { throw 'No YAML sources in the tested snapshot.' }
    foreach ($path in $index.Keys) { Add-SourceFinding 'UntestedIndexedPath' $path 'Indexed path missing from the tested snapshot.' }
    $after = @(Get-StagedGitChange $repo.Directory $commit)
    if ($changes.Count -ne $after.Count -or ($changes.Count -and
        @(Compare-Object $changes $after -Property Path,Status,OldMode,Mode,Blob -CaseSensitive).Count)) {
        Add-SourceFinding 'IndexChanged' '' 'The staged diff changed during verification. Rerun the check.'
    }
    if ((Get-GitText $repo.Directory @('rev-parse','--verify','HEAD')) -cne $commit) {
        Add-SourceFinding 'ParentMismatch' 'HEAD' 'HEAD moved during verification. Rerun the check.'
    }
}

[pscustomobject]@{
    Outcome=if ($findings.Count) {'Failed'} else {'Passed'}
    RepositoryRoot=$repo.Directory; ExpectedParent=$ExpectedParent; Commit=$commit
    TestedSourceRoot=$snapshot.Directory; Summary=[pscustomobject]$summary; Findings=$findings.ToArray()
}

# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.
#requires -Version 7.5
#requires -Modules yayaml

<#
.SYNOPSIS
Checks that the entire staged change is one complete, new DSC schema publication folder.
.DESCRIPTION
Reads the publication inventory at HEAD and compares its exact paths with all staged changes.
Each expected path must be a regular-file addition. The folder must not already exist at HEAD.
.PARAMETER RepositoryRoot
Root of the DSC checkout whose Git index should be checked.
.PARAMETER Version
Exact committed release pin or its new minor or major alias. Not for updating existing aliases.
.OUTPUTS
One object with Outcome, Commit, Version, Summary and Findings. Mismatches return Failed;
invalid inputs, an unusable inventory and unsuccessful Git operations throw.
.EXAMPLE
.\Test-DscSchemaStagedPublication.ps1 -RepositoryRoot 'C:\code\DSC' -Version 'v3.3.0'
.NOTES
Read-only and offline. Checks paths and Git statuses, not JSON contents, working-tree changes
or byte identity with the approved preview. Does not stage or commit.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateNotNullOrEmpty()][string]$RepositoryRoot,
    [Parameter(Mandatory)][ValidatePattern('^v[0-9]+(?:\.[0-9]+){0,2}\z')][string]$Version
)

$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\private\SourceEndpoint.ps1"
$repo = Resolve-SourceEndpoint $RepositoryRoot 'HEAD'
if ($repo.Prefix) { throw "Expected the repository root, not '$($repo.Prefix)'." }
$commit = $repo.Info.Commit
$inventory = & "$PSScriptRoot\Test-DscSchemaInventory.ps1" -SchemaRoot (Join-Path $repo.Directory 'schemas') -Revision $commit
if ($inventory.Outcome -cne 'Passed') {
    throw "Invalid committed schema inventory: $($inventory.Findings | ConvertTo-Json -Compress -AsArray)"
}
if ($inventory.Version -cnotmatch '^(v[0-9]+)(\.[0-9]+)\.[0-9]+\z') {
    throw "Expected a committed exact release pin, got '$($inventory.Version)'."
}
if ($Version -cnotin @($inventory.Version, ($Matches[1] + $Matches[2]), $Matches[1])) {
    throw "'$Version' is not the committed release '$($inventory.Version)' or one of its aliases."
}

$folder = "schemas/$Version"
$findings = [Collections.Generic.List[object]]::new()
function Add-StagingFinding ([string]$Check, [string]$Path, [string]$Detail) {
    $findings.Add([pscustomobject]@{Check=$Check; Path=$Path; Detail=$Detail})
}
if (Get-GitText $repo.Directory @('ls-tree','--full-tree','-z',$commit,'--',$folder)) {
    Add-StagingFinding 'ExistingTarget' $folder 'This additions-only check requires a new publication folder.'
}
$missing = [Collections.Generic.SortedSet[string]]::new([StringComparer]::Ordinal)
foreach ($path in $inventory.ExpectedPaths) { $null = $missing.Add("$folder/$path") }

$changes = @(Get-StagedGitChange $repo.Directory $commit)
$added = 0
foreach ($change in $changes) {
    $status = $change.Status
    $mode = $change.Mode
    $path = $change.Path
    if ($status -ceq 'A') { $added++ }
    if (!$missing.Remove($path)) {
        Add-StagingFinding 'UnexpectedStagedPath' $path "Staged as '$status'; not in the expected publication."
    } elseif ($status -cne 'A') {
        Add-StagingFinding 'NotAddition' $path "Expected an addition, got '$status'."
    } elseif ($mode -notin '100644','100755') {
        Add-StagingFinding 'NotRegularFile' $path "Expected a regular file, got Git mode '$mode'."
    }
}
foreach ($path in $missing) { Add-StagingFinding 'MissingStagedPath' $path 'Expected path not in the staged diff.' }

[pscustomobject]@{
    Outcome = if ($findings.Count) { 'Failed' } else { 'Passed' }
    Commit = $commit
    Version = $Version
    Summary = [pscustomobject]@{Expected=$inventory.ExpectedPaths.Count; Staged=$changes.Count; Additions=$added}
    Findings = $findings.ToArray()
}

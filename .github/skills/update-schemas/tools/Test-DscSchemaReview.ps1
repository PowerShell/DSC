# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.
#requires -Version 7.5
#requires -Modules yayaml

<#
.SYNOPSIS
Runs the behavioral and source comparisons in a local DSC schema review plan.
.DESCRIPTION
Reads YAML or JSON data, not PowerShell expressions. Schema set roots are relative to the selected
repository. Each comparison checks one authored file against a local revision, requiring parsed
equality unless that comparison specifies allowed annotations or a move with two expected IDs.
.PARAMETER RepositoryRoot
DSC checkout containing the candidate schemas\src and the plan's named schema set roots.
.PARAMETER PlanFile
Review plan containing caseFile (relative to the plan), schemaSets, expectedEvaluations and
comparisons. See cases\resource-path-quotes-review.yaml for the plan format.
.OUTPUTS
One object with Outcome, Summary, Behavior (the full case report), and Comparisons (the full
source reports). Any mismatch fails the review, including an unexpected number of evaluations.
Unreadable or invalid inputs and evaluator errors throw; they are not validation verdicts.
.EXAMPLE
$reviewParams = @{
    RepositoryRoot = (Get-Location).Path
    PlanFile = '.\.github\skills\update-schemas\tools\cases\resource-path-quotes-review.yaml'
}
& '.\.github\skills\update-schemas\tools\Test-DscSchemaReview.ps1' @reviewParams
.NOTES
Read-only and offline. Does not publish files or change the checkout.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateNotNullOrEmpty()][string]$RepositoryRoot,
    [Parameter(Mandatory)][ValidateNotNullOrEmpty()][string]$PlanFile
)

$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\private\SourceEndpoint.ps1"
. "$PSScriptRoot\private\CaseData.ps1"

function Get-ReviewString {
    param([System.Text.Json.JsonElement]$Object, [string]$Key)
    $value = $Object.GetProperty($Key).GetString()
    if ([string]::IsNullOrWhiteSpace($value)) { throw "Expected a nonempty string for '$Key'." }
    $value
}

function Resolve-ReviewChild {
    param([string]$Directory, [string]$RelativePath)
    if (!(Test-SourceRelativePath $RelativePath)) { throw "Expected a literal relative path: '$RelativePath'." }
    $path = $Directory
    foreach ($segment in $RelativePath.Replace('\','/').Split('/')) {
        $path = Join-Path $path $segment
        if ([IO.File]::GetAttributes($path) -band [IO.FileAttributes]::ReparsePoint) {
            throw "Link below the selected root: '$path'."
        }
    }
    $path
}

$file = Get-Item -LiteralPath $PlanFile
if ($file -isnot [IO.FileInfo] -or $file.Extension -notin '.yaml','.yml','.json') {
    throw "Expected a YAML or JSON review plan: '$PlanFile'."
}
$repo = Get-Item -LiteralPath $RepositoryRoot
if ($repo -isnot [IO.DirectoryInfo]) { throw "Not a filesystem directory: '$RepositoryRoot'." }
$sourceRoot = Resolve-ReviewChild $repo.FullName 'schemas/src'
$plan = Read-CaseElement ([IO.File]::ReadAllText($file.FullName)) $file.FullName
Assert-CaseObject $plan 'review plan' @('caseFile','schemaSets','expectedEvaluations','comparisons')
$caseFile = Resolve-ReviewChild $file.DirectoryName (Get-ReviewString $plan 'caseFile')
$expected = $plan.GetProperty('expectedEvaluations').GetInt32()
if ($expected -lt 1) { throw 'expectedEvaluations must be positive.' }

$sets = @(foreach ($set in (Get-CaseArray $plan 'schemaSets')) {
    Assert-CaseObject $set 'schema set' @('name','root','form') @('revision')
    $entry = @{
        Name = Get-ReviewString $set 'name'
        Root = Resolve-ReviewChild $repo.FullName (Get-ReviewString $set 'root')
        Form = Get-ReviewString $set 'form'
    }
    $field = [System.Text.Json.JsonElement]::new()
    if ($set.TryGetProperty('revision',[ref]$field)) { $entry.Revision = Get-ReviewString $set 'revision' }
    $entry
})
$comparisons = @(foreach ($check in (Get-CaseArray $plan 'comparisons')) {
    Assert-CaseObject $check 'comparison' @('referenceRevision','path') @('allowedAnnotationPointers','move')
    $parameters = @{
        ReferenceRoot = $sourceRoot
        ReferenceRevision = Get-ReviewString $check 'referenceRevision'
        Path = Get-ReviewString $check 'path'
    }
    $field = [System.Text.Json.JsonElement]::new()
    $move = [System.Text.Json.JsonElement]::new()
    $hasMove = $check.TryGetProperty('move',[ref]$move)
    if ($check.TryGetProperty('allowedAnnotationPointers',[ref]$field)) {
        if ($hasMove) { throw 'A move cannot also allow annotation changes.' }
        $parameters.AllowedAnnotationPointer = @(foreach ($p in (Get-CaseArray $check 'allowedAnnotationPointers')) {
            $p.GetString()
        })
    } elseif ($hasMove) {
        Assert-CaseObject $move 'move' @('differencePath','referenceId','differenceId')
        foreach ($key in 'differencePath','referenceId','differenceId') {
            $parameters[$key] = Get-ReviewString $move $key
        }
    } else {
        $parameters.Mode = 'RequireEqual'
    }
    & "$PSScriptRoot\Compare-DscSchemaSource.ps1" @parameters
})
$behavior = & "$PSScriptRoot\Test-DscSchemaCase.ps1" -CaseFile $caseFile -SchemaSet $sets
$failed = @($comparisons | Where-Object Outcome -CNE 'Passed')
$failures = @(
    if ($behavior.Summary.Evaluations -ne $expected) {
        "Expected $expected evaluations; ran $($behavior.Summary.Evaluations)."
    }
    foreach ($comparison in $failed) {
        foreach ($item in $comparison.Files) {
            $pointers = if ($comparison.Check -ceq 'RequireEqual') {
                ($item.Changes | Where-Object Change -CNE 'ScalarStyle').Pointer
            } else { $item.UnexpectedPointers }
            "$($comparison.Check): $($item.Path) at '$($pointers -join "', '")'."
        }
    }
    foreach ($case in $behavior.Cases) {
        foreach ($evaluation in $case.Evaluations) {
            if ($evaluation.Outcome -ceq 'Mismatched') {
                "Case '$($case.Id)' did not match expectations for $($evaluation.Set): $($evaluation.Schema)."
            }
        }
    }
)
[pscustomobject]@{
    Outcome = if ($failures.Count -or $behavior.Outcome -cne 'Passed') {
        'Failed'
    } else { 'Passed' }
    Summary = [pscustomobject]@{
        Cases=$behavior.Summary.Cases; Evaluations=$behavior.Summary.Evaluations; ExpectedEvaluations=$expected
        Matched=$behavior.Summary.Matched; Comparisons=$comparisons.Count; FailedComparisons=$failed.Count
    }
    Failures = $failures
    PlanFile = $file.FullName
    Behavior = $behavior
    Comparisons = $comparisons
}

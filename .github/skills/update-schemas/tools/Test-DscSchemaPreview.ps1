# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.
#requires -Version 7.5
#requires -Modules yayaml

<#
.SYNOPSIS
Validates a fresh DSC schema preview offline in a separate PowerShell worker.
.DESCRIPTION
Checks the frozen configuration, inventory, published IDs, placeholders, meta-schemas, reference
targets, examples, and ECMAScript patterns (Node). Bundles are evaluated without canonical
siblings. Optional inputs add reproducibility, reviewed behavior and release compatibility checks.
.PARAMETER PreviewDirectory
Directory returned by New-DscSchemaPreview, containing inputs and out.
.PARAMETER ExpectedVersion
Expected pin and name of the version folder under out.
.PARAMETER ComparisonDirectory
An independently generated version folder with which to compare all paths and file bytes.
.PARAMETER CasePlan
YAML/JSON plan with caseFiles relative to the plan, expectationSet (source case expectations),
and expectedEvaluations. Every selected root must have both configured bundle forms.
.PARAMETER FixtureDirectory
Fresh archive directory and receipt from Save-DscSchemaFixture. Requires BaselineDirectory.
.PARAMETER BaselineDirectory
Previous release version folder, used to evaluate the same target-tag and package manifests.
.OUTPUTS
One report with Outcome, counts and findings. An unrequested optional check is null, not a pass.
Unavailable tools, malformed inputs and evaluator errors throw. No network, writes or publication.
.EXAMPLE
.\Test-DscSchemaPreview.ps1 -PreviewDirectory 'C:\temp\preview' -ExpectedVersion 'v3.3.0'
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$PreviewDirectory,
    [Parameter(Mandatory)][ValidatePattern('^v(?:Next|[0-9]+(?:\.[0-9]+){0,2})\z')][string]$ExpectedVersion,
    [ValidateNotNullOrEmpty()][string]$ComparisonDirectory,
    [ValidateNotNullOrEmpty()][string]$CasePlan,
    [ValidateNotNullOrEmpty()][string]$FixtureDirectory,
    [ValidateNotNullOrEmpty()][string]$BaselineDirectory
)
$ErrorActionPreference = 'Stop'
if ([bool]$FixtureDirectory -ne [bool]$BaselineDirectory) { throw 'Supply FixtureDirectory and BaselineDirectory together.' }
$request = @{Version=$ExpectedVersion}
foreach ($p in 'PreviewDirectory','ComparisonDirectory','FixtureDirectory','BaselineDirectory','CasePlan') {
    if ($PSBoundParameters.ContainsKey($p)) { $request[$p] = (Get-Item -LiteralPath $PSBoundParameters[$p]).FullName }
}
& "$PSScriptRoot\private\Invoke-SchemaWorker.ps1" -Worker 'Invoke-PreviewValidation.ps1' -Request (ConvertTo-Json $request -Compress)

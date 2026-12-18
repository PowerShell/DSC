# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.
#requires -Version 7.5
#requires -Modules yayaml

<#
.SYNOPSIS
Builds fresh test bundles and exercises the retained authoring cases in JSON and YAML.
.DESCRIPTION
Runs the checkout's schema publisher on copied sources and a test-only vNext configuration.
Uses the shipped case files and native editor test host. Does not install extensions, update
the release pin, write published schemas, or reuse a previous suite's output.
.PARAMETER RepositoryRoot
Trusted DSC checkout containing the schema sources and publisher for the snippets under test.
.PARAMETER CodeExecutable
Trusted installed VS Code application executable, not the code CLI wrapper.
.PARAMETER YamlExtensionDirectory
Directory of a trusted installed Red Hat YAML extension. Without it YAML is not tested.
.PARAMETER SessionDirectory
Existing parent outside the checkout for the preview and review workspace. Defaults to temp.
.OUTPUTS
One report with Outcome, Summary, PreviewDirectory, and Cases. Passed requires every expected
insertion in each language. A missing provider gives Incomplete, an observed mismatch Failed.
Missing prerequisites, case data, or incomplete reports throw. The preview and sample pairs
remain available in Directory for inspection.
.EXAMPLE
.\Test-DscSchemaSnippetSuite.ps1 -RepositoryRoot $checkout -CodeExecutable $code -YamlExtensionDirectory $yamlExtension
#>
[CmdletBinding(SupportsShouldProcess)]
param(
    [Parameter(Mandatory)][string]$RepositoryRoot,
    [Parameter(Mandatory)][string]$CodeExecutable,
    [string]$YamlExtensionDirectory,
    [string]$SessionDirectory = [IO.Path]::GetTempPath()
)
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\private\SourceEndpoint.ps1"
. "$PSScriptRoot\private\CaseData.ps1"
$repo = Get-PhysicalSourceDirectory $RepositoryRoot
$session = Get-PhysicalSourceDirectory $SessionDirectory
$relative = [IO.Path]::GetRelativePath($repo,$session)
if (![IO.Path]::IsPathRooted($relative) -and $relative -ne '..' -and
    !$relative.StartsWith('..'+[IO.Path]::DirectorySeparatorChar)) { throw 'Create the suite outside the checkout.' }
$root = Get-PhysicalSourceDirectory (Join-Path $repo 'schemas')
$publisher = Get-Item -LiteralPath (Join-Path $root 'build.ps1')
if ($publisher -isnot [IO.FileInfo] -or $publisher.Attributes -band [IO.FileAttributes]::ReparsePoint) {
    throw 'Expected a regular schema publisher script in the trusted checkout.'
}
$caseDirectory = Join-Path $PSScriptRoot 'cases'
$suite = [ordered]@{
    'snippet-dependency.yaml'=2; 'snippet-policy.yaml'=1; 'snippet-preference.yaml'=5
    'snippet-exit-codes.yaml'=2; 'snippet-export-filter.yaml'=2
    'snippet-bounded-integer.yaml'=2; 'snippet-expose-child.yaml'=2
}
$ids = [Collections.Generic.List[string]]::new()
$expected = 0
$caseFiles = @(foreach ($entry in $suite.GetEnumerator()) {
    $path = Join-Path $caseDirectory $entry.Key
    $spec = Read-CaseElement ([IO.File]::ReadAllText($path)) $path
    if ($spec.GetProperty('runs').GetArrayLength() -ne $entry.Value) { throw "Unexpected run count in '$($entry.Key)'." }
    $ids.Add($spec.GetProperty('id').GetString())
    $expected += $entry.Value
    $path
})
$directory = Join-Path $session "dsc-snippet-suite-$([guid]::NewGuid())"
if (!$PSCmdlet.ShouldProcess($directory,'Build test-only bundles and start the automated VS Code hosts')) { return }
$null = New-Item -ItemType Directory -Path $directory
$inputs = [IO.Directory]::CreateDirectory((Join-Path $directory 'test-inputs')).FullName
try {
    $null = $publisher.CopyTo((Join-Path $inputs 'build.ps1'))
    [IO.File]::Copy((Join-Path $caseDirectory 'schemas.config.snippet-test.yaml'),(Join-Path $inputs 'schemas.config.yaml'))
    Copy-SchemaSourceTree (Join-Path $root 'src') (Join-Path $inputs 'src')
    $preview = & "$PSScriptRoot\New-DscSchemaPreview.ps1" -SchemaRoot $inputs -ExpectedVersion 'vNext' -SessionDirectory $directory
} finally { Remove-Item -LiteralPath $inputs -Recurse -Force -ErrorAction Stop }

$reports = @(& "$PSScriptRoot\Test-DscSchemaSnippet.ps1" -VersionDirectory $preview.VersionDirectory `
    -CaseFile $caseFiles -CodeExecutable $CodeExecutable -YamlExtensionDirectory $YamlExtensionDirectory -SessionDirectory $directory)
if ($reports.Count -ne $suite.Count) { throw 'Missing snippet case report.' }
$totals = @{json=0; yaml=0}
for ($i=0; $i -lt $reports.Count; $i++) {
    $report = $reports[$i]
    if ($report.CaseId -cne $ids[$i] -or ($report.Languages.Language -join ',') -cne 'json,yaml') {
        throw "Unexpected case or provider report for '$($ids[$i])'."
    }
    foreach ($row in $report.Languages) {
        if ($row.Outcome -ceq 'Passed') {
            if ($row.Insertions -ne $suite[[IO.Path]::GetFileName($caseFiles[$i])]) { throw "Shortened successful run for '$($ids[$i])'." }
            $totals[$row.Language] += $row.Insertions
        }
    }
}
$outcome = if ('Failed' -cin $reports.Outcome) { 'Failed' }
    elseif ('Incomplete' -cin $reports.Outcome) { 'Incomplete' }
    elseif ($totals.json -eq $expected -and $totals.yaml -eq $expected) { 'Passed' }
    else { throw 'Incomplete successful snippet suite.' }
[pscustomobject]@{
    Outcome=$outcome; Directory=$directory; PreviewDirectory=$preview.PreviewDirectory
    Summary=[pscustomobject]@{Cases=$reports.Count;ExpectedPerLanguage=$expected;JsonPassed=$totals.json;YamlPassed=$totals.yaml}
    Cases=$reports
}

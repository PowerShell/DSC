# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.
#requires -Version 7.5
#requires -Modules yayaml

<#
.SYNOPSIS
Exercises paired snippet cases with an isolated, installed VS Code extension test host.
.DESCRIPTION
Creates a fresh review workspace, requests actual JSON and YAML completions and applies their
snippet edits with the editor engine. Checks tab selections, completed data and bundle validity.
Starts a temporary VS Code window. Does not install extensions or modify the user's VS Code profile.
.PARAMETER VersionDirectory
Version folder containing the full enhanced root bundle.
.PARAMETER CaseFile
One or more data-only cases. The providers see the same shared workspace prepared for human review.
.PARAMETER CodeExecutable
Trusted VS Code application executable, not the code CLI wrapper.
.PARAMETER YamlExtensionDirectory
Trusted installed Red Hat YAML extension directory. Without it, YAML is reported as NotTested.
.PARAMETER SessionDirectory
Existing parent for the disposable workspace; defaults to the system temporary directory.
.OUTPUTS
One report per case with separate JSON and YAML outcomes, versions, diagnostics and cursor paths.
Both languages must pass. Failure to start the host or return a report throws.
.EXAMPLE
.\Test-DscSchemaSnippet.ps1 -VersionDirectory 'C:\temp\preview\out\vNext' -CaseFile '.\cases\snippet-preference.yaml' -CodeExecutable 'C:\Program Files\Microsoft VS Code\Code.exe' -YamlExtensionDirectory 'C:\extensions\redhat.vscode-yaml-2.0.0'
#>
[CmdletBinding(SupportsShouldProcess)]
param(
    [Parameter(Mandatory)][string]$VersionDirectory,
    [Parameter(Mandatory)][ValidateNotNullOrEmpty()][string[]]$CaseFile,
    [Parameter(Mandatory)][string]$CodeExecutable,
    [string]$YamlExtensionDirectory,
    [string]$SessionDirectory = [IO.Path]::GetTempPath()
)
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\private\CaseData.ps1"
$exe = Get-Item -LiteralPath $CodeExecutable
if ($exe -isnot [IO.FileInfo]) { throw "Expected the VS Code executable: '$CodeExecutable'." }
if ($YamlExtensionDirectory) {
    $ext = Get-Item -LiteralPath $YamlExtensionDirectory
    $package = Get-Content -Raw -LiteralPath (Join-Path $ext.FullName 'package.json') | ConvertFrom-Json
    if ("$($package.publisher).$($package.name)" -cne 'redhat.vscode-yaml') { throw "Not the Red Hat YAML extension: '$YamlExtensionDirectory'." }
}
if (!$PSCmdlet.ShouldProcess($SessionDirectory,'Create a fresh workspace and launch an isolated VS Code snippet test host')) { return }
$workspaces = & "$PSScriptRoot\New-DscSnippetReviewWorkspace.ps1" -VersionDirectory $VersionDirectory -CaseFile $CaseFile -SessionDirectory $SessionDirectory
foreach ($workspace in $workspaces) {
    $dir = $workspace.Directory
    $hostDir = [IO.Directory]::CreateTempSubdirectory('dsc-snippet-host-')
    $profile = [IO.Directory]::CreateDirectory((Join-Path $hostDir.FullName 'profile' 'User'))
    [IO.File]::WriteAllText((Join-Path $profile.FullName 'settings.json'),
        '{"telemetry.telemetryLevel":"off","extensions.autoUpdate":false,"git.enabled":false}')
    $resultFile = Join-Path $workspace.CaseDirectory 'editor-result.json'
    $driver = Join-Path $PSScriptRoot 'private' 'snippet-host'
    $start = [Diagnostics.ProcessStartInfo]::new()
    $start.FileName = $exe.FullName
    $start.UseShellExecute = $false
    $start.RedirectStandardOutput = $start.RedirectStandardError = $true
    $null = $start.Environment.Remove('ELECTRON_RUN_AS_NODE')
    $start.Environment['DSC_SNIPPET_RESULT'] = $resultFile
    $start.Environment['DSC_SNIPPET_CASE'] = Join-Path $workspace.CaseDirectory 'review-case.json'
    foreach ($arg in @('--new-window','--skip-welcome','--skip-release-notes','--disable-updates','--disable-telemetry',
        "--user-data-dir=$(Join-Path $hostDir.FullName 'profile')","--extensions-dir=$(Join-Path $hostDir.FullName 'extensions')",
        "--extensionDevelopmentPath=$driver","--extensionTestsPath=$(Join-Path $driver 'run.cjs')")) {
        $start.ArgumentList.Add($arg)
    }
    if ($ext) { $start.ArgumentList.Add("--extensionDevelopmentPath=$($ext.FullName)") }
    $start.ArgumentList.Add($dir)
    $process = [Diagnostics.Process]::Start($start)
    try {
        $stdout=$process.StandardOutput.ReadToEndAsync()
        $stderr=$process.StandardError.ReadToEndAsync()
        if (!$process.WaitForExit(150000)) {
            $process.Kill($true)
            $process.WaitForExit()
            throw "Snippet test host timed out; inspect '$($hostDir.FullName)'."
        }
        if ($process.ExitCode -ne 0 -or ![IO.File]::Exists($resultFile)) {
            $detail=$stderr.GetAwaiter().GetResult()
            throw "Snippet test host exited $($process.ExitCode) without completing; inspect '$($hostDir.FullName)'. $($detail.Substring(0,[Math]::Min(1000,$detail.Length)))"
        }
    } finally { $process.Dispose() }
    $editor = ConvertFrom-Json -AsHashtable -DateKind String -InputObject ([IO.File]::ReadAllText($resultFile))
    $spec = Read-CaseElement ([IO.File]::ReadAllText($start.Environment['DSC_SNIPPET_CASE'])) 'review-case.json'
    $expectedRuns = $spec.GetProperty('runs')
    $validations = [Collections.Generic.List[object]]::new()
    foreach ($lang in 'json','yaml') {
        $row = $editor.languages[$lang]
        if (!$row -or $row.outcome -cnotin 'Passed','Failed','NotTested') { throw "Incomplete editor report: $lang" }
        if ($row.outcome -cne 'Passed') { continue }
        if ($row.runs.Count -ne $expectedRuns.GetArrayLength()) { throw "Incomplete $lang run count." }
        foreach ($run in $row.runs) {
            try {
                $actual = Read-CaseElement $run.text "insertion.$lang"
                $expected = $expectedRuns[$run.index].GetProperty('expected')
                if (![Text.Json.JsonElement]::DeepEquals($actual,$expected)) { throw "Completed $lang document differs from the expected data at run $($run.index)." }
                $validations.Add(@{id="$lang-$($run.index)"; instance=(ConvertFrom-Json -InputObject $actual.GetRawText() -AsHashtable -NoEnumerate -DateKind String)
                    checks=@(@{schema=@{EditorBundle=$spec.GetProperty('bundle').GetString()}; expect=@{review=@{valid=$true}}})})
            } catch { $row.outcome='Failed'; $row.detail=$_.Exception.Message; break }
        }
    }
    if ($validations.Count) {
        $cases = Join-Path $workspace.CaseDirectory 'expanded-cases.json'
        [IO.File]::WriteAllText($cases,(ConvertTo-Json @{cases=$validations} -Compress -Depth 100 -WarningAction Stop))
        $check = & "$PSScriptRoot\Test-DscSchemaCase.ps1" -CaseFile $cases -SchemaSet @{Name='review';Root=$workspace.SchemaDirectory;Form='EditorBundle'}
        foreach ($c in $check.Cases) {
            if ($c.Evaluations[0].Outcome -cne 'Matched') {
                $row=$editor.languages[$c.Id.Split('-')[0]]; $row.outcome='Failed'; $row.detail="Invalid expanded document: $($c.Id)"
            }
        }
    }
    $results = @(foreach ($lang in 'json','yaml') {
        $row=$editor.languages[$lang]
        [pscustomobject]@{Language=$lang; Provider=$row.provider; Outcome=$row.outcome; Insertions=$row.runs.Count; Detail=$row.detail}
    })
    [pscustomobject]@{
        Outcome=if ('Failed' -cin $results.Outcome) { 'Failed' } elseif ('NotTested' -cin $results.Outcome) { 'Incomplete' } else { 'Passed' }
        CaseId=$workspace.CaseId; VSCode=$editor.vscode; Languages=$results; Workspace=$dir
        JsonCursor=$workspace.JsonCursor; YamlCursor=$workspace.YamlCursor
    }
    Remove-Item -LiteralPath $hostDir.FullName -Recurse -Force -ErrorAction Stop
}

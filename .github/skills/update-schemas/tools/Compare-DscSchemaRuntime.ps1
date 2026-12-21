# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.
#requires -Version 7.5
#requires -Modules yayaml

<#
.SYNOPSIS
Compares candidate schema validation with discovery of configuration resources by a pinned DSC.
.DESCRIPTION
Runs only --version and resource list. Each fixture and a known-good control are the only
manifests in a disposable discovery directory. Compares normalized document data, not YAML
parser behavior. Does not run the resource or fetch a binary or schema. Restricted discovery
is not a sandbox: use trusted binaries, a controlled machine and non-sensitive test fixtures.
.PARAMETER ReceiptFile
Local JSON receipt created by New-DscSchemaRuntimeReceipt.ps1 and reviewed with the user.
.PARAMETER ConfirmedReceiptSha256
Digest of the receipt the user confirmed for this comparison. Do not silently substitute the
digest of a new receipt. The executable itself is hashed again before each launch.
.PARAMETER CaseFile
YAML or JSON with a nonempty cases array. Each entry has a unique id and either an instance or
a literal instancePath relative to the case file. No executable paths, commands or probe options.
.PARAMETER SchemaSet
Named local schema sets as for Test-DscSchemaCase.ps1 (Name, Root, Form, and optional Revision).
Uses the configResource/configResource root for each form. No remote branch inputs.
.OUTPUTS
One report with runtime provenance, schema sets, and a row per case and set. Agree/Disagree
describe observed acceptance, not correctness. NotTested yields NoComparison. Receipt or
schema evaluation errors throw; they are never classified as loader rejections.
.EXAMPLE
.\Compare-DscSchemaRuntime.ps1 -ReceiptFile $receipt -ConfirmedReceiptSha256 $confirmed -CaseFile $cases -SchemaSet @{Name='candidate';Root=$src;Form='Source'}
#>
[CmdletBinding(SupportsShouldProcess)]
param(
    [Parameter(Mandatory)][string]$ReceiptFile,
    [Parameter(Mandatory)][ValidatePattern('^[0-9a-fA-F]{64}\z')][string]$ConfirmedReceiptSha256,
    [Parameter(Mandatory)][string]$CaseFile,
    [Parameter(Mandatory)][ValidateNotNullOrEmpty()][Collections.IDictionary[]]$SchemaSet
)
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\private\SourceEndpoint.ps1"
. "$PSScriptRoot\private\CaseData.ps1"
. "$PSScriptRoot\private\RuntimeDiscovery.ps1"

$bytes = [IO.File]::ReadAllBytes((Get-Item -LiteralPath $ReceiptFile).FullName)
$digest = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($bytes))
if ($digest -ine $ConfirmedReceiptSha256) { throw 'Receipt changed or is not the confirmed receipt.' }
$element = Read-CaseElement ([Text.Encoding]::UTF8.GetString($bytes)) 'receipt.json'
Assert-CaseObject $element 'runtime receipt' @('executable','sha256','source') @('revision','archiveSha256')
$receipt = ConvertFrom-Json -AsHashtable -DateKind String -InputObject $element.GetRawText()
if (![IO.Path]::IsPathFullyQualified($element.GetProperty('executable').GetString()) -or
    $element.GetProperty('sha256').GetString() -notmatch '^[0-9a-f]{64}\z' -or
    [string]::IsNullOrWhiteSpace($element.GetProperty('source').GetString()) -or
    ($receipt.Contains('revision') -and $element.GetProperty('revision').GetString() -notmatch '^(?:[0-9a-f]{40}|[0-9a-f]{64})\z') -or
    ($receipt.Contains('archiveSha256') -and $element.GetProperty('archiveSha256').GetString() -notmatch '^[0-9a-f]{64}\z')) {
    throw 'Invalid runtime receipt.'
}
$schemaPaths = @{Source='configResource/configResource.yaml';Canonical='configResource/configResource.json'
    Bundle='bundled/configResource/configResource.json';EditorBundle='bundled/configResource/configResource.vscode.json'}
$expects = [Collections.Generic.Dictionary[string,object]]::new([StringComparer]::Ordinal)
foreach ($set in $SchemaSet) {
    if ($set.Contains('RemoteBranch') -or $set.Form -cnotin $schemaPaths.Keys -or !$set.Name) {
        throw 'Expected a named, local schema set and a supported form.'
    }
    # Test-DscSchemaCase supplies ActualValid independently of this placeholder expectation.
    $expects.Add($set.Name,@{valid=$true})
}
$file = Get-Item -LiteralPath $CaseFile
if ($file -isnot [IO.FileInfo] -or $file.Extension -notin '.yaml','.yml','.json') { throw 'Expected a YAML or JSON case file.' }
$spec = Read-CaseElement ([IO.File]::ReadAllText($file.FullName)) $file.Name
Assert-CaseObject $spec 'runtime cases' @('cases')
$ep = Resolve-SourceEndpoint $file.DirectoryName
$ids = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
$fixtures = @(foreach ($case in (Get-CaseArray $spec 'cases')) {
    Assert-CaseObject $case 'runtime case' @('id') @('instance','instancePath')
    $id = $case.GetProperty('id').GetString()
    if ([string]::IsNullOrWhiteSpace($id) -or !$ids.Add($id)) { throw "Empty or duplicate case ID '$id'." }
    $instance = [Text.Json.JsonElement]::new()
    $hasInline = $case.TryGetProperty('instance',[ref]$instance)
    $relative = [Text.Json.JsonElement]::new()
    if ($hasInline -eq $case.TryGetProperty('instancePath',[ref]$relative)) { throw "Case '$id' needs exactly one instance or instancePath." }
    if (!$hasInline) { $instance = Read-CaseInstancePath $ep $relative.GetString() $id }
    @{Id=$id; Json=$instance.GetRawText()}
})
if (!$PSCmdlet.ShouldProcess($receipt.executable,'Compare local schema sets with configuration-resource discovery')) { return }
$scratch = [IO.Directory]::CreateTempSubdirectory('dsc-schema-runtime-').FullName
try {
    $directory = [IO.Directory]::CreateDirectory((Join-Path $scratch 'discovery')).FullName
    $plan = @(for ($i=0; $i -lt $fixtures.Count; $i++) {
        [IO.File]::WriteAllText((Join-Path $scratch "$i.json"),$fixtures[$i].Json)
        @{id=$fixtures[$i].Id; instancePath="$i.json"; checks=@(@{schema=$schemaPaths;expect=$expects})}
    })
    $planFile = Join-Path $scratch 'schema-cases.json'
    [IO.File]::WriteAllText($planFile,(ConvertTo-Json @{cases=$plan} -Depth 10 -WarningAction Stop))
    $schemas = & "$PSScriptRoot\Test-DscSchemaCase.ps1" -CaseFile $planFile -SchemaSet $SchemaSet
    $version = Invoke-PinnedDsc $receipt $directory -VersionOnly
    $versionText = $null
    $unavailable = if ($version.Failure) { $version.Failure }
        elseif ($version.ExitCode -ne 0 -or $version.Stdout.Trim() -cnotmatch '^dsc \S+\z') { 'The pinned executable did not report a DSC version.' }
        else { $versionText = $version.Stdout.Trim() }

    $controlType = 'SchemaReview/Control' + [guid]::NewGuid().ToString('N')
    $controlPath = Join-Path $directory 'control.dsc.configResource.json'
    $samplePath = Join-Path $directory 'sample.dsc.configResource.json'
    $control = @{'$schema'='https://aka.ms/dsc/schemas/vNext/bundled/configResource/configResource.json'
        manifest=@{type=$controlType;version='1.0.0';operations=@('get')};resources=@();outputs=@{status=@{type='string';value='ok'}}}
    [IO.File]::WriteAllText($controlPath,(ConvertTo-Json $control -Depth 6))
    $rows = @(for ($i=0; $i -lt $fixtures.Count; $i++) {
        $observed = if ($unavailable) { @{State='NotTested';Detail=$unavailable} } else {
            [IO.File]::Copy((Join-Path $scratch "$i.json"),$samplePath,$true)
            $run = Invoke-PinnedDsc $receipt $directory
            Get-DiscoveryVerdict $run $samplePath $controlPath $controlType
        }
        $case = $schemas.Cases[$i]
        if ($case.Id -cne $fixtures[$i].Id) { throw 'Schema evaluator returned a different case.' }
        foreach ($evaluation in $case.Evaluations) {
            [pscustomobject]@{
                Id=$case.Id; Set=$evaluation.Set; SchemaValid=$evaluation.ActualValid
                Diagnostics=$evaluation.Diagnostics; Runtime=$observed.State; Detail=$observed.Detail
                Verdict=if ($observed.State -ceq 'NotTested') {'NoComparison'}
                    elseif ($evaluation.ActualValid -eq ($observed.State -ceq 'Accepted')) {'Agree'} else {'Disagree'}
            }
        }
    })
    [pscustomobject]@{
        Outcome=if ('NoComparison' -cin $rows.Verdict) {'Incomplete'} else {'Reported'}
        Operation='ConfigResourceDiscovery'; ReceiptSha256=$digest; Runtime=$receipt; Version=$versionText
        SchemaSets=$schemas.SchemaSets; Summary=[pscustomobject]@{Cases=$fixtures.Count;Comparisons=$rows.Count
            Agree=@($rows | Where-Object Verdict -CEQ 'Agree').Count
            Disagree=@($rows | Where-Object Verdict -CEQ 'Disagree').Count
            NoComparison=@($rows | Where-Object Verdict -CEQ 'NoComparison').Count}
        Rows=$rows
    }
} finally { Remove-Item -LiteralPath $scratch -Recurse -Force -ErrorAction Stop }

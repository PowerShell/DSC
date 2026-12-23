# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.
#requires -Version 7.5
#requires -Modules yayaml

<#
.SYNOPSIS
Tests declarative instances and expected diagnostics against named DSC schema sets.
.DESCRIPTION
Runs evaluation in a clean PowerShell worker. Source and Canonical registries are local to each
set; Bundle and EditorBundle registries contain only the selected bundle and standard dialects.
Returns Failed for an expectation mismatch. Invalid inputs, missing references and evaluator
failures throw; they cannot satisfy a negative case. This is not a DSC runtime or regex audit.
.PARAMETER CaseFile
Literal YAML or JSON file containing cases. Each has an id, exactly one instance or instancePath,
and checks with explicit schema paths by form and expectations by set name. Instance paths are
relative to the case file. Expected diagnostics use instancePointer, keyword, and optionally
missingProperty for required. Pointers are RFC 6901 pointers into the instance.
.PARAMETER SchemaSet
Named dictionaries with Name, Root, Form (Source, Canonical, Bundle, EditorBundle), and optionally
Revision or RemoteBranch. Root is the source directory or version folder, not the repository root.
Local revisions do not fetch. A configured remote/branch is fetched privately and pinned once.
.PARAMETER CaseId
Exact IDs to run. Defaults to all cases. Unknown or repeated IDs are errors.
.OUTPUTS
One object with Outcome, Summary, SchemaSets and Cases. Each evaluation reports its set, schema,
expected and actual validity, match outcome and normalized diagnostics.
.EXAMPLE
$caseParams = @{
    CaseFile = '.\.github\skills\update-schemas\tools\cases\resource-path-quotes.yaml'
    SchemaSet = @(
        @{Name='v320'; Root='.\schemas\v3.2.0'; Form='Canonical'}
        @{Name='v321'; Root='.\schemas\v3.2.1'; Form='Canonical'}
    )
}
& '.\.github\skills\update-schemas\tools\Test-DscSchemaCase.ps1' @caseParams
.NOTES
Requires PowerShell's bundled JsonSchema.Net. Does not install a validator, resolve schemas
over the network, execute fixtures, or write case results into a worktree.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateNotNullOrEmpty()][string]$CaseFile,
    [Parameter(Mandatory)][ValidateNotNullOrEmpty()][Collections.IDictionary[]]$SchemaSet,
    [ValidateNotNullOrEmpty()][string[]]$CaseId
)

$ErrorActionPreference = 'Stop'
$file = Get-Item -LiteralPath $CaseFile
if ($file -isnot [IO.FileInfo] -or $file.Extension -notin '.yaml','.yml','.json') {
    throw "Expected a YAML or JSON case file: '$CaseFile'."
}
$names = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
$sets = foreach ($set in $SchemaSet) {
    $fields = @('Name','Root','Form','Revision','RemoteBranch')
    foreach ($key in $set.psbase.Keys) {
        if ($key -cnotin $fields -or $set[$key] -isnot [string] -or [string]::IsNullOrWhiteSpace($set[$key])) {
            throw "Unknown or invalid SchemaSet field '$key'."
        }
    }
    if (!$set.Name -or !$set.Root -or $set.Form -cnotin 'Source','Canonical','Bundle','EditorBundle') {
        throw 'Each schema set needs Name, Root, and a supported Form.'
    }
    if (!$names.Add($set.Name)) { throw "Duplicate schema set '$($set.Name)'." }
    if ($set.RemoteBranch -and ($set.Revision -or $set.RemoteBranch -cnotmatch '^[A-Za-z0-9][A-Za-z0-9._-]*/[^/].*\z')) {
        throw "Expected Revision or a configured RemoteBranch (remote/branch) for '$($set.Name)'."
    }
    $root = Get-Item -LiteralPath $set.Root
    if ($root -isnot [IO.DirectoryInfo]) { throw "Not a filesystem directory: '$($set.Root)'." }
    @{Name=$set.Name; Root=$root.FullName; Form=$set.Form; Revision=$set.Revision; RemoteBranch=$set.RemoteBranch}
}
$request = @{CaseFile=$file.FullName; Sets=@($sets); Ids=[string[]]$CaseId} | ConvertTo-Json -Compress -Depth 8

& "$PSScriptRoot\private\Invoke-SchemaWorker.ps1" -Worker 'Invoke-SchemaCaseWorker.ps1' -Request $request

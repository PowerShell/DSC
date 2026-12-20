# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.
#requires -Version 7.5
#requires -Modules yayaml

<#
.SYNOPSIS
Checks parsed values at JSON Pointers in local DSC schema source files.
.DESCRIPTION
Each named check compares an actual {path, pointer} with either a literal equals value
or an equalsFrom {path, pointer}. Strings are exact, including Markdown line breaks.
Mapping order is immaterial; array order and JSON types matter. No commands, expressions
or references in check data are evaluated.
.PARAMETER Root
Filesystem directory containing the schema sources. All check operands are literal YAML paths
relative to this root; no traversal or links below the root are allowed.
.PARAMETER CheckFile
Literal path to a YAML or JSON file containing a nonempty checks array.
.OUTPUTS
One object with Outcome, Root, CheckFile, Summary and Checks. Mismatches return Failed with
the expected and actual values. Invalid checks, unreadable files and missing pointers throw.
.EXAMPLE
& '.\Test-DscSchemaAssertion.ps1' -Root 'C:\code\DSC\schemas\src' -CheckFile '.\cases\export-hovers.yaml'
.NOTES
Read-only and offline. Does not follow $ref, invoke Git, run a validator, or save results.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateNotNullOrEmpty()][string]$Root,
    [Parameter(Mandatory)][ValidateNotNullOrEmpty()][string]$CheckFile
)

$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\private\SourceEndpoint.ps1"
. "$PSScriptRoot\private\CaseData.ps1"

function Get-AssertionValue {
    param([System.Text.Json.JsonElement]$Location, [string]$Label)
    Assert-CaseObject $Location $Label @('path','pointer')
    $path = $Location.GetProperty('path').GetString()
    $pointer = $Location.GetProperty('pointer').GetString()
    if (!$path -or !(Test-SourceRelativePath $path) -or $path -notmatch '\.ya?ml\z') {
        throw "Expected a literal relative YAML path at ${Label}: '$path'."
    }
    if ($null -eq $pointer -or $pointer -cnotmatch '^(?:/(?:[^~/]|~[01])*)*\z') {
        throw "Invalid JSON Pointer at ${Label}: '$pointer'."
    }
    $path = $path.Replace('\','/')
    if (!$documents.ContainsKey($path)) {
        $file = Read-SourceFile $endpoint $path
        if (!$file.Present) { throw "Missing schema file for ${Label}: '$($file.Label)'." }
        $documents.Add($path,(Read-CaseElement $file.Text $file.Label))
    }
    $value = $documents[$path]
    if ($pointer.Length) {
        foreach ($segment in $pointer.Substring(1).Split('/')) {
            $key = $segment.Replace('~1','/').Replace('~0','~')
            $child = [System.Text.Json.JsonElement]::new()
            $index = 0
            if ($value.ValueKind -eq 'Object' -and $value.TryGetProperty($key,[ref]$child)) {
                $value = $child
            } elseif ($value.ValueKind -eq 'Array' -and $key -cmatch '^(?:0|[1-9][0-9]*)\z' -and
                [int]::TryParse($key,[ref]$index) -and $index -lt $value.GetArrayLength()) {
                $value = $value[$index]
            } else { throw "Pointer '$pointer' not found in '$path' ($Label)." }
        }
    }
    return $value
}

$endpoint = Resolve-SourceEndpoint $Root
$inputFile = Get-Item -LiteralPath $CheckFile
if ($inputFile -isnot [IO.FileInfo] -or $inputFile.Extension -notin '.yaml','.yml','.json') {
    throw "Expected a YAML or JSON check file: '$CheckFile'."
}
$plan = Read-CaseElement ([IO.File]::ReadAllText($inputFile.FullName)) $inputFile.FullName
Assert-CaseObject $plan 'check file' @('checks')
$documents = [Collections.Generic.Dictionary[string,System.Text.Json.JsonElement]]::new([StringComparer]::Ordinal)
$names = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
$mismatched = 0
$checks = @(foreach ($check in (Get-CaseArray $plan checks)) {
    Assert-CaseObject $check 'check' @('id','actual') @('equals','equalsFrom')
    $id = $check.GetProperty('id').GetString()
    if ([string]::IsNullOrWhiteSpace($id) -or !$names.Add($id)) { throw "Empty or duplicate check ID '$id'." }
    $expected = [System.Text.Json.JsonElement]::new()
    $other = [System.Text.Json.JsonElement]::new()
    $literal = $check.TryGetProperty('equals',[ref]$expected)
    if ($literal -eq $check.TryGetProperty('equalsFrom',[ref]$other)) {
        throw "Check '$id' requires exactly one of equals and equalsFrom."
    }
    $location = $check.GetProperty('actual')
    $actual = Get-AssertionValue $location "$id.actual"
    if (!$literal) { $expected = Get-AssertionValue $other "$id.equalsFrom" }
    $matched = [System.Text.Json.JsonElement]::DeepEquals($actual,$expected)
    $row = [ordered]@{
        Id = $id; Path = $location.GetProperty('path').GetString(); Pointer = $location.GetProperty('pointer').GetString()
        Outcome = if ($matched) { 'Matched' } else { 'Mismatched' }
    }
    if (!$literal) {
        $row.EqualsFrom = @{Path=$other.GetProperty('path').GetString(); Pointer=$other.GetProperty('pointer').GetString()}
    }
    if (!$matched) {
        $mismatched++
        $row.Actual = ConvertFrom-Json -InputObject $actual.GetRawText() -AsHashtable -NoEnumerate -DateKind String
        $row.Expected = ConvertFrom-Json -InputObject $expected.GetRawText() -AsHashtable -NoEnumerate -DateKind String
    }
    [pscustomobject]$row
})
[pscustomobject]@{
    Outcome = if ($mismatched) { 'Failed' } else { 'Passed' }
    Root = $endpoint.Directory; CheckFile = $inputFile.FullName
    Summary = [ordered]@{Checks=$checks.Count; Matched=$checks.Count-$mismatched; Mismatched=$mismatched}
    Checks = $checks
}

# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.
#requires -Version 7.5
#requires -Modules yayaml

<#
.SYNOPSIS
Inventories VS Code snippets at schema locations, without counting examples or following refs.
.PARAMETER Root
Authored schema directory or an isolated version folder.
.PARAMETER Path
Optional literal relative YAML or JSON file. Without it, scans the YAML sources below Root.
.OUTPUTS
One object per snippet: file, schema pointer (empty at the root), index, label, definition,
errors and advisories. Does not interpret VS Code snippet syntax or predict provider visibility.
.EXAMPLE
.\Get-DscSchemaSnippet.ps1 -Root '.\schemas\src' -Path 'config\document.resource.yaml'
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Root,
    [ValidateNotNullOrEmpty()][string]$Path
)
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\private\SourceEndpoint.ps1"
. "$PSScriptRoot\private\SchemaRole.ps1"
. "$PSScriptRoot\private\CaseData.ps1"

function Find-Snippet($Node, [string]$Role, [string]$Pointer) {
    if ($Node.ValueKind -eq 'Array') {
        $i = 0
        foreach ($child in $Node.EnumerateArray()) { Find-Snippet $child 'Schema' "$Pointer/$i"; $i++ }
    } elseif ($Node.ValueKind -eq 'Object') {
        $entries = [Text.Json.JsonElement]::new()
        if ($Role -ceq 'Schema' -and $Node.TryGetProperty('defaultSnippets',[ref]$entries)) {
            if ($entries.ValueKind -ne 'Array') { throw "Expected a snippet array at ${relative}#$Pointer." }
            $items = @(foreach ($entry in $entries.EnumerateArray()) {
                Assert-CaseObject $entry "snippet at ${relative}#$Pointer" @() @('label','body','bodyText','description','markdownDescription')
                ConvertFrom-Json -AsHashtable -DateKind String -InputObject $entry.GetRawText()
            })
            for ($i=0; $i -lt $items.Count; $i++) {
                $item=$items[$i]
                [pscustomobject]@{
                    Path=$relative; SchemaPointer=$Pointer; Index=$i; Label=$item.label; Definition=$item
                    Errors=@(
                        if (!$item.Contains('body') -and !$item.Contains('bodyText')) { 'No insertion body.' }
                        foreach ($field in 'label','bodyText','description','markdownDescription') {
                            if ($item.Contains($field) -and $item[$field] -isnot [string]) { "Expected a string for $field." }
                        }
                    )
                    Advisories=@(
                        if (!$item.label) { 'No task label.' }
                        elseif (@($items | Where-Object { $_.label -ceq $item.label }).Count -gt 1) { 'Duplicate label at this location.' }
                        if ($item.Contains('body') -and $item.Contains('bodyText')) { 'Both body and bodyText supplied; use one.' }
                    )
                }
            }
        }
        foreach ($p in $Node.EnumerateObject()) {
            $roleNext = if ($Role -ceq 'Namespace') {
                if ($p.Name.EndsWith('.json')) { 'Schema' } else { 'Namespace' }
            } elseif ($namespace -and $Pointer -ceq '/$defs' -and $p.Name -ceq $namespace) { 'Namespace' }
            else {
                $kind = if ($p.Value.ValueKind -eq 'Array') { 'Sequence' } else { '' }
                Get-ChildRole $Role $p.Name $kind
            }
            if ($roleNext -cne 'Data') { Find-Snippet $p.Value $roleNext ($Pointer+'/'+$p.Name.Replace('~','~0').Replace('/','~1')) }
        }
    }
}
$ep = Resolve-SourceEndpoint $Root
$paths = if ($Path) {
    if (!(Test-SourceRelativePath $Path) -or $Path -notmatch '\.(json|ya?ml)\z') { throw "Invalid schema path: $Path" }
    $Path.Replace('\','/')
} else { Get-SourceTreePath $ep '\.ya?ml\z' | Sort-Object }
foreach ($relative in $paths) {
    $source = Read-SourceFile $ep $relative
    if (!$source.Present) { throw "Missing schema '$relative'." }
    $doc = Read-CaseElement $source.Text $relative
    $namespace = if ($relative.EndsWith('.vscode.json')) { ([uri]$doc.GetProperty('$id').GetString()).Segments[1].TrimEnd('/') }
    Find-Snippet $doc 'Schema' ''
}

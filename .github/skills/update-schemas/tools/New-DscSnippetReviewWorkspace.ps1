# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.
#requires -Version 7.5
#requires -Modules yayaml

<#
.SYNOPSIS
Creates paired JSON and YAML samples for reviewing snippets in VS Code's real completion list.
.DESCRIPTION
Copies each complete enhanced bundle under .vscode/schemas in a fresh workspace. Only the paired
samples appear at the root. No global snippets, extensions, settings, or schema files are installed.
.PARAMETER VersionDirectory
Isolated publisher output containing the case's enhanced bundle.
.PARAMETER CaseFile
One or more data-only YAML/JSON cases. Each ID names a sample pair. Mark cursors with @@cursor@@
and use @@schema@@ for the local schema URI in a YAML modeline.
.PARAMETER SessionDirectory
Existing parent for the new review directory. Defaults to the system temporary directory.
.OUTPUTS
One record per case in input order: shared workspace directory, one-based cursor locations,
review task, and internal case directory. Does not launch VS Code.
An explicit YAML schema modeline in the case is a comment, not a document property.
.EXAMPLE
.\New-DscSnippetReviewWorkspace.ps1 -VersionDirectory 'C:\temp\preview\out\vNext' -CaseFile '.\cases\snippet-preference.yaml'
#>
[CmdletBinding(SupportsShouldProcess)]
param(
    [Parameter(Mandatory)][string]$VersionDirectory,
    [Parameter(Mandatory)][ValidateNotNullOrEmpty()][string[]]$CaseFile,
    [string]$SessionDirectory = [IO.Path]::GetTempPath()
)
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\private\SourceEndpoint.ps1"
. "$PSScriptRoot\private\CaseData.ps1"
$ep = Resolve-SourceEndpoint $VersionDirectory
$marker = '@@cursor@@'
$ids = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
$selectors = [Collections.Generic.Dictionary[string,string]]::new([StringComparer]::Ordinal)
$bundles = [Collections.Generic.Dictionary[string,string]]::new([StringComparer]::OrdinalIgnoreCase)
$specs = @(foreach ($casePath in $CaseFile) {
    $file = Get-Item -LiteralPath $casePath
    if ($file -isnot [IO.FileInfo] -or $file.Extension -notin '.yaml','.yml','.json') { throw 'Expected a YAML or JSON case file.' }
    $element = Read-CaseElement ([IO.File]::ReadAllText($file.FullName)) $file.Name
    Assert-CaseObject $element 'snippet case' @('id','task','bundle','schemaPointer','instancePointer','label','json','yaml','runs') @('selector','choice')
    $case = ConvertFrom-Json -AsHashtable -DateKind String -InputObject $element.GetRawText()
    if ($case.id -cnotmatch '^[a-z][a-z0-9]*(?:-[a-z0-9]+)*(?:\.dsc\.[a-zA-Z][a-zA-Z0-9]*)?\z' -or
        $case.id -match '^(con|prn|aux|nul|com[0-9]|lpt[0-9])(\.|\z)') {
        throw 'Use a lowercase, hyphen-separated task ID, optionally ending in .dsc.<kind>, as the sample basename.'
    }
    if (!$ids.Add($case.id)) { throw "Duplicate sample basename: '$($case.id)'." }
    if (!$case.task -or !$case.label -or !(Test-SourceRelativePath $case.bundle) -or !$case.bundle.EndsWith('.vscode.json')) {
        throw 'Expected a task, snippet label and relative enhanced-bundle path.'
    }
    $case.bundle = $case.bundle.Replace('\','/')
    foreach ($key in 'schemaPointer','instancePointer') {
        if ($case[$key] -isnot [string] -or $case[$key] -cnotmatch '^(?:/(?:[^~/]|~[01])*)*\z') { throw "Invalid $key." }
    }
    if (!$bundles.ContainsKey($case.bundle)) {
        $bundle = Read-SourceFile $ep $case.bundle
        if (!$bundle.Present) { throw "Missing complete bundle: '$($case.bundle)'." }
        $bundles.Add($case.bundle,$bundle.Text)
    } elseif ($case.bundle -cnotin $bundles.Keys) {
        throw "Conflicting bundle path casing: '$($case.bundle)'."
    }
    if ($case.selector) {
        if ($selectors.ContainsKey($case.selector) -and $selectors[$case.selector] -cne $case.bundle) {
            throw "Different bundles claim selector '$($case.selector)' in one workspace."
        }
        $selectors[$case.selector] = $case.bundle
    }
    $entries = @(& "$PSScriptRoot\Get-DscSchemaSnippet.ps1" -Root $ep.Directory -Path $case.bundle |
        Where-Object { $_.SchemaPointer -ceq $case.schemaPointer -and $_.Label -ceq $case.label })
    if ($entries.Count -ne 1 -or $entries[0].Errors.Count) { throw "Expected one usable '$($case.label)' at bundle pointer '$($case.schemaPointer)'." }

    foreach ($lang in 'json','yaml') {
        Assert-CaseObject ($element.GetProperty($lang)) $lang @('sample','readiness','readyLabel')
        foreach ($key in 'sample','readiness') {
            $text = $case[$lang][$key]
            if ($text -isnot [string] -or $text.Split($marker,[StringSplitOptions]::None).Length -ne 2) { throw "Expected one $marker in $lang.$key." }
        }
        if (!$case[$lang].readyLabel -or $case[$lang].readyLabel.Trim() -ceq $case.label.Trim()) { throw "Use an independent readiness control for $lang." }
    }
    foreach ($run in (Get-CaseArray $element 'runs')) {
        Assert-CaseObject $run 'snippet run' @('expected','tabs')
        if ($run.GetProperty('tabs').ValueKind -ne 'Array') { throw 'Expected an array of tab stops.' }
        foreach ($tab in $run.GetProperty('tabs').EnumerateArray()) {
            Assert-CaseObject $tab 'tab stop' @('selected') @('type')
            $null = $tab.GetProperty('selected').GetString()
            $inputText = [Text.Json.JsonElement]::new()
            if ($tab.TryGetProperty('type',[ref]$inputText)) { $null = $inputText.GetString() }
        }
    }
    $null = Test-Json -Json '{}' -Schema '{}'
    $pointer = [Json.Pointer.JsonPointer]::Parse($case.instancePointer)
    $covered = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($run in $element.GetProperty('runs').EnumerateArray()) {
        $target = $pointer.Evaluate($run.GetProperty('expected'))
        if ($null -eq $target) {
            throw "Expected document has no value at the case's instance pointer '$pointer'."
        }
        if ($case.Contains('choice')) {
            # The editor's choice token contains text; keep the expected document itself typed.
            $choiceText = switch ($target.ValueKind) {
                'String' { $target.GetString() }
                'True'   { 'true' }
                'False'  { 'false' }
                default  { throw "Expected a string or boolean choice at '$pointer'." }
            }
            $null = $covered.Add($choiceText)
        }
    }
    if ($case.Contains('choice')) {
        $choice = $element.GetProperty('choice')
        Assert-CaseObject $choice 'choice' @('tabStop','values')
        $stop = $choice.GetProperty('tabStop').GetInt32()
        $values = [string[]]@(foreach ($v in (Get-CaseArray $choice 'values')) { $v.GetString() })
        if ($stop -lt 1 -or $values.Count -ne $covered.Count -or !$covered.SetEquals($values)) {
            throw 'Declare a positive choice tab stop and exercise every distinct choice at the instance pointer.'
        }
        $escaped = foreach ($v in $values) { $v.Replace('\','\\').Replace(',','\,').Replace('|','\|') }
        $case.choiceToken = '${' + $stop + '|' + ($escaped -join ',') + '|}'
    }
    $definition = $entries[0].Definition
    $case.documentation = if ($definition.markdownDescription) { $definition.markdownDescription } else { $definition.description }
    $uriPath = ($case.bundle.Split('/') | ForEach-Object { [uri]::EscapeDataString($_) }) -join '/'
    foreach ($key in 'sample','readiness') {
        $case.yaml[$key] = [regex]::Replace($case.yaml[$key],
            '(?m)^# yaml-language-server: \$schema=(?:@@schema@@|\./bundle\.vscode\.json)(?=\r?$)',
            { "# yaml-language-server: `$schema=./.vscode/schemas/$uriPath" })
    }
    $case
})
$parent = Get-Item -LiteralPath $SessionDirectory
if ($parent -isnot [IO.DirectoryInfo]) { throw 'Expected a filesystem session directory.' }
$relative = [IO.Path]::GetRelativePath($ep.Directory,$parent.FullName)
if (![IO.Path]::IsPathRooted($relative) -and $relative -ne '..' -and !$relative.StartsWith('..'+[IO.Path]::DirectorySeparatorChar)) {
    throw 'Create review workspaces outside the bundle directory.'
}
$dir = Join-Path $parent.FullName "dsc-snippet-review-$([guid]::NewGuid())"
if (!$PSCmdlet.ShouldProcess($dir,'Create a local JSON and YAML snippet review workspace')) { return }
$null = New-Item -ItemType Directory -Path $dir
$settingsDir = [IO.Directory]::CreateDirectory((Join-Path $dir '.vscode')).FullName
$schemaDir = [IO.Directory]::CreateDirectory((Join-Path $settingsDir 'schemas')).FullName
foreach ($entry in $bundles.GetEnumerator()) {
    $dest = Join-Path $schemaDir $entry.Key
    $null = [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($dest))
    [IO.File]::WriteAllText($dest,$entry.Value)
}
$jsonAssociations = [Collections.Generic.Dictionary[string,hashtable]]::new([StringComparer]::Ordinal)
$settings = @{
    'json.schemaDownload.enable'=$false; 'yaml.schemas'=@{}
    'yaml.schemaStore.enable'=$false; 'yaml.kubernetesCRDStore.enable'=$false; 'yaml.yamlVersion'='1.2'
}
$reviews = foreach ($case in $specs) {
    $localUri = ([uri](Join-Path $schemaDir $case.bundle)).AbsoluteUri
    $url = if ($case.selector) { $case.selector } else { $localUri }
    if (!$jsonAssociations.ContainsKey($url)) {
        $association = @{fileMatch=@(); url=$url}
        # A document selector takes precedence over fileMatch. Resolve it to the same local copy.
        if ($case.selector) { $association.schema = @{'$ref'=$localUri} }
        $jsonAssociations.Add($url,$association)
    }
    $jsonAssociations[$url].fileMatch += "/$($case.id).json"
    if (!$settings['yaml.schemas'].ContainsKey($localUri)) { $settings['yaml.schemas'][$localUri] = @() }
    $settings['yaml.schemas'][$localUri] += "**/$($case.id).yaml"
    $locations = foreach ($lang in 'json','yaml') {
        $text=$case[$lang].sample
        $before=$text.Substring(0,$text.IndexOf($marker,[StringComparison]::Ordinal)).Split("`n")
        $path=Join-Path $dir "$($case.id).$lang"
        [IO.File]::WriteAllText($path,$text.Replace($marker,''))
        "${path}:$($before.Length):$($before[-1].Length+1)"
    }
    $caseDir = [IO.Directory]::CreateDirectory((Join-Path $settingsDir 'snippet-review' $case.id)).FullName
    [IO.File]::WriteAllText((Join-Path $caseDir 'review-case.json'),(ConvertTo-Json -InputObject $case -Depth 100 -WarningAction Stop))
    [pscustomobject]@{Directory=$dir; CaseId=$case.id; CaseDirectory=$caseDir; SchemaDirectory=$schemaDir
        Task=$case.task; Label=$case.label; JsonCursor=$locations[0]; YamlCursor=$locations[1]}
}
$settings['json.schemas'] = @($jsonAssociations.Values)
[IO.File]::WriteAllText((Join-Path $settingsDir 'settings.json'),(ConvertTo-Json $settings -Depth 100 -WarningAction Stop))
$reviews

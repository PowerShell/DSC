# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.
#requires -Modules yayaml

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
[Console]::InputEncoding = [Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
. "$PSScriptRoot\Initialize-SchemaValidator.ps1"
. "$PSScriptRoot\SourceEndpoint.ps1"
. "$PSScriptRoot\SchemaRole.ps1"
. "$PSScriptRoot\CaseData.ps1"
. "$PSScriptRoot\CaseEvaluation.ps1"
. "$PSScriptRoot\PreviewFixture.ps1"

function New-PublicationState ([string]$Root) {
    $ep = Resolve-SourceEndpoint $Root
    $forms = @{}
    foreach ($form in 'Canonical','Bundle','EditorBundle') {
        $state = @{Endpoint=$ep; Form=$form; Bundles=[Collections.Generic.Dictionary[string,object]]::new([StringComparer]::Ordinal)}
        if ($form -eq 'Canonical') {
            $state.Shared = Initialize-CaseRegistry $false
            foreach ($path in (Get-CaseSchemaPath $ep $form)) { Add-CaseSchema $state.Shared $ep $form $path }
        }
        $forms[$form] = $state
    }
    $forms
}

function Test-PreviewNode ($Node, [uri]$Scope, [string]$Pointer, [string]$Role) {
    if ($Node.ValueKind -eq 'Array') {
        $i = 0
        foreach ($child in $Node.EnumerateArray()) { Test-PreviewNode $child $Scope "$Pointer/$i" 'Schema'; $i++ }
        return
    }
    if ($Node.ValueKind -ne 'Object') { return }
    $field = [System.Text.Json.JsonElement]::new()
    if ($Role -ceq 'Schema') {
        if ($Node.TryGetProperty('$id',[ref]$field)) {
            $Scope = [uri]::new($Scope,$field.GetString())
            $Pointer = ''
        }
        foreach ($key in '$ref','$dynamicRef','$recursiveRef') {
            if (!$Node.TryGetProperty($key,[ref]$field)) { continue }
            $target = [uri]::new($Scope,$field.GetString()).AbsoluteUri
            if ($resolved.Add($target)) {
                # Resolving the reference is the test; the probe instance need not validate.
                $probe = [Json.Schema.JsonSchema]::FromText((ConvertTo-Json @{'$ref'=$target} -Compress))
                try { $null = $probe.Evaluate($null,$registry.Options) }
                catch { throw "Cannot evaluate reference '$target' at ${path}#${Pointer}: $_" }
            }
            $counts.References++
        }
        if ($Node.TryGetProperty('pattern',[ref]$field)) { $null = $patterns.Add($field.GetString()) }
        if ($Node.TryGetProperty('patternProperties',[ref]$field)) {
            foreach ($property in $field.EnumerateObject()) { $null = $patterns.Add($property.Name) }
        }
        if ($Node.TryGetProperty('examples',[ref]$field)) {
            $probe = [Json.Schema.JsonSchema]::FromText((ConvertTo-Json @{'$ref'="$($Scope.AbsoluteUri)#$Pointer"} -Compress))
            $i = 0
            foreach ($example in $field.EnumerateArray()) {
                $instance = [Text.Json.Nodes.JsonNode]::Parse($example.GetRawText())
                if (!$probe.Evaluate($instance,$registry.Options).IsValid) { $failures.Add("Invalid example ${i}: ${path}#$Pointer") }
                $counts.Examples++; $i++
            }
        }
    }
    foreach ($property in $Node.EnumerateObject()) {
        $key = $property.Name
        $next = if ($Role -ceq 'Namespace') {
            if ($key.EndsWith('.json',[StringComparison]::Ordinal)) { 'Schema' } else { 'Namespace' }
        } elseif ($form -ceq 'EditorBundle' -and $Pointer -ceq '/$defs' -and $key -ceq $namespaceRoot) {
            'Namespace'
        } else {
            $kind = if ($property.Value.ValueKind -eq 'Array') { 'Sequence' } else { '' }
            Get-ChildRole $Role $key $kind
        }
        if ($next -ceq 'Data') { continue }
        $segment = [uri]::EscapeDataString($key.Replace('~','~0').Replace('/','~1'))
        # Keep the JSON Pointer keyword legible (and comparable to the publisher's $defs path).
        $segment = $segment.Replace('%24','$')
        Test-PreviewNode $property.Value $Scope "$Pointer/$segment" $next
    }
}

try {
    $request = ConvertFrom-Json -AsHashtable -InputObject ([Console]::In.ReadToEnd())
    $inputs = Join-Path $request.PreviewDirectory 'inputs'
    $version = Join-Path $request.PreviewDirectory 'out' $request.Version
    $inventory = & "$PSScriptRoot\..\Test-DscSchemaInventory.ps1" -SchemaRoot $inputs -VersionDirectory $version -ExpectedVersion $request.Version
    if ($inventory.Outcome -cne 'Passed') { throw "Invalid preview inventory: $($inventory.Findings | ConvertTo-Json -Compress -AsArray)" }
    $config = Get-Content -Raw -LiteralPath (Join-Path $inputs 'schemas.config.yaml') | yayaml\ConvertFrom-Yaml
    $namespaceRoot = $config.prefix.Split('/')[0]
    $base = "$($config.host)/$($config.prefix)/$($config.version)/"
    $mapping = [Collections.Generic.Dictionary[string,object]]::new([StringComparer]::Ordinal)
    $rootForBundle = [Collections.Generic.Dictionary[string,string]]::new([StringComparer]::Ordinal)
    foreach ($bundle in $config.bundle_schemas) {
        $prefix = "$($bundle.OutputDirectory)/$($bundle.Name)"
        $mapping.Add($bundle.ConfigFilePath,@{Canonical=$bundle.ConfigFilePath; Bundle="$prefix.json"; EditorBundle="$prefix.vscode.json"})
        foreach ($suffix in '.json','.vscode.json') { $rootForBundle.Add("$prefix$suffix",$bundle.ConfigFilePath) }
    }
    $failures = [Collections.Generic.List[string]]::new()
    $bytes = if ($request.ComparisonDirectory) {
        $other = Resolve-SourceEndpoint $request.ComparisonDirectory
        if ([IO.Path]::GetRelativePath($version,$other.Directory) -eq '.') {
            throw 'ComparisonDirectory must be an independent version folder, not the candidate itself.'
        }
        $otherPaths = [Collections.Generic.HashSet[string]]::new([string[]]@(Get-SourceTreePath $other),[StringComparer]::Ordinal)
        $matched = 0
        foreach ($path in $inventory.ExpectedPaths) {
            if (!$otherPaths.Remove($path)) { $failures.Add("Missing comparison file: $path"); continue }
            if ((Get-FileHash -LiteralPath (Join-Path $other.Directory $path)).Hash -cne
                (Get-FileHash -LiteralPath (Join-Path $version $path)).Hash) { $failures.Add("Different bytes: $path") }
            else { $matched++ }
        }
        foreach ($path in $otherPaths) { $failures.Add("Extra comparison file: $path") }
        $matched
    }
    $states = New-PublicationState $version
    $patterns = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    $counts = [ordered]@{Schemas=0; References=0; Examples=0; Patterns=0}
    foreach ($path in $inventory.ExpectedPaths) {
        $canonical = $path
        $form = if ($rootForBundle.ContainsKey($path)) {
            $canonical = $rootForBundle[$path]
            if ($path.EndsWith('.vscode.json')) { 'EditorBundle' } else { 'Bundle' }
        } else { 'Canonical' }
        $registry = Get-CaseRegistry $states[$form] $path
        $text = (Read-SourceFile $states[$form].Endpoint $path).Text
        $doc = Read-CaseElement $text $path
        $null = $doc.GetProperty('$schema').GetString()
        if ($doc.GetProperty('$id').GetString() -cne "$base$canonical") { $failures.Add("Incorrect published ID: $path") }
        if ($text -cmatch '<(?:HOST|PREFIX|VERSION|DOCS_BASE_URL|DOCS_VERSION_PIN)>') { $failures.Add("Unexpanded token: $path") }
        $resolved = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
        Test-PreviewNode $doc ([uri]"$base$canonical") '' 'Schema'
        $counts.Schemas++
    }
    if ($patterns.Count) {
        ConvertTo-Json -InputObject ([string[]]$patterns) -Compress | node -e "for(const s of JSON.parse(require('node:fs').readFileSync(0,'utf8')))new RegExp(s,'u')"
    }
    $counts.Patterns = $patterns.Count
    $behavior = if ($request.CasePlan) {
        $plan = Read-CaseElement ([IO.File]::ReadAllText($request.CasePlan)) $request.CasePlan
        Assert-CaseObject $plan 'publication case plan' @('expectationSet','caseFiles','expectedEvaluations')
        $name = $plan.GetProperty('expectationSet').GetString()
        $expected = $plan.GetProperty('expectedEvaluations').GetInt32()
        if ($expected -le 0 -or [string]::IsNullOrWhiteSpace($name)) { throw 'Expected a positive evaluation count and a set name.' }
        $planRoot = Resolve-SourceEndpoint ([IO.Path]::GetDirectoryName($request.CasePlan))
        $files = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
        $cases = $evaluations = $mismatches = 0
        foreach ($entry in (Get-CaseArray $plan 'caseFiles')) {
            $relative = $entry.GetString().Replace('\','/')
            if (!(Test-SourceRelativePath $relative) -or !$files.Add($relative) -or $relative -notmatch '\.(json|ya?ml)\z') {
                throw "Invalid or duplicate case file: '$relative'."
            }
            $file = Read-SourceFile $planRoot $relative
            if (!$file.Present) { throw "Missing case file: '$relative'." }
            $sourcePlans = Get-CasePlan @{CaseFile=$file.Label; Sets=@(@{Name=$name; Form='Source'})}
            foreach ($case in $sourcePlans) {
                $cases++
                $instance = [Text.Json.Nodes.JsonNode]::Parse($case.Json)
                foreach ($run in $case.Runs) {
                    $canonical = [IO.Path]::ChangeExtension($run.Path,'.json')
                    if (!$mapping.ContainsKey($canonical)) { throw "No configured bundle for '$canonical' ($relative, $($case.Id))." }
                    foreach ($form in 'Canonical','Bundle','EditorBundle') {
                        $row = Invoke-CaseEvaluation $states[$form] @{Path=$mapping[$canonical][$form]; Set=$form; Valid=$run.Valid; Diagnostic=$run.Diagnostic} $instance
                        $evaluations++
                        if ($row.Outcome -cne 'Matched') {
                            $mismatches++
                            $failures.Add("Case '$relative/$($case.Id)' ($form): $($row | ConvertTo-Json -Depth 10 -Compress)")
                        }
                    }
                }
            }
        }
        if ($evaluations -ne $expected) { $failures.Add("Expected $expected behavioral evaluations; ran $evaluations.") }
        @{Cases=$cases; Evaluations=$evaluations; Mismatches=$mismatches}
    }
    $fixtures = if ($request.FixtureDirectory) {
        Compare-PreviewFixture $request $states $mapping $failures
    }
    [Console]::Out.Write((ConvertTo-Json -Depth 15 -Compress -InputObject ([ordered]@{
        Outcome=if ($failures.Count) { 'Failed' } else { 'Passed' }; Version=$request.Version; Directory=$version
        Inventory=$inventory.Summary; Content=$counts; ByteIdentical=$bytes; Behavior=$behavior
        TagFixtures=if ($fixtures) { $fixtures.Tag.Total }; PackagedManifests=if ($fixtures) { $fixtures.Packages.Total }
        Compatibility=$fixtures; Findings=$failures.ToArray()
    })))
} catch {
    [Console]::Error.WriteLine($_.ToString())
    exit 1
}

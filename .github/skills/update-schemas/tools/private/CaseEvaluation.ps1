# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

function Get-CaseSchemaPath {
    param($Endpoint, [string]$Form)
    $pattern = if ($Form -ceq 'Source') { '\.ya?ml\z' } else { '\.json\z' }
    Get-SourceTreePath $Endpoint $pattern -ExcludeBundled:($Form -ceq 'Canonical')
}

function Resolve-CaseSchemaUri {
    param($Node, [string]$Role)
    if ($Node -is [System.Text.Json.Nodes.JsonArray]) {
        foreach ($item in $Node) { Resolve-CaseSchemaUri $item (Get-ChildRole $Role '' '') }
    } elseif ($Node -is [System.Text.Json.Nodes.JsonObject]) {
        if ($Role -ceq 'Schema') {
            foreach ($keyword in '$id','$ref','$schema','$dynamicRef','$recursiveRef') {
                if ($Node.ContainsKey($keyword)) {
                    $uri = $Node[$keyword].GetValue[string]()
                    $Node[$keyword] = $uri.Replace('<HOST>', 'https://dsc-source.invalid').Replace('<PREFIX>', 'schemas').Replace('<VERSION>', 'source')
                }
            }
        }
        foreach ($pair in $Node.GetEnumerator()) {
            $kind = if ($pair.Value -is [System.Text.Json.Nodes.JsonArray]) { 'Sequence' } else { '' }
            $childRole = Get-ChildRole $Role $pair.Key $kind
            if ($childRole -cne 'Data') { Resolve-CaseSchemaUri $pair.Value $childRole }
        }
    }
}

function Initialize-CaseRegistry {
    param([bool]$Editor)
    $options = [Json.Schema.EvaluationOptions]::new()
    $options.EvaluateAs = [Json.Schema.SpecVersion]::Draft202012
    $options.OutputFormat = [Json.Schema.OutputFormat]::Hierarchical
    # Historical editor bundles rebase pointers through grouping keys that are not schema keywords.
    $options.AllowReferencesIntoUnknownKeywords = $Editor
    $options.SchemaRegistry.Fetch = [Json.Schema.SchemaRegistry]::Global.Fetch
    return @{Options=$options; ByPath=[Collections.Generic.Dictionary[string,object]]::new([StringComparer]::Ordinal)
        ById=[Collections.Generic.Dictionary[string,string]]::new([StringComparer]::Ordinal)}
}

function Add-CaseSchema {
    param($Registry, $Endpoint, [string]$Form, [string]$Path)
    $file = Read-SourceFile $Endpoint $Path
    if (!$file.Present) { throw "Missing $Form schema '$Path'." }
    try {
        $element = Read-CaseElement $file.Text $file.Label
        $node = [System.Text.Json.Nodes.JsonNode]::Parse($element.GetRawText())
        if ($Form -ceq 'Source') { Resolve-CaseSchemaUri $node 'Schema' }
        $retrieval = [uri]::new([uri]'https://dsc-source.invalid/schemas/source/', (($Path.Split('/') | ForEach-Object { [uri]::EscapeDataString($_) }) -join '/'))
        $id = $retrieval
        $meta = [Json.Schema.MetaSchemas]::Draft202012
        if ($node -is [System.Text.Json.Nodes.JsonObject]) {
            if ($node.ContainsKey('$id')) { $id = [uri]::new($retrieval,$node['$id'].GetValue[string]()) }
            if ($node.ContainsKey('$schema')) {
                $dialect = $node['$schema'].GetValue[string]().TrimEnd('#')
                $meta = $metaSchemas[$dialect]
                if (!$meta) { throw "Unavailable schema dialect '$dialect'." }
            }
        }
        if (!$meta.Evaluate($node,$metaOptions).IsValid) { throw 'Schema does not conform to its meta-schema.' }
        if ($Registry.ById.ContainsKey($id.AbsoluteUri)) {
            throw "Duplicate schema identity '$id' (also '$($Registry.ById[$id.AbsoluteUri])')."
        }
        if ($Form -ceq 'EditorBundle') {
            # A document caches subschemas reached by pointer through historical grouping keys.
            # Re-parsing those targets on each recursive $ref can exhaust JsonSchema.Net's stack.
            $document = [Json.Schema.JsonNodeBaseDocument]::new($node,$id)
            $Registry.Options.SchemaRegistry.Register($id,$document)
            $schema = [Json.Schema.JsonSchema]::FromText((ConvertTo-Json @{'$ref'=$id.AbsoluteUri} -Compress))
        } else {
            $schema = [Json.Schema.JsonSchema]::FromText($node.ToJsonString())
            $Registry.Options.SchemaRegistry.Register($retrieval,$schema)
        }
        $Registry.ById.Add($id.AbsoluteUri,$Path)
        $Registry.ByPath.Add($Path,$schema)
    } catch { throw "Cannot register '$($file.Label)': $_" }
}

function Get-CaseDiagnostic {
    param([Json.Schema.EvaluationResults]$Node, [string]$ParentKeyword)
    if ($Node.IsValid) { return }
    $location = [ordered]@{InstancePointer=$Node.InstanceLocation.ToString(); SchemaLocation=$Node.SchemaLocation.AbsoluteUri}
    foreach ($keyword in $Node.Errors.psbase.Keys) {
        # A false property subschema has an empty error key; keep the offending property's pointer.
        $name = if ($keyword -ceq '' -and $ParentKeyword -cin 'unevaluatedProperties','additionalProperties') {
            $ParentKeyword
        } else { $keyword }
        $entry = $location + @{Keyword=$name}
        if ($keyword -ceq 'required') {
            # The worker configured the public [[missing]] template to emit a JSON array, not prose.
            $names = [System.Text.Json.JsonDocument]::Parse($Node.Errors[$keyword])
            try {
                foreach ($name in $names.RootElement.EnumerateArray()) { $entry + @{MissingProperty=$name.GetString()} }
            } finally { $names.Dispose() }
        } else { $entry }
    }
    $depth = $Node.EvaluationPath.Count
    $choicePassed = @{}
    $notMatched = $false
    foreach ($child in $Node.Details) {
        if ($child.EvaluationPath.Count -le $depth) { continue }
        $keyword = $child.EvaluationPath[$depth]
        if ($keyword -cin 'anyOf','oneOf') {
            $choicePassed[$keyword] = $choicePassed[$keyword] -or $child.IsValid
        } elseif ($keyword -ceq 'not' -and $child.IsValid) {
            $notMatched = $true
        }
    }
    # JsonSchema.Net can mark an applicator invalid without putting its name in Errors.
    # Use the evaluated branches, not the parent's invalidity or localized message text.
    $implicit = @(
        if ($choicePassed.ContainsKey('anyOf') -and !$choicePassed.anyOf) { 'anyOf' }
        if ($notMatched) { 'not' }
    )
    foreach ($keyword in $implicit) {
        if (!$Node.HasErrors -or !$Node.Errors.ContainsKey($keyword)) { $location + @{Keyword=$keyword} }
    }
    foreach ($child in $Node.Details) {
        if ($child.IsValid) { continue }
        # A failed predicate (or an unused alternative of a successful choice) is not a reason
        # the instance failed. For contains the assertion is about the number of matches.
        $keyword = $null
        if ($child.EvaluationPath.Count -gt $depth) {
            $keyword = $child.EvaluationPath[$depth]
            if ($keyword -cin 'if','not','contains') { continue }
            if ($keyword -cin 'oneOf','anyOf' -and $choicePassed[$keyword]) { continue }
        }
        Get-CaseDiagnostic $child $keyword
    }
}

function Get-CaseRegistry {
    param($State, [string]$Path)
    if ($State.Shared) { $registry = $State.Shared }
    else {
        if (!$State.Bundles.ContainsKey($Path)) {
            $newRegistry = Initialize-CaseRegistry ($State.Form -ceq 'EditorBundle')
            Add-CaseSchema $newRegistry $State.Endpoint $State.Form $Path
            $State.Bundles.Add($Path,$newRegistry)
        }
        $registry = $State.Bundles[$Path]
    }
    if (!$registry.ByPath.ContainsKey($Path)) { throw "Missing $($State.Form) schema '$Path'." }
    $registry
}

function Invoke-CaseEvaluation {
    param($State, $Run, [AllowNull()][System.Text.Json.Nodes.JsonNode]$Instance)
    $registry = Get-CaseRegistry $State $Run.Path
    try { $result = $registry.ByPath[$Run.Path].Evaluate($Instance,$registry.Options) }
    catch [Json.Schema.RefResolutionException] {
        throw "Unavailable offline schema reference: $($_.Exception.GetBaseException().Message)"
    }
    $diagnostics = @(Get-CaseDiagnostic $result)
    $matched = $Run.Valid -eq $result.IsValid
    $expected = $Run.Diagnostic
    if ($matched -and $expected) {
        $matched = $false
        foreach ($d in $diagnostics) {
            if ([string]::Equals($d.InstancePointer,$expected.InstancePointer,[StringComparison]::Ordinal) -and
                [string]::Equals($d.Keyword,$expected.Keyword,[StringComparison]::Ordinal) -and
                (!$expected.Contains('MissingProperty') -or [string]::Equals($d.MissingProperty,$expected.MissingProperty,[StringComparison]::Ordinal))) {
                $matched = $true; break
            }
        }
    }
    $out = [ordered]@{Schema=$Run.Path; Set=$Run.Set; ExpectedValid=$Run.Valid; ActualValid=$result.IsValid
        Outcome=if ($matched) { 'Matched' } else { 'Mismatched' }; Diagnostics=$diagnostics}
    if ($expected) { $out.ExpectedDiagnostic = $expected }
    return $out
}

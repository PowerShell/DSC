# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

$nonProseAnnotations = @('default', 'readOnly', 'writeOnly', 'deprecated', 'examples', '$comment')
$annotationKeywords = $nonProseAnnotations + @(
    'title', 'description', 'markdownDescription', 'markdownEnumDescriptions', 'enumDescriptions',
    'defaultSnippets', 'errorMessage', 'patternErrorMessage', 'deprecationMessage', 'markdownDeprecationMessage',
    'enumSortTexts', 'suggestSortText', 'doNotSuggest', 'completionDetail'
)
$validationKeywords = @(
    '$id', '$schema', '$ref', '$anchor', '$dynamicRef', '$dynamicAnchor', '$vocabulary',
    '$recursiveRef', '$recursiveAnchor', 'type', 'enum', 'const', 'required', 'dependentRequired',
    'minProperties', 'maxProperties', 'minItems', 'maxItems', 'uniqueItems', 'minContains', 'maxContains',
    'pattern', 'format', 'minLength', 'maxLength', 'minimum', 'maximum', 'exclusiveMinimum', 'exclusiveMaximum',
    'multipleOf', 'contentMediaType', 'contentEncoding'
)

function Add-SourceNode {
    param($Document, $Yaml, $Value, [string]$At, [string]$Role, [string]$Category, [int]$FirstLine,
        [bool]$IsAnnotation)

    $kind = $Yaml.NodeType.ToString()
    if (!$Yaml.Anchor.IsEmpty) { throw "Anchors/aliases have ambiguous source locations at '$At'." }
    $last = $Yaml.End.Line
    if ($Yaml.End.Column -eq 1 -and $last -gt $FirstLine) { $last-- }
    $source = [ordered]@{ StartLine = $FirstLine; EndLine = [Math]::Max($FirstLine, $last) }
    $node = @{
        Kind = $kind; Role = $Role; Category = $Category; IsAnnotation = $IsAnnotation
        Value = $Value; Source = $source; Children = [Collections.Generic.List[string]]::new()
    }
    $Document.Nodes.Add($At, $node)
    if ($kind -eq 'Scalar') {
        if ($Category -cin 'Documentation', 'Annotation' -and $Value -is [string]) {
            $style = $Yaml.Style.ToString()
            $source.ScalarStyle = $style
            if ($style -in 'Folded', 'Literal') {
                $header = $Document.Text.Substring($Yaml.Start.Index, $Yaml.End.Index - $Yaml.Start.Index)
                if ($header -notmatch '^(?<indicator>[|>][1-9+\-]{0,2})(?=[ \t\r\n#]|$)') {
                    throw "Unrecognized block scalar header at '$At'."
                }
                $source.Indicator = $Matches.indicator
                $source.ScalarStyle += if ($source.Indicator.Contains('-')) { 'Trimmed' }
                    elseif ($source.Indicator.Contains('+')) { 'Kept' } else { 'Clipped' }
            } elseif ($style -eq 'Plain' -and $source.StartLine -eq $source.EndLine) {
                $source.ScalarStyle = 'Inline'
            }
        }
        # JSON encoding distinguishes strings from booleans and preserves nested array boundaries.
        $node.Identity = ConvertTo-Json -InputObject $Value -Compress -Depth 100
        return
    }

    $parts = [Collections.Generic.List[string]]::new()
    if ($kind -eq 'Mapping') {
        if ($Value -isnot [Collections.IDictionary]) { throw "Expected a mapping at '$At'." }
        foreach ($pair in $Yaml.Children.GetEnumerator()) {
            $key = $pair.Key.Value
            if ($pair.Key.NodeType -ne 'Scalar' -or !$Value.psbase.Contains($key)) {
                throw "Expected a JSON string key at '$At' (quote non-string YAML keys)."
            }
            $child = $At + '/' + $key.Replace('~', '~0').Replace('/', '~1')
            $childRole = Get-ChildRole $Role $key $pair.Value.NodeType
            $annotation = $Role -ceq 'Schema' -and $key -cin $annotationKeywords
            $childCategory = if ($annotation) {
                if ($key -cin $nonProseAnnotations) { 'Annotation' } else { 'Documentation' }
            } elseif ($Role -ceq 'Schema' -and $childRole -eq 'Data' -and $key -cnotin $validationKeywords) {
                'Other'
            } else { $Category }
            $node.Children.Add($child)
            Add-SourceNode $Document $pair.Value $Value[$key] $child $childRole $childCategory $pair.Key.Start.Line $annotation
            $parts.Add((ConvertTo-Json -InputObject $key -Compress) + ':' + $Document.Nodes[$child].Identity)
        }
        $parts.Sort([StringComparer]::Ordinal)
        $node.Identity = '{' + ($parts -join ',') + '}'
    } elseif ($kind -eq 'Sequence') {
        for ($i = 0; $i -lt $Yaml.Children.Count; $i++) {
            $child = "$At/$i"
            $item = $Yaml.Children[$i]
            $node.Children.Add($child)
            Add-SourceNode $Document $item $Value[$i] $child (Get-ChildRole $Role $i $item.NodeType) $Category $item.Start.Line $false
            $parts.Add($Document.Nodes[$child].Identity)
        }
        $node.Identity = '[' + ($parts -join ',') + ']'
    } else { throw "Unsupported YAML node $kind at '$At'." }

    # RepresentationModel marks a collection's opening token, not its last child.
    foreach ($child in $node.Children) {
        $source.EndLine = [Math]::Max($source.EndLine, $Document.Nodes[$child].Source.EndLine)
    }
}

function Initialize-SourceDocument {
    param($Document)
    $Document.Nodes = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal)
    $Document.Lines = [string[]]@()
    if (!$Document.Present) { return }
    try {
        $value = yayaml\ConvertFrom-Yaml -InputObject $Document.Text -NoEnumerate -ErrorAction Stop
        $moduleRoot = (Get-Module -Name yayaml).ModuleBase + [IO.Path]::DirectorySeparatorChar
        $assembly = @([AppDomain]::CurrentDomain.GetAssemblies() | Where-Object {
            $_.GetName().Name -eq 'YamlDotNet' -and $_.Location.StartsWith($moduleRoot, [StringComparison]::OrdinalIgnoreCase)
        })
        if ($assembly.Count -ne 1) { throw 'Cannot locate the YamlDotNet source parser shipped with yayaml.' }
        $stream = [Activator]::CreateInstance($assembly[0].GetType('YamlDotNet.RepresentationModel.YamlStream', $true))
        $reader = [IO.StringReader]::new($Document.Text)
        try { $stream.Load($reader) } finally { $reader.Dispose() }
        if ($stream.Documents.Count -ne 1) { throw 'Expected one YAML document.' }
        $root = $stream.Documents[0].RootNode
        if ($root.NodeType -ne 'Mapping' -and $value -isnot [bool]) { throw 'Expected an object or boolean schema.' }
        $Document.Lines = [regex]::Split($Document.Text, '\r\n|\n|\r')
        if ($Document.Lines[-1] -eq '') {
            $Document.Lines = [string[]]$Document.Lines[0..($Document.Lines.Length-2)]
        }
        Add-SourceNode $Document $root $value '' 'Schema' 'Validation' $root.Start.Line $false
    } catch { throw "Cannot compare '$($Document.Label)': $_" }
}

function Get-NodeSide {
    param($Node)
    if ($null -eq $Node) { return [ordered]@{ Present = $false } }
    return [ordered]@{ Present = $true; Value = $Node.Value; Source = $Node.Source }
}

function Compare-EnumHover {
    param([string]$At, $Findings)
    $bySide = foreach ($doc in @($left, $right)) {
        $map = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal)
        $choices = $doc.Nodes["$At/enum"]
        $hovers = $doc.Nodes["$At/markdownEnumDescriptions"]
        if ($null -ne $hovers -and ($hovers.Kind -ne 'Sequence' -or $null -eq $choices -or
            $choices.Children.Count -ne $hovers.Children.Count)) {
            $Findings.Add([ordered]@{ Pointer = $At; Finding = 'CountMismatch'; File = $doc.Label
                ChoiceCount = if ($choices) { $choices.Children.Count } else { 0 }
                HoverCount = $hovers.Children.Count })
        }
        if ($null -ne $choices) {
            for ($i = 0; $i -lt $choices.Children.Count; $i++) {
                $entry = $doc.Nodes[$choices.Children[$i]]
                if ($map.ContainsKey($entry.Identity)) {
                    $Findings.Add([ordered]@{ Pointer = "$At/enum/$i"; Finding = 'DuplicateValue'; File = $doc.Label })
                    continue
                }
                $map.Add($entry.Identity, @{ Value = $entry.Value; Index = $i; Hover = $doc.Nodes["$At/markdownEnumDescriptions/$i"] })
            }
        }
        ,$map
    }
    $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($id in @($bySide[0].Keys) + @($bySide[1].Keys)) {
        if (!$seen.Add($id)) { continue }
        $a = $bySide[0][$id]
        $b = $bySide[1][$id]
        $kinds = @(
            if (!$a) { 'Added' } elseif (!$b) { 'Removed' } else {
                if ($a.Index -ne $b.Index) { 'IndexChanged' }
                if (![string]::Equals($a.Hover.Identity, $b.Hover.Identity, [StringComparison]::Ordinal)) { 'HoverChanged' }
            }
        )
        if ($kinds.Count) {
            $Findings.Add([ordered]@{ Pointer = $At; Value = if ($a) { $a.Value } else { $b.Value }
                Findings = $kinds; ReferenceIndex = $a.Index; DifferenceIndex = $b.Index
                ReferenceHover = Get-NodeSide $a.Hover; DifferenceHover = Get-NodeSide $b.Hover })
        }
    }
}

function Compare-SourceNode {
    param([string]$At)
    $a = $left.Nodes[$At]
    $b = $right.Nodes[$At]
    $node = if ($null -ne $a) { $a } else { $b }
    if ($node.Role -eq 'Schema' -and ($left.Nodes.ContainsKey("$At/markdownEnumDescriptions") -or
        $right.Nodes.ContainsKey("$At/markdownEnumDescriptions"))) { Compare-EnumHover $At $findings }

    $change = if (!$a) { 'Added' } elseif (!$b) { 'Removed' } elseif ($a.Kind -cne $b.Kind) { 'Replaced' }
    elseif ($a.Kind -eq 'Scalar') {
        if (![string]::Equals($a.Identity, $b.Identity, [StringComparison]::Ordinal)) { 'Replaced' }
        elseif ($a.Source.ScalarStyle -cne $b.Source.ScalarStyle -or $a.Source.Indicator -cne $b.Source.Indicator) { 'ScalarStyle' }
    } elseif ($a.Kind -eq 'Sequence' -and $At -cmatch '/(?:enum|markdownEnumDescriptions)$' -and
        ![string]::Equals($a.Identity, $b.Identity, [StringComparison]::Ordinal) -and
        $left.Nodes[$At.Substring(0,$At.LastIndexOf('/'))].Role -eq 'Schema') {
        # Report these arrays as units; the per-value findings describe movement without cascading replacements.
        'Replaced'
    } else {
        $children = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
        foreach ($child in @($a.Children.ToArray()) + @($b.Children.ToArray())) {
            if ($children.Add($child)) { Compare-SourceNode $child }
        }
    }
    if ($change) {
        $changes.Add([ordered]@{ Pointer = $At; Category = if ($change -eq 'ScalarStyle') { 'SourceStyle' } else { $node.Category }
            Change = $change; Reference = Get-NodeSide $a; Difference = Get-NodeSide $b; HunkIds = @() })
    }
}

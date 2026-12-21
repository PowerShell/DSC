# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.
#requires -Version 7.5

<#
.SYNOPSIS
Checks the mechanical Markdown conventions for DSC schema release notes.
.DESCRIPTION
Reads only the supplied notes and checks relative targets from each note's own directory.
Uses PowerShell's bundled Markdown parser. Does not rewrite, fetch URLs, verify fragments,
judge wording, or check claims about DSC releases.
.PARAMETER Path
One or more literal paths to Markdown files in the checkout or snapshot to inspect.
.OUTPUTS
One report with Outcome (Passed or Failed), FilesChecked, and Findings. Each finding has Path,
Line (one-based), Rule, and Reason. A missing or unreadable input note throws.
.EXAMPLE
& '.\.github\skills\update-schemas\tools\Test-DscSchemaReleaseNote.ps1' -Path '.\schemas\updates\v3.2.1.md'
#>
[CmdletBinding()]
param([Parameter(Mandatory)][ValidateNotNullOrEmpty()][string[]]$Path)

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName Markdig.Signed
$builder = [Markdig.MarkdownPipelineBuilder]::new()
$null = [Markdig.MarkdownExtensions]::UsePreciseSourceLocation($builder)
$null = [Markdig.MarkdownExtensions]::UsePipeTables($builder, $null)
$pipeline = $builder.Build()
$findings = [Collections.Generic.List[object]]::new()

function Add-Finding ([int]$Line, [string]$Rule, [string]$Reason) {
    $findings.Add([pscustomobject]@{Path=$file.FullName; Line=$Line; Rule=$Rule; Reason=$Reason})
}

foreach ($inputPath in $Path) {
    $file = Get-Item -LiteralPath $inputPath
    if ($file -isnot [IO.FileInfo] -or $file.Extension -ine '.md') {
        throw "Expected a Markdown file: '$inputPath'."
    }
    $lines = [IO.File]::ReadAllLines($file.FullName, [Text.UTF8Encoding]::new($false, $true))
    $text = $lines -join "`n"

    # Markdown normally treats an unresolved reference as plain text. Supply temporary definitions
    # so the parser locates explicit uses and bare numbered references, but still ignores code.
    $labels = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($match in [regex]::Matches($text, '(?:\]\[(?<id>[^\[\]\\\r\n]{1,999})|\[(?<id>[0-9]+))\]')) {
        $null = $labels.Add($match.Groups['id'].Value)
    }
    $prefix = ($labels | ForEach-Object { "[$_]: #`n" }) -join ''
    $offset = $labels.Count
    if ($offset) { $prefix += "`n"; $offset++ }
    $source = $prefix + $text
    $doc = [Markdig.Markdown]::Parse($source, $pipeline)
    $nodes = @([Markdig.Syntax.MarkdownObjectExtensions]::Descendants($doc) |
        Where-Object { $_.Line -ge $offset })
    $definitions = @($nodes | Where-Object { $_ -is [Markdig.Syntax.LinkReferenceDefinition] } |
        Sort-Object { $_.Span.Start })
    $defined = @{}
    $definitionLines = @{}
    foreach ($def in $definitions) {
        $id = $def.Label
        $line = $def.Line - $offset + 1
        $last = $line + [regex]::Matches($source.Substring($def.Span.Start, $def.Span.Length), "`n").Count
        for ($i=$line; $i -le $last; $i++) { $definitionLines[$i] = $true }
        if ($defined.ContainsKey($id)) {
            Add-Finding $line 'DuplicateDefinition' "[$id] was already defined on line $($defined[$id])."
        } else { $defined[$id] = $line }
        $url = $def.Url
        if ($url -match '^(?:[\\/]|[a-z]:|file:)') {
            Add-Finding $line 'RelativeTargetRequired' "Use a relative path for [$id]: '$url'."
        } elseif ($url -notmatch '^[a-z][a-z0-9+.-]*:') {
            $local = [uri]::UnescapeDataString(($url -split '[?#]', 2)[0])
            if ($local -match '^(?:[\\/]|[a-z]:)') {
                Add-Finding $line 'RelativeTargetRequired' "Use a relative path for [$id]: '$url'."
            } elseif ($local -and !(Test-Path -LiteralPath (Join-Path $file.DirectoryName $local))) {
                Add-Finding $line 'MissingLocalTarget' "Reference [$id] points to '$url', which does not exist."
            }
        }
    }

    $uses = [Collections.Generic.List[string]]::new()
    $seen = @{}
    $proseStart = @{}
    $hardBreak = @{}
    $atomic = @{}
    foreach ($node in $nodes) {
        $line = $node.Line - $offset + 1
        if ($node -is [Markdig.Syntax.ParagraphBlock]) {
            $count = [regex]::Matches($source.Substring($node.Span.Start, $node.Span.Length), "`n").Count
            for ($i=$line; $i -le $line+$count; $i++) { $proseStart[$i] = 0 }
            # Use source offsets, not display columns: a quote or list prefix may contain tabs.
            foreach ($inline in $node.Inline) {
                if ($null -eq $inline.PreviousSibling -or
                    $inline.PreviousSibling -is [Markdig.Syntax.Inlines.LineBreakInline]) {
                    $start = $inline.Span.Start - $doc.LineStartIndexes[$inline.Line]
                    $proseStart[$inline.Line - $offset + 1] = $start
                }
            }
        } elseif ($node -is [Markdig.Syntax.Inlines.LineBreakInline] -and $node.IsHard) {
            $hardBreak[$line] = $true
        } elseif ($node -is [Markdig.Syntax.Inlines.LinkInline] -or
            $node -is [Markdig.Syntax.Inlines.AutolinkInline] -or $node -is [Markdig.Syntax.Inlines.CodeInline]) {
            if ($node -is [Markdig.Syntax.Inlines.LinkInline]) {
                $id = $node.Label
                if ($null -eq $node.Reference) {
                    Add-Finding $line 'NumberedReferenceRequired' 'Use a numbered reference instead of an inline link.'
                } elseif ($node.IsShortcut -and $id -notmatch '^[0-9]+$' -and !$defined.ContainsKey($id)) {
                    continue # An artificial definition must not turn a literal [word] into a link.
                } elseif (!$seen.ContainsKey($id)) {
                    $seen[$id] = $true
                    $uses.Add($id)
                    $expected = $uses.Count.ToString('D2', [Globalization.CultureInfo]::InvariantCulture)
                    if ($id -cne $expected) {
                        Add-Finding $line 'ReferenceNumber' "First use of [$id] should be [$expected]."
                    }
                    if (!$defined.ContainsKey($id)) {
                        Add-Finding $line 'MissingDefinition' "No definition for [$id]."
                    }
                }
            } elseif ($node -is [Markdig.Syntax.Inlines.AutolinkInline]) {
                Add-Finding $line 'NumberedReferenceRequired' 'Use a numbered reference instead of an autolink.'
            }
            $token = $source.Substring($node.Span.Start, $node.Span.Length)
            if ($node -is [Markdig.Syntax.Inlines.LinkInline] -and $null -ne $node.Reference -and
                $token.Contains("`n")) {
                Add-Finding $line 'SplitReferenceLink' "Keep reference link [$id] on one source line."
            }
            if (!$atomic.ContainsKey($line)) { $atomic[$line] = [Collections.Generic.List[string]]::new() }
            $atomic[$line].Add($token)
        }
    }

    $lastContent = $lines.Count
    while ($lastContent -gt 0 -and
        (!$lines[$lastContent-1].Trim() -or $definitionLines.ContainsKey($lastContent))) { $lastContent-- }
    $orderedUses = @($uses | Where-Object { $defined.ContainsKey($_) })
    $index = 0
    foreach ($def in $definitions) {
        $id = $def.Label
        $line = $def.Line - $offset + 1
        if ($line -lt $lastContent) { Add-Finding $line 'DefinitionBlock' "Move [$id] to the closing definitions." }
        if ($defined[$id] -ne $line) { continue }
        if (!$seen.ContainsKey($id)) { Add-Finding $line 'UnusedDefinition' "No reference uses [$id]." }
        else {
            $expected = $orderedUses[$index++]
            if ($id -cne $expected) {
                Add-Finding $line 'ReferenceOrder' "Expected definition [$expected] here, found [$id]."
            }
        }
    }
    for ($i=0; $i -lt $lines.Count; $i++) {
        $s = $lines[$i]
        $line = $i + 1
        if ($s -match '([ \t]+)$' -and !($hardBreak[$line] -and $Matches[1] -match '^ {2,}$')) {
            Add-Finding $line 'TrailingWhitespace' 'Remove trailing whitespace; this is not a Markdown hard break.'
        }
        if (!$proseStart.ContainsKey($line) -or $s.Length -le 100) { continue }
        $prefixLength = $proseStart[$line]
        $body = $s.Substring($prefixLength).TrimEnd()
        if ($body -match '^https?://\S+$') { continue }
        $intact = $false
        foreach ($token in $atomic[$line]) {
            if ($prefixLength + $token.Length -gt 100 -and $body.StartsWith($token, [StringComparison]::Ordinal) -and
                $body.Substring($token.Length) -match '^[.,;:!?]*$') { $intact = $true; break }
        }
        if (!$intact) { Add-Finding $line 'ProseWidth' "Wrap this $($s.Length)-character line at 100 characters." }
    }
}
[pscustomobject]@{
    Outcome = if ($findings.Count) { 'Failed' } else { 'Passed' }
    FilesChecked = $Path.Count
    Findings = @($findings | Sort-Object Path, Line, Rule)
}

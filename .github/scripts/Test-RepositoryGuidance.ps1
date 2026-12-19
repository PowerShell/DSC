# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

#Requires -Modules YaYaml

<#
.SYNOPSIS
Validates repository instruction and skill metadata, links, and review routing.
.DESCRIPTION
Checks guidance under .github without compiling DSC. Local inline links and reference definitions
outside fenced code blocks must resolve. External URLs and fragments are not validated.
.PARAMETER RepositoryRoot
Root of the repository to validate. Defaults to the repository containing this script.
.EXAMPLE
./.github/scripts/Test-RepositoryGuidance.ps1
.OUTPUTS
System.String
.NOTES
Requires the repository-standard YaYaml module. Throws when guidance is invalid.
#>
[CmdletBinding()]
param(
    [ValidateNotNullOrEmpty()]
    [string]$RepositoryRoot = (Join-Path $PSScriptRoot '../..')
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

function Get-GuidanceHeader {
    param(
        [string]$Content,
        [string]$Path
    )

    if ($Content -notmatch '(?s)\A---\r?\n(?<yaml>.*?)\r?\n---(?:\r?\n|\z)') {
        throw "${Path}: YAML frontmatter is required."
    }

    try {
        $metadata = YaYaml\ConvertFrom-Yaml -InputObject $Matches.yaml -ErrorAction Stop
    } catch {
        throw "${Path}: Invalid YAML frontmatter: $_"
    }
    if ($metadata -isnot [System.Collections.IDictionary]) {
        throw "${Path}: Frontmatter must be a YAML mapping."
    }
    return $metadata
}

$root = (Resolve-Path -LiteralPath $RepositoryRoot).Path
$github = Join-Path $root '.github'
$skills = Join-Path $github 'skills'
$reviewDirectory = Join-Path $skills 'code-review'
$reviewSkill = Join-Path $reviewDirectory 'SKILL.md'
$files = @(
    Get-Item -LiteralPath (Join-Path $github 'copilot-instructions.md')
    Get-ChildItem -LiteralPath (Join-Path $github 'instructions') -Filter '*.md' -Recurse -File
    Get-ChildItem -LiteralPath $skills -Filter '*.md' -Recurse -File
)
$errors = [System.Collections.Generic.List[string]]::new()
$linksByFile = @{}

foreach ($file in $files) {
    $content = Get-Content -LiteralPath $file.FullName -Raw
    if ($file.Name -ceq 'SKILL.md') {
        $metadata = Get-GuidanceHeader -Content $content -Path $file.FullName
        $name = $metadata['name']
        if ($name -isnot [string] -or $name -cnotmatch '^[a-z0-9]+(?:-[a-z0-9]+)*$' -or
            $name -cne $file.Directory.Name) {
            $errors.Add("$($file.FullName): Skill name must match its lowercase, hyphenated directory name.")
        }
        if ($metadata['description'] -isnot [string] -or
            [string]::IsNullOrWhiteSpace($metadata['description'])) {
            $errors.Add("$($file.FullName): Skill description must be a nonempty string.")
        }
    } elseif ($file.Name.EndsWith('.instructions.md')) {
        $metadata = Get-GuidanceHeader -Content $content -Path $file.FullName
        if ($metadata['applyTo'] -isnot [string] -or
            [string]::IsNullOrWhiteSpace($metadata['applyTo']) -or
            @($metadata['applyTo'] -split ',' | Where-Object { [string]::IsNullOrWhiteSpace($_) }).Count) {
            $errors.Add("$($file.FullName): applyTo must contain nonempty, comma-separated path patterns.")
        }
    }

    $links = [System.Collections.Generic.List[string]]::new()
    $targets = [System.Collections.Generic.List[string]]::new()
    $html = (Microsoft.PowerShell.Utility\ConvertFrom-Markdown -InputObject $content).Html
    foreach ($link in [regex]::Matches($html, '<(?:a|img)\b[^>]*?\s(?:href|src)="(?<target>[^"]*)"')) {
        $targets.Add([System.Net.WebUtility]::HtmlDecode($link.Groups['target'].Value))
    }

    # Also validate unused reference definitions, which do not appear in rendered HTML.
    $fenceCharacter = $null
    $fenceLength = 0
    foreach ($line in ($content -split '\r?\n')) {
        if ($line -match '^\s{0,3}(?<fence>`{3,}|~{3,})(?<info>.*)$') {
            $marker = $Matches.fence
            if ($null -eq $fenceCharacter) {
                $fenceCharacter = $marker[0]
                $fenceLength = $marker.Length
            } elseif ($marker[0] -eq $fenceCharacter -and $marker.Length -ge $fenceLength -and
                [string]::IsNullOrWhiteSpace($Matches.info)) {
                $fenceCharacter = $null
            }
            continue
        }
        if ($null -ne $fenceCharacter) {
            continue
        }

        if ($line -match '^\s{0,3}\[[^\]\r\n]+\]:\s*(?<target><[^>\r\n]+>|\S+)') {
            $targets.Add($Matches.target.Trim([char[]]'<>'))
        }
    }
    foreach ($target in ($targets | Select-Object -Unique)) {
        if ($target -match '^(?:[a-zA-Z][a-zA-Z0-9+.-]*:|//|#)') {
            continue
        }
        $path = [uri]::UnescapeDataString(($target -split '[?#]', 2)[0])
        if ([string]::IsNullOrEmpty($path)) {
            continue
        }
        $basePath = $path.StartsWith('/') ? $root : $file.DirectoryName
        $resolvedPath = [System.IO.Path]::GetFullPath((Join-Path $basePath $path.TrimStart('/')))
        if (-not (Test-Path -LiteralPath $resolvedPath)) {
            $errors.Add("$($file.FullName): Broken local link '$target'.")
        }
        $links.Add($resolvedPath)
    }
    $linksByFile[$file.FullName] = $links
}

if (-not (Test-Path -LiteralPath $reviewSkill -PathType Leaf)) {
    $errors.Add("${reviewSkill}: Review skill is required.")
} else {
    foreach ($area in (Get-ChildItem -LiteralPath $reviewDirectory -Filter '*.instructions.md' -File)) {
        if ($linksByFile[$reviewSkill] -cnotcontains $area.FullName) {
            $errors.Add("$($area.FullName): Review area must be linked from code-review/SKILL.md; its applyTo defines routing.")
        }
    }
}

if ($errors.Count -gt 0) {
    throw "Repository guidance validation failed:`n$($errors -join "`n")"
}

"Validated $($files.Count) repository guidance files."

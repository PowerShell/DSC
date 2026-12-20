# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

Describe 'Repository guidance validation' {
    BeforeAll {
        $checker = Join-Path -Path $PSScriptRoot -ChildPath '..' -AdditionalChildPath '.github', 'scripts', 'Test-RepositoryGuidance.ps1'
        $validSkill = @'
---
name: code-review
description: |
  Review DSC changes.
---
# Code review

[Engine](./engine.instructions.md)
[Reference][guide]
[Website](https://example.com/not-checked)
[Section](#not-checked)

[guide]: ../../instructions/guide.md

````markdown
```json
{}
```
[Template](./not-a-real-file.md)
````

~~~markdown
[Another template](./also-not-real.md)
~~~
'@
    }

    BeforeEach {
        $fixture = Join-Path $TestDrive ([guid]::NewGuid().ToString())
        $areaDirectory = Join-Path -Path $fixture -ChildPath '.github' -AdditionalChildPath 'skills', 'code-review'
        $instructionDirectory = Join-Path -Path $fixture -ChildPath '.github' -AdditionalChildPath 'instructions'
        $null = New-Item -ItemType Directory -Path $areaDirectory, $instructionDirectory -Force
        $skillPath = Join-Path $areaDirectory 'SKILL.md'
        Set-Content -LiteralPath $skillPath -Value $validSkill
        Set-Content -LiteralPath (Join-Path $areaDirectory 'engine.instructions.md') -Value @'
---
applyTo: 'lib/**'
description: Engine review.
---
# Engine
'@
        Set-Content -LiteralPath (Join-Path $instructionDirectory 'guide.md') -Value '# Build guide'
        Set-Content -LiteralPath (Join-Path -Path $fixture -ChildPath '.github' -AdditionalChildPath 'copilot-instructions.md') -Value @'
# Guidance
[Review](./skills/code-review/SKILL.md)
'@
    }

    It 'Accepts valid metadata and local links while ignoring external URLs, fragments, and fenced examples' {
        { & $checker -RepositoryRoot $fixture | Out-Null } | Should -Not -Throw
    }

    It 'Validates the actual repository guidance' {
        { & $checker | Out-Null } | Should -Not -Throw
    }

    It 'Rejects invalid skill metadata: <Case>' -ForEach @(
        @{ Case = 'missing name'; Metadata = 'description: Review changes.'; Expected = '*Skill name*' }
        @{ Case = 'mismatched name'; Metadata = "name: wrong-name`ndescription: Review changes."; Expected = '*Skill name*' }
        @{ Case = 'missing description'; Metadata = 'name: code-review'; Expected = '*Skill description*' }
        @{ Case = 'non-string description'; Metadata = "name: code-review`ndescription: [review]"; Expected = '*Skill description*' }
        @{ Case = 'malformed YAML'; Metadata = 'name: [unclosed'; Expected = '*Invalid YAML frontmatter*' }
    ) {
        Set-Content -LiteralPath $skillPath -Value "---`n$Metadata`n---`n# Review"

        { & $checker -RepositoryRoot $fixture } | Should -Throw $Expected
    }

    It 'Rejects invalid frontmatter: <Case>' -ForEach @(
        @{ Case = 'missing'; Content = '# Review'; Expected = '*YAML frontmatter is required*' }
        @{ Case = 'sequence'; Content = "---`n- code-review`n---"; Expected = '*Frontmatter must be a YAML mapping*' }
        @{ Case = 'scalar'; Content = "---`ncode-review`n---"; Expected = '*Frontmatter must be a YAML mapping*' }
    ) {
        Set-Content -LiteralPath $skillPath -Value $Content

        { & $checker -RepositoryRoot $fixture } | Should -Throw $Expected
    }

    It 'Rejects a broken <Style> local link' -ForEach @(
        @{ Style = 'inline'; Link = '[Missing](./missing.md)' }
        @{ Style = 'reference'; Link = '[missing]: ./missing.md' }
    ) {
        Add-Content -LiteralPath $skillPath -Value $Link

        { & $checker -RepositoryRoot $fixture } | Should -Throw "*Broken local link './missing.md'*"
    }

    It 'Checks links after a closing fence and resolves encoded paths relative to their document' {
        Set-Content -LiteralPath (Join-Path $instructionDirectory 'with spaces.md') -Value '# Guide'
        Add-Content -LiteralPath $skillPath -Value '[Guide](../../instructions/with%20spaces.md#section)'
        { & $checker -RepositoryRoot $fixture | Out-Null } | Should -Not -Throw

        Remove-Item -LiteralPath (Join-Path $instructionDirectory 'with spaces.md')
        { & $checker -RepositoryRoot $fixture } | Should -Throw '*Broken local link*with%20spaces.md*'
    }

    It 'Ignores inline code links: <Example>' -ForEach @(
        @{ Example = '`[Example](./placeholder.md)`' }
        @{ Example = '``[Example](./placeholder.md) with `inside` ticks``' }
    ) {
        Add-Content -LiteralPath $skillPath -Value "$Example [Real](../../instructions/guide.md)"

        { & $checker -RepositoryRoot $fixture | Out-Null } | Should -Not -Throw
    }

    It 'Resolves balanced link destinations: <Link>' -ForEach @(
        @{ Link = '[Guide](../../instructions/guide(v2).md)' }
        @{ Link = '[Guide](../../instructions/guide(v2).md "Guide")' }
        @{ Link = "[Guide](../../instructions/guide(v2).md 'Guide')" }
        @{ Link = '[Guide](../../instructions/guide(v2).md (Guide))' }
    ) {
        Set-Content -LiteralPath (Join-Path $instructionDirectory 'guide(v2).md') -Value '# Guide'
        Add-Content -LiteralPath $skillPath -Value $Link

        { & $checker -RepositoryRoot $fixture | Out-Null } | Should -Not -Throw
    }

    It 'Rejects a broken link with <Title> title delimiters' -ForEach @(
        @{ Title = 'double-quoted'; Link = '[Guide](./missing.md "Guide")' }
        @{ Title = 'single-quoted'; Link = "[Guide](./missing.md 'Guide')" }
        @{ Title = 'parenthesized'; Link = '[Guide](./missing.md (Guide))' }
    ) {
        Add-Content -LiteralPath $skillPath -Value $Link

        { & $checker -RepositoryRoot $fixture } | Should -Throw "*Broken local link './missing.md'*"
    }

    It 'Rejects invalid routing patterns: <Case>' -ForEach @(
        @{ Case = 'missing'; Metadata = 'description: Engine review.' }
        @{ Case = 'non-string'; Metadata = 'applyTo: [lib/**]' }
        @{ Case = 'empty'; Metadata = "applyTo: ''" }
        @{ Case = 'empty segment'; Metadata = "applyTo: 'lib/**,,dsc/**'" }
        @{ Case = 'leading empty segment'; Metadata = "applyTo: ',lib/**'" }
        @{ Case = 'trailing whitespace segment'; Metadata = "applyTo: 'lib/**, '" }
    ) {
        Set-Content -LiteralPath (Join-Path $areaDirectory 'engine.instructions.md') -Value "---`n$Metadata`n---`n# Engine"

        { & $checker -RepositoryRoot $fixture } | Should -Throw '*applyTo must contain*'
    }

    It 'Rejects a missing review skill even without a broken link to it' {
        Set-Content -LiteralPath (Join-Path -Path $fixture -ChildPath '.github' -AdditionalChildPath 'copilot-instructions.md') -Value '# Guidance'
        Remove-Item -LiteralPath $skillPath

        { & $checker -RepositoryRoot $fixture } | Should -Throw '*Review skill is required*'
    }

    It 'Rejects a new review area omitted from the skill index' {
        Set-Content -LiteralPath (Join-Path $areaDirectory 'new-area.instructions.md') -Value @'
---
applyTo: 'resources/**'
description: New area.
---
# New area
'@
        { & $checker -RepositoryRoot $fixture } | Should -Throw '*Review area must be linked*'
    }
}

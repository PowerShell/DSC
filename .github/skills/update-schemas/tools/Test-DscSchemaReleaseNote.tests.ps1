# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

Describe 'Test-DscSchemaReleaseNote' {
    BeforeAll {
        $script:tool = Join-Path $PSScriptRoot 'Test-DscSchemaReleaseNote.ps1'
        $script:release = Join-Path $PSScriptRoot '..\..\..\..\schemas\updates\v3.2.1.md'
    }

    BeforeEach {
        $script:note = Join-Path $TestDrive 'v1.0.0.md'
    }

    It 'accepts an unchanged historical release note' {
        $result = & $tool -Path $release
        $result.Outcome | Should -BeExactly 'Passed'
        $result.FilesChecked | Should -Be 1
        $result.Findings | Should -HaveCount 0
    }

    It 'reports a one-character target typo at its definition, even in a batch' {
        [IO.File]::WriteAllText((Join-Path $TestDrive 'guide.md'), '# Guide')
        $lines = @('# DSC v1.0.0 schema updates', '', 'See [the guide][01].', '', '[01]: guide.md')
        [IO.File]::WriteAllLines($note, $lines)
        (& $tool -Path $note).Outcome | Should -BeExactly 'Passed'

        $lines[-1] = '[01]: guido.md'
        [IO.File]::WriteAllLines($note, $lines)
        $result = & $tool -Path @($release, $note)
        $result.Outcome | Should -BeExactly 'Failed'
        $result.FilesChecked | Should -Be 2
        $result.Findings | Should -HaveCount 1
        $result.Findings[0].Rule | Should -BeExactly 'MissingLocalTarget'
        $result.Findings[0].Line | Should -Be 5
        $result.Findings[0].Path | Should -BeExactly $note
        $result.Findings[0].Reason | Should -Match 'guido\.md'
    }

    It 'checks definition order without treating code or repeated uses as new references' {
        $lines = @(
            'Example: `[ignored][77]`. Read [one][01], [two][02], then [one][01] again.'
            ''
            '```markdown'
            '[ignored][88]'
            '[88]: missing.md'
            '```'
            ''
            '[01]: https://example.invalid/one'
            '[02]: https://example.invalid/two'
        )
        [IO.File]::WriteAllLines($note, $lines)
        (& $tool -Path $note).Outcome | Should -BeExactly 'Passed'

        $lines[-2], $lines[-1] = $lines[-1], $lines[-2]
        [IO.File]::WriteAllLines($note, $lines)
        $result = & $tool -Path $note
        $result.Outcome | Should -BeExactly 'Failed'
        ($result.Findings | Where-Object Rule -CEQ 'ReferenceOrder').Line | Should -Contain 8
    }

    It 'reports <Rule> at its source line for <Case>' -ForEach @(
        @{Case='missing'; Lines=@('See [a][01] and [a again][01].'); Rule='MissingDefinition'; At=1}
        @{Case='missing shorthand'; Lines=@('Ignore `[02]`; see [01].'); Rule='MissingDefinition'; At=1}
        @{Case='duplicate'; Lines=@('[a][01]', '', '[01]: #x', '[01]: #y'); Rule='DuplicateDefinition'; At=4}
        @{Case='unused'; Lines=@('[a][01]', '', '[01]: #x', '[02]: #y'); Rule='UnusedDefinition'; At=4}
        @{Case='gap'; Lines=@('[a][01]', 'and [b][03]', '', '[01]: #x', '[03]: #y'); Rule='ReferenceNumber'; At=2}
        @{Case='padding'; Lines=@('[a][1]', '', '[1]: #x'); Rule='ReferenceNumber'; At=1}
        @{Case='early definition'; Lines=@('[01]: #x', '', '[a][01]'); Rule='DefinitionBlock'; At=1}
        @{Case='inline link'; Lines=@('See [the guide](guide.md).'); Rule='NumberedReferenceRequired'; At=1}
    ) {
        [IO.File]::WriteAllLines($note, $Lines)
        $result = & $tool -Path $note
        $result.Outcome | Should -BeExactly 'Failed'
        $result.Findings | Should -HaveCount 1
        $result.Findings[0].Rule | Should -BeExactly $Rule
        $result.Findings[0].Line | Should -Be $At
    }

    It 'includes list indentation and punctuation in the 100-column boundary' {
        $prefix = '  - ' + ('word ' * 19)
        [IO.File]::WriteAllText($note, $prefix + 'x')
        (& $tool -Path $note).Outcome | Should -BeExactly 'Passed'
        [IO.File]::WriteAllText($note, $prefix + 'x.')
        $result = & $tool -Path $note
        $result.Findings | Should -HaveCount 1
        $result.Findings[0].Rule | Should -BeExactly 'ProseWidth'
        $result.Findings[0].Reason | Should -Match '101'
    }

    It 'allows a long code span alone on a quoted list line, but not extra prose' {
        $token = '`' + ('field' * 21) + '`'
        $lines = @("> - $token", ">   $token")
        [IO.File]::WriteAllLines($note, $lines)
        (& $tool -Path $note).Outcome | Should -BeExactly 'Passed'

        $lines[1] = ">   See $token"
        [IO.File]::WriteAllLines($note, $lines)
        $result = & $tool -Path $note
        $result.Findings | Should -HaveCount 1
        $result.Findings[0].Rule | Should -BeExactly 'ProseWidth'
        $result.Findings[0].Line | Should -Be 2
    }

    It 'reports the opening line of a split reference even when its number was already used' {
        $text = @(
            'See [first use][01].'
            ''
            'Read [resource path argument][01].'
            ''
            '```markdown'
            '[split example'
            'inside code][99]'
            '```'
            ''
            '[01]: #example'
        ) -join "`n"
        [IO.File]::WriteAllText($note, $text)
        (& $tool -Path $note).Outcome | Should -BeExactly 'Passed'

        [IO.File]::WriteAllText($note, $text.Replace('path argument', "path`nargument"))
        $result = & $tool -Path $note
        $result.Findings | Should -HaveCount 1
        $result.Findings[0].Rule | Should -BeExactly 'SplitReferenceLink'
        $result.Findings[0].Line | Should -Be 3
    }

    It 'allows an indivisible <Case> on its own line, but not additional words' -ForEach @(
        @{Case='URL'; Token=('https://example.invalid/' + ('x' * 100)); Suffix=@()}
        @{Case='code span'; Token=('`' + ('long name ' * 11) + 'x`'); Suffix=@()}
        @{Case='reference link'; Token=('[' + ('long name ' * 11) + 'x][01]'); Suffix=@('', '[01]: #x')}
    ) {
        [IO.File]::WriteAllLines($note, @($Token) + $Suffix)
        (& $tool -Path $note).Outcome | Should -BeExactly 'Passed'
        [IO.File]::WriteAllLines($note, @("See $Token") + $Suffix)
        $result = & $tool -Path $note
        $result.Findings | Should -HaveCount 1
        $result.Findings[0].Rule | Should -BeExactly 'ProseWidth'
    }

    It 'allows an actual hard break but not trailing blanks elsewhere' {
        [IO.File]::WriteAllLines($note, @('First  ', 'second line.', '', 'End.  '))
        $result = & $tool -Path $note
        $result.Findings | Should -HaveCount 1
        $result.Findings[0].Rule | Should -BeExactly 'TrailingWhitespace'
        $result.Findings[0].Line | Should -Be 4
    }

    It 'reports every independent finding and does not rewrite the note' {
        $text = "See [missing][01]. `n`n" + ('word ' * 20) + 'x'
        [IO.File]::WriteAllText($note, $text)
        $result = & $tool -Path $note
        $result.Findings | Should -HaveCount 3
        foreach ($finding in $result.Findings) {
            $finding.Line | Should -Be @{MissingDefinition=1; TrailingWhitespace=1; ProseWidth=3}[$finding.Rule]
        }
        [IO.File]::ReadAllText($note) | Should -BeExactly $text
    }

    It 'throws for a missing note even after checking a valid note' {
        { & $tool -Path @($release, (Join-Path $TestDrive 'absent.md')) } | Should -Throw '*absent.md*'
    }

    It 'throws for an existing note that cannot be read' {
        $stream = [IO.File]::Open($note, 'Create', 'ReadWrite', 'None')
        try {
            { & $tool -Path $note } | Should -Throw '*v1.0.0.md*'
        } finally {
            $stream.Dispose()
        }
    }
}

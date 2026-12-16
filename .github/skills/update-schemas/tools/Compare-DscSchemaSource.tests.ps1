# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.
#requires -Modules yayaml

Describe 'Compare-DscSchemaSource' {
    BeforeAll {
        $script:tool = Join-Path $PSScriptRoot 'Compare-DscSchemaSource.ps1'
        $old = (New-Item -ItemType Directory -Path "$TestDrive\reference").FullName
        $new = (New-Item -ItemType Directory -Path "$TestDrive\difference").FullName
        $script:compare = @{ ReferenceRoot = $old; DifferenceRoot = $new; Path = 'sample.yaml' }
        function Initialize-FixturePair ([string]$Before, [string]$After) {
            [IO.File]::WriteAllText((Join-Path $old 'sample.yaml'), $Before)
            [IO.File]::WriteAllText((Join-Path $new 'sample.yaml'), $After)
        }
    }

    It 'rejects invalid scope before resolving either root or remote' {
        $bad = @{ ReferenceRoot = "$TestDrive\absent"; ReferenceRemoteBranch = 'upstream/main' }
        { & $tool @bad -Path 'a.yaml','b.yaml' -Pointer '/description' } | Should -Throw '*exactly one*'
        { & $tool @bad -Path 'a.yaml' -Pointer '' -Mode RequireEqual } | Should -Throw '*Report mode*'
        { & $tool @bad -Path 'a.yaml' -Mode Report -AllowedAnnotationPointer '/title' } | Should -Throw '*parameter set*'
        { & $tool @bad -Path '..\other.yaml' } | Should -Throw '*relative YAML*'
    }

    It 'locates original scalar headers, inclusive spans and three context lines on LF and CRLF' {
        $text = "# heading`ntitle: Example`ndescription: >- # human note`n  before`nitems:`n  type: string`n  title: Item`n"
        Initialize-FixturePair $text ($text.Replace('before','after').Replace("`n","`r`n"))
        $file = (& $tool @compare -Pointer '/description').Files[0]
        $change = $file.Changes[0]
        $change.Reference.Source.StartLine | Should -Be 3
        $change.Difference.Source.EndLine | Should -Be 4
        $change.Reference.Source.Indicator | Should -BeExactly '>-'
        $change.HunkIds | Should -Contain 1
        $file.SourceHunks[0].Display | Should -Match '(?m)^\s*1\s+1\s+\|  # heading'
        $file.SourceHunks[0].Display | Should -Match '(?m)^\s*7\s+7\s+\|    title: Item'
    }

    It 'reports style-only changes without failing parsed equality' {
        $text = "title: Name`ndescription: >-`n  same`nmarkdownDescription: |2+`n  hello`n`n"
        Initialize-FixturePair $text ($text.Replace('title: Name', "title: 'Name'").Replace('>-','|-'))
        $r = & $tool @compare -Mode RequireEqual
        $r.Outcome | Should -BeExactly 'Passed'
        $r.Files[0].SourceBytesEqual | Should -BeFalse
        $r.Files[0].Changes.Count | Should -Be 2
        $c = $r.Files[0].Changes | Where-Object Pointer -CEQ /description
        $c.Change | Should -BeExactly 'ScalarStyle'
        $c.Reference.Source.ScalarStyle | Should -BeExactly 'FoldedTrimmed'
        $c.Difference.Source.ScalarStyle | Should -BeExactly 'LiteralTrimmed'
        $t = $r.Files[0].Changes | Where-Object Pointer -CEQ /title
        $t.Reference.Source.ScalarStyle | Should -BeExactly 'Inline'
        $t.Difference.Source.ScalarStyle | Should -BeExactly 'SingleQuoted'
    }

    It 'links a change deep inside a selected mapping to its source hunk' {
        $initial = "properties:`n  nested:`n    type: object`n    properties:`n      name:`n        description: old"
        Initialize-FixturePair $initial ($initial.Replace('old','new'))
        $file = (& $tool @compare -Pointer '/properties/nested').Files[0]
        $file.Changes[0].Pointer | Should -BeExactly '/properties/nested/properties/name/description'
        $file.Changes[0].HunkIds | Should -Contain 1
        $file.SourceHunks[0].Display | Should -Match '(?m)^\s*6\s+\| \+.*description: new'
    }

    It 'checks the whole document for annotation gates and does not treat property names as keywords' {
        $before = '{"required":["description"],"properties":{"description":{"type":"string","markdownDescription":"before"}}}'
        $after = $before.Replace('before','after')
        $allowed = '/properties/description/markdownDescription'
        Initialize-FixturePair $before $after
        (& $tool @compare -AllowedAnnotationPointer $allowed).Outcome | Should -BeExactly 'Passed'
        Initialize-FixturePair $before ($after.Replace('"required":["description"],',''))
        $r = & $tool @compare -AllowedAnnotationPointer $allowed
        $r.Outcome | Should -BeExactly 'Failed'
        $r.Files[0].UnexpectedPointers | Should -Contain '/required'
        { & $tool @compare -AllowedAnnotationPointer '/properties/description' } | Should -Throw '*not a named schema annotation*'
    }

    It 'preserves escaped keys, typed values, literal example data, and missing versus null' {
        Initialize-FixturePair '{"properties":{"a/b~c":{"enum":[false]}},"examples":[{"$ref":"one"}]}' `
            '{"properties":{"a/b~c":{"enum":["false"],"default":null}},"examples":[{"$ref":"two"}]}'
        $r = & $tool @compare -Pointer '/properties/a~1b~0c/enum/0'
        $r.Files[0].Changes[0].Reference.Value | Should -BeOfType ([bool])
        $r.Files[0].Changes[0].Difference.Value | Should -BeOfType ([string])
        $r = & $tool @compare -AllowedAnnotationPointer '/examples','/properties/a~1b~0c/default'
        $r.Files[0].UnexpectedPointers | Should -Contain '/properties/a~1b~0c/enum'
        $c = $r.Files[0].Changes | Where-Object Pointer -CEQ '/properties/a~1b~0c/default'
        $c.Reference.Present | Should -BeFalse
        $c.Difference.Present | Should -BeTrue
        ($null -eq $c.Difference.Value) | Should -BeTrue
    }

    It 'aligns hover wording by typed enum value rather than the old array index' {
        $before = "enum: [false, 'false', get]`nmarkdownEnumDescriptions: [flag, text, read]"
        $after = "enum: [get, false, set, 'false']`nmarkdownEnumDescriptions: [read, changed, write, text]"
        Initialize-FixturePair $before $after
        $f = (& $tool @compare).Files[0].EnumHoverFindings
        @($f | Where-Object { 'HoverChanged' -in $_.Findings }).Count | Should -Be 1
        ($f | Where-Object { 'HoverChanged' -in $_.Findings }).Value | Should -BeOfType ([bool])
        ($f | Where-Object Value -CEQ 'get').Findings | Should -Contain 'IndexChanged'
        Initialize-FixturePair $before ($after.Replace(', text]',']'))
        (& $tool @compare).Files[0].EnumHoverFindings.Finding | Should -Contain 'CountMismatch'
    }

    It 'reports a one-sided file and terminates on a missing pair or malformed YAML' {
        $params = @{ ReferenceRoot = $old; DifferenceRoot = $new; Path = 'added.yaml' }
        { & $tool @params } | Should -Throw '*absent on both*'
        [IO.File]::WriteAllText("$new\added.yaml",'type: object')
        $r = & $tool @params -Mode RequireEqual
        $r.Outcome | Should -BeExactly 'Failed'
        $r.Files[0].Changes[0].Change | Should -BeExactly 'Added'
        [IO.File]::WriteAllText("$new\added.yaml","type: object`ntype: array")
        { & $tool @params } | Should -Throw '*Cannot compare*'
    }

    It 'checks both literal move IDs and all other parsed keywords across different paths' {
        $argsForMove = @{
            DifferencePath = 'renamed.yaml'; ReferenceId = 'urn:dsc:old'; DifferenceId = 'urn:dsc:new'
        }
        $before = '{"$id":"urn:dsc:old","type":"string","examples":["a"]}'
        $after = '{"examples":["a"],"type":"string","$id":"urn:dsc:new"}'
        [IO.File]::WriteAllText("$old\sample.yaml",$before)
        [IO.File]::WriteAllText("$new\renamed.yaml",$after)
        (& $tool @compare @argsForMove).Outcome | Should -BeExactly 'Passed'

        [IO.File]::WriteAllText("$old\sample.yaml",$before.Replace('urn:dsc:old','urn:dsc:OLD'))
        [IO.File]::WriteAllText("$new\renamed.yaml",$after.Replace(',"$id":"urn:dsc:new"','').Replace('"a"','"b"'))
        $r = & $tool @compare @argsForMove
        $r.Outcome | Should -BeExactly 'Failed'
        $r.Files[0].ReferenceId.Actual | Should -BeExactly 'urn:dsc:OLD'
        $r.Files[0].DifferenceId.Actual | Should -BeNullOrEmpty
        $r.Files[0].UnexpectedPointers | Should -Contain '/$id'
        $r.Files[0].UnexpectedPointers | Should -Contain '/examples/0'
    }

    It 'rejects a wrong expected ID even if all other move checks pass (<Side>)' -ForEach @(
        @{Side='ReferenceId'}, @{Side='DifferenceId'}
    ) {
        [IO.File]::WriteAllText("$old\sample.yaml",'{"$id":"old"}')
        [IO.File]::WriteAllText("$new\renamed.yaml",'{"$id":"new"}')
        $argsForMove = @{DifferencePath='renamed.yaml'; ReferenceId='old'; DifferenceId='new'}
        $argsForMove[$Side] = 'wrong'
        $r = & $tool @compare @argsForMove
        $r.Outcome | Should -BeExactly 'Failed'
        $r.Files[0].UnexpectedPointers | Should -Contain '/$id'
    }

    It 'reads a fresh configured branch without moving caller refs, index or working files' {
        $ErrorActionPreference = 'Stop'
        function Invoke-FixtureGit {
            git @args
            if ($LASTEXITCODE -ne 0) { throw "Git fixture setup failed (exit $LASTEXITCODE)." }
        }
        $remote = "$TestDrive\remote"; $client = "$TestDrive\client"
        Invoke-FixtureGit init --quiet --template= --initial-branch=main $remote
        $source = (New-Item -ItemType Directory -Path "$remote\schemas\src").FullName
        function Add-FixtureCommit ([string]$Title) {
            [IO.File]::WriteAllText("$source\sample.yaml","title: $Title`n")
            Invoke-FixtureGit -C $remote -c core.autocrlf=false add -- schemas/src/sample.yaml
            Invoke-FixtureGit -C $remote -c user.name='Schema Test' -c user.email='test@example.invalid' -c commit.gpgSign=false `
                -c core.hooksPath="$TestDrive\no-hooks" commit --quiet -m 'Schema fixture' `
                -m 'Co-authored-by: Copilot <223556219+Copilot@users.noreply.github.com>'
            Invoke-FixtureGit -C $remote rev-parse HEAD
        }
        $cached = Add-FixtureCommit 'cached'
        Invoke-FixtureGit clone --quiet --no-local --template= --origin upstream $remote $client
        $clientRoot = "$client\schemas\src"
        [IO.File]::WriteAllText("$clientRoot\sample.yaml","title: staged`n")
        Invoke-FixtureGit -C $client -c core.autocrlf=false add -- schemas/src/sample.yaml
        [IO.File]::WriteAllText("$clientRoot\sample.yaml","title: working`n")
        $fresh = Add-FixtureCommit 'fresh'
        $params = @{ ReferenceRoot = $clientRoot; Path = 'sample.yaml'; Pointer = '/title' }
        $index = (Get-FileHash -LiteralPath "$client\.git\index").Hash
        $refs = (git -C $client show-ref --head) -join "`n"
        $r = & $tool @params -ReferenceRemoteBranch upstream/main
        $r.Reference.Commit | Should -BeExactly $fresh
        $r.Files[0].Changes[0].Difference.Value | Should -BeExactly 'working'
        $r.Files[0].Changes[0].Reference.Value | Should -BeExactly 'fresh'
        { & $tool @params -ReferenceRemoteBranch upstream/absent } | Should -Throw '*fetch failed*'
        $r = & $tool @params -ReferenceRevision refs/remotes/upstream/main -DifferenceRevision HEAD
        $r.Reference.Commit | Should -BeExactly $cached
        $r.Files[0].ParsedEqual | Should -BeTrue
        (Get-FileHash -LiteralPath "$client\.git\index").Hash | Should -BeExactly $index
        ((git -C $client show-ref --head) -join "`n") | Should -BeExactly $refs
        [IO.File]::ReadAllText("$clientRoot\sample.yaml") | Should -BeExactly "title: working`n"
    }
}

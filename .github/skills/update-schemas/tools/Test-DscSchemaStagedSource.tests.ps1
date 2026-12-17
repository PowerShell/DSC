# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

Describe 'Test-DscSchemaStagedSource' {
    BeforeAll {
        $tool = Join-Path $PSScriptRoot 'Test-DscSchemaStagedSource.ps1'
        function Invoke-FixtureGit {
            git --no-pager -C $repo @args
            if ($LASTEXITCODE -ne 0) { throw "Git fixture setup failed (exit $LASTEXITCODE)." }
        }
        function Write-SourcePair ($Name,$Text) {
            [IO.File]::WriteAllText((Join-Path $src $Name),$Text)
            [IO.File]::WriteAllText((Join-Path $tested $Name),$Text)
        }
    }
    BeforeEach {
        $parent = Join-Path $TestDrive ([guid]::NewGuid().ToString())
        $repo = Join-Path $parent 'repo'
        $src = [IO.Directory]::CreateDirectory((Join-Path $repo 'schemas\src')).FullName
        $tested = [IO.Directory]::CreateDirectory((Join-Path $parent 'tested')).FullName
        Write-SourcePair 'a file.yaml' "type: object`n"
        Write-SourcePair 'unchanged.yaml' "type: number`n"
        Invoke-FixtureGit init --quiet --template=
        Invoke-FixtureGit config core.autocrlf false
        Invoke-FixtureGit config user.name 'Schema Test'
        Invoke-FixtureGit config user.email 'test@example.invalid'
        Invoke-FixtureGit config commit.gpgSign false
        Invoke-FixtureGit config core.hooksPath (Join-Path $parent 'no-hooks')
        [IO.File]::WriteAllText((Join-Path $repo '.gitattributes'),"*.yaml text`n")
        Invoke-FixtureGit add -- '.gitattributes' 'schemas/src'
        Invoke-FixtureGit commit --quiet -m 'Baseline fixture' -m 'Co-authored-by: Copilot <223556219+Copilot@users.noreply.github.com>'
        $params = @{RepositoryRoot=$repo; ExpectedParent=(Invoke-FixtureGit rev-parse HEAD); TestedSourceRoot=$tested}
    }

    It 'checks a mixed staged commit and Git text normalization without using unstaged files or touching the index' {
        Write-SourcePair 'a file.yaml' "# revised`r`ntype: object`r`n"
        Write-SourcePair 'new.yaml' "type: boolean`n"
        Invoke-FixtureGit add -- 'schemas/src'
        [IO.File]::WriteAllText((Join-Path $src 'a file.yaml'),'an unrelated unstaged edit')
        $index = Join-Path $repo '.git\index'
        $before = (Get-FileHash -LiteralPath $index).Hash
        $r = & $tool @params
        $r.Outcome | Should -BeExactly 'Passed'
        $r.Summary.TestedSources | Should -Be 3
        $r.Summary.Normalized | Should -Be 1
        $r.Summary.Additions | Should -Be 1
        $r.Summary.Modifications | Should -Be 1
        (Get-FileHash -LiteralPath $index).Hash | Should -BeExactly $before
    }

    It 'reports stale staged contents even when the working file looks like the tested snapshot' {
        Write-SourcePair 'a file.yaml' "type: string`n"
        Invoke-FixtureGit add -- 'schemas/src/a file.yaml'
        Write-SourcePair 'a file.yaml' 'type: string'
        $r = & $tool @params
        $r.Outcome | Should -BeExactly 'Failed'
        ($r.Findings | Where-Object Check -EQ 'ContentMismatch').Path | Should -BeExactly 'schemas/src/a file.yaml'
    }

    It 'does not excuse different line endings when the staged attributes disable text conversion' {
        [IO.File]::WriteAllText((Join-Path $repo '.gitattributes'),"*.yaml -text`n")
        Invoke-FixtureGit add -- '.gitattributes'
        Invoke-FixtureGit commit --quiet -m 'Disable text conversion in fixture' -m 'Co-authored-by: Copilot <223556219+Copilot@users.noreply.github.com>'
        $params.ExpectedParent=Invoke-FixtureGit rev-parse HEAD
        Write-SourcePair 'a file.yaml' "type: integer`n"
        Invoke-FixtureGit add -- 'schemas/src/a file.yaml'
        [IO.File]::WriteAllText((Join-Path $tested 'a file.yaml'),"type: integer`r`n")
        [IO.File]::WriteAllText((Join-Path $repo '.gitattributes'),"*.yaml text`n")
        (& $tool @params).Findings.Check | Should -Contain 'ContentMismatch'
    }

    It 'rejects a wrong path despite matching counts and reports a staged path outside the source tree' {
        [IO.File]::WriteAllText((Join-Path $tested 'expected.yaml'),'type: string')
        [IO.File]::WriteAllText((Join-Path $src 'instead.yaml'),'type: string')
        [IO.File]::WriteAllText((Join-Path $repo 'unrelated.txt'),'unrelated')
        Invoke-FixtureGit add -- 'schemas/src/instead.yaml' 'unrelated.txt'
        $r = & $tool @params
        $r.Summary.IndexedSources | Should -Be $r.Summary.TestedSources
        ($r.Findings | Where-Object Check -EQ 'MissingIndexedPath').Path | Should -BeExactly 'schemas/src/expected.yaml'
        ($r.Findings | Where-Object Check -EQ 'UntestedIndexedPath').Path | Should -BeExactly 'schemas/src/instead.yaml'
        ($r.Findings | Where-Object Check -EQ 'UnexpectedStagedPath').Path | Should -BeExactly 'unrelated.txt'
    }

    It 'rejects a deletion even if absent from the snapshot, and rejects a staged mode change' {
        Invoke-FixtureGit rm --quiet -- 'schemas/src/unchanged.yaml'
        Remove-Item -LiteralPath (Join-Path $tested 'unchanged.yaml')
        Invoke-FixtureGit update-index --chmod=+x -- 'schemas/src/a file.yaml'
        $r = & $tool @params
        $r.Findings.Check | Should -Contain 'UnsupportedChange'
        $r.Findings.Check | Should -Contain 'UnexpectedMode'
    }

    It 'does not treat an intent-to-add as committable, and stops if HEAD is no longer the approved parent' {
        Write-SourcePair 'planned.yaml' 'type: object'
        Invoke-FixtureGit add -N -- 'schemas/src/planned.yaml'
        $r = & $tool @params
        $r.Findings.Check | Should -Contain 'EmptyStage'
        $r.Findings.Check | Should -Contain 'MissingIndexedPath'
        Invoke-FixtureGit commit --quiet --allow-empty -m 'Moved fixture parent' -m 'Co-authored-by: Copilot <223556219+Copilot@users.noreply.github.com>'
        (& $tool @params).Findings.Check | Should -Contain 'ParentMismatch'
    }

    It 'does not run a configured clean filter to reconcile different bytes' {
        [IO.File]::WriteAllText((Join-Path $repo '.gitattributes'),"*.yaml text filter=fixture`n")
        Invoke-FixtureGit add -- '.gitattributes'
        Invoke-FixtureGit commit --quiet -m 'Fixture attributes' -m 'Co-authored-by: Copilot <223556219+Copilot@users.noreply.github.com>'
        $params.ExpectedParent=Invoke-FixtureGit rev-parse HEAD
        Write-SourcePair 'a file.yaml' "type: integer`r`n"
        Invoke-FixtureGit add -- 'schemas/src/a file.yaml'
        Invoke-FixtureGit config filter.fixture.required true
        Invoke-FixtureGit config filter.fixture.clean 'echo unexpectedly-executed > filter-ran; exit 1'
        $r = & $tool @params
        $r.Findings.Check | Should -Contain 'ContentMismatch'
        (Join-Path $repo 'filter-ran') | Should -Not -Exist
    }
}

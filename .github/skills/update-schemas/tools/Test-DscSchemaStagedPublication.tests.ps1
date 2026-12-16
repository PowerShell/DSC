# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.
#requires -Modules yayaml

Describe 'Test-DscSchemaStagedPublication' {
    BeforeAll {
        $tool = Join-Path $PSScriptRoot 'Test-DscSchemaStagedPublication.ps1'
        function Write-FixtureFile ([string]$Path, [string]$Text) {
            $null = [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($Path))
            [IO.File]::WriteAllText($Path,$Text)
        }
        function Invoke-FixtureGit {
            git --no-pager -C $repo -c core.autocrlf=false @args
            if ($LASTEXITCODE -ne 0) { throw "Git fixture setup failed (exit $LASTEXITCODE)." }
        }
        $paths = 'a file.json','bundled/a file.json','bundled/a file.vscode.json'
        function Add-FixturePublication ([string]$Version) {
            foreach ($path in $paths) { Write-FixtureFile (Join-Path $repo "schemas/$Version/$path") '{}' }
            Invoke-FixtureGit add -- "schemas/$Version"
        }
    }
    BeforeEach {
        $repo = Join-Path $TestDrive ([guid]::NewGuid().ToString())
        Write-FixtureFile "$repo\schemas\src\a file.yaml" 'type: string'
        Write-FixtureFile "$repo\schemas\v3\a file.json" '{"type":"number"}'
        Write-FixtureFile "$repo\schemas\schemas.config.yaml" @'
version: v3.3.0
bundle_schemas:
  - ConfigFilePath: a file.json
    OutputDirectory: bundled
    Name: a file
    OutputFormat: [Json, JsonVSCode]
'@
        Invoke-FixtureGit init --quiet --template=
        Invoke-FixtureGit add -- 'schemas'
        Invoke-FixtureGit -c user.name='Schema Test' -c user.email='test@example.invalid' -c commit.gpgSign=false `
            -c core.hooksPath="$TestDrive\no-hooks" commit --quiet -m 'Staging fixture' `
            -m 'Co-authored-by: Copilot <223556219+Copilot@users.noreply.github.com>'
    }

    It 'checks a new <Version> against HEAD without changing the index or consulting unstaged sources' -ForEach @(
        @{Version='v3.3.0'}, @{Version='v3.3'}
    ) {
        Add-FixturePublication $Version
        Write-FixtureFile "$repo\schemas\src\uncommitted.yaml" 'type: object'
        $hash = (Get-FileHash -LiteralPath "$repo\.git\index").Hash
        $r = & $tool -RepositoryRoot $repo -Version $Version
        $r.Outcome | Should -BeExactly 'Passed'
        $r.Summary.Additions | Should -Be 3
        (Get-FileHash -LiteralPath "$repo\.git\index").Hash | Should -BeExactly $hash
    }

    It 'reports both the missing addition and its replacement even if the staged count matches' {
        Add-FixturePublication 'v3.3.0'
        Invoke-FixtureGit rm --cached --quiet -- 'schemas/v3.3.0/a file.json'
        Write-FixtureFile "$repo\schemas\updates\note.md" 'Separate commit.'
        Invoke-FixtureGit add -- 'schemas/updates/note.md'
        $r = & $tool -RepositoryRoot $repo -Version 'v3.3.0'
        $r.Outcome | Should -BeExactly 'Failed'
        $r.Summary.Staged | Should -Be $r.Summary.Expected
        ($r.Findings | Where-Object Check -EQ 'UnexpectedStagedPath').Path | Should -BeExactly 'schemas/updates/note.md'
        ($r.Findings | Where-Object Check -EQ 'MissingStagedPath').Path | Should -BeExactly 'schemas/v3.3.0/a file.json'
    }

    It 'does not apply the additions-only rule to regeneration of an existing alias' {
        Add-FixturePublication 'v3'
        $r = & $tool -RepositoryRoot $repo -Version 'v3'
        $r.Outcome | Should -BeExactly 'Failed'
        ($r.Findings | Where-Object Check -EQ 'ExistingTarget').Path | Should -BeExactly 'schemas/v3'
        ($r.Findings | Where-Object Check -EQ 'NotAddition').Detail | Should -Match "'M'"
    }

    It 'rejects an empty index or a target unrelated to the committed release pin' {
        $r = & $tool -RepositoryRoot $repo -Version 'v3.3.0'
        $r.Outcome | Should -BeExactly 'Failed'
        $r.Summary.Staged | Should -Be 0
        @($r.Findings | Where-Object Check -EQ 'MissingStagedPath') | Should -HaveCount 3
        { & $tool -RepositoryRoot $repo -Version 'v3.2' } | Should -Throw '*not the committed release*'
    }
}

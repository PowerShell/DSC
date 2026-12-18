# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.
#requires -Modules yayaml

Describe 'Test-DscSchemaInventory' {
    BeforeAll {
        $tool = Join-Path $PSScriptRoot 'Test-DscSchemaInventory.ps1'
        function Write-FixtureFile ([string]$Path, [string]$Text) {
            $null = [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($Path))
            [IO.File]::WriteAllText($Path,$Text)
        }
        function Set-FixtureConfig {
            Write-FixtureFile "$root\schemas.config.yaml" (ConvertTo-Json $configuration -Depth 6)
        }
        function Invoke-FixtureGit {
            git --no-pager -C $root @args
            if ($LASTEXITCODE -ne 0) { throw "Git fixture setup failed (exit $LASTEXITCODE)." }
        }
    }
    BeforeEach {
        $root = Join-Path $TestDrive ([guid]::NewGuid().ToString())
        $bundle = @{ConfigFilePath='nested/root.json'; OutputDirectory='bundled/group'; Name='result.detail'; OutputFormat=@('Json','JsonVSCode')}
        $configuration = @{version='v3.2.3'; bundle_schemas=@($bundle)}
        Set-FixtureConfig
        Write-FixtureFile "$root\src\nested\root.yaml" 'type: object'
        Write-FixtureFile "$root\src\defs\part.yaml" 'type: string'
    }

    It 'checks complete file paths in a supplied alias, not just counts or the directory name' {
        $folder = "$root\v3.2"
        foreach ($path in 'nested/root.json','defs/part.json','bundled/group/result.detail.json','bundled/group/result.detail.vscode.json') {
            Write-FixtureFile (Join-Path $folder $path) '{}'
        }
        $r = & $tool -SchemaRoot $root -VersionDirectory $folder
        $r.Outcome | Should -BeExactly 'Passed'
        $r.Summary.ActualFiles | Should -Be 4
        [IO.File]::Move("$folder\bundled\group\result.detail.vscode.json","$folder\stale.txt")
        $r = & $tool -SchemaRoot $root -VersionDirectory $folder
        $r.Outcome | Should -BeExactly 'Failed'
        ($r.Findings | Where-Object Check -EQ 'MissingOutput').Path | Should -BeExactly 'bundled/group/result.detail.vscode.json'
        ($r.Findings | Where-Object Check -EQ 'UnexpectedOutput').Path | Should -BeExactly 'stale.txt'
    }

    It 'reports missing and duplicate roots, non-release formats and output collisions before building' {
        Write-FixtureFile "$root\src\bundled\group\RESULT.detail.yaml" 'type: object'
        $configuration.bundle_schemas += $bundle.Clone()
        $configuration.bundle_schemas += @{
            ConfigFilePath='missing.json'; OutputDirectory='defs/part.json/subdir'; Name='other'; OutputFormat=@('Json')
        }
        Set-FixtureConfig
        $r = & $tool -SchemaRoot $root
        $r.Outcome | Should -BeExactly 'Failed'
        ($r.Findings | Where-Object Check -EQ 'DuplicateBundleRoot').Path | Should -BeExactly 'nested/root.json'
        ($r.Findings | Where-Object Check -EQ 'MissingBundleRoot').Path | Should -BeExactly 'missing.json'
        ($r.Findings | Where-Object Check -EQ 'UnexpectedFormats').Path | Should -BeExactly 'missing.json'
        $collisions = ($r.Findings | Where-Object Check -EQ 'OutputCollision').Path
        $collisions | Should -Contain 'bundled/group/result.detail.json'
        $collisions | Should -Contain 'defs/part.json/subdir/other.json'
        $r.Summary.ActualFiles | Should -BeNullOrEmpty
    }

    It 'uses the config and source inventory at one revision and reports working tree drift' {
        Invoke-FixtureGit init --quiet --template=
        Invoke-FixtureGit -c core.autocrlf=false add -- .
        Invoke-FixtureGit -c user.name='Schema Test' -c user.email='test@example.invalid' -c commit.gpgSign=false `
            -c core.hooksPath="$TestDrive\no-hooks" commit --quiet -m 'Inventory fixture' `
            -m 'Co-authored-by: Copilot <223556219+Copilot@users.noreply.github.com>'
        $configuration.version = 'v3.3'
        Set-FixtureConfig
        [IO.File]::Move("$root\src\defs\part.yaml","$root\src\defs\renamed.yaml")
        $historical = & $tool -SchemaRoot $root -Revision 'HEAD' -ExpectedVersion 'v3.2.3'
        $historical.Outcome | Should -BeExactly 'Passed'
        $historical.ExpectedPaths | Should -Contain 'defs/part.json'
        $r = & $tool -SchemaRoot $root -ReferenceRevision 'HEAD' -ExpectedVersion 'v3.3.0'
        $r.Outcome | Should -BeExactly 'Failed'
        $r.Findings.Check | Should -Contain 'VersionMismatch'
        ($r.Findings | Where-Object Check -EQ 'MissingSource').Path | Should -BeExactly 'defs/part.yaml'
        ($r.Findings | Where-Object Check -EQ 'UnexpectedSource').Path | Should -BeExactly 'defs/renamed.yaml'
        $r.Reference.Commit | Should -BeExactly $historical.Inputs.Commit
    }

    It 'rejects traversal and does not treat an unreadable version directory as an empty inventory' {
        { & $tool -SchemaRoot $root -VersionDirectory "$root\absent" } | Should -Throw '*absent*'
        $bundle.OutputDirectory = '../outside'
        Set-FixtureConfig
        { & $tool -SchemaRoot $root } | Should -Throw '*literal relative OutputDirectory*'
    }
}

# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.
#requires -Modules yayaml

Describe 'Test-DscSchemaReview' {
    BeforeAll {
        $runner = Join-Path $PSScriptRoot 'Test-DscSchemaReview.ps1'
        $repo = "$TestDrive\repo"
        $src = [IO.Directory]::CreateDirectory("$repo\schemas\src").FullName
        $planFile = "$TestDrive\plan.json"
        $caseFile = "$TestDrive\cases.json"
        $original = "type: string`nmarkdownDescription: before"
        foreach ($name in 'candidate','consumer') {
            [IO.File]::WriteAllText("$src\$name.yaml",$original)
        }
        function Invoke-FixtureGit {
            git --no-pager -C $repo @args
            if ($LASTEXITCODE -ne 0) { throw "Git fixture setup failed (exit $LASTEXITCODE)." }
        }
        Invoke-FixtureGit init --quiet --template=
        Invoke-FixtureGit add -- schemas
        Invoke-FixtureGit -c user.name='Schema Test' -c user.email='test@example.invalid' -c commit.gpgSign=false `
            -c core.hooksPath="$TestDrive\no-hooks" commit --quiet -m 'Baseline fixture' `
            -m 'Co-authored-by: Copilot <223556219+Copilot@users.noreply.github.com>'
        $plan = @{
            caseFile='cases.json'; schemaSets=@(@{name='working'; root='schemas/src'; form='Source'})
            comparisons=@(
                @{path='candidate.yaml'; referenceRevision='HEAD'; allowedAnnotationPointers=@('/markdownDescription')}
                @{path='consumer.yaml'; referenceRevision='HEAD'}
            )
        }
        $caseData = '{"cases":[{"id":"string","instance":"ok","checks":[{"schema":{"Source":"consumer.yaml"},"expect":{"working":{"valid":true}}}]}]}'
        function Invoke-FixtureReview {
            [IO.File]::WriteAllText($planFile,(ConvertTo-Json $plan -Depth 10))
            & $runner -RepositoryRoot $repo -PlanFile $planFile
        }
    }
    BeforeEach {
        $plan.expectedEvaluations = 1
        $plan.caseFile = 'cases.json'
        [IO.File]::WriteAllText($caseFile,$caseData)
        [IO.File]::WriteAllText("$src\candidate.yaml",$original.Replace('before','after'))
        [IO.File]::WriteAllText("$src\consumer.yaml",$original)
    }
    It 'allows the named hover only on the named file' {
        (Invoke-FixtureReview).Outcome | Should -BeExactly 'Passed'
        [IO.File]::WriteAllText("$src\consumer.yaml",$original.Replace('before','after'))
        $r = Invoke-FixtureReview
        $r.Outcome | Should -BeExactly 'Failed'
        $r.Comparisons[0].Outcome | Should -BeExactly 'Passed'
        $r.Failures | Should -Contain "RequireEqual: consumer.yaml at '/markdownDescription'."
    }
    It 'retains case failures and reports an incomplete evaluation count' {
        [IO.File]::WriteAllText($caseFile,$caseData.Replace('"valid":true','"valid":false'))
        $plan.expectedEvaluations = 2
        $r = Invoke-FixtureReview
        $r.Outcome | Should -BeExactly 'Failed'
        $r.Failures | Should -Contain 'Expected 2 evaluations; ran 1.'
        $r.Failures | Should -Contain "Case 'string' did not match expectations for working: consumer.yaml."
        $r.Behavior.Cases[0].Evaluations[0].ActualValid | Should -BeTrue
    }
    It 'does not treat an unreadable case file as a failed or skipped check' {
        $plan.caseFile = 'missing.json'
        { Invoke-FixtureReview } | Should -Throw '*missing.json*'
    }
}

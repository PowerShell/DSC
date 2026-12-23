# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.
#requires -Modules yayaml

Describe 'Test-DscSchemaCase' {
    BeforeAll {
        $script:runner = Join-Path $PSScriptRoot 'Test-DscSchemaCase.ps1'
        $script:workedCases = Join-Path $PSScriptRoot 'cases\listless-adapter.yaml'
        function Write-FixtureFile ([string]$Path, [string]$Text) {
            $null = [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($Path))
            [IO.File]::WriteAllText($Path,$Text)
        }
        function Invoke-FixtureGit {
            git @args
            if ($LASTEXITCODE -ne 0) { throw "Git fixture setup failed (exit $LASTEXITCODE)." }
        }
    }

    It 'runs all eight listless adapter expectations against a pinned Git set and a working tree' {
        $repo = "$TestDrive\repo"; $root = "$repo\schemas\src"
        Invoke-FixtureGit init --quiet --template= --initial-branch=main $repo
        $cli = '{"$id":"<HOST>/<PREFIX>/<VERSION>/outputs/resource/list.yaml","properties":{"manifest":{"oneOf":[{"type":"null"},{"properties":{"adapter":{"$ref":"/<PREFIX>/<VERSION>/contract#/$defs/adapter","required":["inputKind"]}}}]}}}'
        Write-FixtureFile "$root\outputs\resource\list.yaml" $cli
        Write-FixtureFile "$root\elsewhere.yaml" '{"$id":"<HOST>/<PREFIX>/<VERSION>/contract","$defs":{"adapter":{"type":"object","properties":{"list":{"type":["object","null"]}}}}}'
        Write-FixtureFile "$root\resource\stdout\list.yaml" '{"required":["requireAdapter"],"properties":{"manifest":{"properties":{"adapter":{"$ref":"/<PREFIX>/<VERSION>/contract#/$defs/adapter"}}}}}'
        Invoke-FixtureGit -C $repo -c core.autocrlf=false add -- schemas
        Invoke-FixtureGit -C $repo -c user.name='Schema Test' -c user.email='test@example.invalid' -c commit.gpgSign=false `
            -c core.hooksPath="$TestDrive\no-hooks" commit --quiet -m 'Approved fixture contract' `
            -m 'Co-authored-by: Copilot <223556219+Copilot@users.noreply.github.com>'
        $commit = Invoke-FixtureGit -C $repo rev-parse HEAD
        Write-FixtureFile "$root\outputs\resource\list.yaml" ($cli.Replace('["inputKind"]','["inputKind","list"]'))
        $sets = @(@{Name='approved'; Root=$root; Revision='HEAD'; Form='Source'},@{Name='replay'; Root=$root; Form='Source'})
        $report = & $runner -CaseFile $workedCases -SchemaSet $sets
        $report.Outcome | Should -BeExactly 'Passed'
        $report.Summary.Matched | Should -Be 8
        $report.SchemaSets[0].Commit | Should -BeExactly $commit
        $rejected = @($report.Cases.Evaluations | Where-Object { !$_.ActualValid })
        $rejected.Count | Should -Be 1
        $rejected[0].Set | Should -BeExactly 'replay'
        $leaf = @($rejected[0].Diagnostics | Where-Object { $_.InstancePointer -ceq '/manifest/adapter' -and $_.Keyword -ceq 'required' })
        $leaf.MissingProperty | Should -Contain 'list'
    }

    It 'matches a failed required assertion by location and exact member name, not just an invalid verdict' {
        $root = "$TestDrive\diagnostics"; $caseFile = "$TestDrive\diagnostics.yaml"
        Write-FixtureFile "$root\record.json" '{"type":"object","properties":{"a/b":{"$ref":"#rule"}},"$defs":{"body":{"$anchor":"rule","required":["a~b","quoted\""]}}}'
        Write-FixtureFile "$TestDrive\data\record.json" '{"a/b":{}}'
        Write-FixtureFile $caseFile @'
cases:
  - id: diagnostic
    instancePath: data/record.json
    checks:
      - schema: {Canonical: record.json}
        expect:
          exact: {valid: false, diagnostic: {instancePointer: /a~1b, keyword: required, missingProperty: 'quoted"'}}
          wrong: {valid: false, diagnostic: {instancePointer: /a~1b, keyword: required, missingProperty: missing}}
  - id: other
    instance: null
    checks:
      - schema: {Canonical: record.json}
        expect: {exact: {valid: false}, wrong: {valid: false}}
'@
        $sets = @(@{Name='exact'; Root=$root; Form='Canonical'},@{Name='wrong'; Root=$root; Form='Canonical'})
        $report = & $runner -CaseFile $caseFile -SchemaSet $sets -CaseId diagnostic
        $report.Summary.Cases | Should -Be 1
        $report.Outcome | Should -BeExactly 'Failed'
        $report.Cases[0].Evaluations[0].Outcome | Should -BeExactly 'Matched'
        $report.Cases[0].Evaluations[1].Outcome | Should -BeExactly 'Mismatched'
        $report.Cases[0].Evaluations[1].ActualValid | Should -BeFalse
    }

    It 'resolves a cross-document fragment at its nested base and evaluates an editor-rebased pointer' {
        $root = "$TestDrive\forms"; $caseFile = "$TestDrive\forms.json"
        $main = '{"$id":"https://schema.invalid/root.json","properties":{"value":{"$ref":"lib/hub#/$defs/selected"}}}'
        $hub = '{"$id":"https://schema.invalid/lib/hub","$defs":{"selected":{"$id":"nested/choice","$ref":"leaf#/$defs/token"}}}'
        $leaf = '{"$id":"https://schema.invalid/lib/nested/leaf","$defs":{"token":{"const":"pass"}}}'
        Write-FixtureFile "$root\root.json" $main
        Write-FixtureFile "$root\file-not-named-hub.json" $hub
        Write-FixtureFile "$root\leaf.json" $leaf
        Write-FixtureFile "$root\decoy.json" '{"$id":"https://schema.invalid/lib/leaf","$defs":{"token":{"const":17}}}'
        $bundle = ConvertFrom-Json -AsHashtable -InputObject $main
        $bundle['$defs'] = @{hub=(ConvertFrom-Json -AsHashtable -InputObject $hub); leaf=(ConvertFrom-Json -AsHashtable -InputObject $leaf)}
        Write-FixtureFile "$root\bundled\root.json" (ConvertTo-Json $bundle -Depth 20)
        Write-FixtureFile "$root\bundled\root.vscode.json" '{"$id":"https://schema.invalid/root.json","properties":{"value":{"$ref":"#/$defs/organization/repository/token"}},"$defs":{"organization":{"repository":{"token":{"const":"pass"}}}}}'
        $checks = @{schema=@{Canonical='root.json'; Bundle='bundled/root.json'; EditorBundle='bundled/root.vscode.json'}}
        $forms = @('Canonical','Bundle','EditorBundle')
        $sets = foreach ($form in $forms) { @{Name=$form; Root=$root; Form=$form} }
        $cases = foreach ($value in 'pass',17) {
            $expect = @{}; foreach ($form in $forms) { $expect[$form] = @{valid=$value -is [string]} }
            @{id="value-$value"; instance=@{value=$value}; checks=@($checks + @{expect=$expect})}
        }

        Write-FixtureFile $caseFile (ConvertTo-Json @{cases=$cases} -Depth 20)
        $r = & $runner -CaseFile $caseFile -SchemaSet $sets
        $r.Summary.Matched | Should -Be 6
    }

    It 'validates recursive editor targets through the original grouped pointers' {
        $root = "$TestDrive\editor-recursion"
        Write-FixtureFile "$root\tree.json" @'
{"$id":"https://example.invalid/tree","$ref":"#/$defs/group/tree.json","$defs":{"group":{"tree.json":{"type":"object","properties":{"next":{"$ref":"#/$defs/group/tree.json"},"value":{"type":"number"}}}}}}
'@
        Write-FixtureFile "$TestDrive\recursive.json" @'
{"cases":[{"id":"recursive","instance":{"next":{"next":{"value":"wrong"}}},"checks":[{"schema":{"EditorBundle":"tree.json"},"expect":{"candidate":{"valid":false,"diagnostic":{"instancePointer":"/next/next/value","keyword":"type"}}}}]}]}
'@
        $r = & $runner -CaseFile "$TestDrive\recursive.json" -SchemaSet @{Name='candidate';Root=$root;Form='EditorBundle'}
        $r.Outcome | Should -BeExactly 'Passed'
    }

    It 'keeps embedded resource IDs resolvable in an isolated editor bundle' {
        $root = "$TestDrive\editor-id"
        Write-FixtureFile "$root\item.json" @'
{"$id":"https://example.invalid/root","$defs":{"child":{"$id":"child","$anchor":"inside","type":"string"}},"$ref":"child#inside"}
'@
        Write-FixtureFile "$TestDrive\editor-id-case.json" @'
{"cases":[{"id":"child-anchor","instance":12,"checks":[{"schema":{"EditorBundle":"item.json"},"expect":{"candidate":{"valid":false,"diagnostic":{"instancePointer":"","keyword":"type"}}}}]}]}
'@
        (& $runner -CaseFile "$TestDrive\editor-id-case.json" -SchemaSet @{Name='candidate';Root=$root;Form='EditorBundle'}).Outcome |
            Should -BeExactly 'Passed'
    }

    It 'does not match incidental errors from predicates or unused choice branches' {
        $root = "$TestDrive\alternatives"; $caseFile = "$TestDrive\alternatives.json"
        Write-FixtureFile "$root\record.json" '{"required":["other"],"if":{"required":["list"]},"then":{},"not":{"required":["list"]},"oneOf":[{"required":["list"]},{"type":"object"}],"anyOf":[{"required":["list"]},{"type":"object"}]}'
        Write-FixtureFile $caseFile '{"cases":[{"id":"wrong-reason","instance":{},"checks":[{"schema":{"Bundle":"record.json"},"expect":{"candidate":{"valid":false,"diagnostic":{"instancePointer":"","keyword":"required","missingProperty":"list"}}}}]}]}'
        $r = & $runner -CaseFile $caseFile -SchemaSet @{Name='candidate'; Root=$root; Form='Bundle'}
        $r.Outcome | Should -BeExactly 'Failed'
        $r.Cases[0].Evaluations[0].Diagnostics.Count | Should -Be 1
        $r.Cases[0].Evaluations[0].Diagnostics[0].MissingProperty | Should -BeExactly 'other'
    }

    It 'reports failed anyOf and not assertions, recursive leaf errors, and the offending extra key' {
        $root = "$TestDrive\failed-branches"; $caseFile = "$TestDrive\failed-branches.yaml"
        Write-FixtureFile "$root\record.json" '{"$id":"https://case.invalid/record","type":"object","properties":{"targetResource":{"anyOf":[{"type":"null"},{"$ref":"#"}]},"adapter":{"required":["list"]},"flag":{"not":{"const":"forbidden"}},"closed":{"unevaluatedProperties":false}}}'
        Write-FixtureFile $caseFile @'
cases:
  - id: recursive
    instance: {targetResource: {adapter: {}}}
    checks:
      - schema: &schema {Bundle: record.json}
        expect: {candidate: {valid: false, diagnostic: {instancePointer: /targetResource, keyword: anyOf}}}
      - schema: *schema
        expect: {candidate: {valid: false, diagnostic: {instancePointer: /targetResource/adapter, keyword: required, missingProperty: list}}}
  - id: negation
    instance: {flag: forbidden}
    checks:
      - schema: *schema
        expect: {candidate: {valid: false, diagnostic: {instancePointer: /flag, keyword: not}}}
  - id: extra
    instance: {closed: {'a/b~': 1}}
    checks:
      - schema: *schema
        expect: {candidate: {valid: false, diagnostic: {instancePointer: /closed/a~1b~0, keyword: unevaluatedProperties}}}
'@
        $r = & $runner -CaseFile $caseFile -SchemaSet @{Name='candidate'; Root=$root; Form='Bundle'}
        $r.Summary.Matched | Should -Be 4
    }

    It 'validates embedded filter property schemas against standard dialects offline' {
        $root = "$TestDrive\embedded-filter"; $caseFile = "$TestDrive\embedded-filter.yaml"
        Write-FixtureFile "$root\list.json" @'
{
  "$id": "https://case.invalid/list",
  "properties": {
    "filterProperty": {
      "anyOf": [
        {"$ref": "https://json-schema.org/draft/2020-12/schema"},
        {"$ref": "https://json-schema.org/draft/2019-09/schema"},
        {"$ref": "http://json-schema.org/draft-07/schema#"}
      ]
    }
  }
}
'@
        Write-FixtureFile $caseFile @'
cases:
  - id: valid-property
    instance: {filterProperty: {type: string}}
    checks: [{schema: {Bundle: list.json}, expect: {candidate: {valid: true}}}]
  - id: invalid-property
    instance: {filterProperty: {type: not-a-type}}
    checks: [{schema: {Bundle: list.json}, expect: {candidate: {valid: false}}}]
'@
        $r = & $runner -CaseFile $caseFile -SchemaSet @{Name='candidate'; Root=$root; Form='Bundle'}
        $r.Summary.Matched | Should -Be 2
    }

    It 'does not borrow a missing bundle dependency from a canonical sibling, prior set, or caller registry' {
        $root = "$TestDrive\isolation"; $caseFile = "$TestDrive\isolation.yaml"
        $leaf = '{"$id":"https://case.invalid/parent-only","type":"integer"}'
        $ref = '{"$id":"https://case.invalid/test","$ref":"parent-only"}'
        Write-FixtureFile "$root\leaf.json" $leaf
        Write-FixtureFile "$root\canonical.json" $ref
        Write-FixtureFile "$root\bundled\broken.json" $ref
        Write-FixtureFile $caseFile @'
cases:
  - id: isolated
    instance: not-an-integer
    checks:
      - schema: {Canonical: canonical.json, Bundle: bundled/broken.json}
        expect: {complete: {valid: false}, broken: {valid: false}}
'@
        # Seed the caller, but never alter the global registry of the Pester host.
        $job = Start-Job -ScriptBlock {
            $ErrorActionPreference = 'Stop'
            $null = Test-Json -Json '{}' -Schema '{}'
            [Json.Schema.SchemaRegistry]::Global.Register([Json.Schema.JsonSchema]::FromText($using:leaf))
            $sets = @(@{Name='complete'; Form='Canonical'; Root=$using:root},@{Name='broken'; Form='Bundle'; Root=$using:root})
            try { $null = & $using:runner -CaseFile $using:caseFile -SchemaSet $sets }
            catch { return $_.Exception.Message }
            throw 'The broken bundle incorrectly produced a comparison result.'
        }
        (Receive-Job $job -Wait -AutoRemoveJob -ErrorAction Stop) | Should -BeLike '*Unavailable offline schema*parent-only*'
    }

    It 'preserves explicit null, an array containing null, and literal schema-like properties in data' {
        $root = "$TestDrive\data-cases"; $caseFile = "$TestDrive\values.yaml"
        Write-FixtureFile "$root\value.yaml" '{"$id":"<HOST>/<PREFIX>/<VERSION>/value.yaml","enum":[null,{"$ref":"/<PREFIX>/<VERSION>/literal"}]}'
        Write-FixtureFile $caseFile @'
cases:
  - id: 'null'
    instance: null
    checks: [{schema: {Source: value.yaml}, expect: {local: {valid: true}}}]
  - id: array
    instance: [null]
    checks: [{schema: {Source: value.yaml}, expect: {local: {valid: false}}}]
  - id: literal-ref
    instance: {$ref: '/<PREFIX>/<VERSION>/literal'}
    checks: [{schema: {Source: value.yaml}, expect: {local: {valid: true}}}]
'@
        $r = & $runner -CaseFile $caseFile -SchemaSet @{Name='local'; Root=$root; Form='Source'}
        $r.Summary.Matched | Should -Be 3
    }

    It 'rejects incomplete case definitions rather than silently skipping or passing them' {
        $root = "$TestDrive\errors"; $caseFile = "$TestDrive\errors.json"
        Write-FixtureFile "$root\test.json" 'true'
        $set = @{Name='here'; Root=$root; Form='Bundle'}
        $case = @{id='case'; instance=$null; checks=@(@{schema=@{Bundle='test.json'}; expect=@{here=@{valid=$true}}})}
        Write-FixtureFile $caseFile (ConvertTo-Json @{cases=@($case)} -Depth 20)
        { & $runner -CaseFile $caseFile -SchemaSet $set -CaseId nonexistent } | Should -Throw '*Unknown case ID*'
        $case.checks[0].expect.Remove('here')
        Write-FixtureFile $caseFile (ConvertTo-Json @{cases=@($case)} -Depth 20)
        { & $runner -CaseFile $caseFile -SchemaSet $set } | Should -Throw '*No*expectation*'
        $case.Remove('instance')
        Write-FixtureFile $caseFile (ConvertTo-Json @{cases=@($case)} -Depth 20)
        { & $runner -CaseFile $caseFile -SchemaSet $set } | Should -Throw '*exactly one*'
        $case.instancePath = '../outside.json'
        Write-FixtureFile $caseFile (ConvertTo-Json @{cases=@($case)} -Depth 20)
        { & $runner -CaseFile $caseFile -SchemaSet $set } | Should -Throw '*Invalid instancePath*'
    }

    It 'treats a malformed schema and an unavailable dialect as errors, not expected rejections' {
        $root = "$TestDrive\bad-schema"; $caseFile = "$TestDrive\bad-schema.json"
        Write-FixtureFile $caseFile '{"cases":[{"id":"invalid","instance":{},"checks":[{"schema":{"Bundle":"test.json"},"expect":{"candidate":{"valid":false}}}]}]}'
        $set = @{Name='candidate'; Root=$root; Form='Bundle'}
        Write-FixtureFile "$root\test.json" '{"type":"object","required":["x","x"]}'
        { & $runner -CaseFile $caseFile -SchemaSet $set } | Should -Throw '*meta-schema*'
        Write-FixtureFile "$root\test.json" '{"$schema":"https://case.invalid/not-a-dialect"}'
        { & $runner -CaseFile $caseFile -SchemaSet $set } | Should -Throw '*Unavailable schema dialect*'
    }
}

# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.
#requires -Modules yayaml

Describe 'Test-DscSchemaAssertion' {
    BeforeAll {
        $script:runner = Join-Path $PSScriptRoot 'Test-DscSchemaAssertion.ps1'
        $script:root = (New-Item -ItemType Directory -Path "$TestDrive\src").FullName
        $script:file = "$TestDrive\checks.yaml"
        [IO.File]::WriteAllText("$root\record.yaml", @'
properties:
  method:
    title: Filter command
    markdownDescription: |-
      First line.
      Second line.
  'a/b~c': [null, false, 'false', [2, 1]]
'@)
        [IO.File]::WriteAllText("$root\authored.yaml", 'command: {title: Filter command}')
    }

    It 'compares different paths and pointers, literal multiline text, and escaped typed values' {
        [IO.File]::WriteAllText($file, @'
checks:
  - id: shared-title
    actual: {path: record.yaml, pointer: /properties/method/title}
    equalsFrom: {path: authored.yaml, pointer: /command/title}
  - id: literal-hover
    actual: {path: record.yaml, pointer: /properties/method/markdownDescription}
    equals: |-
      First line.
      Second line.
  - id: exact-array
    actual: {path: record.yaml, pointer: /properties/a~1b~0c}
    equals: [null, false, 'false', [2, 1]]
  - id: explicit-null
    actual: {path: record.yaml, pointer: /properties/a~1b~0c/0}
    equals: null
'@)
        $report = & $runner -Root $root -CheckFile $file
        $report.Outcome | Should -BeExactly 'Passed'
        $report.Summary.Matched | Should -Be 4
        $report.Checks[0].EqualsFrom.Pointer | Should -BeExactly '/command/title'
    }

    It 'reports mismatched values without coercion or executing literal check data' {
        [IO.File]::WriteAllText($file, @'
checks:
  - id: type
    actual: {path: record.yaml, pointer: /properties/a~1b~0c/1}
    equals: 'false'
  - id: expression-is-data
    actual: {path: record.yaml, pointer: /properties/method/title}
    equals: '$(throw "not data")'
  - id: different-source-value
    actual: {path: record.yaml, pointer: /properties/a~1b~0c/3}
    equalsFrom: {path: authored.yaml, pointer: /command/title}
'@)
        $report = & $runner -Root $root -CheckFile $file
        $report.Outcome | Should -BeExactly 'Failed'
        $report.Summary.Mismatched | Should -Be 3
        $report.Checks[0].Actual | Should -BeOfType ([bool])
        $report.Checks[0].Expected | Should -BeOfType ([string])
        $report.Checks[1].Expected | Should -BeExactly '$(throw "not data")'
        $report.Checks[2].Actual.Count | Should -Be 2
    }

    It 'rejects invalid check or operand: <reason>' -ForEach @(
        @{reason='traversal'; body='actual: {path: ../record.yaml, pointer: ""}, equals: null'; message='*relative YAML path*'}
        @{reason='missing file'; body='actual: {path: absent.yaml, pointer: ""}, equals: null'; message='*Missing schema file*'}
        @{reason='missing actual'; body='actual: {path: record.yaml, pointer: /Properties}, equals: null'; message='*not found*'}
        @{reason='missing equalsFrom'; body='actual: {path: record.yaml, pointer: /properties}, equalsFrom: {path: authored.yaml, pointer: /missing}'; message='*not found*equalsFrom*'}
        @{reason='invalid escape'; body='actual: {path: record.yaml, pointer: /a~2b}, equals: null'; message='*Invalid JSON Pointer*'}
        @{reason='non-index'; body='actual: {path: record.yaml, pointer: /properties/a~1b~0c/-}, equals: null'; message='*not found*'}
        @{reason='both operands'; body='actual: {path: record.yaml, pointer: ""}, equals: null, equalsFrom: {}'; message='*exactly one*'}
        @{reason='no operand'; body='actual: {path: record.yaml, pointer: ""}'; message='*exactly one*'}
        @{reason='command field'; body='actual: {path: record.yaml, pointer: ""}, equals: null, command: Get-Date'; message='*Unknown key*'}
    ) {
        [IO.File]::WriteAllText($file, "checks: [{id: some-check, $body}]")
        { & $runner -Root $root -CheckFile $file } | Should -Throw $message
    }
}

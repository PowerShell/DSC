# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

Describe 'dsc config test tests' {
    It 'Compliant assertions preserve their <Operation> result shape' -ForEach @(
        @{ Operation = 'get' }
        @{ Operation = 'set' }
        @{ Operation = 'test' }
    ) {
        $configuration = @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
            resources = @(@{
                name = 'assertion'
                type = 'Microsoft.DSC/Assertion'
                properties = @{
                    '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
                    resources = @(@{
                        name = 'echo'
                        type = 'Microsoft.DSC.Debug/Echo'
                        properties = @{ output = 'compliant' }
                    })
                }
            })
        }
        $out = dsc config $Operation -i ($configuration | ConvertTo-Json -Depth 10) 2> "$TestDrive/assertion.log" |
            ConvertFrom-Json -Depth 20
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content "$TestDrive/assertion.log" -Raw)
        $out.hadErrors | Should -BeFalse
        switch ($Operation) {
            'get' { $out.results[0].result[0].result.actualState.output | Should -BeExactly 'compliant' }
            'set' { $out.results[0].result.afterState[0].result.actualState.output | Should -BeExactly 'compliant' }
            'test' {
                $out.results[0].result.inDesiredState | Should -BeTrue
                $out.results[0].result.actualState.resources[0].properties.output | Should -BeExactly 'compliant'
            }
        }
    }

    It 'Assertion works correctly' {
        $configYaml = @'
 $schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
 resources:
   - name: Operating System Assertion
     type: Microsoft.DSC/Assertion
     properties:
       $schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
       resources:
         - name: Is64BitOS
           type: Microsoft/OSInfo
           properties:
             bitness: 64
         - name: Family Test
           type: Microsoft/OSInfo
           properties:
             family: Windows
'@

        $out = dsc config test -i $configYaml 2> "$TestDrive/trace.log" | ConvertFrom-Json
        if ($IsWindows) {
            $LASTEXITCODE | Should -Be 0
            $out.results[0].result.inDesiredState | Should -BeTrue
        } else {
            $LASTEXITCODE | Should -Be 2
            $log = Get-Content "$TestDrive/trace.log" -Raw
            $log | Should -Match '.*Assertion failed.*'
        }
    }

    It '_inDesiredState returned is used when: inDesiredState = <inDesiredState> and same = <same>' -TestCases @(
        @{ inDesiredState = $true; valueOne = 1; valueTwo = 2; same = $true }
        @{ inDesiredState = $true; valueOne = 3; valueTwo = 4; same = $false }
        @{ inDesiredState = $false; valueOne = 1; valueTwo = 2; same = $true }
        @{ inDesiredState = $false; valueOne = 3; valueTwo = 4; same = $false }
    ) {
        param($inDesiredState, $valueOne, $valueTwo)

        $configYaml = @"
  `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
  resources:
    - name: Test
      type: Test/InDesiredState
      properties:
        _inDesiredState: $inDesiredState
        valueOne: $valueOne
        valueTwo: $valueTwo
"@

        $out = dsc config test -i $configYaml | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $out.results[0].result.inDesiredState | Should -Be $inDesiredState
        if ($same) {
            $out.results[0].result.differingProperties | Should -BeNullOrEmpty
        }
        else {
            $out.results[0].result.differingProperties | Should -Be @('valueOne', 'valueTwo')
        }
    }

    It 'Duplicate resource names are not allowed' {
        $configYaml = @'
  $schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
  resources:
    - name: MyTest
      type: Microsoft.DSC.Debug/Echo
      properties:
        output: 1
    - name: Test2
      type: Microsoft.DSC.Debug/Echo
      properties:
        output: 2
    - name: MyTest
      type: Microsoft.DSC.Debug/Echo
      properties:
        output: 2
'@

        $null = dsc config test -i $configYaml 2> "$TestDrive/trace.log"
        $LASTEXITCODE | Should -Be 2
        $log = Get-Content "$TestDrive/trace.log" -Raw
        $log | Should -Match ".*Resource named 'MyTest' for type 'Microsoft.DSC.Debug/Echo' is specified more than once.*" -Because ($log | Out-String)
    }

    It 'Schema validation failures return exit code 5' {
        $configYaml = @'
$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
resources:
- name: invalid Echo property
  type: Microsoft.DSC.Debug/Echo
  properties:
    output: 1
    outpt: 2
'@
        $tracePath = Join-Path $TestDrive 'trace.log'

        $null = dsc config test --input $configYaml 2> $tracePath
        $LASTEXITCODE | Should -Be 5
        $log = Get-Content -Path $tracePath -Raw
        $log | Should -Match "'outpt' was unexpected"
    }

    It 'Instance of <Type> without properties is tested with an empty object' -TestCases @(
        @{ Type = 'Microsoft/OSInfo' }
        @{ Type = 'Test/Operation' }
    ) {
        param($Type)
        $configYaml = @"
`$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
resources:
- name: example
  type: $Type
"@
        $out = dsc config test -i $configYaml 2> "$TestDrive/error.log" | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content "$TestDrive/error.log" -Raw)
        $out.results.Count | Should -Be 1
    }
}

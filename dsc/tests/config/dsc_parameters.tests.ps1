# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

Describe 'Parameters tests' {
    Context 'Individual command-line parameters' {
        BeforeAll {
            $config = @'
$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
parameters:
  text:
    type: string
    allowedValues: ['true', hello, file]
  count:
    type: int
  enabled:
    type: bool
  items:
    type: array
  secret:
    type: secureString
  secureObject:
    type: secureObject
  object:
    type: object
resources:
- name: Echo
  type: Microsoft.DSC.Debug/Echo
  properties:
    output:
      text: "[parameters('text')]"
      count: "[parameters('count')]"
      enabled: "[parameters('enabled')]"
      items: "[parameters('items')]"
'@
            $defaults = '{"parameters":{"text":{"value":"file"},"count":{"value":1},"enabled":{"value":false},"items":{"value":["original"]}}}'
        }

        It 'Converts declared types, supports repetition, and overrides complex parameter input' {
            $result = $config | dsc config -p $defaults --parameter text true --parameter count -42 --parameter enabled true --parameter items one,two --parameter text hello get -f - | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0
            $output = $result.results[0].result.actualState.output
            $output.text | Should -BeExactly 'hello'
            $output.count | Should -Be -42
            $output.enabled | Should -BeTrue
            $output.items | Should -Be @('one', 'two')
        }

        It 'Accepts individual parameters without another parameter source' {
            $result = $config | dsc config --parameter text hello --parameter count 7 --parameter enabled false --parameter items one,two get -f - | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0
            $result.results[0].result.actualState.output.count | Should -Be 7
        }

        It 'Preserves a string that resembles a boolean' {
            $result = $config | dsc config -p $defaults --parameter text true get -f - | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0
            $result.results[0].result.actualState.output.text | Should -BeExactly 'true'
        }

        It 'Overrides file and inline values while retaining other file parameters' {
            $parameterFile = Join-Path $TestDrive 'cli.parameters.json'
            Set-Content -Path $parameterFile -Value $defaults
            $inline = '{"parameters":{"text":{"value":"true"},"count":{"value":2}}}'
            $result = $config | dsc config -f $parameterFile -p $inline --parameter count 3 get -f - | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0
            $result.results[0].result.actualState.output.count | Should -Be 3
            $result.results[0].result.actualState.output.text | Should -BeExactly 'true'
            $result.results[0].result.actualState.output.items | Should -Be @('original')
        }

        It 'Rejects unsupported <name> without echoing its value' -TestCases @(
            @{ name = 'secret' }
            @{ name = 'secureObject' }
            @{ name = 'object' }
        ) {
            param($name)
            $output = & { $config | dsc config -p $defaults --parameter $name sensitive-value get -f - 2>&1 }
            $LASTEXITCODE | Should -Be 4
            $output | Should -Match 'cannot be passed via CLI'
            $output | Should -Not -Match 'sensitive-value'
        }

        It 'Rejects invalid or unknown parameter <name>' -TestCases @(
            @{ name = 'count'; value = 'not-an-int' }
            @{ name = 'enabled'; value = 'not-a-bool' }
            @{ name = 'missing'; value = 'value' }
            @{ name = 'Text'; value = 'hello' }
            @{ name = 'text'; value = 'not-allowed' }
        ) {
            param($name, $value)
            $output = & { $config | dsc config -p $defaults --parameter $name $value get -f - 2>&1 }
            $LASTEXITCODE | Should -Be 4
            $output | Should -Match 'Parameter input failure'
        }

        It 'Requires both a name and a value' {
            $output = & { dsc config --parameter text 2>&1 }
            $LASTEXITCODE | Should -Not -Be 0
            ($output | Out-String) | Should -Match 'VALUE'
        }
    }

    It 'Input can be provided as <inputType>' -TestCases @(
        @{ inputType = 'string' }
        @{ inputType = 'file' }
    ) {
        param($inputType)

        $config_yaml = @"
            `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            parameters:
              param1:
                type: string
            resources:
            - name: Echo
              type: Microsoft.DSC.Debug/Echo
              properties:
                output: '[parameters(''param1'')]'
"@
        $params_json = @{ parameters = @{ param1 = 'hello' }} | ConvertTo-Json

        if ($inputType -eq 'file') {
            $file_path = "$TestDrive/test.parameters.json"
            Set-Content -Path $file_path -Value $params_json
            $out = $config_yaml | dsc config -f $file_path get -f - | ConvertFrom-Json
        }
        else {
            $out = $config_yaml | dsc config -p $params_json get -f - | ConvertFrom-Json
        }

        $LASTEXITCODE | Should -Be 0
        $out.results[0].result.actualState.output | Should -BeExactly 'hello'
    }

    It 'Input is <type>' -TestCases @(
        @{ type = 'string'; value = 'hello' }
        @{ type = 'int'; value = 42}
        @{ type = 'bool'; value = $true}
        @{ type = 'array'; value = @('hello', 'world')}
    ) {
        param($type, $value)

        $config_yaml = @"
            `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            parameters:
              param1:
                type: $type
            resources:
            - name: Echo
              type: Microsoft.DSC.Debug/Echo
              properties:
                output: '[parameters(''param1'')]'
"@
        $params_json = @{ parameters = @{ param1 = $value }} | ConvertTo-Json

        $out = $config_yaml | dsc config -p $params_json get -f - | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $out.results[0].result.actualState.output | Should -BeExactly $value
    }

    It 'Preserves <description> array input from <inputType>' -TestCases @(
        @{ description = 'empty'; value = '[]'; inputType = 'inline' }
        @{ description = 'one-item'; value = '["https://example.test"]'; inputType = 'inline' }
        @{ description = 'two-item'; value = '["one","two"]'; inputType = 'inline' }
        @{ description = 'one-object'; value = '[{"value":"one"}]'; inputType = 'inline' }
        @{ description = 'wrapped one-item'; value = '{"value":["one"]}'; inputType = 'inline' }
        @{ description = 'one-item'; value = '["one"]'; inputType = 'file' }
        @{ description = 'one-item with CLI override'; value = '["one"]'; inputType = 'override' }
    ) {
        param($description, $value, $inputType)

        $config = @'
$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
parameters:
  items:
    type: array
  text:
    type: string
    defaultValue: original
resources:
- name: Echo
  type: Microsoft.DSC.Debug/Echo
  properties:
    output: "[parameters('items')]"
'@
        $parameters = '{"parameters":{"items":' + $value + '}}'
        if ($inputType -eq 'file') {
            $parameterFile = Join-Path $TestDrive 'array.parameters.json'
            Set-Content -Path $parameterFile -Value $parameters
            $result = $config | dsc config -f $parameterFile get -f - | ConvertFrom-Json
        } elseif ($inputType -eq 'override') {
            $result = $config | dsc config -p $parameters --parameter text updated get -f - | ConvertFrom-Json
        } else {
            $result = $config | dsc config -p $parameters get -f - | ConvertFrom-Json
        }
        $LASTEXITCODE | Should -Be 0
        $expected = if ($description -eq 'wrapped one-item') { '["one"]' } else { $value }
        ConvertTo-Json -InputObject $result.results[0].result.actualState.output -Compress -Depth 10 | Should -BeExactly $expected
    }

    It 'Input is incorrect type <type>' -TestCases @(
        @{ type = 'string'; value = 42 }
        @{ type = 'int'; value = 'hello' }
        @{ type = 'bool'; value = 'hello' }
        @{ type = 'array'; value = 'hello' }
    ) {
        param($type, $value)

        $config_yaml = @"
            `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            parameters:
              param1:
                type: $type
            resources:
            - name: Echo
              type: Microsoft.DSC.Debug/Echo
              properties:
                output: '[parameters(''param1'')]'
"@
        $params_json = @{ parameters = @{ param1 = $value }} | ConvertTo-Json

        $testError = & {$config_yaml | dsc config -p $params_json get -f - 2>&1}
        $testError | Should -match 'Parameter input failure:'
        $LASTEXITCODE | Should -Be 4
    }

    It 'Input length is wrong for <type> with value: <value>' -TestCases @(
        @{ type = 'string'; value = 'hi' }
        @{ type = 'string'; value = 'hello' }
        @{ type = 'array'; value = @('hello', 'there') }
        @{ type = 'array'; value = @('hello', 'there', 'bye', 'now') }
    ) {
        param($type, $value)

        $config_yaml = @"
            `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            parameters:
              param1:
                type: $type
                minLength: 3
                maxLength: 3
            resources:
            - name: Echo
              type: Microsoft.DSC.Debug/Echo
              properties:
                output: '[parameters(''param1'')]'
"@
        $params_json = @{ parameters = @{ param1 = $value }} | ConvertTo-Json

        $testError = & {$config_yaml | dsc config -p $params_json get -f - 2>&1}
        $testError[0] | Should -match 'error'
        $LASTEXITCODE | Should -Be 4
    }

    It 'Input number value is out of range for <min> and <max>' -TestCases @(
        @{ value = 42; min = 43; max = 44 }
        @{ value = 42; min = 41; max = 41 }
        @{ value = 42; min = 43; max = 41 }
    ) {
        param($type, $value, $min, $max)

        $config_yaml = @"
            `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            parameters:
              param1:
                type: int
                minValue: $min
                maxValue: $max
            resources:
            - name: Echo
              type: Microsoft.DSC.Debug/Echo
              properties:
                output: '[parameters(''param1'')]'
"@
        $params_json = @{ parameters = @{ param1 = $value }} | ConvertTo-Json

        $testError = & {$config_yaml | dsc config -p $params_json get -f - 2>&1}
        $testError[0] | Should -match 'error'
        $LASTEXITCODE | Should -Be 4
    }

    It 'Input is not in the allowed value list for <type>' -TestCases @(
        @{ type = 'string'; value = 'hello'; allowed = @('world', 'planet') }
        @{ type = 'int'; value = 42; allowed = @(43, 44) }
    ) {
        param($type, $value, $allowed)

        $config_yaml = @"
            `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            parameters:
              param1:
                type: $type
                allowedValues: $($allowed | ConvertTo-Json -Compress)
            resources:
            - name: Echo
              type: Microsoft.DSC.Debug/Echo
              properties:
                output: '[parameters(''param1'')]'
"@
        $params_json = @{ parameters = @{ param1 = $value }} | ConvertTo-Json

        $testError = & {$config_yaml | dsc config -p $params_json get -f - 2>&1}
        $testError[0] | Should -match 'error'
        $LASTEXITCODE | Should -Be 4
    }

    It 'Length constraint is incorrectly applied to <type> with <constraint>' -TestCases @(
        @{ type = 'int'; value = 42; constraint = 'minLength' }
        @{ type = 'int'; value = 42; constraint = 'maxLength' }
        @{ type = 'bool'; value = $true; constraint = 'minLength' }
        @{ type = 'bool'; value = $true; constraint = 'maxLength' }
    ) {
        param($type, $value, $constraint)

        $config_yaml = @"
            `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            parameters:
              param1:
                type: $type
                ${constraint}: 3
            resources:
            - name: Echo
              type: Microsoft.DSC.Debug/Echo
              properties:
                output: '[parameters(''param1'')]'
"@
        $params_json = @{ parameters = @{ param1 = $value }} | ConvertTo-Json

        $testError = & {$config_yaml | dsc config -p $params_json get -f - 2>&1}
        $testError[0] | Should -match 'error'
        $LASTEXITCODE | Should -Be 4
    }

    It 'Default value is used when not provided' {
        $config_yaml = @"
            `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            parameters:
              paramString:
                type: string
                defaultValue: 'hello'
              paramInt:
                type: int
                defaultValue: 7
              paramBool:
                type: bool
                defaultValue: false
              paramArray:
                type: array
                defaultValue: ['hello', 'world']
            resources:
            - name: String
              type: Microsoft.DSC.Debug/Echo
              properties:
                output: '[parameters(''paramString'')]'
            - name: Int
              type: Microsoft.DSC.Debug/Echo
              properties:
                output: '[parameters(''paramInt'')]'
            - name: Bool
              type: Microsoft.DSC.Debug/Echo
              properties:
                output: '[parameters(''paramBool'')]'
            - name: Array
              type: Microsoft.DSC.Debug/Echo
              properties:
                output: '[parameters(''paramArray'')]'
"@

        $out = $config_yaml | dsc config get -f - | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $out.results[0].result.actualState.output | Should -BeExactly 'hello'
        $out.results[1].result.actualState.output | Should -BeExactly 7
        $out.results[2].result.actualState.output | Should -BeExactly $false
        $out.results[3].result.actualState.output | Should -BeExactly @('hello', 'world')
    }

    It 'property value uses parameter value' {
      $os = 'Windows'
      if ($IsLinux) {
        $os = 'Linux'
      }
      elseif ($IsMacOS) {
        $os = 'macOS'
      }

      $params = @{
        parameters = @{
          osFamily = $os
        }
      } | ConvertTo-Json

      $config_yaml = @'
        $schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
        parameters:
          osFamily:
            type: string
            defaultValue: Windows
            allowedValues:
              - Windows
              - Linux
              - macOS
        resources:
        - name: os
          type: Microsoft/OSInfo
          properties:
            family: '[parameters(''osFamily'')]'
'@

      $out = dsc config -p $params test -i $config_yaml | ConvertFrom-Json
      $LASTEXITCODE | Should -Be 0
      $out.results[0].result.actualState.family | Should -BeExactly $os
      $out.results[0].result.inDesiredState | Should -BeTrue
    }

    It 'secure types can be passed as objects to resources but redacted in output: <operation> <property>' -TestCases @(
        @{ operation = 'get'; property = 'actualState' }
        @{ operation = 'set'; property = 'beforeState' }
        @{ operation = 'set'; property = 'afterState' }
        @{ operation = 'test'; property = 'desiredState' }
        @{ operation = 'test'; property = 'actualState' }
        @{ operation = 'export'; property = $null }
    ) {
      param($operation, $property)

      $out = dsc -l trace config -f $PSScriptRoot/../../examples/secure_parameters.parameters.yaml $operation -f $PSScriptRoot/../../examples/secure_parameters.dsc.yaml 2> $TestDrive/error.log | ConvertFrom-Json
      $LASTEXITCODE | Should -Be 0
      if ($operation -eq 'export') {
        $out.resources.Count | Should -Be 5
        $out.resources[0].properties.output | Should -BeExactly '<secureValue>'
        $out.resources[1].properties.output | Should -BeExactly '<secureValue>'
        $out.resources[2].properties.output | Should -BeExactly 'mySecretProperty'
        $out.resources[3].properties.output[0] | Should -BeExactly 'item1'
        $out.resources[3].properties.output[1] | Should -BeExactly 'item2'
        $out.resources[4].properties.output | Should -BeExactly 'item2'
      } else {
        $out.results.Count | Should -Be 5 -Because ($out | ConvertTo-Json -Dep 10 | Out-String)
        $out.results[0].result.$property.output | Should -BeExactly '<secureValue>' -Because ($out | ConvertTo-Json -Dep 10 | Out-String)
        $out.results[1].result.$property.output | Should -BeExactly '<secureValue>'
        $out.results[2].result.$property.output | Should -BeExactly 'mySecretProperty'
        $out.results[3].result.$property.output[0] | Should -BeExactly 'item1'
        $out.results[3].result.$property.output[1] | Should -BeExactly 'item2'
        $out.results[4].result.$property.output | Should -BeExactly 'item2'
      }
    }

    It 'secure types can be passed as objects to resources: <operation> <property>' -TestCases @(
        # `set` beforeState is redacted in output, `test` desiredState is redacted in output so those test cases are not included here
        @{ operation = 'get'; property = 'actualState' }
        @{ operation = 'set'; property = 'afterState' }
        @{ operation = 'test'; property = 'actualState' }
        @{ operation = 'export'; property = $null }
    ) {
      param($operation, $property)

      $out = dsc config -f $PSScriptRoot/../../examples/secure_parameters_shown.parameters.yaml $operation -f $PSScriptRoot/../../examples/secure_parameters.dsc.yaml | ConvertFrom-Json
      $LASTEXITCODE | Should -Be 0
      if ($operation -eq 'export') {
        $out.resources.Count | Should -Be 5 -Because ($out | ConvertTo-Json -Dep 10 | Out-String)
        $out.resources[0].properties.output | Should -BeExactly 'mySecret'
        $out.resources[1].properties.output.myProperty | Should -BeExactly  'mySecretProperty'
        $out.resources[1].properties.output.myArray | Should -BeExactly @('item1', 'item2')
        $out.resources[2].properties.output | Should -BeExactly 'mySecretProperty'
        $out.resources[3].properties.output[0] | Should -BeExactly 'item1'
        $out.resources[3].properties.output[1] | Should -BeExactly 'item2'
        $out.resources[4].properties.output | Should -BeExactly 'item2'
      } else {
        $out.results.Count | Should -Be 5
        $out.results[0].result.$property.output | Should -BeExactly 'mySecret' -Because ($out | ConvertTo-Json -Dep 10 | Out-String)
        $out.results[1].result.$property.output.myProperty | Should -BeExactly  'mySecretProperty'
        $out.results[1].result.$property.output.myArray | Should -BeExactly @('item1', 'item2')
        $out.results[2].result.$property.output | Should -BeExactly 'mySecretProperty'
        $out.results[3].result.$property.output[0] | Should -BeExactly 'item1'
        $out.results[3].result.$property.output[1] | Should -BeExactly 'item2'
        $out.results[4].result.$property.output | Should -BeExactly 'item2'
      }
    }

    It 'parameter types are validated for <type>' -TestCases @(
      @{ type = 'array'; value = 'hello'}
      @{ type = 'bool'; value = 'hello'}
      @{ type = 'int'; value = @(1,2)}
      @{ type = 'object'; value = 1}
      @{ type = 'secureString'; value = 1}
      @{ type = 'secureObject'; value = 'hello'}
      @{ type = 'string'; value = 42 }
    ){
      param($type, $value)

      $config_yaml = @"
        `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
        parameters:
          param:
            type: $type
        resources:
        - name: Echo
          type: Microsoft.DSC.Debug/Echo
          properties:
            output: '[parameters(''param'')]'
"@

      $params_json = @{ parameters = @{ param = $value }} | ConvertTo-Json
      $output = $config_yaml | dsc config -p $params_json get -f - 2>&1
      $LASTEXITCODE | Should -Be 4
      if ($type -eq 'secureString') {
        $type = 'string'
      }
      elseif ($type -eq 'secureObject') {
        $type = 'object'
      }

      $output | Should -Match "Parameter input failure:.*?$type"
    }

    It 'Parameters can be read from STDIN' {
      $params = @{
        parameters = @{
          osFamily = 'Windows'
        }
      } | ConvertTo-Json -Compress

      $out = $params | dsc config -f - test -f "$PSScriptRoot/../../examples/osinfo_parameters.dsc.yaml" 2> $TestDrive/error.log | ConvertFrom-Json
      $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Path $TestDrive/error.log | Out-String)
      $out.results[0].result.desiredState.family | Should -BeExactly 'Windows'
      $out.results[0].result.inDesiredState | Should -Be $IsWindows
    }

    It 'Parameters and input cannot both be from STDIN' {
      $params = @{
        parameters = @{
          osFamily = 'Windows'
        }
      } | ConvertTo-Json -Compress

      $out = $params | dsc config -f - test -f - 2> $TestDrive/error.log
      $LASTEXITCODE | Should -Be 4
      $out | Should -BeNullOrEmpty
      $errorMessage = Get-Content -Path $TestDrive/error.log -Raw
      $errorMessage | Should -BeLike "*ERROR*Empty input provided*"
    }

    It 'Parameters in ARM syntax are supported' {
      $config_yaml = @"
        `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
        parameters:
          myString:
            type: string
          myObject:
            type: object
          myArray:
            type: array
          myInt:
            type: int
          myBool:
            type: bool
        resources:
        - name: echo
          type: Microsoft.DSC.Debug/Echo
          properties:
            output: >-
              [concat(
                parameters('myString'),
                '-',
                parameters('myObject').prop1,
                '-',
                parameters('myArray')[0],
                parameters('myArray')[1],
                '-',
                string(parameters('myInt')),
                '-',
                string(parameters('myBool')
              )]
"@
      $params = @{
        parameters = @{
          myString = @{
            value = 'Hello'
          }
          myObject = @{
            value = @{
              prop1 = 'World'
            }
          }
          myArray = @{
            value = @('Item1', 'Item2')
          }
          myInt = @{
            value = 123
          }
          myBool = @{
            value = $true
          }
        }
      } | ConvertTo-Json -Compress -Depth 5

      $out = $config_yaml | dsc -l trace config -p $params get -f - 2> $TestDrive/error.log | ConvertFrom-Json
      $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Path $TestDrive/error.log -Raw | Out-String)
      $out.results[0].result.actualState.output | Should -BeExactly 'Hello-World-Item1Item2-123-true'
    }

    It 'Invalid parameters read from STDIN result in error' {
      $params = @{
        osFamily = 'Windows'
      } | ConvertTo-Json -Compress

      $out = $params | dsc config -f - test -f "$PSScriptRoot/../../examples/osinfo_parameters.dsc.yaml" 2> $TestDrive/error.log
      $LASTEXITCODE | Should -Be 4
      $out | Should -BeNullOrEmpty
      $errorMessage = Get-Content -Path $TestDrive/error.log -Raw
      $errorMessage | Should -BeLike "*ERROR*Invalid parameters format: missing field ````parameters````*"
    }

    It 'Parameters defaults cannot use parameters() function' {
        $config_yaml = @"
            `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            parameters:
              basePrefix:
                type: string
                defaultValue: base
              computedPrefix:
                type: string
                defaultValue: "[concat(parameters('basePrefix'), '-computed')]"
            resources:
            - name: Echo
              type: Microsoft.DSC.Debug/Echo
              properties:
                output: "[parameters('computedPrefix')]"
"@
        $params_json = @{ parameters = @{ basePrefix = 'override' }} | ConvertTo-Json

        $null = $config_yaml | dsc config -p $params_json get -f - 2>$TestDrive/error.log
        $errorLog = Get-Content -Path $TestDrive/error.log -Raw
        $LASTEXITCODE | Should -Be 4 -Because $errorLog
        $errorLog | Should -BeLike "*The 'parameters()' function is not available within parameters defaults*"
    }
    It 'Default value violates <constraint> constraint' -TestCases @(
        @{ constraint = 'minLength'; type = 'string'; value = 'ab'; min = 3; max = 20; errorMatch = 'minimum length' }
        @{ constraint = 'maxLength'; type = 'string'; value = 'verylongusernamethatexceedslimit'; min = 3; max = 20; errorMatch = 'maximum length' }
        @{ constraint = 'minValue'; type = 'int'; value = 0; min = 1; max = 65535; errorMatch = 'minimum value' }
        @{ constraint = 'maxValue'; type = 'int'; value = 99999; min = 1; max = 65535; errorMatch = 'maximum value' }
    ) {
        param($constraint, $type, $value, $min, $max, $errorMatch)

        if ($type -eq 'string') {
            $value = "'$value'"
        }

        $minConstraint = if ($type -eq 'string') { "minLength: $min" } else { "minValue: $min" }
        $maxConstraint = if ($type -eq 'string') { "maxLength: $max" } else { "maxValue: $max" }

        $config_yaml = @"
            `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            parameters:
              param1:
                type: $type
                $minConstraint
                $maxConstraint
                defaultValue: $value
            resources:
            - name: Echo
              type: Microsoft.DSC.Debug/Echo
              properties:
                output: '[parameters(''param1'')]'
"@

        $testError = & {$config_yaml | dsc config get -f - 2>&1}
        $LASTEXITCODE | Should -Be 4
        $testError | Should -Match $errorMatch
    }

    It 'Default value violates allowedValues constraint for <type>' -TestCases @(
        @{ type = 'string'; value = 'staging'; allowed = @('dev', 'test', 'prod') }
        @{ type = 'int'; value = 7; allowed = @(1, 5, 10) }
    ) {
        param($type, $value, $allowed)

        if ($type -eq 'string') {
            $value = "'$value'"
        }

        $config_yaml = @"
            `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            parameters:
              param1:
                type: $type
                allowedValues: $($allowed | ConvertTo-Json -Compress)
                defaultValue: $value
            resources:
            - name: Echo
              type: Microsoft.DSC.Debug/Echo
              properties:
                output: '[parameters(''param1'')]'
"@

        $testError = & {$config_yaml | dsc config get -f - 2>&1}
        $LASTEXITCODE | Should -Be 4
        $testError | Should -Match 'allowed values'
    }

    It 'Default values pass constraint validation for <type>' -TestCases @(
        @{ type = 'string'; value = 'admin'; min = 3; max = 20 }
        @{ type = 'string'; value = 'abc'; min = 3; max = 20 }
        @{ type = 'string'; value = 'abcdefghijklmnopqrst'; min = 3; max = 20 }
        @{ type = 'int'; value = 8080; min = 1; max = 65535 }
        @{ type = 'int'; value = 1; min = 1; max = 65535 }
        @{ type = 'int'; value = 65535; min = 1; max = 65535 }
    ) {
        param($type, $value, $min, $max)

        $minConstraint = if ($type -eq 'string') { "minLength: $min" } else { "minValue: $min" }
        $maxConstraint = if ($type -eq 'string') { "maxLength: $max" } else { "maxValue: $max" }

        $config_yaml = @"
            `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            parameters:
              param1:
                type: $type
                $minConstraint
                $maxConstraint
                defaultValue: $value
            resources:
            - name: Echo
              type: Microsoft.DSC.Debug/Echo
              properties:
                output: '[parameters(''param1'')]'
"@

        $out = $config_yaml | dsc config get -f - | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $out.results[0].result.actualState.output | Should -BeExactly $value
    }

    It 'Default values with allowedValues pass validation for <type>' -TestCases @(
        @{ type = 'string'; value = 'dev'; allowed = @('dev', 'test', 'prod') }
        @{ type = 'string'; value = 'prod'; allowed = @('dev', 'test', 'prod') }
        @{ type = 'int'; value = 5; allowed = @(1, 5, 10) }
        @{ type = 'int'; value = 10; allowed = @(1, 5, 10) }
    ) {
        param($type, $value, $allowed)

        $config_yaml = @"
            `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            parameters:
              param1:
                type: $type
                allowedValues: $($allowed | ConvertTo-Json -Compress)
                defaultValue: $value
            resources:
            - name: Echo
              type: Microsoft.DSC.Debug/Echo
              properties:
                output: '[parameters(''param1'')]'
"@

        $out = $config_yaml | dsc config get -f - | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $out.results[0].result.actualState.output | Should -BeExactly $value
    }

    It 'Inline parameters and parameters file can be used together' {
        $config_yaml = @"
            `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            parameters:
              message:
                type: string
              environment:
                type: string
              port:
                type: int
            resources:
            - name: Echo
              type: Microsoft.DSC.Debug/Echo
              properties:
                output: "[concat('Message: ', parameters('message'), ', Environment: ', parameters('environment'), ', Port: ', string(parameters('port')))]"
"@
        $paramsFile = @{
            parameters = @{
                message = 'Hello from file'
                environment = 'production'
                port = 8080
            }
        } | ConvertTo-Json

        $inlineParams = @{
            parameters = @{
                message = 'Hello from inline'
                port = 3000
            }
        } | ConvertTo-Json

        $file_path = "$TestDrive/test.parameters.json"
        Set-Content -Path $file_path -Value $paramsFile

        $out = dsc config --parameters-file $file_path --parameters $inlineParams get -i $config_yaml | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $out.results[0].result.actualState.output | Should -BeExactly 'Message: Hello from inline, Environment: production, Port: 3000'
    }

    It 'Inline parameters take precedence over parameters file' {
        $config_yaml = @"
            `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            parameters:
              value1:
                type: string
              value2:
                type: string
            resources:
            - name: Echo
              type: Microsoft.DSC.Debug/Echo
              properties:
                output: "[concat(parameters('value1'), '-', parameters('value2'))]"
"@
        $paramsFile = @{
            parameters = @{
                value1 = 'file1'
                value2 = 'file2'
            }
        } | ConvertTo-Json

        $inlineParams = @{
            parameters = @{
                value1 = 'inline1'
            }
        } | ConvertTo-Json

        $file_path = "$TestDrive/test.parameters.json"
        Set-Content -Path $file_path -Value $paramsFile

        $out = dsc config --parameters-file $file_path --parameters $inlineParams get -i $config_yaml | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $out.results[0].result.actualState.output | Should -BeExactly 'inline1-file2'
    }

    It 'Parameters file from stdin can be merged with inline parameters' {
        $config_yaml = @"
            `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            parameters:
              param1:
                type: string
              param2:
                type: string
            resources:
            - name: Echo
              type: Microsoft.DSC.Debug/Echo
              properties:
                output: "[concat(parameters('param1'), '-', parameters('param2'))]"
"@
        $paramsFile = @{
            parameters = @{
                param1 = 'fromStdin'
                param2 = 'alsoFromStdin'
            }
        } | ConvertTo-Json

        $inlineParams = @{
            parameters = @{
                param2 = 'fromInline'
            }
        } | ConvertTo-Json

        $out = $paramsFile | dsc config --parameters-file - --parameters $inlineParams get -i $config_yaml | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $out.results[0].result.actualState.output | Should -BeExactly 'fromStdin-fromInline'
    }

    It 'Merges wrapped and simple array sources with wrapped source <wrappedSource>' -TestCases @(
        @{ wrappedSource = 'file' }
        @{ wrappedSource = 'inline' }
        @{ wrappedSource = 'stdin' }
    ) {
        param($wrappedSource)
        $config_yaml = @"
            `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            parameters:
              region:
                type: string
              urls:
                type: array
            resources:
            - name: Echo
              type: Microsoft.DSC.Debug/Echo
              properties:
                output:
                  region: "[parameters('region')]"
                  urls: "[parameters('urls')]"
"@
        $paramsFile = '{"parameters":{"region":{"value":"fr"}}}'
        $inlineParams = '{"parameters":{"urls":["https://example.test"]}}'

        $filePath = Join-Path $TestDrive 'mixed.parameters.json'
        if ($wrappedSource -eq 'stdin') {
            $out = $paramsFile | dsc config --parameters-file - --parameters $inlineParams get -i $config_yaml | ConvertFrom-Json
        } else {
            if ($wrappedSource -eq 'inline') {
                $paramsFile, $inlineParams = $inlineParams, $paramsFile
            }
            Set-Content -Path $filePath -Value $paramsFile
            $out = dsc config --parameters-file $filePath --parameters $inlineParams get -i $config_yaml | ConvertFrom-Json
        }

        $LASTEXITCODE | Should -Be 0
        $out.results[0].result.actualState.output.region | Should -BeExactly 'fr'
        ConvertTo-Json -InputObject $out.results[0].result.actualState.output.urls -Compress | Should -BeExactly '["https://example.test"]'
    }

    It 'Preserves <format> object values through <inputType>' -TestCases @(
        @{ format = 'simple'; inputType = 'inline' }
        @{ format = 'simple'; inputType = 'merged' }
        @{ format = 'simple'; inputType = 'override' }
        @{ format = 'wrapped'; inputType = 'inline' }
        @{ format = 'wrapped'; inputType = 'merged' }
        @{ format = 'wrapped'; inputType = 'override' }
        @{ format = 'wrapped'; inputType = 'merged override' }
    ) {
        param($format, $inputType)

        $config = @'
$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
parameters:
  settings:
    type: object
  region:
    type: string
resources:
- name: Echo
  type: Microsoft.DSC.Debug/Echo
  properties:
    output:
      settings: "[parameters('settings')]"
      region: "[parameters('region')]"
'@
        $settings = '{"value":"literal","enabled":true}'
        if ($format -eq 'wrapped') {
            $parameters = '{"parameters":{"settings":{"value":' + $settings + '},"region":{"value":"fr"}}}'
        } else {
            $parameters = '{"parameters":{"settings":' + $settings + ',"region":"fr"}}'
        }
        $arguments = @('--parameters', $parameters)
        if ($inputType -like 'merged*') {
            $filePath = Join-Path $TestDrive 'objects.parameters.json'
            Set-Content -Path $filePath -Value $parameters
            $arguments = @('--parameters-file', $filePath, '--parameters', '{"parameters":{"region":"fr"}}')
        }
        if ($inputType -like '*override') {
            $arguments += @('--parameter', 'region', 'fr')
        }

        $out = dsc config @arguments get -i $config | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $out.results[0].result.actualState.output.settings.value | Should -BeExactly 'literal'
        $out.results[0].result.actualState.output.settings.enabled | Should -BeTrue
        @($out.results[0].result.actualState.output.settings.psobject.Properties).Count | Should -Be 2
        $out.results[0].result.actualState.output.region | Should -BeExactly 'fr'
    }

    It 'Parameters file in YAML format can be merged with inline JSON parameters' {
        $config_yaml = @"
            `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            parameters:
              name:
                type: string
              age:
                type: int
            resources:
            - name: Echo
              type: Microsoft.DSC.Debug/Echo
              properties:
                output: "[concat(parameters('name'), ' is ', string(parameters('age')))]"
"@
        $paramsFileYaml = @"
parameters:
  name: John
  age: 30
"@
        $inlineParams = @{
            parameters = @{
                age = 25
            }
        } | ConvertTo-Json

        $file_path = "$TestDrive/test.parameters.yaml"
        Set-Content -Path $file_path -Value $paramsFileYaml

        $out = dsc config --parameters-file $file_path --parameters $inlineParams get -i $config_yaml | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $out.results[0].result.actualState.output | Should -BeExactly 'John is 25'
    }

    It 'Merged parameters work with default values' {
        $config_yaml = @"
            `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            parameters:
              param1:
                type: string
                defaultValue: default1
              param2:
                type: string
                defaultValue: default2
              param3:
                type: string
                defaultValue: default3
            resources:
            - name: Echo
              type: Microsoft.DSC.Debug/Echo
              properties:
                output: "[concat(parameters('param1'), '-', parameters('param2'), '-', parameters('param3'))]"
"@
        $paramsFile = @{
            parameters = @{
                param2 = 'fromFile'
            }
        } | ConvertTo-Json

        $inlineParams = @{
            parameters = @{
                param3 = 'fromInline'
            }
        } | ConvertTo-Json

        $file_path = "$TestDrive/test.parameters.json"
        Set-Content -Path $file_path -Value $paramsFile

        $out = dsc config --parameters-file $file_path --parameters $inlineParams get -i $config_yaml | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $out.results[0].result.actualState.output | Should -BeExactly 'default1-fromFile-fromInline'
    }

    It 'Merged parameters support all data types: <type>' -TestCases @(
        @{ type = 'string'; fileValue = 'file'; inlineValue = 'inline' }
        @{ type = 'int'; fileValue = 100; inlineValue = 200 }
        @{ type = 'bool'; fileValue = $false; inlineValue = $true }
        @{ type = 'array'; fileValue = @('a', 'b'); inlineValue = @('x', 'y', 'z') }
        @{ type = 'object'; fileValue = @{key1='value1'}; inlineValue = @{key2='value2'} }
    ) {
        param($type, $fileValue, $inlineValue)

        $config_yaml = @"
            `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            parameters:
              fileParam:
                type: $type
              inlineParam:
                type: $type
            resources:
            - name: Echo
              type: Microsoft.DSC.Debug/Echo
              properties:
                output: "[concat(string(parameters('fileParam')), '-', string(parameters('inlineParam')))]"
"@
        $paramsFile = @{
            parameters = @{
                fileParam = $fileValue
                inlineParam = $fileValue
            }
        } | ConvertTo-Json

        $inlineParams = @{
            parameters = @{
                inlineParam = $inlineValue
            }
        } | ConvertTo-Json

        $file_path = "$TestDrive/test.parameters.json"
        Set-Content -Path $file_path -Value $paramsFile

        $out = dsc config --parameters-file $file_path --parameters $inlineParams get -i $config_yaml | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        if ($type -eq 'bool') {
            $expectedOutput = "{0}-{1}" -f $fileValue.ToString().ToLower(), $inlineValue.ToString().ToLower()
        }
        elseif ($type -eq 'array') {
            $fileJson = $fileValue | ConvertTo-Json -Compress
            $inlineJson = $inlineValue | ConvertTo-Json -Compress
            $expectedOutput = "{0}-{1}" -f $fileJson, $inlineJson
        }
        elseif ($type -eq 'object') {
            $fileJson = $fileValue | ConvertTo-Json -Compress
            $inlineJson = $inlineValue | ConvertTo-Json -Compress
            $expectedOutput = "{0}-{1}" -f $fileJson, $inlineJson
        }
        else {
            $expectedOutput = "{0}-{1}" -f $fileValue, $inlineValue
        }
        $out.results[0].result.actualState.output | Should -BeExactly $expectedOutput
    }

    It 'Invalid inline parameters format returns error when merging' {
        $config_yaml = @"
            `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            parameters:
              param1:
                type: string
            resources:
            - name: Echo
              type: Microsoft.DSC.Debug/Echo
              properties:
                output: "[parameters('param1')]"
"@
        $paramsFile = @{
            parameters = @{
                param1 = 'valid'
            }
        } | ConvertTo-Json

        $file_path = "$TestDrive/test.parameters.json"
        Set-Content -Path $file_path -Value $paramsFile

        $invalidInlineParams = 'not valid json'

        $out = & {$config_yaml | dsc config --parameters-file $file_path --parameters $invalidInlineParams get -f - 2>&1}
        $LASTEXITCODE | Should -Be 4
        $out | Should -Match 'Failed to merge parameters'
    }

    It 'Invalid parameters file format returns error when merging' {
        $config_yaml = @"
            `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            parameters:
              param1:
                type: string
            resources:
            - name: Echo
              type: Microsoft.DSC.Debug/Echo
              properties:
                output: "[parameters('param1')]"
"@
        $inlineParams = @{
            parameters = @{
                param1 = 'valid'
            }
        } | ConvertTo-Json

        $file_path = "$TestDrive/test.parameters.json"
        Set-Content -Path $file_path -Value 'not valid json'

        $out = & {$config_yaml | dsc config --parameters-file $file_path --parameters $inlineParams get -f - 2>&1}
        $LASTEXITCODE | Should -Be 4
        $out | Should -Match 'Failed to merge parameters'
    }

    It 'Redacts secureString and secureObject values in error messages: <parameter>' -TestCases @(
      @{ parameter = 'sString' }
      @{ parameter = 'sObject' }
    ){
        param($parameter)

        $config = @{
          '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
          parameters = @{
            sString = @{
              type = 'secureString'
              defaultValue = 'mySecret'
            }
            sObject = @{
              type = 'secureObject'
              defaultValue = @{ key = 'mySecret' }
            }
          }
          resources = @(
            @{
              name = 'File'
              type = 'Microsoft.FileSystem.File/Content'
              properties = @{
                path = "$TestDrive/test.txt"
                content = "[parameters('$parameter')]"
              }
            }
          )
        }

        $out = dsc config set -i ($config | ConvertTo-Json -Depth 5) 2>$TestDrive/error.log
        $LASTEXITCODE | Should -Be 2
        $out | Should -BeNullOrEmpty
        Get-Content -Raw -Path $TestDrive/error.log | Should -BeLike "*Error*Schema*'secureString' and 'secureObject' values are not compatible with the schema, use '.secureString' or '.secureObject' in an expression to convert to string or object*"
    }
}
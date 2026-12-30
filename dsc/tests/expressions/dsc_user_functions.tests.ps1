# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

Describe 'user function tests' {
    BeforeAll {
        $originalResourcePath = $env:DSC_RESOURCE_PATH
        $originalRestrictedPath = $env:DSC_RESTRICTED_PATH
        Import-Module (Join-Path $PSScriptRoot '../helpers/DscTestPublicEcho.psm1')
        New-DscPublicEchoManifest -Directory $TestDrive
        $env:DSC_RESTRICTED_PATH = $null
        $env:DSC_RESOURCE_PATH = (@($TestDrive, $originalResourcePath) -ne $null) -join [System.IO.Path]::PathSeparator
    }

    AfterAll {
        $env:DSC_RESOURCE_PATH = $originalResourcePath
        $env:DSC_RESTRICTED_PATH = $originalRestrictedPath
    }
    It 'user function working with expression: <expression>' -TestCases @(
        @{ expression = "[__MyFunction.ComboFunction('test', 42, true)]"; expected = 'test-42-True' }
        @{ expression = "[MyOtherNamespace.ArrayFunction(createArray('a','b','c','d'))]"; expected = @('["b","c","d"]-a') }
    ) {
        param($expression, $expected)

        $configYaml = @"
`$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
functions:
- namespace: __MyFunction
  members:
    ComboFunction:
      parameters:
      - name: StringParam
        type: string
      - name: NumberParam
        type: int
      - name: BoolParam
        type: bool
      output:
        type: string
        value: "[format('{0}-{1}-{2}', parameters('StringParam'), parameters('NumberParam'), parameters('BoolParam'))]"
- namespace: MyOtherNamespace
  members:
    ArrayFunction:
      parameters:
      - name: ArrayParam
        type: array
      output:
        type: array
        value: "[array(format('{0}-{1}', string(skip(parameters('ArrayParam'),1)), first(parameters('ArrayParam'))))]"
resources:
- name: test
  type: Microsoft.DSC.Debug/Echo
  properties:
    output: "$expression"
"@

        $out = dsc -l trace config get -i $configYaml 2>$testdrive/error.log | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content $testdrive/error.log | Out-String)
        $out.results[0].result.actualState.output | Should -Be $expected -Because ($out | ConvertTo-Json -Depth 10 | Out-String)
    }

    It 'Does not trace a secure user-function argument when the result is public' {
        $config = @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
            functions = @(
                @{ namespace = 'example'; members = @{
                    size = @{
                        parameters = @(@{ name = 'input'; type = 'secureString' })
                        output = @{ type = 'int'; value = "[length(parameters('input').secureString)]" }
                    }
                } }
            )
            resources = @(@{
                name = 'Echo'
                type = 'Microsoft.DSC.Debug/Echo'
                properties = @{ output = '[example.size(json(''{"secureString":"private-argument"}''))]' }
            })
        } | ConvertTo-Json -Depth 20 -Compress
        $errorLog = Join-Path $TestDrive 'secure-argument.log'
        $output = dsc --trace-level trace config get -i $config 2> $errorLog
        $LASTEXITCODE | Should -Be 0
        ($output | ConvertFrom-Json).results[0].result.actualState.output | Should -Be 16
        Get-Content -LiteralPath $errorLog -Raw | Should -Not -Match 'private-argument'

        $null = dsc --trace-level trace config validate -i $config 2> $errorLog
        $LASTEXITCODE | Should -Be 0
        Get-Content -LiteralPath $errorLog -Raw | Should -Not -Match 'private-argument'
    }

    It 'Keeps detailed expression errors after a resource with public properties' {
        $config = @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
            resources = @(
                @{ name = 'First'; type = 'Microsoft.DSC.Debug/Echo'; properties = @{ output = 'public' } }
                @{ name = 'Second'; type = 'Microsoft.DSC.Debug/Echo'; properties = @{ output = "[int('public-invalid-int')]" } }
            )
        } | ConvertTo-Json -Depth 20 -Compress
        $errorLog = Join-Path $TestDrive 'public-argument.log'
        $null = dsc --trace-level trace config get -i $config 2> $errorLog
        $LASTEXITCODE | Should -Not -Be 0
        $trace = Get-Content -LiteralPath $errorLog -Raw
        $trace | Should -Match 'public-invalid-int'
        $trace | Should -Not -Match 'expression details are redacted'
    }

    It 'Does not trace a write-only value copied via <source>' -TestCases @(
        @{ source = 'properties()' }
        @{ source = "reference(resourceId('Microsoft.DSC.Debug/Echo', 'First'))" }
    ) {
        param($source)

        $manifestPath = Join-Path $TestDrive 'echo.dsc.resource.json'
        $originalManifest = Get-Content -LiteralPath $manifestPath -Raw
        $manifest = ConvertFrom-Json -InputObject $originalManifest -AsHashtable
        $manifest.schema.embedded.properties.output = @{
            allOf = @(
                $manifest.schema.embedded.properties.output
                @{ type = 'object'; properties = @{ token = @{ type = 'string'; writeOnly = $true } } }
            )
        }
        $config = @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
            resources = @(
                @{ name = 'First'; type = 'Microsoft.DSC.Debug/Echo'; properties = @{ output = @{ token = 'private-write-only' } } }
                @{
                    name = 'Second'
                    type = 'Microsoft.DSC.Debug/Echo'
                    dependsOn = @("[resourceId('Microsoft.DSC.Debug/Echo', 'First')]")
                    properties = @{ output = @{ copied = "[$source.output.token]" } }
                }
            )
        } | ConvertTo-Json -Depth 20 -Compress
        $errorLog = Join-Path $TestDrive 'write-only-copy.log'
        try {
            $manifest | ConvertTo-Json -Depth 100 | Set-Content -LiteralPath $manifestPath
            $output = dsc --trace-level trace config get -i $config 2> $errorLog
            $LASTEXITCODE | Should -Be 0
            ($output | ConvertFrom-Json).results[1].result.actualState.output.copied | Should -BeExactly 'private-write-only'
            Get-Content -LiteralPath $errorLog -Raw | Should -Not -Match 'private-write-only'
        }
        finally {
            Set-Content -LiteralPath $manifestPath -Value $originalManifest -NoNewline
        }
    }

    It 'Scopes reference diagnostics across sensitive, derived, and public results' {
        $echoManifest = Join-Path $TestDrive 'echo.dsc.resource.json'
        $manifestPath = Join-Path $TestDrive 'sensitiveecho.dsc.resource.json'
        $manifest = Get-Content -LiteralPath $echoManifest -Raw | ConvertFrom-Json -AsHashtable
        $manifest.type = 'Test/SensitiveEcho'
        $manifest.Remove('jsonrpc')
        $manifest.schema.embedded.properties.output = @{
            allOf = @(
                $manifest.schema.embedded.properties.output
                @{ properties = @{ token = @{ type = 'string'; writeOnly = $true } } }
            )
        }
        $config = @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
            resources = @(
                @{
                    name = 'Source'
                    type = 'Test/SensitiveEcho'
                    properties = @{ output = @{ token = 'private-reference-canary' } }
                }
                @{
                    name = 'Derived'
                    type = 'Microsoft.DSC.Debug/Echo'
                    dependsOn = @("[resourceId('Test/SensitiveEcho', 'Source')]")
                    properties = @{ output = "[reference(resourceId('Test/SensitiveEcho', 'Source')).output.token]" }
                }
                @{
                    name = 'Public'
                    type = 'Microsoft.DSC.Debug/Echo'
                    dependsOn = @("[resourceId('Microsoft.DSC.Debug/Echo', 'Derived')]")
                    properties = @{ output = "[concat('public', '-reference-canary')]" }
                }
            )
        }
        $errorLog = Join-Path $TestDrive 'reference-scope.log'
        try {
            $manifest | ConvertTo-Json -Depth 100 | Set-Content -LiteralPath $manifestPath
            $output = dsc --trace-level trace config get -i ($config | ConvertTo-Json -Depth 20 -Compress) 2> $errorLog
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorLog | Select-String 'ERROR' | Out-String)
            $results = ($output | ConvertFrom-Json).results
            $results[1].result.actualState.output | Should -BeExactly 'private-reference-canary'
            $results[2].result.actualState.output | Should -BeExactly 'public-reference-canary'
            Get-Content -LiteralPath $errorLog -Raw | Should -Not -Match 'private-reference-canary'

            $probe = @{
                name = 'Probe'
                type = 'Microsoft.DSC.Debug/Echo'
                dependsOn = @("[resourceId('Microsoft.DSC.Debug/Echo', 'Public')]")
                properties = @{ output = "[restartRequired('invalidKind')]" }
            }
            $config.resources += $probe
            $null = dsc --trace-level trace config get -i ($config | ConvertTo-Json -Depth 20 -Compress) 2> $errorLog
            $LASTEXITCODE | Should -Not -Be 0
            Get-Content -LiteralPath $errorLog -Raw | Should -Match 'ERROR.*invalidKind'

            $probe.properties.output = "[restartRequired(reference(resourceId('Microsoft.DSC.Debug/Echo', 'Public')).output)]"
            $null = dsc --trace-level trace config get -i ($config | ConvertTo-Json -Depth 20 -Compress) 2> $errorLog
            $LASTEXITCODE | Should -Not -Be 0
            Get-Content -LiteralPath $errorLog -Raw | Should -Match 'ERROR.*public-reference-canary'

            $probe.properties.output = "[restartRequired(reference(resourceId('Microsoft.DSC.Debug/Echo', 'Derived')).output)]"
            $null = dsc --trace-level trace config get -i ($config | ConvertTo-Json -Depth 20 -Compress) 2> $errorLog
            $LASTEXITCODE | Should -Not -Be 0
            $trace = Get-Content -LiteralPath $errorLog -Raw
            $trace | Should -Match 'ERROR.*expression details are redacted'
            $trace | Should -Not -Match 'private-reference-canary'
        }
        finally {
            Remove-Item -LiteralPath $manifestPath
        }
    }

    It 'user function returning object works' {
        $configYaml = @"
`$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
functions:
- namespace: MyObjectFunction
  members:
    ObjectFunction:
      parameters:
      - name: ObjectParam
        type: object
      output:
        type: object
        value: "[createObject('myKey', concat('#', string(parameters('ObjectParam'))))]"
resources:
- name: test
  type: Microsoft.DSC.Debug/Echo
  properties:
    output: "[MyObjectFunction.ObjectFunction(createObject('key','value'))]"
"@

        $out = dsc -l trace config get -i $configYaml 2>$testdrive/error.log | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content $testdrive/error.log | Out-String)
        $out.results[0].result.actualState.output.myKey | Should -Be '#{"key":"value"}' -Because ($out | ConvertTo-Json -Depth 10 | Out-String)
    }

    It 'user functions cannot call function with expression: <expression>' -TestCases @(
        @{ expression = "[reference('foo/bar')]"; errorText = "The 'reference()' function is not available in user-defined functions" }
        @{ expression = "[utcNow()]"; errorText = "The 'utcNow()' function can only be used as a parameter default" }
        @{ expression = "[variables('myVar')]"; errorText = "The 'variables()' function is not available in user-defined functions" }
        @{ expression = "[MyFunction.OtherFunction()]"; errorText = "Unknown user function 'MyFunction.OtherFunction'" }
        @{ expression = "[MyFunction.BadFunction()]"; errorText = "Unknown user function 'MyFunction.BadFunction'" }
    ) {
        param($expression, $errorText)

        $configYaml = @"
`$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
variables:
  myVar: someValue
functions:
- namespace: MyFunction
  members:
    BadFunction:
      output:
        type: string
        value: "$expression"
    OtherFunction:
      output:
        type: string
        value: "test"
resources:
- name: test
  type: Microsoft.DSC.Debug/Echo
  properties:
    output: "[MyFunction.BadFunction()]"
"@

        dsc -l trace config get -i $configYaml 2>$testdrive/error.log | Out-Null
        $LASTEXITCODE | Should -Be 2 -Because (Get-Content $testdrive/error.log | Out-String)
        (Get-Content $testdrive/error.log -Raw) | Should -BeLike "*$errorText*" -Because (Get-Content $testdrive/error.log | Out-String)
    }

    It 'user function with invalid parameter fails' {
        $configYaml = @"
`$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
functions:
- namespace: MyFunction
  members:
    BadFunction:
      parameters:
      - name: Param1
        type: string
      output:
        type: string
        value: "[parameters('BadParam')]"
resources:
- name: test
  type: Microsoft.DSC.Debug/Echo
  properties:
    output: "[MyFunction.BadFunction('test')]"
"@

        dsc -l trace config get -i $configYaml 2>$testdrive/error.log | Out-Null
        $LASTEXITCODE | Should -Be 2 -Because (Get-Content $testdrive/error.log | Out-String)
        (Get-Content $testdrive/error.log -Raw) | Should -BeLike "*Parameter 'BadParam' not found in context*" -Because (Get-Content $testdrive/error.log | Out-String)
    }

    It 'user function with wrong output type fails' {
        $configYaml = @"
`$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
functions:
- namespace: MyFunction
  members:
    BadFunction:
      output:
        type: int
        value: "'this is a string'"
resources:
- name: test
  type: Microsoft.DSC.Debug/Echo
  properties:
    output: "[MyFunction.BadFunction()]"
"@
        dsc -l trace config get -i $configYaml 2>$testdrive/error.log | Out-Null
        $LASTEXITCODE | Should -Be 2 -Because (Get-Content $testdrive/error.log | Out-String)
        (Get-Content $testdrive/error.log -Raw) | Should -BeLike "*Output of user function 'MyFunction.BadFunction' did not return expected type 'int'*" -Because (Get-Content $testdrive/error.log | Out-String)
    }
}

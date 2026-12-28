# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

Describe 'DSC Actions' {
    It 'Redacts sensitive action stderr and schema-invalid output in <Invocation>' -ForEach @(
        @{ Invocation = 'configuration' }
        @{ Invocation = 'direct MCP action' }
    ) {
        $fixture = (New-Item -ItemType Directory -Path (Join-Path $TestDrive ([guid]::NewGuid()))).FullName
        $manifest = @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/action/manifest.json'
            type = 'Test/SensitiveActionDiagnostics'
            version = '1.0.0'
            supportedOperations = @('get')
            invoke = @{
                executable = 'dsctest'
                args = @('jsonrpc', '--operation', 'action-diagnostic', @{ jsonInputArg = '--input' })
                inputSchema = @{ embedded = @{ properties = @{ token = @{ type = 'string'; writeOnly = $true } } } }
                outputSchema = @{ embedded = @{ properties = @{ token = @{ type = 'integer' } } } }
            }
        }
        $manifest | ConvertTo-Json -Depth 12 | Set-Content -LiteralPath (Join-Path $fixture 'diagnostics.dsc.action.json')
        $previousResourcePath = $env:DSC_RESOURCE_PATH
        $previousRestrictedPath = $env:DSC_RESTRICTED_PATH
        $canary = 'private-action-diagnostic-canary'
        try {
            $env:DSC_RESTRICTED_PATH = $null
            $env:DSC_RESOURCE_PATH = "$fixture$([IO.Path]::PathSeparator)$previousResourcePath"
            if ($Invocation -eq 'configuration') {
                $configuration = @{
                    '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
                    resources = @(@{ name = 'Action'; type = $manifest.type; properties = @{ token = $canary } })
                } | ConvertTo-Json -Depth 12 -Compress
                $diagnostic = dsc --trace-level trace config get -i $configuration 2>&1 | Out-String
                $LASTEXITCODE | Should -Be 2
            } else {
                $requests = @(
                    @{ jsonrpc = '2.0'; id = 1; method = 'initialize'; params = @{ protocolVersion = '2024-11-05'; capabilities = @{}; clientInfo = @{ name = 'test'; version = '1' } } }
                    @{ jsonrpc = '2.0'; method = 'notifications/initialized' }
                    @{ jsonrpc = '2.0'; id = 2; method = 'tools/call'; params = @{ name = 'invoke_dsc_action'; arguments = @{
                        type = $manifest.type
                        properties_json = (@{ token = $canary } | ConvertTo-Json -Compress)
                    } } }
                )
                $diagnostic = & {
                    foreach ($request in $requests) {
                        $request | ConvertTo-Json -Depth 12 -Compress
                    }
                } | dsc --trace-level trace server 2>&1 | Out-String
            }
            $diagnostic | Should -Match 'Child process diagnostic details are redacted'
            $diagnostic | Should -Match 'sensitive values have been redacted'
            $diagnostic | Should -Not -Match $canary
        } finally {
            $env:DSC_RESOURCE_PATH = $previousResourcePath
            $env:DSC_RESTRICTED_PATH = $previousRestrictedPath
        }
    }

    It 'Actions should be listed' {
        $out = dsc action list 'Test/*' | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $out.count | Should -Be 2
        $out[0].type | Should -BeExactly 'Test/Action2'
        $out[0].version | Should -BeExactly '0.1.0'
        $out[0].inputSchema | Should -BeNullOrEmpty
        $out[0].outputSchema | Should -BeNullOrEmpty
        $out[0].author | Should -BeExactly 'DSC Team'
        $out[0].description | Should -Not -BeNullOrEmpty
        $out[0].supportedOperations | Should -Be @('set')
        $out[0].manifest | Should -Not -BeNullOrEmpty
        $out[1].type | Should -BeExactly 'Test/Action'
        $out[1].version | Should -BeExactly '0.1.0'
        $out[1].inputSchema | Should -Not -BeNullOrEmpty
        $out[1].outputSchema | Should -Not -BeNullOrEmpty
        $out[1].author | Should -BeExactly 'DSC Team'
        $out[1].description | Should -Not -BeNullOrEmpty
        $out[1].supportedOperations | Should -Be @('get', 'set', 'test')
        $out[1].manifest | Should -Not -BeNullOrEmpty
    }

    It 'Action should be invokable with <operation>' -TestCases @(
        @{ operation = 'get' }
        @{ operation = 'set' }
        @{ operation = 'test' }
    ) {
        param($operation)

        $config = @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
            resources = @(
                @{
                    name = 'Action Test'
                    type = 'Test/Action'
                    properties = @{
                        inputText = 'Hello world'
                    }
                }
                @{
                    name = 'Echo'
                    type = 'Microsoft.DSC.Debug/Echo'
                    properties = @{
                        output = 'Echo output'
                    }
                }
            )
        }

        $out = dsc config $operation -i ($config | ConvertTo-Json -Depth 5) | ConvertFrom-Json -Depth 5
        $LASTEXITCODE | Should -Be 0
        $property = if ($operation -eq 'set') {
            'afterState'
        } else {
            'actualState'
        }
        $out.results[0].type | Should -BeExactly 'Test/Action'
        $out.results[0].result.$property.outputText | Should -BeExactly 'Hello world' -Because ($out | ConvertTo-Json -Depth 5 | Out-String)
        $out.results[1].type | Should -BeExactly 'Microsoft.DSC.Debug/Echo'
        $out.results[1].result.$property.output | Should -BeExactly 'Echo output'
    }

    It 'Action with version works correct: <expected>' -TestCases @(
        @{ version = '0.1.0'; expected = 'found' }
        @{ version = '0.2.0'; expected = 'error' }
    ) {
        param ($version, $expected)

        $config = @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
            resources = @(
                @{
                    name = 'Action Test'
                    type = 'Test/Action'
                    requireVersion = "=$version"
                    properties = @{
                        inputText = 'Hello world'
                    }
                }
            )
        }

        $out = dsc config get -i ($config | ConvertTo-Json -Depth 5) 2> $TestDrive/error.log | ConvertFrom-Json -Depth 5
        $errorlog = Get-Content $TestDrive/error.log -Raw
        if ($expected -eq 'found') {
            $LASTEXITCODE | Should -Be 0 -Because $errorLog
            $out.results[0].type | Should -BeExactly 'Test/Action'
        } else {
            $LASTEXITCODE | Should -Be 2
            $errorlog | Should -BeLike '*ERROR*Resource not found: Test/Action =0.2.0*'
        }
    }

    It 'Action JSON schema is validated' {
        $config = @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
            resources = @(
                @{
                    name = 'Action Test'
                    type = 'Test/Action'
                    properties = @{
                        invalidProperty = 'Hello world'
                    }
                }
            )
        }

        dsc config get -i ($config | ConvertTo-Json -Depth 5) 2> $TestDrive/error.log
        $errorlog = Get-Content $TestDrive/error.log -Raw
        $LASTEXITCODE | Should -Be 2 -Because $errorlog
        $errorlog | Should -BeLike '*ERROR Schema: "inputText" is a required property*'
    }

    It 'Action with arg expression works correct' {
        $config = @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
            resources = @(
                @{
                    name = 'Action Test'
                    type = 'Test/Action'
                    properties = @{
                        inputText = 'Hello world'
                        expression = 'some expression'
                    }
                }
            )
        }

        $out = dsc config get -i ($config | ConvertTo-Json -Depth 5) | ConvertFrom-Json -Depth 5
        $LASTEXITCODE | Should -Be 0
        $out.results[0].type | Should -BeExactly 'Test/Action'
        $out.results[0].result.actualState.outputText | Should -BeExactly 'Hello world'
        $out.results[0].result.actualState.expression | Should -BeExactly 'some expression foo'
    }
}

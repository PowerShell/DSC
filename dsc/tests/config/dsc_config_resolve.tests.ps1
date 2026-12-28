# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

Describe 'Static configuration resolution' {
    BeforeAll {
        $schema = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
        $errorLog = Join-Path $TestDrive 'resolve-errors.log'
        $leaf = @{
            '$schema' = $schema
            parameters = @{ text = @{ type = 'string'; defaultValue = 'default' } }
            resources = @(
                @{ name = 'Echo'; type = 'Microsoft.DSC.Debug/Echo'; properties = @{ output = "[parameters('text')]" } }
            )
        }
        $leafPath = Join-Path $TestDrive 'leaf.json'
        $leaf | ConvertTo-Json -Depth 30 | Set-Content -Path $leafPath
        $parametersPath = Join-Path $TestDrive 'parameters.yaml'
        'parameters: {text: supplied}' | Set-Content -Path $parametersPath
    }

    It 'Resolves JSON input, YAML stdin, and command-line parameter precedence' {
        $json = $leaf | ConvertTo-Json -Depth 30 -Compress
        $result = dsc config -p '{"parameters":{"text":"inline"}}' --parameter text final resolve -i $json | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $result.resources[0].properties.output | Should -BeExactly 'final'
        $result.PSObject.Properties.Name | Should -Not -Contain 'parameters'

        $yaml = @"
`$schema: $schema
resources:
- name: Number
  type: NotInstalled/Resource
  properties:
    value: "[add(1,2)]"
"@
        $result = $yaml | dsc config resolve -f - | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $result.resources[0].properties.value | Should -Be 3
    }

    It 'Embeds <configurationKind> with <parameterKind>' -ForEach @(
        @{ configurationKind = 'configurationFile'; parameterKind = 'parametersFile' }
        @{ configurationKind = 'configurationFile'; parameterKind = 'parametersContent' }
        @{ configurationKind = 'configurationFile'; parameterKind = 'parameters' }
        @{ configurationKind = 'configurationContent'; parameterKind = 'parametersFile' }
        @{ configurationKind = 'configurationContent'; parameterKind = 'parametersContent' }
        @{ configurationKind = 'configurationContent'; parameterKind = 'parameters' }
        @{ configurationKind = 'configuration'; parameterKind = 'parametersFile' }
        @{ configurationKind = 'configuration'; parameterKind = 'parametersContent' }
        @{ configurationKind = 'configuration'; parameterKind = 'parameters' }
    ) {
        $include = @{}
        $include[$configurationKind] = switch ($configurationKind) {
            'configurationFile' { $leafPath }
            'configurationContent' { $leaf | ConvertTo-Json -Depth 30 -Compress }
            'configuration' {
                $inlineLeaf = $leaf | ConvertTo-Json -Depth 30 | ConvertFrom-Json -AsHashtable
                $inlineLeaf.resources[0].properties.output = "[[parameters('text')]"
                $inlineLeaf
            }
        }
        $include[$parameterKind] = switch ($parameterKind) {
            'parametersFile' { $parametersPath }
            'parametersContent' { 'parameters: {text: supplied}' }
            'parameters' { @{ text = 'supplied' } }
        }
        $config = @{
            '$schema' = $schema
            resources = @(@{ name = 'Include'; type = 'Microsoft.DSC/Include'; properties = $include })
        } | ConvertTo-Json -Depth 40 -Compress
        $result = dsc config resolve -i $config | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $result.resources[0].type | Should -BeExactly 'Microsoft.DSC/Group'
        $result.resources[0].properties.resources[0].properties.output | Should -BeExactly 'supplied'
    }

    It 'Uses each included file directory for nested relative configurations and parameters' {
        $nested = New-Item -ItemType Directory -Path (Join-Path $TestDrive 'nested')
        $leaf | ConvertTo-Json -Depth 30 | Set-Content -Path (Join-Path $nested 'leaf.json')
        'parameters: {text: nested}' | Set-Content -Path (Join-Path $nested 'values.yaml')
        $branch = @{
            '$schema' = $schema
            resources = @(@{
                name = 'Nested'; type = 'Microsoft.DSC/Include'
                properties = @{ configurationFile = 'leaf.json'; parametersFile = 'values.yaml' }
            })
        }
        $branch | ConvertTo-Json -Depth 30 | Set-Content -Path (Join-Path $nested 'branch.json')
        $configPath = Join-Path $TestDrive 'root.yaml'
        @"
`$schema: $schema
resources:
- name: Branch
  type: Microsoft.DSC/Include
  properties:
    configurationFile: nested/branch.json
"@ | Set-Content -Path $configPath
        $result = dsc config resolve -f $configPath | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $result.resources[0].properties.resources[0].properties.resources[0].properties.output | Should -BeExactly 'nested'
    }

    It 'Rejects include cycles while permitting repeated file inclusion' {
        $configPath = Join-Path $TestDrive 'cycle.json'
        $config = @{
            '$schema' = $schema
            resources = @(@{
                name = 'Cycle'; type = 'Microsoft.DSC/Include'; properties = @{ configurationFile = $configPath }
            })
        }
        $config | ConvertTo-Json -Depth 30 | Set-Content -Path $configPath
        $output = dsc config resolve -f $configPath 2>$errorLog
        $LASTEXITCODE | Should -Not -Be 0
        $output | Should -BeNullOrEmpty
        $errorLog | Should -FileContentMatch 'Recursive configuration include'

        $config.resources = @(
            @{ name = 'One'; type = 'Microsoft.DSC/Include'; properties = @{ configurationFile = $leafPath } }
            @{ name = 'Two'; type = 'Microsoft.DSC/Include'; properties = @{ configurationFile = $leafPath } }
        )
        $result = dsc config resolve -i ($config | ConvertTo-Json -Depth 30 -Compress) | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $result.resources | Should -HaveCount 2
    }

    It 'Preserves inline Include parent evaluation with <parameterKind> child parameters' -ForEach @(
        @{ parameterKind = 'default'; expected = 'default' }
        @{ parameterKind = 'inline'; expected = 'supplied' }
    ) {
        $child = $leaf | ConvertTo-Json -Depth 30 | ConvertFrom-Json -AsHashtable
        $child.resources[0].properties.output = "[[parameters('text')]"
        $include = @{ configuration = $child }
        if ($parameterKind -eq 'inline') {
            $include.parameters = @{ text = 'supplied' }
        }
        $config = @{
            '$schema' = $schema
            parameters = @{ text = @{ type = 'string'; defaultValue = 'parent' } }
            resources = @(@{ name = 'Include'; type = 'Microsoft.DSC/Include'; properties = $include })
        } | ConvertTo-Json -Depth 40 -Compress
        $original = dsc config get -i $config | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $resolved = dsc config resolve -i $config
        $LASTEXITCODE | Should -Be 0
        $result = dsc config get -i $resolved | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $result.results[0].result[0].result.actualState.output | Should -BeExactly $expected
        $result.results[0].result[0].result.actualState.output |
            Should -BeExactly $original.results[0].result[0].result.actualState.output
    }

    It 'Resolves Assertion expressions in the child scope with parent parameter <parentValue>' -ForEach @(
        @{ parentValue = $null }
        @{ parentValue = 'parent' }
    ) {
        $config = @{
            '$schema' = $schema
            resources = @(@{ name = 'Assertion'; type = 'Microsoft.DSC/Assertion'; properties = $leaf })
        }
        if ($null -ne $parentValue) {
            $config.parameters = @{ text = @{ type = 'string'; defaultValue = $parentValue } }
        }
        $resolved = dsc config resolve -i ($config | ConvertTo-Json -Depth 40 -Compress)
        $LASTEXITCODE | Should -Be 0
        ($resolved | ConvertFrom-Json).resources[0].properties.resources[0].properties.output |
            Should -BeExactly 'default'
        $result = dsc config get -i $resolved | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $result.hadErrors | Should -BeFalse
    }

    It 'Keeps unclassified <type> child defaults out of diagnostics' -ForEach @(
        @{ type = 'Microsoft.DSC/Group' }
        @{ type = 'Microsoft.DSC/Assertion' }
    ) {
        $canary = 'private-group-child-default-canary'
        $child = $leaf | ConvertTo-Json -Depth 30 | ConvertFrom-Json -AsHashtable
        $child.parameters.text.defaultValue = $canary
        $config = @{
            '$schema' = $schema
            resources = @(@{ name = 'Child'; type = $type; properties = $child })
        } | ConvertTo-Json -Depth 40 -Compress
        $diagnostics = Join-Path $TestDrive 'child-diagnostics.log'
        $resolved = dsc --trace-level trace config resolve -i $config 2> $diagnostics
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $diagnostics -Raw)
        ($resolved | ConvertFrom-Json).resources[0].properties.resources[0].properties.output |
            Should -BeExactly $canary
        $diagnostics | Should -Not -FileContentMatch $canary
    }

    It 'Preserves custom group scopes without discovering their manifests during resolution' {
        $fixture = New-Item -ItemType Directory -Path (Join-Path $TestDrive 'customgroup')
        $manifestPath = Join-Path $PSScriptRoot '..' '..' 'group.dsc.resource.json'
        $manifest = Get-Content -Raw -LiteralPath $manifestPath | ConvertFrom-Json -AsHashtable
        $manifest.type = 'Test/ScopedGroup'
        $manifest | ConvertTo-Json -Depth 30 | Set-Content -Path (Join-Path $fixture 'group.dsc.resource.json')
        $config = @{
            '$schema' = $schema
            parameters = @{ text = @{ type = 'string'; defaultValue = 'parent' } }
            resources = @(@{ name = 'Custom'; type = 'Test/ScopedGroup'; properties = $leaf })
        } | ConvertTo-Json -Depth 40 -Compress

        # Resolve before installing the group fixture so its manifest cannot affect evaluation.
        $resolved = dsc config resolve --preserve-properties Test/Unused --preserve-properties test/scopedgroup -i $config
        $LASTEXITCODE | Should -Be 0
        $properties = ($resolved | ConvertFrom-Json).resources[0].properties
        $properties.parameters.text.defaultValue | Should -BeExactly 'default'
        $properties.resources[0].properties.output | Should -BeExactly "[parameters('text')]"
        $oldResourcePath = $env:DSC_RESOURCE_PATH
        try {
            $bin = Split-Path -Parent (Get-Command dsc).Source
            $env:DSC_RESOURCE_PATH = "$fixture$([IO.Path]::PathSeparator)$bin$([IO.Path]::PathSeparator)$oldResourcePath"
            $original = dsc config get -i $config | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0
            $result = dsc config get -i $resolved | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0
            $result.results[0].result[0].result.actualState.output | Should -BeExactly 'default'
            $result.results[0].result[0].result.actualState.output |
                Should -BeExactly $original.results[0].result[0].result.actualState.output
        } finally {
            $env:DSC_RESOURCE_PATH = $oldResourcePath
        }
    }

    It 'Keeps a write-only child value in nested group output but out of the trace' {
        $fixture = New-Item -ItemType Directory -Path (Join-Path $TestDrive 'groupdiagnostics')
        $bin = Split-Path -Parent (Get-Command dsc).Source
        $manifest = Get-Content -LiteralPath (Join-Path $bin 'echo.dsc.resource.json') -Raw | ConvertFrom-Json -AsHashtable
        $manifest.type = 'Test/GroupDiagnostics'
        $manifest.Remove('jsonrpc')
        $manifest.schema = @{ embedded = @{ properties = @{ output = @{ type = 'string'; writeOnly = $true } } } }
        $manifest | ConvertTo-Json -Depth 20 | Set-Content -LiteralPath (Join-Path $fixture 'echo.dsc.resource.json')
        $config = @{
            '$schema' = $schema
            resources = @(@{ name = 'Outer'; type = 'Microsoft.DSC/Group'; properties = @{
                '$schema' = $schema
                resources = @(@{ name = 'Inner'; type = 'Microsoft.DSC/Group'; properties = @{
                    '$schema' = $schema
                    resources = @(
                        @{ name = 'Echo'; type = $manifest.type; properties = @{ output = 'private-group-output' } }
                        @{ name = 'Public'; type = 'Microsoft.DSC.Debug/Echo'; properties = @{ output = 'public-group-output' } }
                    )
                } })
            } })
        } | ConvertTo-Json -Depth 20 -Compress
        $oldResourcePath = $env:DSC_RESOURCE_PATH
        $oldRestrictedPath = $env:DSC_RESTRICTED_PATH
        try {
            $env:DSC_RESTRICTED_PATH = $null
            $env:DSC_RESOURCE_PATH = "$fixture$([IO.Path]::PathSeparator)$bin"
            $result = dsc --trace-level trace config get -i $config 2> $errorLog | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorLog -Raw)
            $result.results[0].result[0].result[0].result.actualState.output | Should -BeExactly 'private-group-output'
            Get-Content -LiteralPath $errorLog -Raw | Should -Not -Match 'private-group-output'
        } finally {
            $env:DSC_RESOURCE_PATH = $oldResourcePath
            $env:DSC_RESTRICTED_PATH = $oldRestrictedPath
        }
    }

    It 'Preserves nested array values across resolve and deployment' {
        $config = @{
            '$schema' = $schema
            resources = @(@{
                name = 'Echo'; type = 'Microsoft.DSC.Debug/Echo'
                properties = @{ output = @{ rows = "[json('[[1,2],[3,4]]')]"; literal = '[[notAnExpression]' } }
            })
        } | ConvertTo-Json -Depth 30 -Compress
        $original = dsc config get -i $config | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $resolved = dsc config resolve -i $config
        $LASTEXITCODE | Should -Be 0
        $again = dsc config resolve -i $resolved
        $LASTEXITCODE | Should -Be 0
        $again | Should -BeExactly $resolved
        $result = dsc config get -i $resolved | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $actual = $result.results[0].result.actualState.output
        $actual.rows | Should -HaveCount 2
        $actual.rows[0][1] | Should -Be 2
        $actual.rows[1][0] | Should -Be 3
        $actual.literal | Should -BeExactly '[notAnExpression]'
        ($actual | ConvertTo-Json -Depth 30 -Compress) |
            Should -BeExactly ($original.results[0].result.actualState.output | ConvertTo-Json -Depth 30 -Compress)
    }

    It 'Rejects <expression> without emitting a partial configuration' -ForEach @(
        @{ expression = "[envvar('PATH')]" }
        @{ expression = "[path('C:\','test')]" }
    ) {
        $config = @{
            '$schema' = $schema
            resources = @(@{
                name = 'Runtime'; type = 'NotInstalled/Resource'; properties = @{ value = $expression }
            })
        } | ConvertTo-Json -Depth 30 -Compress
        $output = dsc config resolve -i $config 2>$errorLog
        $LASTEXITCODE | Should -Not -Be 0
        $output | Should -BeNullOrEmpty
        $errorLog | Should -FileContentMatch 'requires runtime information'
    }

    It 'Preserves the hidden Include result envelope' {
        $inputJson = @{ configuration = $leaf; parameters = @{ text = 'included' } } | ConvertTo-Json -Depth 30 -Compress
        $result = dsc config --as-include resolve -i $inputJson | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $result.configuration.resources[0].type | Should -BeExactly 'Microsoft.DSC.Debug/Echo'
        $result.parameters.text | Should -BeExactly 'included'
    }

    It 'Redacts failed secure <parameterType> defaults during static resolution' -ForEach @(
        @{ parameterType = 'secureString'; defaultValue = "[int('resolve-private-default')]" }
        @{ parameterType = 'secureObject'; defaultValue = @{ nested = "[int('resolve-private-default')]" } }
    ) {
        $config = @{
            '$schema' = $schema
            parameters = @{ secret = @{ type = $parameterType; defaultValue = $defaultValue } }
            resources = @()
        } | ConvertTo-Json -Depth 30 -Compress
        $output = dsc --trace-level trace config resolve -i $config 2>$errorLog
        $LASTEXITCODE | Should -Not -Be 0
        $output | Should -BeNullOrEmpty
        $diagnostics = Get-Content -LiteralPath $errorLog -Raw
        $diagnostics | Should -Match "Failed to evaluate the default for secure parameter 'secret'"
        $diagnostics | Should -Not -Match 'resolve-private-default'
    }

    It 'Redacts secure output bodies in unused user functions' {
        $config = @{
            '$schema' = $schema
            resources = @()
            functions = @(
                @{ namespace = 'example'; members = @{
                    secret = @{ parameters = @(); output = @{
                        type = 'secureString'; value = "[concat('resolve-private-function','-body')]"
                    } }
                } }
            )
        } | ConvertTo-Json -Depth 20 -Compress
        $output = dsc --trace-level trace config resolve -i $config 2> $errorLog
        $LASTEXITCODE | Should -Be 0
        ($output | ConvertFrom-Json).resources | Should -BeNullOrEmpty
        Get-Content -LiteralPath $errorLog -Raw | Should -Not -Match 'resolve-private-function'
    }

    It 'Does not trace secure user function bodies or intermediate results when called' {
        $config = @{
            '$schema' = $schema
            resources = @()
            functions = @(
                @{ namespace = 'example'; members = @{
                    secret = @{ parameters = @(); output = @{
                        type = 'secureString'; value = "[concat('resolve-private-function','-body')]"
                    } }
                } }
            )
            variables = @{ size = "[length(example.secret())]" }
            outputs = @{
                size = @{ type = 'int'; value = "[variables('size')]" }
                public = @{ type = 'string'; value = '[example.secret()]' }
            }
        } | ConvertTo-Json -Depth 20 -Compress
        $output = dsc --trace-level trace config resolve -i $config 2> $errorLog
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorLog -Raw)
        $resolved = $output | ConvertFrom-Json
        $resolved.outputs.size.value | Should -Be "[json('29')]"
        $resolved.outputs.public.value | Should -Be '[json(''"resolve-private-function-body"'')]'
        Get-Content -LiteralPath $errorLog -Raw | Should -Not -Match 'resolve-private-function'
    }

    It 'Does not trace a resolved name derived from a secure parameter' {
        $config = @{
            '$schema' = $schema
            parameters = @{ credential = @{ type = 'secureString'; defaultValue = 'private-name' } }
            resources = @(@{
                name = "[parameters('credential').secureString]"
                type = 'Microsoft.DSC.Debug/Echo'
                condition = "[equals(parameters('credential').secureString, 'private-name')]"
                properties = @{ output = 'public' }
            })
        } | ConvertTo-Json -Depth 20 -Compress
        $output = dsc --trace-level trace config resolve -i $config 2> $errorLog
        $LASTEXITCODE | Should -Be 0
        ($output | ConvertFrom-Json).resources[0].name | Should -BeExactly 'private-name'
        Get-Content -LiteralPath $errorLog -Raw | Should -Not -Match 'private-name'
    }

    It 'Does not trace authored name expressions during validation' {
        $config = @{
            '$schema' = $schema
            resources = @(
                @{ name = "[concat('validate-private-name', '-suffix')]"; type = 'Microsoft.DSC.Debug/Echo'; properties = @{ output = 'public' } }
                @{ name = '[[public-literal-name]'; type = 'Microsoft.DSC.Debug/Echo'; properties = @{ output = 'public' } }
            )
        } | ConvertTo-Json -Depth 20 -Compress
        $null = dsc --trace-level trace config validate -i $config 2> $errorLog
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorLog -Raw)
        $diagnostic = Get-Content -LiteralPath $errorLog -Raw
        $diagnostic | Should -Not -Match 'validate-private-name'
        $diagnostic | Should -Match 'public-literal-name'
    }

    It 'Hides export-only write-only inputs before expression evaluation and preserves the result' {
        $fixture = New-Item -ItemType Directory -Path (Join-Path $TestDrive 'exportdiagnostics')
        $bin = Split-Path -Parent (Get-Command dsc).Source
        $manifest = Get-Content -LiteralPath (Join-Path $bin 'echo.dsc.resource.json') -Raw | ConvertFrom-Json -AsHashtable
        $manifest.type = 'Test/ExportDiagnostics'
        $manifest.Remove('jsonrpc')
        $manifest.schema = @{ embedded = @{ type = 'object' } }
        $manifest.export.schema = @{ embedded = @{ properties = @{ output = @{ type = 'string'; writeOnly = $true } } } }
        $manifest | ConvertTo-Json -Depth 20 | Set-Content -LiteralPath (Join-Path $fixture 'export.dsc.resource.json')
        $config = @{
            '$schema' = $schema
            resources = @(@{
                name = 'Export'; type = $manifest.type
                properties = @{ output = "[concat('private-export-input', '-value')]" }
            })
        } | ConvertTo-Json -Depth 20 -Compress
        $oldResourcePath = $env:DSC_RESOURCE_PATH
        $oldRestrictedPath = $env:DSC_RESTRICTED_PATH
        try {
            $env:DSC_RESTRICTED_PATH = $null
            $env:DSC_RESOURCE_PATH = "$fixture$([IO.Path]::PathSeparator)$bin"
            $result = dsc --trace-level trace config export -i $config 2> $errorLog | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorLog -Raw)
            $result.resources[0].properties.output | Should -BeExactly 'private-export-input-value'
            Get-Content -LiteralPath $errorLog -Raw | Should -Not -Match 'private-export-input'
        } finally {
            $env:DSC_RESOURCE_PATH = $oldResourcePath
            $env:DSC_RESTRICTED_PATH = $oldRestrictedPath
        }
    }

    It 'Does not trace secure markers in ordinary <Source> objects with sibling keys' -ForEach @(
        @{ Source = 'parameter' }
        @{ Source = 'variable' }
    ) {
        $config = @{ '$schema' = $schema; resources = @() }
        $value = @{ nested = @(@{ secureString = 'private-marker-canary'; extra = $true }) }
        if ($Source -eq 'parameter') {
            $config.parameters = @{ input = @{ type = 'object'; defaultValue = $value } }
            $expression = "[parameters('input')]"
        } else {
            $config.variables = @{ input = $value }
            $expression = "[variables('input')]"
        }
        $config.outputs = @{ value = @{ type = 'object'; value = $expression } }
        $output = dsc --trace-level trace config resolve -i ($config | ConvertTo-Json -Depth 20 -Compress) 2> $errorLog
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorLog -Raw)
        ($output | ConvertFrom-Json).outputs.value.value | Should -Match 'private-marker-canary'
        Get-Content -LiteralPath $errorLog -Raw | Should -Not -Match 'private-marker-canary'
    }

    It 'Does not trace authored or evaluated expressions that construct secure values' {
        $config = @{
            '$schema' = $schema
            resources = @()
            variables = @{ token = '[json(''{"secureString":"private-variable"}'')]' }
            outputs = @{
                token = @{ type = 'string'; value = "[variables('token').secureString]" }
                direct = @{ type = 'string'; value = '[json(''{"secureString":"private-output"}'').secureString]' }
            }
        } | ConvertTo-Json -Depth 20 -Compress
        $output = dsc --trace-level trace config resolve -i $config 2> $errorLog
        $LASTEXITCODE | Should -Be 0
        $resolved = $output | ConvertFrom-Json
        $resolved.outputs.token.value | Should -Match 'private-variable'
        $resolved.outputs.direct.value | Should -Match 'private-output'
        Get-Content -LiteralPath $errorLog -Raw | Should -Not -Match 'private-variable|private-output'
    }

    It 'Does not trace sensitive values produced by <source>' -ForEach @(
        @{ source = 'public parameter defaults'; declaration = 'parameters'; expression = "[parameters('text')]"; canary = 'private-default' }
        @{ source = 'public function bodies'; declaration = 'functions'; expression = '[example.text()]'; canary = 'private-function' }
    ) {
        $value = '[json(''{{"secureString":"{0}"}}'').secureString]' -f $canary
        $config = @{
            '$schema' = $schema
            resources = @()
            outputs = @{ text = @{ type = 'string'; value = $expression } }
        }
        if ($declaration -eq 'parameters') {
            $config.parameters = @{ text = @{ type = 'string'; defaultValue = $value } }
        }
        else {
            $config.functions = @(@{
                namespace = 'example'
                members = @{ text = @{ parameters = @(); output = @{ type = 'string'; value = $value } } }
            })
        }
        $output = dsc --trace-level trace config resolve -i ($config | ConvertTo-Json -Depth 20 -Compress) 2> $errorLog
        $LASTEXITCODE | Should -Be 0
        ($output | ConvertFrom-Json).outputs.text.value | Should -Match $canary
        Get-Content -LiteralPath $errorLog -Raw | Should -Not -Match $canary
    }

    It 'Masks authored resource names and invalid copy counts in diagnostics' {
        $config = @{
            '$schema' = $schema
            resources = @(@{
                name = '[json(''{"secureString":"private-authored-name"}'').secureString]'
                type = 'Microsoft.DSC.Debug/Echo'
                properties = @{ output = 'public' }
            })
        }
        $output = dsc --trace-level trace config get -i ($config | ConvertTo-Json -Depth 20 -Compress) 2> $errorLog
        $LASTEXITCODE | Should -Be 0
        ($output | ConvertFrom-Json).results[0].name | Should -BeExactly 'private-authored-name'
        Get-Content -LiteralPath $errorLog -Raw | Should -Not -Match 'private-authored-name'

        $config.resources[0].copy = @{
            name = 'loop'
            count = '[json(''{"secureString":"private-count"}'').secureString]'
        }
        $null = dsc --trace-level trace config get -i ($config | ConvertTo-Json -Depth 20 -Compress) 2> $errorLog
        $LASTEXITCODE | Should -Not -Be 0
        Get-Content -LiteralPath $errorLog -Raw | Should -Not -Match 'private-count|private-authored-name'
    }

    It 'Does not expose a sensitive computed dependency type on mismatch' {
        $config = @{
            '$schema' = $schema
            parameters = @{ kind = @{ type = 'secureString'; defaultValue = 'PrivateCanary/Resource' } }
            resources = @(
                @{ name = 'First'; type = 'Microsoft.DSC.Debug/Echo'; properties = @{ output = 'public' } }
                @{
                    name = 'Second'
                    type = 'Microsoft.DSC.Debug/Echo'
                    dependsOn = @("[resourceId(parameters('kind').secureString, 'First')]")
                    properties = @{ output = 'public' }
                }
            )
        } | ConvertTo-Json -Depth 20 -Compress
        $null = dsc --trace-level trace config get -i $config 2> $errorLog
        $LASTEXITCODE | Should -Not -Be 0
        $diagnostics = Get-Content -LiteralPath $errorLog -Raw
        $diagnostics | Should -Match 'does not match'
        $diagnostics | Should -Not -Match 'PrivateCanary/Resource'
    }

    It 'Omits computed Include paths from lookup failures' -ForEach @(
        @{ Key = 'configurationFile' }
        @{ Key = 'parametersFile' }
    ) {
        $properties = @{ configurationFile = $leafPath }
        $properties[$Key] = "[parameters('path').secureString]"
        $config = @{
            '$schema' = $schema
            parameters = @{ path = @{ type = 'secureString'; defaultValue = 'missing-private-include-canary.json' } }
            resources = @(@{ name = 'Include'; type = 'Microsoft.DSC/Include'; properties = $properties })
        } | ConvertTo-Json -Depth 30 -Compress
        $null = dsc --trace-level trace config resolve -i $config 2> $errorLog
        $LASTEXITCODE | Should -Not -Be 0
        $diagnostic = Get-Content -LiteralPath $errorLog -Raw
        $diagnostic | Should -Match 'Failed to load configuration include'
        $diagnostic | Should -Not -Match 'missing-private-include-canary'
    }

    It 'Hides literal Include contents rejected during envelope loading' {
        $config = @{
            '$schema' = $schema
            resources = @(@{
                name = 'Include'
                type = 'Microsoft.DSC/Include'
                properties = @{ configuration = 'private-include-content-canary' }
            })
        } | ConvertTo-Json -Depth 10 -Compress
        $null = dsc --trace-level trace config resolve -i $config 2> $errorLog
        $LASTEXITCODE | Should -Not -Be 0
        $diagnostic = Get-Content -LiteralPath $errorLog -Raw
        $diagnostic | Should -Match 'Failed to load configuration include'
        $diagnostic | Should -Not -Match 'private-include-content-canary'
    }

    It 'Hides malformed declarations before runtime document validation' {
        $config = @{
            '$schema' = $schema
            parameters = @{ token = @{ type = 'secureString'; allowedValues = 'private-malformed-parameter-canary' } }
            resources = @()
        } | ConvertTo-Json -Depth 10 -Compress
        $null = dsc --trace-level trace config get -i $config 2> $errorLog
        $LASTEXITCODE | Should -Not -Be 0
        $diagnostic = Get-Content -LiteralPath $errorLog -Raw
        $diagnostic | Should -Match 'Failed to deserialize configuration'
        $diagnostic | Should -Not -Match 'private-malformed-parameter-canary'
    }

    It 'Omits malformed secure constraints from resolve diagnostics' {
        $canary = 'private-malformed-secure-constraint'
        $config = @{
            '$schema' = $schema
            parameters = @{ token = @{ type = 'secureString'; defaultValue = $canary; minLength = $canary } }
            resources = @()
        } | ConvertTo-Json -Depth 10 -Compress
        $null = dsc --trace-level trace config resolve -i $config 2> $errorLog
        $LASTEXITCODE | Should -Not -Be 0
        $errorLog | Should -Not -FileContentMatch $canary
    }

    It 'Hides parameter and variable values before resource expression evaluation' {
        $config = @{
            '$schema' = $schema
            parameters = @{ text = @{ type = 'string'; defaultValue = "[concat('private-default', '-canary')]" } }
            variables = @{ label = "[concat('private-variable', '-canary')]" }
            resources = @(@{
                name = 'Echo'
                type = 'Microsoft.DSC.Debug/Echo'
                properties = @{ output = "[concat(parameters('text'), variables('label'))]" }
            })
        } | ConvertTo-Json -Depth 30 -Compress
        $output = dsc --trace-level trace config resolve -i $config 2> $errorLog
        $LASTEXITCODE | Should -Be 0
        ($output | ConvertFrom-Json).resources[0].properties.output | Should -BeExactly 'private-default-canaryprivate-variable-canary'
        Get-Content -LiteralPath $errorLog -Raw | Should -Not -Match 'private-default|private-variable'
    }

    It 'Hides unclassified parameters in a subprocess-backed Include without changing the result' {
        $config = @{
            '$schema' = $schema
            resources = @(@{
                name = 'Include'
                type = 'Microsoft.DSC/Include'
                properties = @{
                    parameters = @{ text = 'private-subprocess-include-canary' }
                    configuration = @{
                        '$schema' = $schema
                        parameters = @{ text = @{ type = 'string' } }
                        resources = @(@{
                            name = 'Echo'
                            type = 'Microsoft.DSC.Debug/Echo'
                            properties = @{ output = "[[parameters('text')]" }
                        }, @{
                            name = 'Group'
                            type = 'Microsoft.DSC/Group'
                            properties = @{
                                '$schema' = $schema
                                resources = @(@{
                                    name = "[[concat('private-nested', '-group-canary')]"
                                    type = 'Microsoft.DSC.Debug/Echo'
                                    properties = @{ output = 'nested' }
                                })
                            }
                        })
                    }
                }
            })
        } | ConvertTo-Json -Depth 30 -Compress
        $output = dsc --trace-level trace config get -i $config 2> $errorLog
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorLog -Raw)
        ($output -join "`n") | Should -Match 'private-subprocess-include-canary'
        ($output -join "`n") | Should -Match 'private-nested-group-canary'
        Get-Content -LiteralPath $errorLog -Raw | Should -Not -Match 'private-subprocess-include-canary|private-nested-group-canary'
    }

    It 'Retains parent redaction while binding an inline Include' {
        $config = @{
            '$schema' = $schema
            parameters = @{ credential = @{ type = 'secureString'; defaultValue = 'private-include' } }
            resources = @(@{
                name = 'Include'
                type = 'Microsoft.DSC/Include'
                properties = @{
                    parameters = @{ text = "[parameters('credential').secureString]" }
                    configuration = @{
                        '$schema' = $schema
                        parameters = @{ text = @{ type = 'string' } }
                        variables = @{ label = "[parameters('credential').secureString]" }
                        resources = @(@{
                            name = "[parameters('credential').secureString]"
                            type = 'Microsoft.DSC.Debug/Echo'
                            properties = @{ output = "[[parameters('text')]" }
                        })
                    }
                }
            })
        } | ConvertTo-Json -Depth 30 -Compress
        $output = dsc --trace-level trace config resolve -i $config 2> $errorLog
        $LASTEXITCODE | Should -Be 0
        $child = ($output | ConvertFrom-Json).resources[0].properties.resources[0]
        $child.name | Should -BeExactly 'private-include'
        $child.properties.output | Should -BeExactly 'private-include'
        Get-Content -LiteralPath $errorLog -Raw | Should -Not -Match 'private-include'
    }

    It 'Masks a materialized copy name in trace and progress without changing result identity' {
        $config = @{
            '$schema' = $schema
            parameters = @{ credential = @{ type = 'secureString'; defaultValue = 'private-copy-name' } }
            resources = @(@{
                name = "[parameters('credential').secureString]"
                type = 'Microsoft.DSC.Debug/Echo'
                copy = @{ name = 'instances'; count = 1 }
                properties = @{ output = 'public' }
            })
        } | ConvertTo-Json -Depth 20 -Compress
        $output = dsc --trace-level trace --progress-format json config get -i $config 2> $errorLog
        $LASTEXITCODE | Should -Be 0
        ($output | ConvertFrom-Json).results[0].name | Should -BeExactly 'private-copy-name'
        Get-Content -LiteralPath $errorLog -Raw | Should -Not -Match 'private-copy-name'
    }

    It 'Does not log a skipped resource condition result derived from a secure parameter' {
        $config = @{
            '$schema' = $schema
            parameters = @{ credential = @{ type = 'secureString'; defaultValue = 'private-condition' } }
            resources = @(@{
                name = 'Skipped'
                type = 'Microsoft.DSC.Debug/Echo'
                condition = "[parameters('credential').secureString]"
                properties = @{ output = 'public' }
            })
        } | ConvertTo-Json -Depth 20 -Compress
        $output = dsc --trace-level trace config get -i $config 2> $errorLog
        $LASTEXITCODE | Should -Be 0
        ($output | ConvertFrom-Json).results | Should -BeNullOrEmpty
        $trace = Get-Content -LiteralPath $errorLog -Raw
        $trace | Should -Match "Skipping resource 'Skipped'.*<secureValue>"
        $trace | Should -Not -Match 'private-condition'
    }

    It 'Identifies the secure output without logging its failing <field>' -ForEach @(
        @{ field = 'condition' }
        @{ field = 'value' }
    ) {
        $secureOutput = @{ type = 'secureString'; value = 'unused' }
        $secureOutput[$field] = "[int('resolve-private-output')]"
        $config = @{
            '$schema' = $schema
            resources = @()
            outputs = @{ secret = $secureOutput }
        } | ConvertTo-Json -Depth 20 -Compress
        $output = dsc --trace-level trace config resolve -i $config 2> $errorLog
        $LASTEXITCODE | Should -Not -Be 0
        $output | Should -BeNullOrEmpty
        $diagnostics = Get-Content -LiteralPath $errorLog -Raw
        $diagnostics | Should -Match "Failed to evaluate secure output 'secret'"
        $diagnostics | Should -Not -Match 'resolve-private-output'
    }

    It 'Redacts a failed nested resource input expression without discovering the resource' {
        $config = @{
            '$schema' = $schema
            resources = @(
                @{ name = 'test'; type = 'NotInstalled/Resource'; properties = @{
                    credential = @{ password = "[int('resolve-private-input')]" }
                } }
            )
        } | ConvertTo-Json -Depth 20 -Compress
        $output = dsc --trace-level trace config resolve -i $config 2> $errorLog
        $LASTEXITCODE | Should -Not -Be 0
        $output | Should -BeNullOrEmpty
        $diagnostics = Get-Content -LiteralPath $errorLog -Raw
        $diagnostics | Should -Match "Failed to evaluate configuration input for 'NotInstalled/Resource'"
        $diagnostics | Should -Not -Match 'resolve-private-input'
    }

    It 'Uses the mounted system root when binding the hidden Include envelope' {
        $mountedRoot = New-Item -ItemType Directory -Path (Join-Path $TestDrive 'mounted-root')
        $config = @{
            '$schema' = $schema
            parameters = @{ root = @{ type = 'string'; defaultValue = '[systemRoot()]' } }
            resources = @()
        }
        $inputJson = @{ configuration = $config } | ConvertTo-Json -Depth 30 -Compress
        $result = dsc config --system-root $mountedRoot.FullName --as-include resolve -i $inputJson | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $result.parameters.root | Should -BeExactly $mountedRoot.FullName
        $result.configuration.parameters.root.defaultValue | Should -BeExactly '[systemRoot()]'
    }

    It 'Rejects a nonexistent mounted root for the hidden Include envelope' {
        $inputJson = @{ configuration = $leaf } | ConvertTo-Json -Depth 30 -Compress
        $missingRoot = Join-Path $TestDrive 'nonexistent-mounted-root'
        $output = dsc config --system-root $missingRoot --as-include resolve -i $inputJson 2>$errorLog
        $LASTEXITCODE | Should -Not -Be 0
        $output | Should -BeNullOrEmpty
        $errorLog | Should -FileContentMatch 'Target path does not exist'
    }

    It 'Rejects preserved copy-loop properties without emitting an unusable configuration' {
        $config = @{
            '$schema' = $schema
            resources = @(
                @{ name = 'Valid'; type = 'Microsoft.DSC.Debug/Echo'; properties = @{ output = 'valid' } }
                @{
                    name = "[format('[Item-{0}]',copyIndex())]"; type = 'NotInstalled/Group'
                    copy = @{ name = 'items'; count = 2 }
                    properties = @{ index = '[copyIndex()]' }
                }
            )
        } | ConvertTo-Json -Depth 30 -Compress
        $output = dsc config resolve --preserve-properties NotInstalled/Group -i $config 2>$errorLog
        $LASTEXITCODE | Should -Not -Be 0
        $output | Should -BeNullOrEmpty
        $errorLog | Should -FileContentMatch 'Property preservation cannot be combined with resource copy loops'
    }

    It 'Consumes saved copy context for resource name <name> without changing deployment' -ForEach @(
        @{ name = 'Saved' }
        @{ name = '[[literal]' }
    ) {
        $config = @{
            '$schema' = $schema
            resources = @(@{
                name = $name; type = 'Microsoft.DSC.Debug/Echo'
                metadata = @{ 'Microsoft.DSC' = @{ copyLoops = @{ items = 4 } }; custom = 'retained' }
                properties = @{ output = "[copyIndex('items',2)]" }
            })
        } | ConvertTo-Json -Depth 30 -Compress
        $original = dsc config get -i $config | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $resolvedJson = dsc config resolve -i $config
        $LASTEXITCODE | Should -Be 0
        $resolved = $resolvedJson | ConvertFrom-Json
        $resolved.resources[0].properties.output | Should -Be 6
        $resolved.resources[0].metadata.custom | Should -BeExactly 'retained'
        $resolved.resources[0].metadata.'Microsoft.DSC'.PSObject.Properties.Name | Should -Not -Contain 'copyLoops'
        $actual = dsc config get -i $resolvedJson | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $actual.results[0].name | Should -BeExactly $original.results[0].name
        $actual.results[0].result.actualState.output | Should -Be $original.results[0].result.actualState.output
    }

    It 'Uses saved copy context for Include descriptor expressions' {
        $config = @{
            '$schema' = $schema
            resources = @(@{
                name = 'SavedInclude'; type = 'Microsoft.DSC/Include'
                metadata = @{ 'Microsoft.DSC' = @{ copyLoops = @{ items = 4 } } }
                properties = @{
                    configurationContent = $leaf | ConvertTo-Json -Depth 30 -Compress
                    parameters = @{ text = '[string(copyIndex())]' }
                }
            })
        } | ConvertTo-Json -Depth 30 -Compress
        $original = dsc config get -i $config | ConvertFrom-Json -Depth 30
        $LASTEXITCODE | Should -Be 0
        $resolvedJson = dsc config resolve -i $config
        $LASTEXITCODE | Should -Be 0
        $actual = dsc config get -i $resolvedJson | ConvertFrom-Json -Depth 30
        $LASTEXITCODE | Should -Be 0
        $actual.results[0].result[0].result.actualState.output | Should -BeExactly '4'
        $actual.results[0].result[0].result.actualState.output |
            Should -BeExactly $original.results[0].result[0].result.actualState.output
    }

    It 'Keeps secure output types so deployment continues suppressing their values' {
        $config = @{
            '$schema' = $schema
            parameters = @{ text = @{ type = 'secureString'; defaultValue = 'example-only' } }
            resources = @()
            outputs = @{
                text = @{
                    type = 'secureString'
                    condition = "[equals('private-condition', 'private-condition')]"
                    value = 'example-only'
                }
                object = @{ type = 'secureObject'; value = '[json(''{"example":1}'')]' }
                wrapped = @{ type = 'secureString'; value = "[parameters('text')]" }
                number = @{ type = 'int'; value = '[add(1,2)]' }
            }
        } | ConvertTo-Json -Depth 30 -Compress
        $original = dsc config get -i $config 2>$errorLog | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $resolvedJson = dsc --trace-level trace config resolve -i $config 2> $errorLog
        $LASTEXITCODE | Should -Be 0
        $resolved = $resolvedJson | ConvertFrom-Json
        $resolved.outputs.text.type | Should -BeExactly 'secureString'
        $resolved.outputs.text.value | Should -Match 'example-only'
        Get-Content -LiteralPath $errorLog -Raw | Should -Not -Match 'example-only|private-condition'
        $resolved.outputs.object.type | Should -BeExactly 'secureObject'
        $resolved.outputs.wrapped.type | Should -BeExactly 'secureString'
        $actual = dsc config get -i $resolvedJson 2>$errorLog | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $actual.outputs.PSObject.Properties.Name | Should -BeExactly 'number'
        $actual.outputs.number | Should -Be $original.outputs.number
    }

    It 'Does not invoke import/discover extensions or resource operations when reading files' {
        $fixture = New-Item -ItemType Directory -Path (Join-Path $TestDrive 'noinvoke')
        $marker = Join-Path $fixture 'invoked'
        $script = Join-Path $fixture 'marker.ps1'
        @'
Set-Content -Path (Join-Path $PSScriptRoot 'invoked') -Value invoked
exit 1
'@ | Set-Content -Path $script
        $method = @{ executable = 'pwsh'; args = @('-NoLogo', '-NoProfile', '-File', $script) }
        $manifest = @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json'
            type = 'Test/NoInvoke'; version = '1.0.0'; kind = 'resource'
            get = $method; validate = $method; resolve = $method
            schema = @{ command = $method }
        }
        $manifest | ConvertTo-Json -Depth 30 | Set-Content -Path (Join-Path $fixture 'marker.dsc.resource.json')
        $extension = @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/extension/manifest.json'
            type = 'Test/NoInvoke'; version = '1.0.0'; discover = $method
            import = @{ executable = 'pwsh'; args = $method.args; fileExtensions = @('json', 'yaml') }
        }
        $extension | ConvertTo-Json -Depth 30 | Set-Content -Path (Join-Path $fixture 'marker.dsc.extension.json')
        $configPath = Join-Path $fixture 'config.json'
        $config = $leaf.Clone()
        $config.resources = @(@{ name = 'Marker'; type = 'Test/NoInvoke'; properties = @{ text = "[parameters('text')]" } })
        $config | ConvertTo-Json -Depth 30 | Set-Content -Path $configPath
        $oldPath = $env:PATH
        $oldResourcePath = $env:DSC_RESOURCE_PATH
        $oldRuntimeValue = $env:DSC_TEST_INCLUDE_RUNTIME
        try {
            $env:PATH = "$fixture$([IO.Path]::PathSeparator)$oldPath"
            $env:DSC_RESOURCE_PATH = $fixture
            $result = dsc config --parameters-file $parametersPath resolve -f $configPath | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0
            $result.resources[0].properties.text | Should -BeExactly 'supplied'
            $marker | Should -Not -Exist

            $env:DSC_TEST_INCLUDE_RUNTIME = 'runtime value'
            $config.parameters = @{ text = @{ type = 'string'; defaultValue = "[envvar('DSC_TEST_INCLUDE_RUNTIME')]" } }
            $config.variables = @{ runtime = "[envvar('DSC_TEST_INCLUDE_RUNTIME')]" }
            $envelope = @{ configuration = $config } | ConvertTo-Json -Depth 30 -Compress
            $result = dsc config --as-include resolve -i $envelope | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0
            $result.parameters.text | Should -BeExactly 'runtime value'
            $result.configuration.variables.runtime | Should -BeExactly "[envvar('DSC_TEST_INCLUDE_RUNTIME')]"
            $marker | Should -Not -Exist -Because 'legacy runtime binding must not discover or invoke resources'

            dsc resource get -r Test/NoInvoke 2>$null
            $marker | Should -Exist -Because 'the fixture must execute when ordinary resource invocation is requested'
        } finally {
            $env:PATH = $oldPath
            $env:DSC_RESOURCE_PATH = $oldResourcePath
            $env:DSC_TEST_INCLUDE_RUNTIME = $oldRuntimeValue
        }
    }

    It 'Preserves dependencies on literal name <literalName> across resolution and deployment' -ForEach @(
        @{ literalName = '[literal]' }
        @{ literalName = '[add(1,2)]' }
        @{ literalName = '[[literal]' }
    ) {
        $dependency = "[resourceId('Microsoft.DSC.Debug/Echo','$literalName')]"
        $config = @{
            '$schema' = $schema
            resources = @(
                @{
                    name = 'Dependent'; type = 'Microsoft.DSC.Debug/Echo'; dependsOn = @($dependency)
                    properties = @{ output = 'dependent' }
                }
                @{
                    name = "[$literalName"; type = 'Microsoft.DSC.Debug/Echo'
                    properties = @{ output = 'literal' }
                }
                @{
                    name = 'Another'; type = 'Microsoft.DSC.Debug/Echo'; dependsOn = @($dependency)
                    properties = @{ output = 'another' }
                }
            )
        } | ConvertTo-Json -Depth 30 -Compress
        $resolved = dsc config resolve -i $config
        $LASTEXITCODE | Should -Be 0
        $again = dsc config resolve -i $resolved
        $LASTEXITCODE | Should -Be 0
        $again | Should -BeExactly $resolved
        $result = dsc config get -i $resolved | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $result.results | Should -HaveCount 3
        $result.results[0].name | Should -BeExactly $literalName
        $result.results[0].result.actualState.output | Should -BeExactly 'literal'
        $result.results[1].name | Should -BeExactly 'Dependent'
        $result.results[2].name | Should -BeExactly 'Another'

        $original = dsc config get -i $config | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $original.results.name | Should -BeExactly $result.results.name
    }

    It 'Produces a reusable configuration with the same literal values' {
        $config = $leaf.Clone()
        $config.resources = @(@{
            name = 'Echo'; type = 'Microsoft.DSC.Debug/Echo'
            properties = @{ output = @{ literal = "[[envvar('PATH')]"; number = '[add(1,2)]' } }
        })
        $json = $config | ConvertTo-Json -Depth 30 -Compress
        $resolved = dsc config resolve -i $json
        $LASTEXITCODE | Should -Be 0
        $again = dsc config resolve -i $resolved
        $LASTEXITCODE | Should -Be 0
        $again | Should -BeExactly $resolved
        $result = dsc config get -i $resolved | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $result.results[0].result.actualState.output.literal | Should -BeExactly "[envvar('PATH')]"
        $result.results[0].result.actualState.output.number | Should -Be 3
    }
}

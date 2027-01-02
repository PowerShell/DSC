# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

Describe 'Configuration resources' {
    BeforeAll {
        function New-ConfigResourceDefinition {
            @{
                '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/configResource/configResource.json'
                manifest = @{
                    type = 'Test/ConfigResource'
                    version = '1.0.0'
                    description = 'Configuration resource fixture'
                    tags = @('configResourceTest')
                    operations = @('get', 'set', 'test')
                }
                parameters = @{ publicValue = @{ type = 'string'; defaultValue = 'desired'; minLength = 1 } }
                resources = @(
                    @{ name = 'child'; type = 'Test/ConfigResourceChild'; properties = @{ value = "[parameters('publicValue')]" } }
                )
                outputs = @{
                    publicValue = @{ type = 'string'; value = "[reference(resourceId('Test/ConfigResourceChild', 'child')).value]" }
                }
            }
        }

        function Save-ConfigResourceDefinition {
            param([hashtable]$Definition, [string]$Name = 'fixture.dsc.configResource.json')
            $Definition | ConvertTo-Json -Depth 30 | Set-Content -LiteralPath (Join-Path $TestDrive $Name)
        }

        function New-ConfigResourceConsumer {
            @{
                '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
                variables = @{ desired = 'updated' }
                resources = @(
                    @{ name = 'configResource'; type = 'Test/ConfigResource'; properties = @{ publicValue = "[variables('desired')]" } }
                )
                outputs = @{
                    value = @{ type = 'string'; value = "[reference(resourceId('Test/ConfigResource', 'configResource')).publicValue]" }
                }
            }
        }

        function Save-PretestGroup {
            param([string]$Pretest = 'false')
            $directory = Split-Path -Path (Get-Command dsc).Source -Parent
            $manifest = Get-Content -LiteralPath (Join-Path $directory 'group.dsc.resource.json') -Raw |
                ConvertFrom-Json -AsHashtable
            $manifest.type = 'Test/PretestGroup'
            if ($Pretest -eq 'omitted') {
                $manifest.set.Remove('implementsPretest')
            } else {
                $manifest.set.implementsPretest = $false
            }
            $manifest.set.executable = 'pwsh'
            $manifest.set.args = @('-NoProfile', '-Command', "throw 'compliant group set was invoked'")
            $manifest | ConvertTo-Json -Depth 20 |
                Set-Content -LiteralPath (Join-Path $TestDrive 'pretest-group.dsc.resource.json')
        }

        $childScript = Join-Path $TestDrive 'child.ps1'
        @'
param([string]$Operation)
$ErrorActionPreference = 'Stop'
Add-Content -LiteralPath $env:DSC_CONFIG_RESOURCE_TEST_LOG -Value $Operation
if ($env:DSC_CONFIG_RESOURCE_TEST_FAIL -eq '1') {
    [Console]::Error.WriteLine('{"error":"configuration child failed"}')
    exit 1
}
$value = if (Test-Path -LiteralPath $env:DSC_CONFIG_RESOURCE_TEST_STATE) {
    Get-Content -LiteralPath $env:DSC_CONFIG_RESOURCE_TEST_STATE -Raw | ConvertFrom-Json
} else {
    'initial'
}
if ($Operation -eq 'set') {
    $value = ($input | Out-String | ConvertFrom-Json).value
    ConvertTo-Json -InputObject $value | Set-Content -LiteralPath $env:DSC_CONFIG_RESOURCE_TEST_STATE
}
@{ value = $value } | ConvertTo-Json -Compress
'@ | Set-Content -LiteralPath $childScript
        @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json'
            type = 'Test/ConfigResourceChild'
            version = '1.0.0'
            get = @{ executable = 'pwsh'; args = @('-NoProfile', '-File', $childScript, 'get') }
            set = @{
                executable = 'pwsh'
                args = @('-NoProfile', '-File', $childScript, 'set')
                input = 'stdin'
                return = 'state'
            }
            schema = @{
                embedded = @{
                    type = 'object'
                    additionalProperties = $false
                    properties = @{ value = @{ type = 'string' } }
                }
            }
        } | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath (Join-Path $TestDrive 'child.dsc.resource.json')
    }

    BeforeEach {
        $previousResourcePath = $env:DSC_RESOURCE_PATH
        $previousRestrictedPath = $env:DSC_RESTRICTED_PATH
        $previousState = $env:DSC_CONFIG_RESOURCE_TEST_STATE
        $previousLog = $env:DSC_CONFIG_RESOURCE_TEST_LOG
        $previousFail = $env:DSC_CONFIG_RESOURCE_TEST_FAIL
        $env:DSC_RESOURCE_PATH = $TestDrive
        $env:DSC_RESTRICTED_PATH = $null
        $env:DSC_CONFIG_RESOURCE_TEST_STATE = Join-Path $TestDrive "$([guid]::NewGuid()).state"
        $env:DSC_CONFIG_RESOURCE_TEST_LOG = Join-Path $TestDrive "$([guid]::NewGuid()).log"
        $env:DSC_CONFIG_RESOURCE_TEST_FAIL = $null
        $definition = New-ConfigResourceDefinition
        Save-ConfigResourceDefinition $definition
    }

    AfterEach {
        $env:DSC_RESOURCE_PATH = $previousResourcePath
        $env:DSC_RESTRICTED_PATH = $previousRestrictedPath
        $env:DSC_CONFIG_RESOURCE_TEST_STATE = $previousState
        $env:DSC_CONFIG_RESOURCE_TEST_LOG = $previousLog
        $env:DSC_CONFIG_RESOURCE_TEST_FAIL = $previousFail
        Get-ChildItem -LiteralPath $TestDrive -File |
            Where-Object Name -Like '*.dsc.configResource.*' |
            Remove-Item
    }

    It 'discovers configuration resource metadata without executing children' {
        $result = dsc resource list Test/ConfigResource --tags configResourceTest | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $result.kind | Should -BeExactly 'configResource'
        $result.implementedAs | Should -BeExactly 'configResource'
        $result.PSObject.Properties.Name | Should -Not -Contain 'document'
        $result.version | Should -BeExactly '1.0.0'
        $result.capabilities | Should -Be @('get', 'set', 'setWhatIf', 'test')
        $result.description | Should -BeExactly 'Configuration resource fixture'
        $result.configResource.manifest.tags | Should -Contain 'configResourceTest'
        @(dsc resource list Test/ConfigResource --tags differentTag | ConvertFrom-Json) | Should -HaveCount 0
        $table = dsc resource list Test/ConfigResource --tags CONFIGRESOURCETEST --output-format table-no-truncate | Out-String
        $LASTEXITCODE | Should -Be 0
        $table | Should -Match 'Test/ConfigResource'
        $table | Should -Match 'ConfigResource'
        Test-Path -LiteralPath $env:DSC_CONFIG_RESOURCE_TEST_LOG | Should -BeFalse
        $schema = dsc resource schema -r Test/ConfigResource | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $schema.type | Should -BeExactly 'object'
        $schema.properties.publicValue.type | Should -BeExactly 'string'
        $schema.additionalProperties | Should -BeFalse
        $result.configResource.manifest.PSObject.Properties.Name | Should -Not -Contain 'schema'
    }

    It 'discovers <Extension> files with case-insensitive extensions' -ForEach @(
        @{ Extension = 'YAML' }
        @{ Extension = 'yml' }
    ) {
        @'
$schema: https://aka.ms/dsc/schemas/v3/bundled/configResource/configResource.json
manifest:
  type: Test/YamlConfigResource
  version: 1.0.0
  operations: [get]
parameters:
  value: {type: string, defaultValue: yaml}
resources: []
outputs:
  value: {type: string, value: yaml}
'@ | Set-Content -LiteralPath (Join-Path $TestDrive "yaml.dsc.CONFIGRESOURCE.$Extension")
        $result = dsc resource get -r Test/YamlConfigResource | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $result.actualState.value | Should -BeExactly 'yaml'
    }

    It 'selects versions and does not discover ordinary configuration files' {
        $definition.manifest.version = '2.0.0'
        Save-ConfigResourceDefinition $definition 'new.dsc.configResource.json'
        $definition.manifest.type = 'Test/NotDiscovered'
        Save-ConfigResourceDefinition $definition 'ordinary.dsc.config.json'
        $definition.manifest.type = 'Test/OldExtension'
        Save-ConfigResourceDefinition $definition 'old.dsc.document.json'
        $result = dsc resource get -r Test/ConfigResource --version '=1.0.0' | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $result.actualState.publicValue | Should -BeExactly 'initial'
        $listed = @(dsc resource list Test/NotDiscovered | ConvertFrom-Json)
        $listed | Should -HaveCount 0
        @(dsc resource list Test/OldExtension | ConvertFrom-Json) | Should -HaveCount 0
        Remove-Item -LiteralPath (Join-Path $TestDrive 'old.dsc.document.json')
    }

    It 'executes a <Extension> file as a configuration and resource with matching property names <Matching>' -ForEach @(
        @{ Extension = 'json'; Matching = $true }
        @{ Extension = 'yaml'; Matching = $true }
        @{ Extension = 'yml'; Matching = $true }
        @{ Extension = 'json'; Matching = $false }
        @{ Extension = 'yaml'; Matching = $false }
        @{ Extension = 'yml'; Matching = $false }
    ) {
        $definition.manifest.type = 'Test/Standalone'
        $definition.manifest.operations = @('get')
        $outputName = if ($Matching) { 'publicValue' } else { 'different' }
        if (-not $Matching) {
            $definition.outputs = @{ different = @{ type = 'int'; value = "[length(parameters('publicValue'))]" } }
        }
        $fileName = "standalone.dsc.configResource.$Extension"
        $filePath = Join-Path $TestDrive $fileName
        if ($Extension -eq 'json') {
            Save-ConfigResourceDefinition $definition $fileName
        } else {
            $output = $definition.outputs[$outputName]
            @"
`$schema: https://aka.ms/dsc/schemas/v3/bundled/configResource/configResource.json
manifest:
  type: Test/Standalone
  version: 1.0.0
  operations: [get]
  tags: [normalConfig]
parameters:
  publicValue: {type: string, defaultValue: desired, minLength: 1}
resources:
  - name: child
    type: Test/ConfigResourceChild
    properties:
      value: "[parameters('publicValue')]"
outputs:
  ${outputName}:
    type: $($output.type)
    value: "$($output.value)"
"@ | Set-Content -LiteralPath $filePath
        }
        $errorPath = Join-Path $TestDrive 'standalone.log'
        foreach ($operation in 'get', 'test', 'set', 'validate') {
            $result = dsc config $operation -f $filePath 2> $errorPath | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorPath -Raw)
            if ($operation -eq 'validate') {
                $result.valid | Should -BeTrue
            } else {
                $result.hadErrors | Should -BeFalse
                $result.results[0].type | Should -BeExactly 'Test/ConfigResourceChild'
                $expected = if (-not $Matching) { 7 } elseif ($operation -eq 'set') { 'desired' } else { 'initial' }
                $result.outputs.$outputName | Should -Be $expected
            }
        }
        $operationCount = @(Get-Content -LiteralPath $env:DSC_CONFIG_RESOURCE_TEST_LOG).Count
        $resource = dsc resource get -r Test/Standalone -i '{"publicValue":"supplied"}' 2> $errorPath | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorPath -Raw)
        @(Get-Content -LiteralPath $env:DSC_CONFIG_RESOURCE_TEST_LOG) | Should -HaveCount ($operationCount + 1)
        if ($Matching) {
            $resource.actualState.publicValue | Should -BeExactly 'desired'
        } else {
            $resource.actualState.different | Should -Be 8
            @($resource.actualState.PSObject.Properties.Name) | Should -Be @('different')
            $schema = dsc resource schema -r Test/Standalone | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0
            $schema.properties.publicValue.writeOnly | Should -BeTrue
            $schema.properties.different.readOnly | Should -BeTrue
            $null = dsc resource get -r Test/Standalone -i '{"different":8}' 2> $errorPath
            $LASTEXITCODE | Should -Not -Be 0
            Get-Content -LiteralPath $errorPath -Raw | Should -Match 'Invalid parameters for configuration resource'
            @(Get-Content -LiteralPath $env:DSC_CONFIG_RESOURCE_TEST_LOG) | Should -HaveCount ($operationCount + 1)
        }
    }

    It 'uses an omitted write-only parameter default without tracing its value' {
        $definition.parameters.publicValue.defaultValue = 'private-config-default'
        $definition.outputs = @{ size = @{ type = 'int'; value = "[length(parameters('publicValue'))]" } }
        Save-ConfigResourceDefinition $definition
        $errorPath = Join-Path $TestDrive 'private-default.log'
        $result = dsc --trace-level trace resource get -r Test/ConfigResource 2> $errorPath | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorPath -Raw)
        $result.actualState.size | Should -Be 'private-config-default'.Length
        Get-Content -LiteralPath $errorPath -Raw | Should -Not -Match 'private-config-default'
    }

    It 'rejects shared property names with mismatched types before executing children' {
        $definition.outputs.publicValue = @{ type = 'int'; value = "[length(parameters('publicValue'))]" }
        Save-ConfigResourceDefinition $definition
        $env:DSC_RESTRICTED_PATH = $TestDrive
        $errorPath = Join-Path $TestDrive 'mismatched-types.log'
        $null = dsc resource get -r Test/ConfigResource 2> $errorPath
        $LASTEXITCODE | Should -Not -Be 0
        Get-Content -LiteralPath $errorPath -Raw |
            Should -Match "Property 'publicValue'.*must have the same type in parameters and outputs"
        Test-Path -LiteralPath $env:DSC_CONFIG_RESOURCE_TEST_LOG | Should -BeFalse
    }

    It 'lists the tagged example as a resource and executes it in both modes' {
        $exampleDirectory = Join-Path $PSScriptRoot '..\..\examples\config-resources' -Resolve
        $examplePath = Join-Path $exampleDirectory 'greeting.dsc.configResource.yaml'
        $env:DSC_RESOURCE_PATH = $exampleDirectory
        $listed = dsc resource list Example/Greeting --tags greeting | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $listed.type | Should -BeExactly 'Example/Greeting'
        $listed.kind | Should -BeExactly 'configResource'
        $listed.configResource.manifest.tags | Should -Contain 'greeting'
        $resource = dsc resource get -r Example/Greeting -i '{"greeting":"Hello, DSC!"}' | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $resource.actualState.greeting | Should -BeExactly 'Hello, DSC!'
        $configuration = dsc config get -f $examplePath | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $configuration.outputs.greeting | Should -BeExactly 'Hello, World!'
    }

    It 'projects get, test and set state and remains idempotent' {
        $get = dsc resource get -r Test/ConfigResource | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        @($get.actualState.PSObject.Properties.Name) | Should -Be @('publicValue')
        $get.actualState.publicValue | Should -BeExactly 'initial'
        $test = dsc resource test -r Test/ConfigResource -i '{}' | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $test.inDesiredState | Should -BeFalse
        $test.desiredState.publicValue | Should -BeExactly 'desired'
        $test.actualState.publicValue | Should -BeExactly 'initial'
        $set = dsc resource set -r Test/ConfigResource -i '{}' | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $set.beforeState.publicValue | Should -BeExactly 'initial'
        $set.afterState.publicValue | Should -BeExactly 'desired'
        $set.changedProperties | Should -Contain 'publicValue'
        $test = dsc resource test -r Test/ConfigResource -i '{}' | ConvertFrom-Json
        $test.inDesiredState | Should -BeTrue
        $set = dsc resource set -r Test/ConfigResource -i '{}' | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $set.changedProperties | Should -BeNullOrEmpty
    }

    It 'binds caller expressions and exposes only public outputs through reference' {
        $consumer = New-ConfigResourceConsumer
        $result = dsc config set -i ($consumer | ConvertTo-Json -Depth 20) | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $result.outputs.value | Should -BeExactly 'updated'
        @($result.results[0].result.afterState.PSObject.Properties.Name) | Should -Be @('publicValue')
    }

    It 'tests child-derived read-only outputs without evaluating them against desired state' {
        $definition.resources[0].properties = @{}
        $definition.outputs.publicValue.value = 'public'
        $definition.outputs.computed = @{
            type = 'string'
            value = "[reference(resourceId('Test/ConfigResourceChild', 'child')).value]"
        }
        Save-ConfigResourceDefinition $definition
        $get = dsc resource get -r Test/ConfigResource | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $get.actualState.computed | Should -BeExactly 'initial'
        $errorFile = Join-Path $TestDrive 'read-only-test.log'
        $result = dsc resource test -r Test/ConfigResource -i '{}' 2> $errorFile | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorFile -Raw)
        $result.inDesiredState | Should -BeTrue
        $result.actualState.computed | Should -BeExactly 'initial'
        @($result.desiredState.PSObject.Properties.Name) | Should -Be @('publicValue')
        $result.desiredState.publicValue | Should -BeExactly 'public'
        $result.PSObject.Properties.Name | Should -Contain 'differingProperties'
        $result.differingProperties | Should -BeNullOrEmpty
    }

    It 'projects conditional outputs independently for before and after state' {
        $definition.outputs.publicValue.condition = "[equals(reference(resourceId('Test/ConfigResourceChild', 'child')).value, 'desired')]"
        Save-ConfigResourceDefinition $definition
        $result = dsc resource set -r Test/ConfigResource -i '{}' | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $result.beforeState.PSObject.Properties | Should -BeNullOrEmpty
        $result.afterState.publicValue | Should -BeExactly 'desired'
        $result.changedProperties | Should -Be @('publicValue')
        @(Get-Content -LiteralPath $env:DSC_CONFIG_RESOURCE_TEST_LOG | Where-Object { $_ -eq 'set' }) |
            Should -HaveCount 1
    }

    It 'preserves drift and change signals even when public outputs do not change' {
        $definition.outputs.publicValue.value = 'constant'
        Save-ConfigResourceDefinition $definition
        $test = dsc resource test -r Test/ConfigResource -i '{}' | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $test.inDesiredState | Should -BeFalse
        $test.diffProperties | Should -BeNullOrEmpty
        $consumer = New-ConfigResourceConsumer
        $consumer.outputs.changed = @{ type = 'bool'; value = "[stateChanged(resourceId('Test/ConfigResource', 'configResource'))]" }
        $result = dsc config set -i ($consumer | ConvertTo-Json -Depth 20) | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $result.results[0].result.changedProperties | Should -BeNullOrEmpty
        $result.outputs.changed | Should -BeTrue
        $result = dsc config set -i ($consumer | ConvertTo-Json -Depth 20) | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $result.outputs.changed | Should -BeFalse
    }

    It 'rejects invalid effective inputs before invoking any children' {
        $null = dsc resource set -r Test/ConfigResource -i '{"publicValue":""}' 2> (Join-Path $TestDrive 'error.log')
        $LASTEXITCODE | Should -Not -Be 0
        Test-Path -LiteralPath $env:DSC_CONFIG_RESOURCE_TEST_LOG | Should -BeFalse
        Test-Path -LiteralPath $env:DSC_CONFIG_RESOURCE_TEST_STATE | Should -BeFalse
        Get-Content -LiteralPath (Join-Path $TestDrive 'error.log') -Raw | Should -Match 'Invalid parameters'
    }

    It 'rejects the undeclared <Operation> operation before invoking children' -ForEach @(
        @{ Operation = 'set' }
        @{ Operation = 'test' }
        @{ Operation = 'delete' }
        @{ Operation = 'export' }
    ) {
        $definition.manifest.operations = @('get')
        Save-ConfigResourceDefinition $definition
        $errorFile = Join-Path $TestDrive 'error.log'
        $null = dsc resource $Operation -r Test/ConfigResource -i '{}' 2> $errorFile
        $LASTEXITCODE | Should -Not -Be 0
        Get-Content -LiteralPath $errorFile -Raw | Should -Match "doesn't declare the '$Operation' operation"
        Test-Path -LiteralPath $env:DSC_CONFIG_RESOURCE_TEST_LOG | Should -BeFalse
    }

    It 'previews a set with what-if through <Command> without changing children' -ForEach @(
        @{ Command = 'resource' }
        @{ Command = 'config' }
    ) {
        $errorFile = Join-Path $TestDrive 'what-if.log'
        if ($Command -eq 'resource') {
            $result = dsc resource set -r Test/ConfigResource -i '{}' --what-if 2> $errorFile | ConvertFrom-Json
        } else {
            $consumer = New-ConfigResourceConsumer
            $consumer.resources[0].properties.publicValue = 'desired'
            $consumer.Remove('outputs')
            $configuration = dsc config set --what-if -i ($consumer | ConvertTo-Json -Depth 20) 2> $errorFile | ConvertFrom-Json
            $configuration.metadata.'Microsoft.DSC'.executionType | Should -BeExactly 'whatIf'
            $configuration.results[0].executionInformation.stateChanged | Should -BeTrue
            $result = $configuration.results[0].result
        }
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorFile -Raw)
        $result.beforeState.publicValue | Should -BeExactly 'initial'
        $result.afterState.publicValue | Should -BeExactly 'desired'
        $result.changedProperties | Should -Be @('publicValue')
        Get-Content -LiteralPath $env:DSC_CONFIG_RESOURCE_TEST_LOG | Should -Not -Contain 'set'
        Test-Path -LiteralPath $env:DSC_CONFIG_RESOURCE_TEST_STATE | Should -BeFalse
    }

    It 'keeps observed-only child properties in the what-if projection' {
        $definition.outputs.observed = @{
            type = 'string'
            value = "[reference(resourceId('Test/ObservedWhatIfChild', 'child')).id]"
        }
        $definition.resources = @(@{ name = 'child'; type = 'Test/ObservedWhatIfChild'; properties = @{ value = "[parameters('publicValue')]" } })
        $definition.outputs.publicValue.value = "[reference(resourceId('Test/ObservedWhatIfChild', 'child')).value]"
        Save-ConfigResourceDefinition $definition
        @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json'
            type = 'Test/ObservedWhatIfChild'
            version = '1.0.0'
            get = @{ executable = 'pwsh'; args = @('-NoProfile', '-Command', '''{"value":"initial","id":"generated"}''') }
            set = @{ executable = 'pwsh'; args = @('-NoProfile', '-Command', "throw 'what-if invoked set'"); return = 'state' }
            schema = @{ embedded = @{ type = 'object'; properties = @{ value = @{ type = 'string' }; id = @{ type = 'string'; readOnly = $true } } } }
        } | ConvertTo-Json -Depth 10 |
            Set-Content -LiteralPath (Join-Path $TestDrive 'observed-what-if-child.dsc.resource.json')
        $errorFile = Join-Path $TestDrive 'what-if-observed.log'
        $result = dsc resource set -r Test/ConfigResource -i '{}' --what-if 2> $errorFile | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorFile -Raw)
        $result.beforeState.publicValue | Should -BeExactly 'initial'
        $result.afterState.publicValue | Should -BeExactly 'desired'
        $result.afterState.observed | Should -BeExactly 'generated'
        $result.changedProperties | Should -Be @('publicValue')
    }

    It 'returns child what-if messages without repeats' {
        $definition.resources = @(
            @{ name = 'first'; type = 'Test/WhatIfDelete'; properties = @{ _exist = $false } }
            @{ name = 'second'; type = 'Test/WhatIfDelete'; properties = @{ _exist = $false } }
        )
        $definition.outputs.publicValue.value = 'public'
        Save-ConfigResourceDefinition $definition
        $errorFile = Join-Path $TestDrive 'what-if-messages.log'
        $result = dsc resource set -r Test/ConfigResource -i '{}' --what-if 2> $errorFile | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorFile -Raw)
        $result.afterState._metadata.whatIf | Should -Be @('Delete what-if message 1', 'Delete what-if message 2')
        $result.changedProperties | Should -BeNullOrEmpty
        $consumer = New-ConfigResourceConsumer
        $consumer.Remove('outputs')
        $configuration = dsc config set --what-if -i ($consumer | ConvertTo-Json -Depth 20) 2> $errorFile | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorFile -Raw)
        $configuration.results[0].metadata.whatIf | Should -Be @('Delete what-if message 1', 'Delete what-if message 2')
        $configuration.results[0].result.afterState.PSObject.Properties.Name | Should -Not -Contain '_metadata'

        $consumer.resources += @{
            name = 'consumer'
            type = 'Test/ConfigResource'
            dependsOn = @("[resourceId('Test/ConfigResource', 'configResource')]")
            condition = "[restartRequired(reference(resourceId('Test/ConfigResource', 'configResource'))._metadata.whatIf[0])]"
        }
        $null = dsc --trace-level trace config set --what-if -i ($consumer | ConvertTo-Json -Depth 20) 2> $errorFile
        $LASTEXITCODE | Should -Not -Be 0
        $errors = Get-Content -LiteralPath $errorFile -Raw
        $errors | Should -Match 'ERROR.*expression details are redacted'
        $errors | Should -Not -Match 'Delete what-if message 1'
    }

    It 'handles _exist through set when the definition declares it as a parameter' {
        $definition.parameters._exist = @{ type = 'bool'; defaultValue = $true }
        $definition.resources = @(@{ name = 'child'; type = 'Test/Exist'; properties = @{ _exist = "[parameters('_exist')]" } })
        $definition.outputs = @{
            _exist = @{ type = 'bool'; value = "[reference(resourceId('Test/Exist', 'child'))._exist]" }
            state = @{ type = 'string'; value = "[reference(resourceId('Test/Exist', 'child')).state]" }
        }
        Save-ConfigResourceDefinition $definition
        $listed = dsc resource list Test/ConfigResource | ConvertFrom-Json
        $listed.capabilities | Should -Contain 'setHandlesExist'
        $consumer = New-ConfigResourceConsumer
        $consumer.resources[0].properties = @{ _exist = $false }
        $consumer.Remove('outputs')
        $errorFile = Join-Path $TestDrive 'exist-parameter.log'
        $result = dsc config set -i ($consumer | ConvertTo-Json -Depth 20) 2> $errorFile | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorFile -Raw)
        $result.results[0].result.afterState._exist | Should -BeFalse
        $result.results[0].result.afterState.state | Should -BeExactly 'Absent'
    }

    It 'rejects a definition that declares delete and an _exist parameter' {
        $definition.manifest.operations = @('get', 'set', 'test', 'delete')
        $definition.parameters._exist = @{ type = 'bool'; defaultValue = $true }
        Save-ConfigResourceDefinition $definition
        $errorFile = Join-Path $TestDrive 'exist-conflict.log'
        $null = dsc resource get -r Test/ConfigResource 2> $errorFile
        $LASTEXITCODE | Should -Not -Be 0
        Get-Content -LiteralPath $errorFile -Raw | Should -Match "can't declare both the 'delete' operation and an '_exist' parameter"
    }

    It 'exports the instance for the input without read-only outputs through <Command>' -ForEach @(
        @{ Command = 'resource' }
        @{ Command = 'config' }
    ) {
        $definition.manifest.operations = @('get', 'export')
        $definition.outputs.computed = @{ type = 'int'; value = "[length(parameters('publicValue'))]" }
        Save-ConfigResourceDefinition $definition
        $errorFile = Join-Path $TestDrive 'export.log'
        if ($Command -eq 'resource') {
            $result = dsc resource export -r Test/ConfigResource 2> $errorFile | ConvertFrom-Json
        } else {
            $consumer = New-ConfigResourceConsumer
            $consumer.Remove('outputs')
            $result = dsc config export -i ($consumer | ConvertTo-Json -Depth 20) 2> $errorFile | ConvertFrom-Json
        }
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorFile -Raw)
        $result.resources | Should -HaveCount 1
        $result.resources[0].type | Should -BeExactly 'Test/ConfigResource'
        @($result.resources[0].properties.PSObject.Properties.Name) | Should -Be @('publicValue')
        $result.resources[0].properties.publicValue | Should -BeExactly 'initial'
        Get-Content -LiteralPath $env:DSC_CONFIG_RESOURCE_TEST_LOG | Should -Be @('get')
        $get = dsc resource get -r Test/ConfigResource | ConvertFrom-Json
        $get.actualState.computed | Should -Be 7
    }

    It 'Classifies stored configuration resource output for <Operation> with a <Child> child' -ForEach @(
        @{ Operation = 'get'; Child = 'public' }
        @{ Operation = 'get'; Child = 'sensitive' }
        @{ Operation = 'export'; Child = 'public' }
        @{ Operation = 'export'; Child = 'sensitive' }
        @{ Operation = 'export'; Child = 'sensitive read-only' }
        @{ Operation = 'set'; Child = 'public' }
        @{ Operation = 'test'; Child = 'public' }
    ) {
        $definition.manifest.operations += 'export'
        if ($Child -ne 'public') {
            $manifest = Get-Content -LiteralPath (Join-Path $TestDrive 'child.dsc.resource.json') -Raw |
                ConvertFrom-Json -AsHashtable
            $manifest.type = 'Test/SensitiveConfigResourceChild'
            $manifest.schema.embedded.properties.value.writeOnly = $true
            $manifest | ConvertTo-Json -Depth 10 |
                Set-Content -LiteralPath (Join-Path $TestDrive 'sensitive-child.dsc.resource.json')
            $definition.resources[0].type = $manifest.type
            $definition.outputs.publicValue.value = "[reference(resourceId('Test/SensitiveConfigResourceChild', 'child')).value]"
        }
        if ($Child -eq 'sensitive read-only') {
            $definition.outputs.readOnlyValue = $definition.outputs.publicValue
            $definition.outputs.publicValue = @{ type = 'string'; value = 'public-export-output-canary' }
        }
        Save-ConfigResourceDefinition $definition

        $canary = "$Child-child-output-canary"
        $consumer = New-ConfigResourceConsumer
        if ($Operation -eq 'set') {
            $consumer.variables.desired = $canary
        } else {
            ConvertTo-Json -InputObject $canary | Set-Content -LiteralPath $env:DSC_CONFIG_RESOURCE_TEST_STATE
        }
        $reference = "reference(resourceId('Test/ConfigResource', 'configResource'))"
        $referenceValue = if ($Operation -eq 'export') { "$reference[0].publicValue" } else { "$reference.publicValue" }
        $consumer.outputs.value = @{ type = 'bool'; value = "[restartRequired($referenceValue)]" }
        $errorFile = Join-Path $TestDrive 'stored-output.log'
        $null = dsc --trace-level trace config $Operation -i ($consumer | ConvertTo-Json -Depth 20 -Compress) 2> $errorFile
        $LASTEXITCODE | Should -Not -Be 0
        $errors = Get-Content -LiteralPath $errorFile -Raw
        if ($Child -eq 'sensitive') {
            $errors | Should -Match 'ERROR.*expression details are redacted'
            $errors | Should -Not -Match ([regex]::Escape($canary))
        } else {
            if ($Child -eq 'sensitive read-only') {
                $errors | Should -Match 'ERROR.*public-export-output-canary'
                $errors | Should -Not -Match ([regex]::Escape($canary))
            } else {
                $errors | Should -Match "ERROR.*$([regex]::Escape($canary))"
            }
        }
    }

    Context 'delete' {
        BeforeAll {
            $removableScript = Join-Path $TestDrive 'removable.ps1'
            @'
param([string]$Operation)
$ErrorActionPreference = 'Stop'
$instance = $input | Out-String | ConvertFrom-Json
Add-Content -LiteralPath $env:DSC_CONFIG_RESOURCE_TEST_LOG -Value "$Operation $($instance.name)"
$path = Join-Path $env:DSC_CONFIG_RESOURCE_TEST_ITEMS "$($instance.name).item"
if ($Operation -eq 'set' -and $instance._exist -eq $false) {
    # Only the manifest that handles _exist in set gets here.
    Remove-Item -LiteralPath $path -ErrorAction Ignore
    @{ name = $instance.name; value = ''; _exist = $false; _restartRequired = @(@{ system = $instance.name }) } | ConvertTo-Json -Compress
    return
}
if ($Operation -eq 'set') {
    Set-Content -LiteralPath $path -Value $instance.value
}
if ($Operation -eq 'delete') {
    Remove-Item -LiteralPath $path -ErrorAction Ignore
    return
}
if (Test-Path -LiteralPath $path) {
    @{ name = $instance.name; value = (Get-Content -LiteralPath $path -Raw).Trim(); _exist = $true } | ConvertTo-Json -Compress
} else {
    @{ name = $instance.name; value = ''; _exist = $false } | ConvertTo-Json -Compress
}
'@ | Set-Content -LiteralPath $removableScript
            $method = { param($Operation) @{ executable = 'pwsh'; args = @('-NoProfile', '-File', $removableScript, $Operation); input = 'stdin' } }
            @{
                '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json'
                type = 'Test/ConfigResourceRemovable'
                version = '1.0.0'
                get = & $method 'get'
                set = (& $method 'set') + @{ return = 'state' }
                delete = & $method 'delete'
                schema = @{
                    embedded = @{
                        type = 'object'
                        additionalProperties = $false
                        properties = @{ name = @{ type = 'string' }; value = @{ type = 'string' }; _exist = @{ type = 'boolean' } }
                    }
                }
            } | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath (Join-Path $TestDrive 'removable.dsc.resource.json')
            @{
                '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json'
                type = 'Test/ConfigResourceRemovableBySet'
                version = '1.0.0'
                get = & $method 'get'
                set = (& $method 'set') + @{ return = 'state'; handlesExist = $true }
                schema = @{
                    embedded = @{
                        type = 'object'
                        additionalProperties = $false
                        properties = @{
                            name = @{ type = 'string' }; value = @{ type = 'string' }; _exist = @{ type = 'boolean' }
                            _restartRequired = @{ type = 'array' }
                        }
                    }
                }
            } | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath (Join-Path $TestDrive 'removablebyset.dsc.resource.json')
        }

        BeforeEach {
            $previousItems = $env:DSC_CONFIG_RESOURCE_TEST_ITEMS
            $env:DSC_CONFIG_RESOURCE_TEST_ITEMS = Join-Path $TestDrive ([guid]::NewGuid())
            $null = New-Item -ItemType Directory -Path $env:DSC_CONFIG_RESOURCE_TEST_ITEMS
            $definition.manifest.operations = @('get', 'set', 'test', 'delete')
            $definition.resources = @(
                @{ name = 'first'; type = 'Test/ConfigResourceRemovable'; properties = @{ name = 'first'; value = "[parameters('publicValue')]" } }
                @{
                    name = 'second'; type = 'Test/ConfigResourceRemovable'
                    dependsOn = @("[resourceId('Test/ConfigResourceRemovable', 'first')]")
                    properties = @{ name = 'second'; value = "[reference(resourceId('Test/ConfigResourceRemovable', 'first')).value]" }
                }
            )
            $definition.outputs = @{
                publicValue = @{ type = 'string'; value = "[reference(resourceId('Test/ConfigResourceRemovable', 'second')).value]" }
                _exist = @{ type = 'bool'; value = "[reference(resourceId('Test/ConfigResourceRemovable', 'second'))._exist]" }
            }
            Save-ConfigResourceDefinition $definition
            $errorFile = Join-Path $TestDrive 'delete.log'
            $null = dsc resource set -r Test/ConfigResource -i '{}' 2> $errorFile
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorFile -Raw)
            Remove-Item -LiteralPath $env:DSC_CONFIG_RESOURCE_TEST_LOG
        }

        AfterEach {
            $env:DSC_CONFIG_RESOURCE_TEST_ITEMS = $previousItems
        }

        It 'lists delete capabilities and accepts _exist in the inferred schema' {
            $listed = dsc resource list Test/ConfigResource | ConvertFrom-Json
            $listed.capabilities | Should -Be @('get', 'set', 'setWhatIf', 'test', 'delete', 'deleteWhatIf')
            $schema = dsc resource schema -r Test/ConfigResource | ConvertFrom-Json
            $schema.properties._exist.type | Should -BeExactly 'boolean'
            $schema.properties._exist.PSObject.Properties.Name | Should -Not -Contain 'readOnly'
        }

        It 'removes children in reverse order through dsc resource delete' {
            $null = dsc resource delete -r Test/ConfigResource -i '{}' 2> $errorFile
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorFile -Raw)
            Get-Content -LiteralPath $env:DSC_CONFIG_RESOURCE_TEST_LOG |
                Should -Be @('get first', 'get second', 'delete second', 'delete first')
            Get-ChildItem -LiteralPath $env:DSC_CONFIG_RESOURCE_TEST_ITEMS | Should -BeNullOrEmpty
            $absent = dsc resource test -r Test/ConfigResource -i '{"_exist":false}' 2> $errorFile | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorFile -Raw)
            # The children no longer match their present-state properties; only their absence counts.
            $absent.inDesiredState | Should -BeTrue
            $absent.differingProperties | Should -BeNullOrEmpty
            $absent.desiredState._exist | Should -BeFalse
            $present = dsc resource test -r Test/ConfigResource -i '{}' 2> $errorFile | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorFile -Raw)
            $present.inDesiredState | Should -BeFalse
            $present.desiredState._exist | Should -BeTrue
            $present.actualState._exist | Should -BeFalse
            $present.differingProperties | Should -Contain '_exist'
        }

        It 'removes the instance when a configuration sets _exist to false' {
            $present = dsc resource test -r Test/ConfigResource -i '{"_exist":false}' 2> $errorFile | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorFile -Raw)
            $present.inDesiredState | Should -BeFalse
            $present.differingProperties | Should -Be @('_exist')
            Remove-Item -LiteralPath $env:DSC_CONFIG_RESOURCE_TEST_LOG
            $consumer = New-ConfigResourceConsumer
            $consumer.resources[0].properties = @{ _exist = $false }
            $consumer.outputs = @{ changed = @{ type = 'bool'; value = "[stateChanged(resourceId('Test/ConfigResource', 'configResource'))]" } }
            $result = dsc config set -i ($consumer | ConvertTo-Json -Depth 20) 2> $errorFile | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorFile -Raw)
            $result.results[0].result.beforeState._exist | Should -BeTrue
            $result.results[0].result.afterState._exist | Should -BeFalse
            $result.results[0].result.changedProperties | Should -Contain '_exist'
            $result.outputs.changed | Should -BeTrue
            @(Get-Content -LiteralPath $env:DSC_CONFIG_RESOURCE_TEST_LOG | Where-Object { $_ -like 'delete *' }) |
                Should -Be @('delete second', 'delete first')
            Remove-Item -LiteralPath $env:DSC_CONFIG_RESOURCE_TEST_LOG
            $result = dsc config set -i ($consumer | ConvertTo-Json -Depth 20) 2> $errorFile | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorFile -Raw)
            $result.outputs.changed | Should -BeFalse
            # The children that are already gone aren't deleted again.
            Get-Content -LiteralPath $env:DSC_CONFIG_RESOURCE_TEST_LOG | Should -Not -Match '^delete'
        }

        It 'previews a delete with what-if without removing children' {
            $result = dsc resource delete -r Test/ConfigResource -i '{}' --what-if 2> $errorFile | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorFile -Raw)
            $result._metadata.whatIf | Should -Be @(
                "Would remove resource 'second' of type 'Test/ConfigResourceRemovable'"
                "Would remove resource 'first' of type 'Test/ConfigResourceRemovable'"
            )
            Get-Content -LiteralPath $env:DSC_CONFIG_RESOURCE_TEST_LOG | Should -Not -Match '^delete'
            Get-ChildItem -LiteralPath $env:DSC_CONFIG_RESOURCE_TEST_ITEMS | Should -HaveCount 2
            # Children that are already gone still differ from their present-state properties.
            $null = dsc resource delete -r Test/ConfigResource -i '{}' 2> $errorFile
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorFile -Raw)
            $result = dsc resource delete -r Test/ConfigResource -i '{}' --what-if 2> $errorFile | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorFile -Raw)
            $result._metadata.whatIf | Should -BeNullOrEmpty
        }

        It 'previews no removal for a nested configuration resource that is already gone' {
            $inner = New-ConfigResourceDefinition
            $inner.manifest.type = 'Test/ConfigResourceInner'
            $inner.manifest.operations = @('get', 'set')
            $inner.parameters._exist = @{ type = 'bool'; defaultValue = $true }
            $inner.resources = @(@{
                name = 'first'; type = 'Test/ConfigResourceRemovableBySet'
                properties = @{ name = 'first'; value = "[parameters('publicValue')]"; _exist = "[parameters('_exist')]" }
            })
            $inner.outputs = @{
                publicValue = @{ type = 'string'; value = "[reference(resourceId('Test/ConfigResourceRemovableBySet', 'first')).value]" }
                _exist = @{ type = 'bool'; value = "[reference(resourceId('Test/ConfigResourceRemovableBySet', 'first'))._exist]" }
            }
            Save-ConfigResourceDefinition $inner 'inner.dsc.configResource.json'
            $definition.resources = @(@{ name = 'inner'; type = 'Test/ConfigResourceInner'; properties = @{} })
            $definition.outputs.publicValue.value = "[reference(resourceId('Test/ConfigResourceInner', 'inner')).publicValue]"
            $definition.outputs._exist.value = "[reference(resourceId('Test/ConfigResourceInner', 'inner'))._exist]"
            Save-ConfigResourceDefinition $definition
            $result = dsc resource delete -r Test/ConfigResource -i '{}' --what-if 2> $errorFile | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorFile -Raw)
            $result._metadata.whatIf | Should -Be @("Would remove resource 'inner' of type 'Test/ConfigResourceInner'")
            # The simulated set of the child still differs on its present-state properties.
            Get-ChildItem -LiteralPath $env:DSC_CONFIG_RESOURCE_TEST_ITEMS | Remove-Item
            $result = dsc resource delete -r Test/ConfigResource -i '{}' --what-if 2> $errorFile | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorFile -Raw)
            $result._metadata.whatIf | Should -BeNullOrEmpty
        }

        It 'reports a what-if removal through a configuration as a change' {
            $consumer = New-ConfigResourceConsumer
            $consumer.resources[0].properties = @{ _exist = $false }
            $result = dsc config set -w -i ($consumer | ConvertTo-Json -Depth 20) 2> $errorFile | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorFile -Raw)
            $result.results[0].executionInformation.stateChanged | Should -BeTrue
            $result.results[0].metadata.whatIf | Should -Be @(
                "Would remove resource 'second' of type 'Test/ConfigResourceRemovable'"
                "Would remove resource 'first' of type 'Test/ConfigResourceRemovable'"
            )
            Get-ChildItem -LiteralPath $env:DSC_CONFIG_RESOURCE_TEST_ITEMS | Should -HaveCount 2
        }

        It 'keeps the restart requirement of a child that handles _exist in set' {
            $definition.resources = @(
                @{ name = 'first'; type = 'Test/ConfigResourceRemovableBySet'; properties = @{ name = 'first'; value = "[parameters('publicValue')]" } }
            )
            $definition.outputs.publicValue.value = "[reference(resourceId('Test/ConfigResourceRemovableBySet', 'first')).value]"
            $definition.outputs._exist.value = "[reference(resourceId('Test/ConfigResourceRemovableBySet', 'first'))._exist]"
            Save-ConfigResourceDefinition $definition
            $consumer = New-ConfigResourceConsumer
            $consumer.resources[0].properties = @{ _exist = $false }
            $result = dsc config set -i ($consumer | ConvertTo-Json -Depth 20) 2> $errorFile | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorFile -Raw)
            Test-Path -LiteralPath (Join-Path $env:DSC_CONFIG_RESOURCE_TEST_ITEMS 'first.item') | Should -BeFalse
            # The get that follows the delete requires no restart and must not erase this one.
            $result.results[0].executionInformation.restartRequired.system | Should -Contain 'first'
            $result.executionInformation.restartRequired.system | Should -Contain 'first'
            $result.results[0].executionInformation.stateChanged | Should -BeTrue
        }

        It 'rejects a non-boolean _exist before invoking children' {
            $null = dsc resource get -r Test/ConfigResource -i '{"_exist":"no"}' 2> $errorFile
            $LASTEXITCODE | Should -Not -Be 0
            Get-Content -LiteralPath $errorFile -Raw | Should -Match "'_exist' property .* must be a boolean"
            Test-Path -LiteralPath $env:DSC_CONFIG_RESOURCE_TEST_LOG | Should -BeFalse
        }

        It 'checks that every child can be removed before removing any' {
            $definition.resources += @{ name = 'fixed'; type = 'Test/ConfigResourceChild'; properties = @{ value = 'fixed' } }
            Save-ConfigResourceDefinition $definition
            $null = dsc resource delete -r Test/ConfigResource -i '{}' 2> $errorFile
            $LASTEXITCODE | Should -Not -Be 0
            Get-Content -LiteralPath $errorFile -Raw | Should -Match "Test/ConfigResourceChild.*does not support ``delete``"
            Get-Content -LiteralPath $env:DSC_CONFIG_RESOURCE_TEST_LOG | Should -Not -Match '^delete'
            Get-ChildItem -LiteralPath $env:DSC_CONFIG_RESOURCE_TEST_ITEMS | Should -HaveCount 2
        }
    }

    It 'supports nested configuration resources and rejects recursive invocation' {
        $outer = New-ConfigResourceDefinition
        $outer.manifest.type = 'Test/OuterConfigResource'
        $outer.resources[0].type = 'Test/ConfigResource'
        $outer.resources[0].properties = @{ publicValue = "[parameters('publicValue')]" }
        $outer.outputs.publicValue.value = "[reference(resourceId('Test/ConfigResource', 'child')).publicValue]"
        Save-ConfigResourceDefinition $outer 'outer.dsc.configResource.json'
        $result = dsc resource set -r Test/OuterConfigResource -i '{}' | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $result.afterState.publicValue | Should -BeExactly 'desired'
        $definition.resources[0].type = 'Test/OuterConfigResource'
        $definition.resources[0].properties = @{ publicValue = "[parameters('publicValue')]" }
        Save-ConfigResourceDefinition $definition
        $errorFile = Join-Path $TestDrive 'recursion.log'
        $null = dsc resource get -r Test/OuterConfigResource 2> $errorFile
        $LASTEXITCODE | Should -Not -Be 0
        Get-Content -LiteralPath $errorFile -Raw | Should -Match 'Recursive configuration resource'
    }

    It 'rejects recursive invocation through a group subprocess' {
        $definition.resources = @(
            @{
                name = 'group'
                type = 'Microsoft.DSC/Group'
                properties = @{
                    '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
                    resources = @(
                        @{ name = 'recursive'; type = 'Test/ConfigResource' }
                    )
                }
            }
        )
        $definition.outputs.publicValue.value = 'public'
        Save-ConfigResourceDefinition $definition
        $errorFile = Join-Path $TestDrive 'group-recursion.log'
        $null = dsc resource get -r Test/ConfigResource 2> $errorFile
        $LASTEXITCODE | Should -Not -Be 0
        Get-Content -LiteralPath $errorFile -Raw | Should -Match 'ERROR.*Child process diagnostic details are redacted'
        Test-Path -LiteralPath $env:DSC_CONFIG_RESOURCE_TEST_LOG | Should -BeFalse
    }

    It 'projects state through nested groups without rerunning child mutations' {
        $definition.resources[0].properties.value = 'desired'
        $definition.resources = @(
            @{
                name = 'outer'
                type = 'Microsoft.DSC/Group'
                properties = @{
                    '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
                    resources = @(
                        @{
                            name = 'inner'
                            type = 'Microsoft.DSC/Group'
                            properties = @{
                                '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
                                resources = $definition.resources
                            }
                        }
                    )
                }
            }
        )
        $definition.outputs.publicValue.type = 'array'
        $definition.parameters.publicValue = @{ type = 'array'; defaultValue = @() }
        $definition.outputs.publicValue.value = "[reference(resourceId('Microsoft.DSC/Group', 'outer'))]"
        Save-ConfigResourceDefinition $definition
        $result = dsc resource set -r Test/ConfigResource -i '{}' | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $result.beforeState.publicValue[0][0].result.afterState.value | Should -BeExactly 'initial'
        $result.afterState.publicValue[0][0].result.afterState.value | Should -BeExactly 'desired'
        @(Get-Content -LiteralPath $env:DSC_CONFIG_RESOURCE_TEST_LOG | Where-Object { $_ -eq 'set' }) |
            Should -HaveCount 1
        $test = dsc resource test -r Test/ConfigResource -i '{}' | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $test.inDesiredState | Should -BeTrue
        Remove-Item -LiteralPath $env:DSC_CONFIG_RESOURCE_TEST_STATE
        $result = dsc resource test -r Test/ConfigResource -i '{}' | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $result.desiredState.publicValue[0][0].result.actualState.value | Should -BeExactly 'desired'
        $result.actualState.publicValue[0][0].result.actualState.value | Should -BeExactly 'initial'
        $result.inDesiredState | Should -BeFalse
    }

    It 'uses the definition directory for relative configuration paths without changing the caller environment' {
        $definition.resources = @()
        $definition.outputs.publicValue.value = "[envvar('DSC_CONFIG_ROOT')]"
        Save-ConfigResourceDefinition $definition
        $previousRoot = $env:DSC_CONFIG_ROOT
        try {
            $env:DSC_CONFIG_ROOT = 'caller-root'
            $result = dsc resource get -r Test/ConfigResource | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0
            $result.actualState.publicValue | Should -BeExactly $TestDrive
            $env:DSC_CONFIG_ROOT | Should -BeExactly 'caller-root'
        } finally {
            $env:DSC_CONFIG_ROOT = $previousRoot
        }
    }

    It 'propagates child failures with configuration resource tracing context' {
        $env:DSC_CONFIG_RESOURCE_TEST_FAIL = '1'
        $errorFile = Join-Path $TestDrive 'failure.log'
        $null = dsc -l trace resource set -r Test/ConfigResource -i '{}' 2> $errorFile
        $LASTEXITCODE | Should -Not -Be 0
        $errorText = Get-Content -LiteralPath $errorFile -Raw
        $errorText | Should -Match 'configResource'
        $errorText | Should -Match 'child failed'
    }

    It 'supports adapted child resources' {
        $definition.resources = @(
            @{
                name = 'adapted'
                type = 'Adapted/JsonRpcOne'
                directives = @{ requireAdapter = 'Test/JsonRpcAdapter' }
                properties = @{ value = 42 }
            }
        )
        $definition.outputs = @{
            value = @{ type = 'int'; value = "[reference(resourceId('Adapted/JsonRpcOne', 'adapted')).value]" }
        }
        $definition.parameters = @{ value = @{ type = 'int'; defaultValue = 42 } }
        Save-ConfigResourceDefinition $definition
        $result = dsc resource set -r Test/ConfigResource -i '{}' | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $result.afterState.value | Should -Be 42
    }

    It 'propagates the definition root and recursion stack to a <InputKind> adapter' -ForEach @(
        @{ InputKind = 'full' }
        @{ InputKind = 'sequence' }
    ) {
        $adapterScript = Join-Path $TestDrive 'config-resource-adapter.ps1'
        @'
$ErrorActionPreference = 'Stop'
$properties = @{
    value = (Get-Content -LiteralPath (Join-Path $env:DSC_CONFIG_ROOT 'relative.txt') -Raw).Trim()
    root = $env:DSC_CONFIG_ROOT
    stack = $env:DSC_CONFIG_RESOURCE_STACK
}
@{ result = @(@{ name = 'adapted'; type = 'Test/ConfigResourceAdapted'; properties = $properties }) } |
    ConvertTo-Json -Depth 10 -Compress
'@ | Set-Content -LiteralPath $adapterScript
        'definition-relative' | Set-Content -LiteralPath (Join-Path $TestDrive 'relative.txt')
        @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json'
            type = 'Test/ConfigResourceAdapter'; version = '1.0.0'; kind = 'adapter'
            adapter = @{ inputKind = $InputKind }
            get = @{ executable = 'pwsh'; args = @('-NoProfile', '-File', $adapterScript); input = 'stdin' }
            schema = @{ embedded = @{ type = 'object' } }
        } | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath (Join-Path $TestDrive 'adapter.dsc.resource.json')
        @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/resource/adapted/manifest.json'
            type = 'Test/ConfigResourceAdapted'; version = '1.0.0'; kind = 'resource'
            requireAdapter = 'Test/ConfigResourceAdapter'; capabilities = @('get')
            content = @{}; schema = @{ type = 'object' }
        } | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath (Join-Path $TestDrive 'adapted.dsc.adaptedresource.json')
        $definition.resources = @(@{ name = 'adapted'; type = 'Test/ConfigResourceAdapted' })
        $definition.outputs = @{
            publicValue = @{ type = 'object'; value = "[reference(resourceId('Test/ConfigResourceAdapted', 'adapted'))]" }
        }
        $definition.parameters.publicValue = @{ type = 'object'; defaultValue = @{} }
        Save-ConfigResourceDefinition $definition
        $previousRoot = $env:DSC_CONFIG_ROOT
        try {
            $env:DSC_CONFIG_ROOT = 'caller-root'
            $result = dsc resource get -r Test/ConfigResource | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0
            $result.actualState.publicValue.value | Should -BeExactly 'definition-relative'
            $result.actualState.publicValue.root | Should -BeExactly $TestDrive
            $result.actualState.publicValue.stack | Should -Match 'test/configresource'
            $env:DSC_CONFIG_ROOT | Should -BeExactly 'caller-root'
        } finally {
            $env:DSC_CONFIG_ROOT = $previousRoot
        }
    }

    It 'propagates child restart requirements without adding public state properties' {
        $definition.resources = @(
            @{ name = 'restart'; type = 'Test/RestartRequired'; properties = @{ _restartRequired = @(@{ system = 'configResource' }) } }
        )
        $definition.outputs.publicValue.value = 'public'
        Save-ConfigResourceDefinition $definition
        $consumer = New-ConfigResourceConsumer
        $result = dsc config get -i ($consumer | ConvertTo-Json -Depth 20) | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $result.executionInformation.restartRequired[0].system | Should -BeExactly 'configResource'
        $result.results[0].executionInformation.restartRequired[0].system | Should -BeExactly 'configResource'
        @($result.results[0].result.actualState.PSObject.Properties.Name) | Should -Be @('publicValue')
    }

    It 'preserves hidden configuration resource changes through a group subprocess' {
        $inner = New-ConfigResourceDefinition
        $inner.manifest.type = 'Test/InnerConfigResource'
        $inner.outputs.publicValue.value = 'constant'
        Save-ConfigResourceDefinition $inner 'inner.dsc.configResource.json'
        $definition.resources = @(
            @{
                name = 'group'; type = 'Microsoft.DSC/Group'
                properties = @{
                    '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
                    resources = @(@{ name = 'inner'; type = 'Test/InnerConfigResource' })
                }
            }
        )
        $definition.outputs.publicValue.value = 'constant'
        Save-ConfigResourceDefinition $definition
        $consumer = New-ConfigResourceConsumer
        $consumer.outputs.changed = @{ type = 'bool'; value = "[stateChanged(resourceId('Test/ConfigResource', 'configResource'))]" }
        $result = dsc config set -i ($consumer | ConvertTo-Json -Depth 20) | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $result.outputs.changed | Should -BeTrue
        $result.results[0].result.changedProperties | Should -BeNullOrEmpty
        $result = dsc config set -i ($consumer | ConvertTo-Json -Depth 20) | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $result.outputs.changed | Should -BeFalse
    }

    It 'propagates restarts through nested groups during <Operation>' -ForEach @(
        @{ Operation = 'get' }
        @{ Operation = 'set' }
        @{ Operation = 'test' }
    ) {
        $child = @{ name = 'restart'; type = 'Test/RestartRequired'; properties = @{ _restartRequired = @(@{ system = 'nested-document' }) } }
        foreach ($name in 'inner', 'outer') {
            $child = @{
                name = $name; type = 'Microsoft.DSC/Group'
                properties = @{
                    '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
                    resources = @($child)
                }
            }
        }
        $definition.resources = @($child)
        $definition.outputs.publicValue.value = 'public'
        Save-ConfigResourceDefinition $definition
        $consumer = New-ConfigResourceConsumer
        $result = dsc config $Operation -i ($consumer | ConvertTo-Json -Depth 20) | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $result.executionInformation.restartRequired.system | Should -Contain 'nested-document'
        $result.results[0].executionInformation.restartRequired.system | Should -Contain 'nested-document'
    }

    It 'preserves restarts when nested compliant group pretests have <Pretest> implementsPretest' -ForEach @(
        @{ Pretest = 'omitted' }
        @{ Pretest = 'false' }
    ) {
        Save-PretestGroup -Pretest $Pretest
        $child = @{
            name = 'restart'
            type = 'Test/RestartRequired'
            properties = @{ _restartRequired = @(@{ system = 'compliant-pretest' }) }
        }
        foreach ($name in 'inner', 'outer') {
            $child = @{
                name = $name
                type = 'Test/PretestGroup'
                properties = @{
                    '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
                    resources = @($child)
                }
            }
        }
        $definition.resources = @($child)
        $definition.outputs.publicValue.value = 'public'
        Save-ConfigResourceDefinition $definition
        $consumer = New-ConfigResourceConsumer
        $consumer.outputs.changed = @{ type = 'bool'; value = "[stateChanged(resourceId('Test/ConfigResource', 'configResource'))]" }
        $result = dsc config set -i ($consumer | ConvertTo-Json -Depth 20) | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $result.outputs.changed | Should -BeFalse
        $result.executionInformation.restartRequired.system | Should -Contain 'compliant-pretest'
        $result.results[0].executionInformation.restartRequired.system | Should -Contain 'compliant-pretest'
    }

    It 'preserves observed-only outputs in a no-op set through group <ThroughGroup>' -ForEach @(
        @{ ThroughGroup = $false }
        @{ ThroughGroup = $true }
    ) {
        @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json'
            type = 'Test/ObservedChild'
            version = '1.0.0'
            get = @{ executable = 'pwsh'; args = @('-NoProfile', '-Command', '''{"value":"desired","id":"generated"}''') }
            set = @{ executable = 'pwsh'; args = @('-NoProfile', '-Command', "throw 'compliant child set was invoked'"); return = 'state' }
            schema = @{
                embedded = @{
                    type = 'object'
                    additionalProperties = $false
                    properties = @{ value = @{ type = 'string' }; id = @{ type = 'string'; readOnly = $true } }
                }
            }
        } | ConvertTo-Json -Depth 10 |
            Set-Content -LiteralPath (Join-Path $TestDrive 'observed-child.dsc.resource.json')
        $pretest = dsc resource test -r Test/ObservedChild -i '{"value":"desired"}' | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $pretest.inDesiredState | Should -BeTrue
        $pretest.actualState.id | Should -BeExactly 'generated'
        $definition.resources = @(@{ name = 'child'; type = 'Test/ObservedChild'; properties = @{ value = 'desired' } })
        $definition.outputs.publicValue.value = "[reference(resourceId('Test/ObservedChild', 'child')).id]"
        if ($ThroughGroup) {
            Save-PretestGroup
            $definition.resources = @(@{
                name = 'group'
                type = 'Test/PretestGroup'
                properties = @{
                    '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
                    resources = $definition.resources
                }
            })
            $definition.outputs.publicValue.value = "[reference(resourceId('Test/PretestGroup', 'group'))[0].afterState.id]"
        }
        Save-ConfigResourceDefinition $definition
        $consumer = New-ConfigResourceConsumer
        $consumer.outputs.changed = @{ type = 'bool'; value = "[stateChanged(resourceId('Test/ConfigResource', 'configResource'))]" }
        $configuration = dsc config set -i ($consumer | ConvertTo-Json -Depth 20) | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $configuration.outputs.changed | Should -BeFalse
        $result = $configuration.results[0].result
        $result.beforeState.publicValue | Should -BeExactly 'generated'
        $result.afterState.publicValue | Should -BeExactly 'generated'
        $result.changedProperties | Should -BeNullOrEmpty
    }

    It 'validates unresolved configuration resource input expressions through group <ThroughGroup>' -ForEach @(
        @{ ThroughGroup = $false }
        @{ ThroughGroup = $true }
    ) {
        $definition.parameters.port = @{ type = 'int'; minValue = 1 }
        $definition.outputs.port = @{ type = 'int'; value = "[parameters('port')]" }
        $definition.resources = @()
        $definition.outputs.publicValue.value = "[string(parameters('port'))]"
        Save-ConfigResourceDefinition $definition
        $consumer = New-ConfigResourceConsumer
        $consumer.variables.port = 42
        $consumer.resources[0].properties.port = "[variables('port')]"
        if ($ThroughGroup) {
            $consumer = @{
                '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
                resources = @(@{ name = 'group'; type = 'Microsoft.DSC/Group'; properties = $consumer })
            }
        }
        $json = $consumer | ConvertTo-Json -Depth 20
        $validation = dsc config validate -i $json | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $validation.valid | Should -BeTrue
        Test-Path -LiteralPath $env:DSC_CONFIG_RESOURCE_TEST_LOG | Should -BeFalse
        $result = dsc config get -i $json | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        if ($ThroughGroup) {
            $result.results[0].result[0].result.actualState.publicValue | Should -BeExactly '42'
        } else {
            $result.results[0].result.actualState.publicValue | Should -BeExactly '42'
        }
    }

    It 'rejects omitted required inputs before invoking children during <Operation> with input <InputJson>' -ForEach @(
        @{ Operation = 'get'; InputJson = '{}' }
        @{ Operation = 'set'; InputJson = '{}' }
        @{ Operation = 'test'; InputJson = '{}' }
        @{ Operation = 'get'; InputJson = '{"publicValue":"supplied"}' }
        @{ Operation = 'set'; InputJson = '{"publicValue":"supplied"}' }
        @{ Operation = 'test'; InputJson = '{"publicValue":"supplied"}' }
    ) {
        $definition.parameters.required = @{ type = 'string' }
        $definition.outputs.required = @{ type = 'string'; value = "[parameters('required')]" }
        Save-ConfigResourceDefinition $definition
        $errorFile = Join-Path $TestDrive 'missing-input.log'
        $null = dsc resource $Operation -r Test/ConfigResource -i $InputJson 2> $errorFile
        $LASTEXITCODE | Should -Not -Be 0
        Get-Content -LiteralPath $errorFile -Raw | Should -Match 'Invalid parameters for configuration resource'
        Test-Path -LiteralPath $env:DSC_CONFIG_RESOURCE_TEST_LOG | Should -BeFalse
        Test-Path -LiteralPath $env:DSC_CONFIG_RESOURCE_TEST_STATE | Should -BeFalse
    }

    It 'omits secure defaults from inline discovery traces' {
        $secret = 'inline_discovery_private_default'
        $definition.manifest.type = 'Test/InlineConfigResource'
        $definition.parameters.secret = @{ type = 'secureString'; defaultValue = $secret }
        $definition.outputs.secret = @{ type = 'secureString'; value = "[parameters('secret')]" }
        $responsePath = Join-Path $TestDrive 'inline-response.json'
        @{ manifestContent = $definition } | ConvertTo-Json -Depth 30 -Compress |
            Set-Content -LiteralPath $responsePath
        $scriptPath = Join-Path $TestDrive 'inline-discover.ps1'
        @'
param([string]$ResponsePath)
Get-Content -LiteralPath $ResponsePath
'@ | Set-Content -LiteralPath $scriptPath
        $extensionPath = Join-Path $TestDrive 'inline-config.dsc.extension.json'
        @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/extension/manifest.json'
            type = 'Test/InlineConfigDiscover'
            version = '1.0.0'
            discover = @{
                executable = 'pwsh'
                args = @('-NoProfile', '-File', $scriptPath, $responsePath)
            }
        } | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $extensionPath
        try {
            $env:DSC_RESTRICTED_PATH = @($TestDrive, (Split-Path (Get-Command pwsh).Source -Parent)) -join [IO.Path]::PathSeparator
            $errorFile = Join-Path $TestDrive 'inline-discovery.log'
            $result = dsc -l trace resource list Test/InlineConfigResource 2> $errorFile | ConvertFrom-Json
            $errors = Get-Content -LiteralPath $errorFile -Raw
            $LASTEXITCODE | Should -Be 0 -Because $errors
            $result.type | Should -BeExactly 'Test/InlineConfigResource' -Because $errors
            $result.implementedAs | Should -BeExactly 'configResource'
            $errors.Contains($secret) | Should -BeFalse
        } finally {
            Remove-Item -LiteralPath $extensionPath
        }
    }

    It 'sanitizes failed secure consumer expressions before invoking children' {
        $secret = 'failed_consumer_private_secret'
        $definition.parameters.secret = @{ type = 'secureString' }
        $definition.outputs.secret = @{ type = 'secureString'; value = "[parameters('secret')]" }
        Save-ConfigResourceDefinition $definition
        $consumer = New-ConfigResourceConsumer
        $consumer.resources[0].properties.secret = "[concat('$secret', , 'invalid')]"
        $errorFile = Join-Path $TestDrive 'failed-secure-consumer.log'
        $null = dsc -l trace config get -i ($consumer | ConvertTo-Json -Depth 20) 2> $errorFile
        $LASTEXITCODE | Should -Not -Be 0
        $errors = Get-Content -LiteralPath $errorFile -Raw
        $errors.Contains($secret) | Should -BeFalse
        $errors | Should -Match 'Expression syntax error at line \d+, column \d+; expression details are redacted'
        Test-Path -LiteralPath $env:DSC_CONFIG_RESOURCE_TEST_LOG | Should -BeFalse
    }

    It 'does not trace an omitted secure parameter with a <DefaultKind> default during <Operation>' -ForEach @(
        @{ DefaultKind = 'literal'; Operation = 'get' }
        @{ DefaultKind = 'envvar'; Operation = 'get' }
        @{ DefaultKind = 'literal'; Operation = 'set' }
        @{ DefaultKind = 'envvar'; Operation = 'set' }
        @{ DefaultKind = 'literal'; Operation = 'test' }
        @{ DefaultKind = 'envvar'; Operation = 'test' }
    ) {
        $secret = 'default_document_secret'
        $previousSecret = $env:DSC_CONFIG_RESOURCE_TEST_DEFAULT_SECRET
        try {
            $env:DSC_CONFIG_RESOURCE_TEST_DEFAULT_SECRET = $secret
            $default = if ($DefaultKind -eq 'envvar') { "[envvar('DSC_CONFIG_RESOURCE_TEST_DEFAULT_SECRET')]" } else { $secret }
            $definition.parameters.secret = @{
                type = 'secureString'
                defaultValue = $default
                minLength = 1
                maxLength = $secret.Length
                allowedValues = @($secret)
            }
            $definition.outputs.secret = @{ type = 'secureString'; value = "[parameters('secret')]" }
            $definition.resources = @()
            $definition.outputs.publicValue.value = 'public'
            Save-ConfigResourceDefinition $definition
            $errorFile = Join-Path $TestDrive 'secure-default.log'
            $result = dsc -l trace resource $Operation -r Test/ConfigResource -i '{}' 2> $errorFile
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorFile -Raw)
            $result | Should -Not -Match $secret
            $errors = Get-Content -LiteralPath $errorFile -Raw
            $errors.Contains($secret) | Should -BeFalse
        } finally {
            $env:DSC_CONFIG_RESOURCE_TEST_DEFAULT_SECRET = $previousSecret
        }
    }

    It 'omits secure listing values and skips secure outputs without logging at <Level>' -ForEach @(
        @{ Level = 'debug' }
        @{ Level = 'trace' }
    ) {
        $secret = 'output_only_fixture_secret'
        $definition.resources = @()
        $definition.outputs.publicValue.value = 'public'
        $definition.parameters.secretInput = @{
            type = 'secureString'
            defaultValue = $secret
            allowedValues = @($secret)
        }
        $definition.parameters.settingsInput = @{
            type = 'secureObject'
            defaultValue = @{ token = $secret }
        }
        foreach ($kind in 'secureString', 'secureObject') {
            $definition.outputs[$kind] = @{
                type = $kind
                condition = "[equals('$secret', '$secret')]"
                value = $secret
            }
        }
        Save-ConfigResourceDefinition $definition
        $errorFile = Join-Path $TestDrive 'secure-output.log'
        foreach ($format in 'json', 'yaml') {
            $listing = dsc -l $Level resource list Test/ConfigResource --output-format $format 2> $errorFile | Out-String
            $LASTEXITCODE | Should -Be 0
            $listing | Should -Not -Match $secret
            $listing | Should -Match 'publicValue'
            $errors = Get-Content -LiteralPath $errorFile -Raw
            $errors | Should -Not -Match $secret
            if ($format -eq 'json') {
                $listed = $listing | ConvertFrom-Json
                @($listed.configResource.outputs.PSObject.Properties.Name) | Should -Be @('publicValue')
                foreach ($name in 'secretInput', 'settingsInput') {
                    $listed.configResource.parameters.$name.PSObject.Properties.Name | Should -Not -Contain 'defaultValue'
                    $listed.configResource.parameters.$name.PSObject.Properties.Name | Should -Not -Contain 'allowedValues'
                }
                $listed.configResource.parameters.secretInput.type | Should -BeExactly 'secureString'
                $listed.configResource.parameters.settingsInput.type | Should -BeExactly 'secureObject'
                $listed.configResource.parameters.publicValue.defaultValue | Should -BeExactly 'desired'
            }
        }
        foreach ($operation in 'get', 'set', 'test') {
            $result = dsc -l $Level resource $operation -r Test/ConfigResource -i '{}' 2> $errorFile
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorFile -Raw)
            $result | Should -Not -Match $secret
            $errors = Get-Content -LiteralPath $errorFile -Raw
            $errors | Should -Not -Match $secret
        }
    }

    It 'does not expose failed secure defaults in diagnostics' {
        $secret = 'failed_default_secret'
        $consumer = New-ConfigResourceConsumer
        $consumer.parameters = @{ secret = @{ type = 'secureString'; defaultValue = "[concat('$secret', , 'invalid')]" } }
        $errorFile = Join-Path $TestDrive 'failed-secure-default.log'
        $null = dsc -l trace config get -i ($consumer | ConvertTo-Json -Depth 10) 2> $errorFile
        $LASTEXITCODE | Should -Not -Be 0
        $errors = Get-Content -LiteralPath $errorFile -Raw
        $errors.Contains($secret) | Should -BeFalse
        $errors | Should -Match 'Expression syntax error at line \d+, column \d+; expression details are redacted'
    }

    It 'forwards <Source> <ParameterType> values during <Operation> without tracing plaintext' -ForEach @(
        @{ Source = 'parameter'; ParameterType = 'secureString'; Operation = 'get' }
        @{ Source = 'parameter'; ParameterType = 'secureString'; Operation = 'set' }
        @{ Source = 'parameter'; ParameterType = 'secureString'; Operation = 'test' }
        @{ Source = 'literal'; ParameterType = 'secureString'; Operation = 'get' }
        @{ Source = 'literal'; ParameterType = 'secureString'; Operation = 'set' }
        @{ Source = 'literal'; ParameterType = 'secureString'; Operation = 'test' }
        @{ Source = 'consumer-literal'; ParameterType = 'secureString'; Operation = 'get' }
        @{ Source = 'consumer-literal'; ParameterType = 'secureString'; Operation = 'set' }
        @{ Source = 'consumer-literal'; ParameterType = 'secureString'; Operation = 'test' }
        @{ Source = 'consumer-expression'; ParameterType = 'secureString'; Operation = 'get' }
        @{ Source = 'consumer-expression'; ParameterType = 'secureString'; Operation = 'set' }
        @{ Source = 'consumer-expression'; ParameterType = 'secureString'; Operation = 'test' }
        @{ Source = 'consumer-literal'; ParameterType = 'secureObject'; Operation = 'get' }
        @{ Source = 'consumer-literal'; ParameterType = 'secureObject'; Operation = 'set' }
        @{ Source = 'consumer-literal'; ParameterType = 'secureObject'; Operation = 'test' }
        @{ Source = 'consumer-expression'; ParameterType = 'secureObject'; Operation = 'get' }
        @{ Source = 'consumer-expression'; ParameterType = 'secureObject'; Operation = 'set' }
        @{ Source = 'consumer-expression'; ParameterType = 'secureObject'; Operation = 'test' }
    ) {
        $secret = 'private_document_secret'
        $capturePath = Join-Path $TestDrive "$([guid]::NewGuid()).secure.json"
        $scriptPath = Join-Path $TestDrive 'secure-child.ps1'
        @'
param([string]$CapturePath)
$ErrorActionPreference = 'Stop'
$payload = $input | Out-String
Set-Content -LiteralPath $CapturePath -Value $payload
'{"value":"public"}'
'@ | Set-Content -LiteralPath $scriptPath
        $arguments = @('-NoProfile', '-File', $scriptPath, '-CapturePath', $capturePath)
        @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json'
            type = 'Test/SecureConfigResourceChild'
            version = '1.0.0'
            get = @{ executable = 'pwsh'; args = $arguments; input = 'stdin' }
            set = @{ executable = 'pwsh'; args = $arguments; input = 'stdin'; return = 'state'; implementsPretest = $true }
            test = @{ executable = 'pwsh'; args = $arguments; input = 'stdin'; return = 'state' }
            schema = @{ embedded = @{ type = 'object'; properties = @{ value = @{} } } }
        } | ConvertTo-Json -Depth 10 |
            Set-Content -LiteralPath (Join-Path $TestDrive 'secure-child.dsc.resource.json')
        $definition.parameters.secret = @{ type = $ParameterType }
        $definition.outputs.secret = @{ type = $ParameterType; value = "[parameters('secret')]" }
        $value = if ($Source -eq 'literal') { @{ secureString = $secret } } else { "[parameters('secret')]" }
        $definition.resources = @(@{ name = 'secure'; type = 'Test/SecureConfigResourceChild'; properties = @{ value = $value } })
        $definition.outputs.publicValue.value = 'public'
        Save-ConfigResourceDefinition $definition
        $errorFile = Join-Path $TestDrive 'secure-forwarding.log'
        if ($Source -like 'consumer-*') {
            $consumer = New-ConfigResourceConsumer
            $inputValue = if ($Source -eq 'consumer-expression') { "[concat('private_', 'document_secret')]" } else { $secret }
            if ($ParameterType -eq 'secureObject') {
                $inputValue = @{ token = $inputValue }
            }
            $consumer.resources[0].properties.secret = $inputValue
            $result = dsc -l trace config $Operation -i ($consumer | ConvertTo-Json -Depth 20) 2> $errorFile
        } else {
            $result = dsc -l trace resource $Operation -r Test/ConfigResource -i '{"secret":"private_document_secret"}' 2> $errorFile
        }
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorFile -Raw)
        $result | Should -Not -Match $secret
        $errors = Get-Content -LiteralPath $errorFile -Raw
        $errors.Contains($secret) | Should -BeFalse
        $forwarded = (Get-Content -LiteralPath $capturePath -Raw | ConvertFrom-Json).value
        if ($ParameterType -eq 'secureObject') {
            $forwarded.secureObject.token | Should -BeExactly $secret
        } else {
            $forwarded.secureString | Should -BeExactly $secret
        }
        @($forwarded.PSObject.Properties.Name) | Should -Be @($ParameterType)
    }

    It 'rejects secure transformations without logging plaintext for <Expression> through group <ThroughGroup>' -ForEach @(
        @{ Expression = "[string(parameters('secret'))]"; ThroughGroup = $false }
        @{ Expression = "[parameters('secret').secureString]"; ThroughGroup = $false }
        @{ Expression = "[string(variables('secret'))]"; ThroughGroup = $false }
        @{ Expression = "[format('{0}', parameters('secret'))]"; ThroughGroup = $false }
        @{ Expression = "[createObject('public', 'value')[parameters('secret')]]"; ThroughGroup = $false }
        @{ Expression = "[string(variables('secret'))]"; ThroughGroup = $true }
    ) {
        $definition.resources = @()
        $definition.parameters.secret = @{ type = 'secureString' }
        $definition.outputs.secret = @{ type = 'secureString'; value = "[parameters('secret')]" }
        $definition.variables = @{ secret = "[parameters('secret')]" }
        $definition.outputs.publicValue.value = $Expression
        if ($ThroughGroup) {
            $definition.resources = @(@{
                name = 'secure group'
                type = 'Microsoft.DSC/Group'
                properties = @{
                    '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
                    variables = @{ secret = @{ secureString = 'private_document_secret' } }
                    resources = @(@{
                        name = 'secure expression'
                        type = 'Microsoft.DSC.Debug/Echo'
                        properties = @{ output = $Expression }
                    })
                }
            })
            $definition.outputs.publicValue.value = 'public'
        }
        Save-ConfigResourceDefinition $definition
        $errorFile = Join-Path $TestDrive 'secure-transform.log'
        $result = dsc -l trace resource get -r Test/ConfigResource -i '{"secret":"private_document_secret"}' 2> $errorFile
        $LASTEXITCODE | Should -Not -Be 0
        $result | Should -Not -Match 'private_document_secret'
        $errors = Get-Content -LiteralPath $errorFile -Raw
        $errors | Should -Not -Match 'private_document_secret'
        if ($ThroughGroup) {
            $errors | Should -Match 'ERROR.*Child process diagnostic details are redacted'
        } else {
            $errors | Should -Match 'Secure values must be passed intact'
        }
    }

    It 'does not return secure values or include them in input validation diagnostics' {
        $definition.parameters.secret = @{ type = 'secureString'; minLength = 100 }
        $definition.outputs.secret = @{ type = 'secureString'; value = "[parameters('secret')]" }
        Save-ConfigResourceDefinition $definition
        $errorFile = Join-Path $TestDrive 'secure.log'
        $secretInput = '{"publicValue":"valid","secret":"private_document_secret"}'
        $null = dsc resource get -r Test/ConfigResource -i $secretInput 2> $errorFile
        $LASTEXITCODE | Should -Not -Be 0
        Get-Content -LiteralPath $errorFile -Raw | Should -Not -Match 'private_document_secret'
        Test-Path -LiteralPath $env:DSC_CONFIG_RESOURCE_TEST_LOG | Should -BeFalse
        $definition.parameters.secret.minLength = 1
        Save-ConfigResourceDefinition $definition
        $result = dsc resource get -r Test/ConfigResource -i $secretInput 2> $errorFile
        $LASTEXITCODE | Should -Be 0
        $result | Should -Not -Match 'private_document_secret'
        ($result | ConvertFrom-Json).actualState.publicValue | Should -BeExactly 'initial'
    }
}

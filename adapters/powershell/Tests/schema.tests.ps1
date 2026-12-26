# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

Describe 'PowerShell adapter embedded schemas' {
    BeforeAll {
        $adapterPath = Split-Path -Path $PSScriptRoot -Parent
        $scriptPath = Join-Path $adapterPath 'psDscAdapter' 'powershell.resource.ps1'
        $oldModulePath = $env:PSModulePath
        $oldLocalAppData = $env:LOCALAPPDATA
        $oldHome = $env:HOME
        $oldRestrictedPath = $env:DSC_RESTRICTED_PATH
        $oldResourcePath = $env:DSC_RESOURCE_PATH
        $env:LOCALAPPDATA = $TestDrive
        $env:HOME = $TestDrive
        $env:PSModulePath = $TestDrive
        $env:DSC_RESOURCE_PATH = $null
        $env:DSC_RESTRICTED_PATH = $adapterPath + [IO.Path]::PathSeparator + $PSHOME

        $modulePath = Join-Path $TestDrive 'TestSchemaResource'
        New-Item -Path $modulePath -ItemType Directory | Out-Null
        @'
@{
    RootModule = 'TestSchemaResource.psm1'
    ModuleVersion = '1.0.0'
    DscResourcesToExport = @('TestSchemaResource', 'TestNullableResource', 'TestValidationResource')
}

'@ | Set-Content -Path (Join-Path $modulePath 'TestSchemaResource.psd1')
        @'
enum SchemaEnsure {
    Present
    Absent
}

[Flags()]
enum SchemaAccess {
    Read = 1
    Write = 2
}

class SchemaBase {
    [DscProperty(Key)]
    [string] $Name = 'default-key'

    [DscProperty()]
    [string] $Inherited

    [DscProperty()]
    [SchemaEnsure] $InheritedEnsure
}

[DscResource()]
class TestSchemaResource : SchemaBase {
    [DscProperty(Key)]
    [string] $Name = 'default-key'

    [DscProperty(Mandatory)]
    [string] $RequiredValue

    [DscProperty()]
    [bool] $Enabled

    [DscProperty()]
    [int] $Count

    [DscProperty()]
    [double] $Ratio

    [DscProperty()]
    [ValidateSet(1, 2)]
    [int] $Selection

    [DscProperty()]
    [ValidateSet('One', 'Two')]
    [string] $Choice

    [DscProperty()]
    [SchemaAccess] $Access

    [DscProperty()]
    [System.Management.Automation.ValidateSetAttribute('One', 'Two', IgnoreCase = $false)]
    [string] $ExactChoice

    [DscProperty(NotConfigurable)]
    [string] $Observed

    [DscProperty()]
    [SchemaBase] $Details

    [DscProperty()]
    [ValidateSet('One', 'Two')]
    [string[]] $Choices

    [DscProperty()]
    [AllowNull()]
    [ValidateSet('', 'One')]
    [string] $EmptyChoice

    [DscProperty()]
    [AllowNull()]
    [ValidateSet(0, 1)]
    [int] $ZeroCount

    [DscProperty()]
    [AllowNull()]
    [ValidateSet('False')]
    [bool] $Disabled

    [DscProperty()]
    [string[]] $Names

    [DscProperty()]
    [SchemaEnsure] $Ensure

    [DscProperty()]
    [SchemaEnsure[]] $Ensures

    [DscProperty()]
    [hashtable] $Options

    [DscProperty()]
    [PSCredential] $Credential

    [DscProperty()]
    [SecureString] $Secret

    [DscProperty()]
    [SecureString[]] $Secrets

    [DscProperty()]
    [PSCredential[]] $Credentials

    [DscProperty()]
    [string] $IPAddress

    [DscProperty()]
    [string] ${Resource-Name}

    [string] $NotDscProperty

    [TestSchemaResource] Get() {
        if ($this.Name -eq 'observed-defaults') {
            $instance = [TestSchemaResource]::new()
            $instance.Name = $this.Name
            return $instance
        }
        return $this
    }
    [void] Set() {}
    [bool] Test() { return $true }

    static [object[]] Export() {
        return @([pscustomobject]@{ Name = 'export'; RequiredValue = 'value'; Selection = 1; Choice = 'One' })
    }

    static [object[]] Export([TestSchemaResource] $Filter) {
        if ($Filter.Name -eq 'missing-key') {
            return @([pscustomobject]@{ RequiredValue = 'value'; Selection = 1; Choice = 'One' })
        }
        if ($Filter.Name -eq 'invalid-value') {
            return @([pscustomobject]@{ Name = 'invalid'; RequiredValue = 'value'; Count = 'invalid'; Selection = 1; Choice = 'One' })
        }
        if ($Filter.Name -eq 'invalid-desired') {
            return @([pscustomobject]@{ Name = 'invalid'; RequiredValue = 'value'; Selection = 0; Choice = 'One' })
        }
        if ($Filter.Name -in @('sensitive-export', 'invalid-sensitive-export')) {
            return @([pscustomobject]@{
                Name = $Filter.Name; RequiredValue = 'value'; Selection = 1; Choice = 'One'
                Count = if ($Filter.Name -eq 'invalid-sensitive-export') { 'invalid' } else { 1 }
                Secret = 'returned-export-canary'
            })
        }
        return @([pscustomobject]@{ Name = $Filter.Name; RequiredValue = 'value'; Selection = 1; Choice = 'One'; Names = @(); Ensures = @([SchemaEnsure]::Present) })
    }
}

[DscResource()]
class TestNullableResource {
    [DscProperty(Key)]
    [string] $Name

    [DscProperty(Mandatory)]
    [ValidateSet(1, 2)]
    [Nullable[int]] $RequiredCount

    [DscProperty(Mandatory)]
    [Nullable[SchemaEnsure]] $RequiredEnsure

    [DscProperty()]
    [System.Nullable[bool]] $Enabled

    [DscProperty()]
    [ValidateSet(1, 2)]
    [Nullable[int]] $Selection

    [DscProperty()]
    [Nullable[SchemaEnsure]] $Ensure

    [DscProperty()]
    [AllowNull()]
    [ValidateSet('One', 'Two')]
    [string] $Choice

    [DscProperty()]
    [System.Management.Automation.AllowNullAttribute()]
    [ValidateSet('One', 'Two')]
    [string[]] $Choices

    [TestNullableResource] Get() { return $this }
    [void] Set() {}
    [bool] Test() { return $true }
}

[DscResource()]
class TestValidationResource {
    [DscProperty(Key)]
    [string] $Name

    [DscProperty()]
    [ValidateRange(1, 10)]
    [int] $Level

    [DscProperty()]
    [System.Management.Automation.ValidateRangeAttribute(0, [int]::MaxValue)]
    [int] $Retries

    [DscProperty()]
    [ValidateRange(1, 10)]
    [double] $Weight

    [DscProperty()]
    [ValidateRange(0.25, 0.75)]
    [double] $Ratio

    [DscProperty()]
    [ValidateRange(1, 100)]
    [int[]] $Ports

    [DscProperty()]
    [AllowNull()]
    [ValidateRange(0, 10)]
    [int] $Spare

    [DscProperty()]
    [AllowNull()]
    [ValidateRange(1, 10)]
    [int] $Minimum

    [DscProperty()]
    [AllowNull()]
    [ValidateRange(1.0, [double]::MaxValue)]
    [double] $Scale

    [DscProperty()]
    [AllowNull()]
    [ValidateLength(1, 8)]
    [string] $Label

    [DscProperty()]
    [AllowNull()]
    [ValidateCount(0, 5)]
    [string[]] $Aliases

    [DscProperty()]
    [byte] $Octet

    [DscProperty()]
    [uint64] $Capacity

    [DscProperty()]
    [char] $Drive

    [DscProperty()]
    [ValidateLength(2, 4)]
    [string] $Code

    [DscProperty()]
    [ValidateCount(1, 2)]
    [ValidateLength(1, 8)]
    [string[]] $Tags

    [DscProperty()]
    [ValidatePattern('^[a-z][a-z0-9-]{1,14}$')]
    [string] $HostName

    [DscProperty()]
    [ValidatePattern('^\d{3}-\d{4}$', Options = 'None')]
    [string] $Phone

    [DscProperty()]
    [ValidatePattern('^.{2}$')]
    [string] $Pair

    [DscProperty()]
    [ValidatePattern('\bword\b')]
    [string] $Sentence

    [TestValidationResource] Get() { return $this }
    [void] Set() {}
    [bool] Test() { return $true }

    static [TestValidationResource[]] Export() {
        # Every other property keeps its default, which is zero for the numbers.
        $instance = [TestValidationResource]::new()
        $instance.Name = 'export'
        $instance.Retries = 3
        return @($instance)
    }
}
'@ | Set-Content -Path (Join-Path $modulePath 'TestSchemaResource.psm1')

        $resources = & $scriptPath -Operation List -ResourceType Single | ConvertFrom-Json
        $resource = $resources | Where-Object -Property type -EQ 'TestSchemaResource/TestSchemaResource'
        $schema = $resource.schema | ConvertTo-Json -Depth 100 -Compress
        $nullableResource = $resources | Where-Object -Property type -EQ 'TestSchemaResource/TestNullableResource'
        $nullableSchema = $nullableResource.schema | ConvertTo-Json -Depth 100 -Compress
        $validationResource = $resources | Where-Object -Property type -EQ 'TestSchemaResource/TestValidationResource'
        $validationSchema = $validationResource.schema | ConvertTo-Json -Depth 100 -Compress
        $ast = [System.Management.Automation.Language.Parser]::ParseFile($scriptPath, [ref]$null, [ref]$null)
        foreach ($functionName in @('ConvertTo-CanonicalPropertyName', 'Test-PropertyAllowsNull', 'Test-LcmResource', 'Test-LcmProperty', 'ConvertTo-ResourceState', 'ConvertTo-SchemaPattern', 'Test-NullSatisfiesValidation', 'Test-ConstraintAllowsNull', 'Add-ValidationKeyword', 'ConvertTo-PropertySchema', 'ConvertTo-ResourceSchema')) {
            $functionAst = $ast.Find({ param($node) $node -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -eq $functionName }, $true)
            . ([scriptblock]::Create($functionAst.Extent.Text))
        }
    }

    AfterAll {
        $env:PSModulePath = $oldModulePath
        $env:LOCALAPPDATA = $oldLocalAppData
        $env:HOME = $oldHome
        $env:DSC_RESTRICTED_PATH = $oldRestrictedPath
        $env:DSC_RESOURCE_PATH = $oldResourcePath
    }

    It 'Removes validate and embeds a schema in <Manifest>' -ForEach @(
        @{ Manifest = 'PowerShell_adapter.dsc.resource.json' }
        @{ Manifest = 'WindowsPowerShell_adapter.dsc.resource.json' }
        @{ Manifest = 'powershell.dsc.resource.json' }
        @{ Manifest = 'windowspowershell.dsc.resource.json' }
    ) {
        $manifestContent = Get-Content -Raw -Path (Join-Path $adapterPath $Manifest) | ConvertFrom-Json
        $manifestContent.PSObject.Properties.Name | Should -Not -Contain 'validate'
        $manifestContent.schema.embedded.type | Should -BeExactly 'object'
    }

    It 'Rejects the removed Validate operation' {
        $output = & pwsh -NoProfile -File $scriptPath -Operation Validate 2>&1
        $LASTEXITCODE | Should -Not -Be 0
        $output -join "`n" | Should -Match '(?s)Cannot validate argument on parameter .Operation.*Validate.*ValidateSet'
    }

    It 'Allows legacy resource instances without export filters in <Manifest>' -ForEach @(
        @{ Manifest = 'powershell.dsc.resource.json' }
        @{ Manifest = 'windowspowershell.dsc.resource.json' }
    ) {
        $manifestContent = Get-Content -Raw -Path (Join-Path $adapterPath $Manifest) | ConvertFrom-Json
        $legacySchema = $manifestContent.schema.embedded | ConvertTo-Json -Depth 100
        foreach ($json in @(
            '{"resources":[{"name":"export","type":"TestSchemaResource/TestSchemaResource"}]}'
            '{"Resources":[{"Name":"legacy","Type":"TestSchemaResource/TestSchemaResource"}]}'
            '{"resources":[{"type":"TestSchemaResource/TestSchemaResource"}]}'
            '{"resources":[{"type":"TestSchemaResource/TestSchemaResource","properties":null}]}'
        )) {
            Test-Json -Json $json -Schema $legacySchema -ErrorAction Stop | Should -BeTrue
        }
    }

    It 'Includes a resource schema with inherited DSC properties only' {
        $resource.requireAdapter | Should -BeExactly 'Microsoft.Adapter/PowerShell'
        $resource.schema.type | Should -BeExactly 'object'
        $resource.schema.properties.PSObject.Properties.Name | Should -Contain 'inherited'
        $resource.schema.properties.PSObject.Properties.Name | Should -Not -Contain 'notDscProperty'
        $resource.schema.properties.Ensure.anyOf[0].enum | Should -Be @('Present', 'Absent')
        $resource.schema.properties.InheritedEnsure.anyOf[0].enum | Should -Be @('Present', 'Absent')
        $resource.schema.properties.Ensures.items.anyOf[0].enum | Should -Be @('Present', 'Absent')
    }

    It 'Keeps redeclared inherited keys unique in desired and observed schemas' {
        @($resource.schema.required | Where-Object { $_ -eq 'name' }) | Should -HaveCount 1
        @($resource.schema.'x-dsc-getRequired') | Should -Be @('name')
        @($resource.schema.'x-dsc-outputSchema'.required) | Should -Be @('name')
        Test-Json -Json '{"name":"example"}' -Schema ($resource.schema.'x-dsc-outputSchema' | ConvertTo-Json -Depth 100) -ErrorAction Stop |
            Should -BeTrue
    }

    It 'Accepts valid resource data including complex properties' {
        $json = '{"name":"test","requiredValue":"value","enabled":true,"count":2,"ratio":1.5,"names":["one"],"ensure":"Present","options":{"nested":{"value":1}},"credential":{"username":"user","password":"secret"},"secret":"secret","inherited":"value"}'
        Test-Json -Json $json -Schema $schema -ErrorAction Stop | Should -BeTrue
    }

    It 'Canonicalizes alphanumeric names without duplicating property schemas' {
        $resource.properties | Should -Contain 'ipAddress'
        $resource.properties | Should -Contain 'Resource-Name'
        $propertyNames = $resource.schema.properties.PSObject.Properties.Name
        $propertyNames -ccontains 'requiredValue' | Should -BeTrue
        $propertyNames -ccontains 'ipAddress' | Should -BeTrue
        $propertyNames -ccontains 'Resource-Name' | Should -BeTrue
        $propertyNames -ccontains 'RequiredValue' | Should -BeFalse
        $resource.schema.required | Should -Be @('name', 'requiredValue')
        $resource.schema.PSObject.Properties.Name | Should -Not -Contain 'patternProperties'
        $resource.schema.PSObject.Properties.Name | Should -Not -Contain 'allOf'
    }

    It 'Preserves case-insensitive enumeration values' {
        Test-Json -Json '{"name":"test","requiredValue":"value","ensure":"present","choice":"one","selection":1}' -Schema $schema -ErrorAction Stop |
            Should -BeTrue
    }

    It 'Honors qualified case-sensitive validation attributes and read-only metadata' {
        $resource.schema.properties.observed.readOnly | Should -BeTrue
        $resource.schema.properties.details.type | Should -BeExactly 'object'
        Test-Json -Json '{"name":"test","requiredValue":"value","exactChoice":"One","details":{}}' -Schema $schema -ErrorAction Stop |
            Should -BeTrue
        Test-Json -Json '{"name":"test","requiredValue":"value","exactChoice":"one"}' -Schema $schema -ErrorAction Ignore |
            Should -BeFalse
        Test-Json -Json '{"name":"test","requiredValue":"value","details":"invalid"}' -Schema $schema -ErrorAction Ignore |
            Should -BeFalse
    }

    It 'Warns and retains numeric type validation for nonnumeric value maps' {
        $warnings = @()
        $numericSchema = ConvertTo-PropertySchema -PropertyType 'int' -Values @('1', 'Other') -WarningVariable warnings 3>$null
        $warnings | Should -HaveCount 1
        $numericSchema.ContainsKey('enum') | Should -BeFalse
        Test-Json -Json '2' -Schema ($numericSchema | ConvertTo-Json) -ErrorAction Stop | Should -BeTrue
        Test-Json -Json '"Other"' -Schema ($numericSchema | ConvertTo-Json) -ErrorAction Ignore | Should -BeFalse
    }

    It 'Preserves a Keys resource property during dictionary normalization' {
        $state = ConvertTo-ResourceState -State @{ Name = 'test'; Keys = @('user') } -Properties @()
        $state.name | Should -BeExactly 'test'
        $state['keys'] | Should -Be @('user')
        $state.PSBase.Keys | Should -HaveCount 2
    }

    It 'Normalizes object export states without removing legitimate class properties' {
        $state = ConvertTo-ResourceState -State ([pscustomobject]@{ Name = 'test'; DependsOn = 'value' }) -Properties @()
        $state.name | Should -BeExactly 'test'
        $state.dependsOn | Should -BeExactly 'value'
        $mofState = ConvertTo-ResourceState -State @{ Name = 'test'; DependsOn = 'LCM'; PsDscRunAsCredential = 'LCM' } -Properties @() -ExcludeLcmProperties $true
        $mofState.Keys | Should -Not -Contain 'dependsOn'
        $mofState.Keys | Should -Not -Contain 'psDscRunAsCredential'
    }

    It 'Preserves MOF read-only properties while removing provider bookkeeping' {
        $windowsAst = [System.Management.Automation.Language.Parser]::ParseFile((Join-Path $adapterPath 'psDscAdapter/win_psDscAdapter.psm1'), [ref]$null, [ref]$null)
        $reader = $windowsAst.Find({ param($node) $node -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -eq 'Merge-MofPropertyMetadata' }, $true)
        . ([scriptblock]::Create($reader.Extent.Text))
        $properties = @(
            [pscustomobject]@{ Name = 'Name'; PropertyType = '[string]'; IsMandatory = $true; Values = @() }
            [pscustomobject]@{ Name = 'GetScript'; PropertyType = '[string]'; IsMandatory = $true; Values = @() }
        )
        $cimProperties = @(
            [pscustomobject]@{ Name = 'Name'; Qualifiers = @{ Key = @{ Value = $true } } }
            [pscustomobject]@{ Name = 'GetScript'; Qualifiers = @{ Write = @{ Value = $true } } }
            [pscustomobject]@{ Name = 'Result'; CimType = 'String'; Qualifiers = @{ Read = @{ Value = $true } } }
        )
        foreach ($cimType in 'String', 'Instance', 'StringArray', 'InstanceArray') {
            $cimProperties += [pscustomobject]@{
                Name = "Credential$cimType"; CimType = $cimType
                Qualifiers = @{ Read = @{ Value = $true }; EmbeddedInstance = @{ Value = 'MSFT_Credential' } }
            }
        }
        $merged = @(Merge-MofPropertyMetadata -Properties $properties -CimProperties $cimProperties)
        $mofSchema = ConvertTo-ResourceSchema -Type 'Test/Script' -ResourceInfo @{
            ImplementationDetail = 'ScriptBased'; OutputSchemaComplete = $true; Properties = $merged
        }
        $mofSchema.properties.result.readOnly | Should -BeTrue
        $mofSchema.'x-dsc-outputSchema'.writeOnly | Should -BeFalse
        foreach ($cimType in 'String', 'Instance', 'StringArray', 'InstanceArray') {
            $propertyName = "credential$cimType"
            $mofSchema.properties[$propertyName].writeOnly | Should -BeTrue
            $mofSchema.properties[$propertyName].readOnly | Should -BeTrue
            $credential = @{ UserName = 'user'; Password = @{} }
            $credentialState = @{ name = 'test' }
            $credentialState[$propertyName] = if ($cimType.EndsWith('Array')) { ,@($credential) } else { $credential }
            Test-Json -Json ($credentialState | ConvertTo-Json -Depth 10) -Schema ($mofSchema.'x-dsc-outputSchema' | ConvertTo-Json -Depth 100) -ErrorAction Stop |
                Should -BeTrue
        }
        $mofSchema.'x-dsc-getRequired' | Should -Be @('name')
        $observed = ConvertTo-ResourceState -State @{
            Name = 'test'; Result = 'observed'; PSComputerName = 'localhost'
            ModuleName = 'Test'; ModuleVersion = '1.0'
        } -Properties $merged -ExcludeLcmProperties $true
        $observed.Keys | Should -HaveCount 2
        $observed.result | Should -BeExactly 'observed'
        Test-Json -Json ($observed | ConvertTo-Json) -Schema ($mofSchema.'x-dsc-outputSchema' | ConvertTo-Json -Depth 100) -ErrorAction Stop |
            Should -BeTrue
        $classState = ConvertTo-ResourceState -State @{ ModuleName = 'legitimate' } -Properties @()
        $classState.moduleName | Should -BeExactly 'legitimate'
    }

    It 'Redacts incomplete MOF metadata for <Scenario>' -ForEach @(
        @{ Scenario = 'valid output'; InvalidOutput = $false; InvalidInput = $false }
        @{ Scenario = 'invalid output'; InvalidOutput = $true; InvalidInput = $false }
        @{ Scenario = 'invalid input'; InvalidOutput = $false; InvalidInput = $true }
    ) {
        $mofSchema = ConvertTo-ResourceSchema -Type 'Test/IncompleteMof' -ResourceInfo @{
            ImplementationDetail = 'ScriptBased'; OutputSchemaComplete = $false
            Properties = @(
                @{ Name = 'Name'; PropertyType = 'string'; IsKey = $true; IsMandatory = $true; Values = @() }
                @{ Name = 'Count'; PropertyType = 'int'; Values = @() }
            )
        }
        $fixturePath = Join-Path $TestDrive 'incomplete-mof-adapter'
        New-Item -ItemType Directory -Path $fixturePath -Force | Out-Null
        @{
            type = 'Test/IncompleteMof'; kind = 'resource'; version = '1.0.0'
            requireAdapter = 'Test/IncompleteMofAdapter'; capabilities = @('get'); schema = $mofSchema
        } | ConvertTo-Json -Depth 20 -Compress | Set-Content (Join-Path $fixturePath 'target.json')
        @'
param($Operation, [switch]$InvalidOutput)
if ($Operation -eq 'list') { Get-Content -Raw (Join-Path $PSScriptRoot 'target.json'); return }
@{
    name = 'test'
    count = if ($InvalidOutput) { 'invalid' } else { 1 }
    unlistedSecret = 'incomplete-mof-output-canary'
} | ConvertTo-Json -Compress
'@ | Set-Content (Join-Path $fixturePath 'fixture.ps1')
        $commandArgs = @('-NoLogo', '-NoProfile', '-File', (Join-Path $fixturePath 'fixture.ps1'))
        $getArgs = @($commandArgs)
        if ($InvalidOutput) { $getArgs += '-InvalidOutput' }
        @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json'
            type = 'Test/IncompleteMofAdapter'; kind = 'adapter'; version = '1.0.0'
            get = @{ executable = 'pwsh'; args = $getArgs }
            schema = @{ embedded = @{ type = 'object' } }
            adapter = @{ inputKind = 'single'; list = @{ executable = 'pwsh'; args = $commandArgs + @('-Operation', 'list') } }
        } | ConvertTo-Json -Depth 20 | Set-Content (Join-Path $fixturePath 'fallback.dsc.resource.json')
        $previousRestrictedPath = $env:DSC_RESTRICTED_PATH
        try {
            $env:DSC_RESTRICTED_PATH = $fixturePath + [IO.Path]::PathSeparator + $PSHOME
            $inputJson = if ($InvalidInput) { '{"name":"test","unlistedInput":"incomplete-mof-input-canary"}' } else { '{"name":"test"}' }
            $output = dsc -l trace resource get -r Test/IncompleteMof -i $inputJson 2> (Join-Path $TestDrive 'incomplete-mof.log')
            $diagnostic = Get-Content -Raw (Join-Path $TestDrive 'incomplete-mof.log')
            if ($InvalidOutput -or $InvalidInput) {
                $LASTEXITCODE | Should -Not -Be 0
                $diagnostic | Should -Match 'redacted'
            } else {
                $LASTEXITCODE | Should -Be 0 -Because $diagnostic
                ($output | ConvertFrom-Json).actualState.unlistedSecret | Should -BeExactly 'incomplete-mof-output-canary'
            }
            $diagnostic | Should -Not -Match 'incomplete-mof-output-canary'
            $diagnostic | Should -Not -Match 'incomplete-mof-input-canary'
        } finally {
            $env:DSC_RESTRICTED_PATH = $previousRestrictedPath
        }
    }

    It 'Validates nullable-element arrays for <PropertyType>' -ForEach @(
        @{ PropertyType = 'Nullable[int][]' }
        @{ PropertyType = 'System.Nullable[int][]' }
        @{ PropertyType = '[Nullable[int][]]' }
    ) {
        $arraySchema = ConvertTo-PropertySchema -PropertyType $PropertyType
        $arraySchemaJson = $arraySchema | ConvertTo-Json -Depth 20
        Test-Json -Json '[1,null,2]' -Schema $arraySchemaJson -ErrorAction Stop | Should -BeTrue
        foreach ($invalid in '1', '{}', 'null', '["1"]') {
            Test-Json -Json $invalid -Schema $arraySchemaJson -ErrorAction Ignore | Should -BeFalse
        }
        $constrainedSchema = ConvertTo-PropertySchema -PropertyType $PropertyType -Values @('1', '2') | ConvertTo-Json -Depth 20
        Test-Json -Json '[1,2]' -Schema $constrainedSchema -ErrorAction Stop | Should -BeTrue
        foreach ($invalid in '[1,null,2]', '[3]') {
            Test-Json -Json $invalid -Schema $constrainedSchema -ErrorAction Ignore | Should -BeFalse
        }
        Test-PropertyAllowsNull -Property @{ PropertyType = $PropertyType; IsMandatory = $true } | Should -BeFalse
    }

    It 'Restores only missing/null LCM keys from the request for <Case>' -ForEach @(
        @{ Case = 'missing keys'; State = @{ Result = 'observed' }; Expected = 'requested' }
        @{ Case = 'null keys'; State = [pscustomobject]@{ GetScript = $null; Result = 'observed' }; Expected = 'requested' }
        @{ Case = 'returned keys'; State = @{ GetScript = 'returned'; Result = 'observed' }; Expected = 'returned' }
    ) {
        $properties = @(
            [pscustomobject]@{ Name = 'GetScript'; PropertyType = 'string'; IsKey = $true; IsMandatory = $true }
            [pscustomobject]@{ Name = 'Result'; PropertyType = 'string' }
        )
        $request = [pscustomobject]@{ getScript = 'requested' }
        $observed = ConvertTo-ResourceState -State $State -Properties $properties -ExcludeLcmProperties $true -KeyValues $request
        $observed.getScript | Should -BeExactly $Expected
        $observed.result | Should -BeExactly 'observed'
        if ($Case -eq 'missing keys') {
            $exported = ConvertTo-ResourceState -State $State -Properties $properties -ExcludeLcmProperties $true
            $exported.Keys | Should -Not -Contain 'getScript'
            $classState = ConvertTo-ResourceState -State $State -Properties $properties -KeyValues $request
            $classState.Keys | Should -Not -Contain 'getScript'
        }
    }

    It 'Restores original request keys after invocation prunes properties during <Operation>' -ForEach @(
        @{ Operation = 'Get' }
        @{ Operation = 'Set' }
    ) {
        $prunedPath = Join-Path $TestDrive 'pruned-key-adapter'
        New-Item -ItemType Directory -Path $prunedPath -Force | Out-Null
        $prunedScript = Join-Path $prunedPath 'powershell.resource.ps1'
        Copy-Item $scriptPath $prunedScript
        "@{ RootModule = 'psDscAdapter.psm1'; ModuleVersion = '1.0.0' }" |
            Set-Content (Join-Path $prunedPath 'psDscAdapter.psd1')
        @'
function Invoke-DscCacheRefresh {
    param($Module)
    [pscustomobject]@{
        Type = 'Test/PrunedKeys'
        DscResourceInfo = [pscustomobject]@{
            ImplementationDetail = 'ScriptBased'
            Properties = @(
                [pscustomobject]@{ Name = 'GetScript'; PropertyType = 'string'; IsMandatory = $true; IsKey = $true; Values = @() }
                [pscustomobject]@{ Name = 'Result'; PropertyType = 'string'; Values = @() }
            )
        }
    }
}
function Get-DscResourceObject {
    param($JsonInput, $Type)
    [pscustomobject]@{ Type = $Type; Properties = ($JsonInput | ConvertFrom-Json) }
}
function Invoke-DscOperation {
    param($Operation, $DesiredState, $DscResourceCache)
    if ($Operation -eq 'Get') {
        $DesiredState.Properties.PSObject.Properties.Remove('getScript')
    }
    [pscustomobject]@{ Properties = @{ Result = 'observed' } }
}
'@ | Set-Content (Join-Path $prunedPath 'psDscAdapter.psm1')
        $output = & pwsh -NoLogo -NoProfile -File $prunedScript -Operation $Operation -ResourceType Test/PrunedKeys -jsonInput '{"getScript":"requested-key"}' 2> (Join-Path $TestDrive 'pruned-key-error.log')
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw (Join-Path $TestDrive 'pruned-key-error.log'))
        $state = $output | ConvertFrom-Json
        $state.getScript | Should -BeExactly 'requested-key'
        $state.result | Should -BeExactly 'observed'
    }

    It 'Filters only LCM metadata for <Representation> implementation metadata' -ForEach @(
        @{ Representation = 'named script'; ScriptImplementation = 'ScriptBased'; ClassImplementation = 'ClassBased' }
        @{ Representation = 'JSON-cached script'; ScriptImplementation = 0; ClassImplementation = 1 }
        @{ Representation = 'named binary'; ScriptImplementation = 'Binary'; ClassImplementation = 'ClassBased' }
        @{ Representation = 'JSON-cached binary'; ScriptImplementation = 2; ClassImplementation = 1 }
    ) {
        $metadata = @{
            ImplementationDetail = $ScriptImplementation
            Properties = @(
                [pscustomobject]@{ Name = 'Name'; PropertyType = '[string]'; IsMandatory = $true }
                [pscustomobject]@{ Name = 'DependsOn'; PropertyType = '[string[]]' }
                [pscustomobject]@{ Name = 'PsDscRunAsCredential'; PropertyType = '[PSCredential]' }
                [pscustomobject]@{ Name = 'State'; PropertyType = '[string]'; Values = @('Running', 'Stopped') }
            )
        }
        $mofSchema = ConvertTo-ResourceSchema -ResourceInfo $metadata -Type 'Test/Script'
        $mofSchema.properties.Keys | Should -Not -Contain 'dependsOn'
        $mofSchema.properties.Keys | Should -Not -Contain 'psDscRunAsCredential'
        Test-Json -Json '{"name":"test","state":"running"}' -Schema ($mofSchema | ConvertTo-Json -Depth 100) -ErrorAction Stop | Should -BeTrue
        $mofState = ConvertTo-ResourceState -State @{ Name = 'test'; DependsOn = 'LCM'; PsDscRunAsCredential = 'LCM' } -Properties $metadata.Properties -ExcludeLcmProperties (Test-LcmResource -ResourceInfo $metadata)
        $mofState.Keys | Should -Not -Contain 'dependsOn'
        $mofState.Keys | Should -Not -Contain 'psDscRunAsCredential'
        $metadata.ImplementationDetail = $ClassImplementation
        $classSchema = ConvertTo-ResourceSchema -ResourceInfo $metadata -Type 'Test/Class'
        $classSchema.properties.Keys | Should -Contain 'dependsOn'
        $classSchema.properties.Keys | Should -Contain 'psDscRunAsCredential'
        $classState = ConvertTo-ResourceState -State @{ Name = 'test'; DependsOn = @('value') } -Properties $metadata.Properties -ExcludeLcmProperties (Test-LcmResource -ResourceInfo $metadata)
        $classState.Keys | Should -Contain 'dependsOn'
    }

    It 'Isolates a schema-generation failure and warns with the resource type' {
        Mock ConvertTo-PropertySchema {
            param($PropertyType)
            if ($PropertyType -eq 'BrokenType') { throw 'Invalid metadata' }
            return @{ type = 'string' }
        }
        $warnings = @()
        $broken = ConvertTo-ResourceSchema -ResourceInfo @{ Properties = @(@{ Name = 'Name'; PropertyType = 'BrokenType' }) } -Type 'Test/Broken' -WarningVariable warnings 3>$null
        $healthy = ConvertTo-ResourceSchema -ResourceInfo @{ Properties = @(@{ Name = 'Name'; PropertyType = 'string'; IsMandatory = $true }) } -Type 'Test/Healthy'
        $warnings | Should -HaveCount 1
        $warnings[0].Message | Should -Match 'Test/Broken.*Invalid metadata'
        Test-Json -Json '{"unknown":"allowed"}' -Schema ($broken | ConvertTo-Json) -ErrorAction Stop | Should -BeTrue
        Test-Json -Json '{"_metadata":{}}' -Schema ($broken | ConvertTo-Json -Depth 10) -ErrorAction Ignore | Should -BeFalse
        $healthy.required | Should -Be @('name')
        $healthy.properties.name.type | Should -BeExactly 'string'
        $fixturePath = Join-Path $TestDrive 'fallback-adapter'
        New-Item -ItemType Directory -Path $fixturePath | Out-Null
        @{
            type = 'Test/FallbackTarget'; kind = 'resource'; version = '1.0.0'
            requireAdapter = 'Test/FallbackAdapter'; capabilities = @('get'); schema = $broken
        } | ConvertTo-Json -Depth 20 -Compress | Set-Content (Join-Path $fixturePath 'target.json')
        @'
param($Operation)
if ($Operation -eq 'list') { Get-Content -Raw (Join-Path $PSScriptRoot 'target.json') }
else { '{"credential":"fallback-diagnostic-canary"}' }
'@ | Set-Content (Join-Path $fixturePath 'fixture.ps1')
        $command = @{ executable = 'pwsh'; args = @('-NoLogo', '-NoProfile', '-File', (Join-Path $fixturePath 'fixture.ps1')) }
        @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json'
            type = 'Test/FallbackAdapter'; kind = 'adapter'; version = '1.0.0'
            get = $command
            adapter = @{ inputKind = 'single'; list = @{
                executable = 'pwsh'; args = @($command.args) + @('-Operation', 'list')
            } }
        } | ConvertTo-Json -Depth 20 | Set-Content (Join-Path $fixturePath 'fallback.dsc.resource.json')
        $previousRestrictedPath = $env:DSC_RESTRICTED_PATH
        try {
            $env:DSC_RESTRICTED_PATH = $fixturePath + [IO.Path]::PathSeparator + $PSHOME
            $null = dsc -l trace resource get -r Test/FallbackTarget -i '{"_metadata":{},"credential":"fallback-diagnostic-canary"}' 2> (Join-Path $TestDrive 'fallback-trace.log')
            $LASTEXITCODE | Should -Not -Be 0
            Get-Content -Raw (Join-Path $TestDrive 'fallback-trace.log') | Should -Match 'redacted'
            Get-Content -Raw (Join-Path $TestDrive 'fallback-trace.log') | Should -Not -Match 'fallback-diagnostic-canary'
        } finally {
            $env:DSC_RESTRICTED_PATH = $previousRestrictedPath
        }
    }

    It 'Discovers inherited keys and attribute metadata through the Windows AST reader' {
        $windowsAst = [System.Management.Automation.Language.Parser]::ParseFile((Join-Path $adapterPath 'psDscAdapter/win_psDscAdapter.psm1'), [ref]$null, [ref]$null)
        $propertyClass = $windowsAst.Find({ param($node) $node -is [System.Management.Automation.Language.TypeDefinitionAst] -and $node.Name -eq 'DscResourcePropertyInfo' }, $true)
        $reader = $windowsAst.Find({ param($node) $node -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -eq 'GetClassBasedProperties' }, $true)
        $validationReader = $windowsAst.Find({ param($node) $node -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -eq 'Get-PropertyValidation' }, $true)
        $readProperties = [scriptblock]::Create('param($Path)' + "`n" + $propertyClass.Extent.Text + "`n" + $validationReader.Extent.Text + "`n" + $reader.Extent.Text + "`n" + 'GetClassBasedProperties -filePath $Path -className TestSchemaResource')
        $windowsProperties = & $readProperties (Join-Path $modulePath 'TestSchemaResource.psd1')
        ($windowsProperties | Where-Object Name -EQ Name).IsMandatory | Should -BeTrue
        ($windowsProperties | Where-Object Name -EQ Name).IsKey | Should -BeTrue
        ($windowsProperties | Where-Object Name -EQ Observed).IsReadOnly | Should -BeTrue
        ($windowsProperties | Where-Object Name -EQ ExactChoice).IgnoreCase | Should -BeFalse
        ($windowsProperties | Where-Object Name -EQ Details).IsClass | Should -BeTrue
        ($windowsProperties | Where-Object Name -EQ Access).Values | Should -BeNullOrEmpty
        $windowsSchema = ConvertTo-ResourceSchema -ResourceInfo @{ Properties = $windowsProperties } -Type 'TestSchemaResource/TestSchemaResource'
        @($windowsSchema.required | Where-Object { $_ -eq 'name' }) | Should -HaveCount 1
        @($windowsSchema.'x-dsc-getRequired') | Should -Be @('name')
        Test-Json -Json '{"name":"example"}' -Schema ($windowsSchema.'x-dsc-outputSchema' | ConvertTo-Json -Depth 100) -ErrorAction Stop |
            Should -BeTrue
    }

    It 'Warns about unevaluable attribute arguments without losing other property metadata in <AdapterModule>' -ForEach @(
        @{ AdapterModule = 'psDscAdapter.psm1'; ReaderName = 'Add-AstMember' }
        @{ AdapterModule = 'win_psDscAdapter.psm1'; ReaderName = 'GetClassBasedProperties' }
    ) {
        $dynamicPath = Join-Path $TestDrive 'Dynamic.psm1'
        @'
class ValuesGenerator : System.Management.Automation.IValidateSetValuesGenerator {
    [string[]] GetValidValues() { return @('One', 'Two') }
}

class Dynamic {
    [DscProperty(Key)] [string] $Name
    [DscProperty()] [ValidateSet([ValuesGenerator])] [string] $Choice
    [DscProperty(Key = $env:DSC_DYNAMIC_FLAG, Mandatory = $env:DSC_DYNAMIC_FLAG, NotConfigurable = $env:DSC_DYNAMIC_FLAG)]
    [string] $UnresolvedFlags
    [DscProperty()] [int] $Count
}
'@ | Set-Content $dynamicPath
        $moduleAst = [System.Management.Automation.Language.Parser]::ParseFile((Join-Path $adapterPath "psDscAdapter/$AdapterModule"), [ref]$null, [ref]$null)
        $propertyClass = $moduleAst.Find({ param($node) $node -is [System.Management.Automation.Language.TypeDefinitionAst] -and $node.Name -eq 'DscResourcePropertyInfo' }, $true)
        $reader = $moduleAst.Find({ param($node) $node -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -eq $ReaderName }, $true)
        $validationReader = $moduleAst.Find({ param($node) $node -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -eq 'Get-PropertyValidation' }, $true)
        $readMetadata = [scriptblock]::Create('param($ReaderName, $Path)' + "`n" + $propertyClass.Extent.Text + "`n" + $validationReader.Extent.Text + "`n" + $reader.Extent.Text + @'

if ($ReaderName -eq 'Add-AstMember') {
    $typeAst = [System.Management.Automation.Language.Parser]::ParseFile($Path, [ref]$null, [ref]$null).
        Find({ param($node) $node -is [System.Management.Automation.Language.TypeDefinitionAst] -and $node.Name -eq 'Dynamic' }, $true)
    $properties = [System.Collections.Generic.List[DscResourcePropertyInfo]]::new()
    Add-AstMember -TypeDefinitionsByName @{ Dynamic = $typeAst } -TypeAst $typeAst -Properties $properties
    return $properties
}
GetClassBasedProperties -filePath ($Path -replace '\.psm1$', '.psd1') -className Dynamic
'@)
        Mock Import-Module { [pscustomobject]@{ Path = $dynamicPath } }
        $output = @(& $readMetadata $ReaderName $dynamicPath 3>&1)
        $warnings = @($output | Where-Object { $_ -is [System.Management.Automation.WarningRecord] -and $_.Message -like 'Cannot resolve *' })
        $properties = @($output | Where-Object { $_ -isnot [System.Management.Automation.WarningRecord] })
        $warnings | Should -HaveCount 4
        $warnings[0].Message | Should -Match 'Cannot resolve ValidateSet.*Dynamic.Choice'
        foreach ($flag in 'Key', 'Mandatory', 'NotConfigurable') {
            ($warnings.Message -join "`n") | Should -Match "Cannot resolve DscProperty flag '$flag'.*Dynamic.UnresolvedFlags"
        }
        $properties.Name | Should -Be @('Name', 'Choice', 'UnresolvedFlags', 'Count')
        $unresolved = $properties | Where-Object Name -EQ UnresolvedFlags
        $unresolved.IsKey | Should -BeFalse
        $unresolved.IsMandatory | Should -BeFalse
        $unresolved.IsReadOnly | Should -BeFalse
        ($properties | Where-Object Name -EQ Choice).Values | Should -BeNullOrEmpty
        $dynamicSchema = ConvertTo-ResourceSchema -ResourceInfo @{ Properties = $properties } -Type 'Test/Dynamic'
        Test-Json -Json '{"name":"test","choice":"resolved by PowerShell","count":1}' -Schema ($dynamicSchema | ConvertTo-Json -Depth 100) -ErrorAction Stop | Should -BeTrue
    }

    It 'Uses derived property metadata for schema and normalization in <AdapterModule>' -ForEach @(
        @{ AdapterModule = 'psDscAdapter.psm1'; ReaderName = 'Add-AstMember' }
        @{ AdapterModule = 'win_psDscAdapter.psm1'; ReaderName = 'GetClassBasedProperties' }
    ) {
        $overridePath = Join-Path $TestDrive 'Override.psm1'
        @'
class OverrideBase {
    [DscProperty(Key)] [string] $Name
    [DscProperty(Mandatory)] [string] $SourceLocation
    [DscProperty(NotConfigurable)] [string] $Value
}
class Override : OverrideBase {
    [DscProperty()] [string] $name
    [DscProperty()] [string] $Sourcelocation
    [DscProperty()] [string[]] $Value
}
'@ | Set-Content $overridePath
        $moduleAst = [System.Management.Automation.Language.Parser]::ParseFile((Join-Path $adapterPath "psDscAdapter/$AdapterModule"), [ref]$null, [ref]$null)
        $propertyClass = $moduleAst.Find({ param($node) $node -is [System.Management.Automation.Language.TypeDefinitionAst] -and $node.Name -eq 'DscResourcePropertyInfo' }, $true)
        $reader = $moduleAst.Find({ param($node) $node -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -eq $ReaderName }, $true)
        $validationReader = $moduleAst.Find({ param($node) $node -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -eq 'Get-PropertyValidation' }, $true)
        $readMetadata = [scriptblock]::Create('param($ReaderName, $Path)' + "`n" + $propertyClass.Extent.Text + "`n" + $validationReader.Extent.Text + "`n" + $reader.Extent.Text + @'

if ($ReaderName -eq 'Add-AstMember') {
    $ast = [System.Management.Automation.Language.Parser]::ParseFile($Path, [ref]$null, [ref]$null)
    $types = @{}
    foreach ($definition in $ast.FindAll({ param($node) $node -is [System.Management.Automation.Language.TypeDefinitionAst] }, $true)) {
        $types[$definition.Name] = $definition
    }
    $properties = [System.Collections.Generic.List[DscResourcePropertyInfo]]::new()
    Add-AstMember -TypeDefinitionsByName $types -TypeAst $types.Override -Properties $properties
    return $properties
}
GetClassBasedProperties -filePath ($Path -replace '\.psm1$', '.psd1') -className Override
'@)
        Mock Import-Module { [pscustomobject]@{ Path = $overridePath } }
        $properties = @(& $readMetadata $ReaderName $overridePath)
        $properties | Should -HaveCount 3
        $properties.Name | Should -BeExactly @('name', 'Sourcelocation', 'Value')
        $overrideSchema = ConvertTo-ResourceSchema -ResourceInfo @{ Properties = $properties } -Type 'Test/Override'
        $overrideSchema.required | Should -BeNullOrEmpty
        $overrideSchema.'x-dsc-getRequired' | Should -BeNullOrEmpty
        $overrideSchema.properties.value.readOnly | Should -Not -BeTrue
        $overrideSchema.properties.value.type | Should -BeExactly 'array'
        Test-Json -Json '{}' -Schema ($overrideSchema | ConvertTo-Json -Depth 100) -ErrorAction Stop | Should -BeTrue
        $normalized = ConvertTo-ResourceState -State @{ NAME = $null; SOURCELOCATION = 'value'; VALUE = @('one') } -Properties $properties
        $normalized.Keys | Should -Not -Contain 'name'
        $normalized.Keys -ccontains 'sourcelocation' | Should -BeTrue
        $normalized.value | Should -Be @('one')
    }

    It 'Preserves arrays and metadata spelling in <Shape> output' -ForEach @(
        @{ Shape = 'dictionary' }
        @{ Shape = 'object' }
    ) {
        $state = @{ Names = @('one'); Choices = @(); sourcelocation = 'test' }
        if ($Shape -eq 'object') { $state = [pscustomobject]$state }
        $normalized = ConvertTo-ResourceState -State $state -Properties @([pscustomobject]@{ Name = 'SourceLocation' })
        $json = $normalized | ConvertTo-Json -Depth 10 -Compress
        $json | Should -Match '"names":\["one"\]'
        $json | Should -Match '"choices":\[\]'
        $normalized.Keys -ccontains 'sourceLocation' | Should -BeTrue
    }

    It 'Maps boolean validation sets for <Case>' -ForEach @(
        @{ Case = 'scalar'; Type = 'bool'; Values = @('True', 'False'); IgnoreCase = $true; AllowNull = $false; Valid = 'true'; Invalid = '"True"' }
        @{ Case = 'array'; Type = 'bool[]'; Values = @('true'); IgnoreCase = $true; AllowNull = $false; Valid = '[true]'; Invalid = '[false]' }
        @{ Case = 'explicit null converted to false'; Type = 'bool'; Values = @('False'); IgnoreCase = $true; AllowNull = $true; Valid = 'null'; Invalid = 'true' }
        @{ Case = 'case-sensitive values'; Type = 'bool'; Values = @('True', 'false'); IgnoreCase = $false; AllowNull = $false; Valid = 'true'; Invalid = 'false' }
        @{ Case = 'null excluded by the set'; Type = 'bool'; Values = @('True'); IgnoreCase = $true; AllowNull = $true; Valid = 'true'; Invalid = 'null' }
    ) {
        $booleanSchema = ConvertTo-PropertySchema -PropertyType $Type -Values $Values -IgnoreCase $IgnoreCase -AllowNull $AllowNull |
            ConvertTo-Json -Depth 100
        Test-Json -Json $Valid -Schema $booleanSchema -ErrorAction Stop | Should -BeTrue
        Test-Json -Json $Invalid -Schema $booleanSchema -ErrorAction Ignore | Should -BeFalse
    }

    It 'Rejects every boolean when a case-sensitive validation set has no assignable value' {
        $booleanSchema = ConvertTo-PropertySchema -PropertyType bool -Values @('true') -IgnoreCase $false -AllowNull $true |
            ConvertTo-Json -Depth 100
        foreach ($json in 'true', 'false', 'null') {
            Test-Json -Json $json -Schema $booleanSchema -ErrorAction Ignore | Should -BeFalse
        }
    }

    It 'Accepts explicit nullability for <Case>' -ForEach @(
        @{ Case = 'a required nullable enum without ValidateSet'; Json = '{"name":"test","requiredCount":1,"requiredEnsure":null}' }
        @{ Case = 'non-null optional nullable values'; Json = '{"name":"test","requiredCount":2,"requiredEnsure":"Absent","enabled":true,"selection":1,"ensure":"present","choices":["one","Two"]}' }
    ) {
        Test-Json -Json $Json -Schema $nullableSchema -ErrorAction Stop | Should -BeTrue
    }

    It 'Rejects nullable metadata misuse for <Reason>' -ForEach @(
        @{ Reason = 'a missing required nullable property'; Json = '{"name":"test","requiredEnsure":null}' }
        @{ Reason = 'a null required nullable value with ValidateSet'; Json = '{"name":"test","requiredCount":null,"requiredEnsure":null}' }
        @{ Reason = 'an AllowNull scalar excluded by ValidateSet'; Json = '{"name":"test","requiredCount":1,"requiredEnsure":"present","choice":null}' }
        @{ Reason = 'an AllowNull array with ValidateSet'; Json = '{"name":"test","requiredCount":1,"requiredEnsure":"Present","choices":null}' }
        @{ Reason = 'a null optional nullable boolean'; Json = '{"name":"test","requiredCount":1,"requiredEnsure":null,"enabled":null}' }
        @{ Reason = 'a null optional nullable integer'; Json = '{"name":"test","requiredCount":1,"requiredEnsure":null,"selection":null}' }
        @{ Reason = 'a null optional nullable enum'; Json = '{"name":"test","requiredCount":1,"requiredEnsure":null,"ensure":null}' }
        @{ Reason = 'a null item in an AllowNull array'; Json = '{"name":"test","requiredCount":1,"requiredEnsure":null,"choices":["One",null]}' }
        @{ Reason = 'an invalid required nullable numeric validation set'; Json = '{"name":"test","requiredCount":3,"requiredEnsure":null}' }
        @{ Reason = 'an invalid required nullable enum'; Json = '{"name":"test","requiredCount":1,"requiredEnsure":"Other"}' }
        @{ Reason = 'an invalid optional nullable numeric validation set'; Json = '{"name":"test","requiredCount":1,"requiredEnsure":null,"selection":3}' }
    ) {
        Test-Json -Json $Json -Schema $nullableSchema -ErrorAction Ignore | Should -BeFalse
    }

    It 'Preserves nested array and enumeration schemas during listing' {
        $json = '{"name":"test","requiredValue":"value","ensures":["Present","absent"],"inheritedEnsure":"present"}'
        Test-Json -Json $json -Schema $schema -ErrorAction Stop | Should -BeTrue
    }

    It 'Accepts the serialized representation of a SecureString in resource output' {
        $json = '{"name":"test","requiredValue":"value","secret":{"Length":6}}'
        Test-Json -Json $json -Schema ($resource.schema.'x-dsc-outputSchema' | ConvertTo-Json -Depth 100) -ErrorAction Stop |
            Should -BeTrue
        Test-Json -Json $json -Schema $schema -ErrorAction Ignore | Should -BeFalse
    }

    It 'Rejects <Reason>' -ForEach @(
        @{ Reason = 'a missing key'; Json = '{"requiredValue":"value"}' }
        @{ Reason = 'a missing mandatory property'; Json = '{"name":"test"}' }
        @{ Reason = 'a non-string key'; Json = '{"name":42,"requiredValue":"value"}' }
        @{ Reason = 'a non-boolean value'; Json = '{"name":"test","requiredValue":"value","enabled":"yes"}' }
        @{ Reason = 'a fractional integer'; Json = '{"name":"test","requiredValue":"value","count":1.5}' }
        @{ Reason = 'a non-numeric value'; Json = '{"name":"test","requiredValue":"value","ratio":"bad"}' }
        @{ Reason = 'an invalid array item'; Json = '{"name":"test","requiredValue":"value","names":[1]}' }
        @{ Reason = 'an invalid enumeration'; Json = '{"name":"test","requiredValue":"value","ensure":"Other"}' }
        @{ Reason = 'an invalid string validation set'; Json = '{"name":"test","requiredValue":"value","choice":"Other"}' }
        @{ Reason = 'an invalid numeric validation set'; Json = '{"name":"test","requiredValue":"value","selection":3}' }
        @{ Reason = 'an invalid array validation-set item'; Json = '{"name":"test","requiredValue":"value","choices":["Other"]}' }
        @{ Reason = 'an invalid enum-array item'; Json = '{"name":"test","requiredValue":"value","ensures":["Other"]}' }
        @{ Reason = 'a null value for a non-nullable enum'; Json = '{"name":"test","requiredValue":"value","ensure":null}' }
        @{ Reason = 'a null numeric validation set'; Json = '{"name":"test","requiredValue":"value","selection":null}' }
        @{ Reason = 'a null string'; Json = '{"name":"test","requiredValue":"value","inherited":null}' }
        @{ Reason = 'a null string validation set'; Json = '{"name":"test","requiredValue":"value","choice":null}' }
        @{ Reason = 'a null array'; Json = '{"name":"test","requiredValue":"value","names":null}' }
        @{ Reason = 'a null array item'; Json = '{"name":"test","requiredValue":"value","choices":["One",null]}' }
        @{ Reason = 'a null object'; Json = '{"name":"test","requiredValue":"value","options":null}' }
        @{ Reason = 'a null SecureString'; Json = '{"name":"test","requiredValue":"value","secret":null}' }
        @{ Reason = 'a non-object credential'; Json = '{"name":"test","requiredValue":"value","credential":"secret"}' }
        @{ Reason = 'noncanonical required property casing'; Json = '{"name":"test","RequiredValue":"value"}' }
        @{ Reason = 'noncanonical optional property casing'; Json = '{"name":"test","requiredValue":"value","Count":2}' }
        @{ Reason = 'an unknown property'; Json = '{"name":"test","requiredValue":"value","unknown":"value"}' }
    ) {
        Test-Json -Json $Json -Schema $schema -ErrorAction Ignore | Should -BeFalse
    }

    It 'Maps validation attributes and integer type bounds to schema keywords' {
        $properties = $validationResource.schema.properties
        $properties.level.minimum | Should -Be 1
        $properties.level.maximum | Should -Be 10
        $properties.retries.minimum | Should -Be 0
        $properties.retries.maximum | Should -Be ([int]::MaxValue)
        # PowerShell rounds a double to the type of integer bounds before it compares them.
        $properties.weight.minimum | Should -Be 0.5
        $properties.weight.maximum | Should -Be 10.5
        $properties.ratio.minimum | Should -Be 0.25
        $properties.ratio.maximum | Should -Be 0.75
        $properties.scale.minimum | Should -Be 1
        $properties.scale.PSObject.Properties.Name | Should -Not -Contain 'maximum' -Because '[double]::MaxValue excludes nothing'
        $properties.ports.items.minimum | Should -Be 1
        $properties.ports.items.maximum | Should -Be 100
        $properties.octet.minimum | Should -Be 0
        $properties.octet.maximum | Should -Be 255
        $validationSchema | Should -Match '"maximum":18446744073709551615[,}]'
        $properties.drive.minLength | Should -Be 1
        $properties.drive.maxLength | Should -Be 1
        $properties.code.maxLength | Should -Be 4
        $properties.code.anyOf[0].minLength | Should -Be 2
        $properties.tags.minItems | Should -Be 1
        $properties.tags.maxItems | Should -Be 2
        $properties.tags.items.minLength | Should -Be 1
        $properties.tags.items.maxLength | Should -Be 8
        $properties.hostName.pattern | Should -BeExactly '(?i:^[a-z\u0130][a-z0-9\-\u0130]{1,14}(?=\n?$))'
        $properties.phone.pattern | Should -BeExactly '^\p{Nd}{3}-\p{Nd}{4}(?=\n?$)'
        $properties.pair.pattern | Should -BeExactly '(?i:^[^\n]{2}(?=\n?$))|[^\x00-\uFFFF]'
        $properties.sentence.PSObject.Properties.Name | Should -Not -Contain 'pattern'
        # Returned state keeps the type only.
        $output = $validationResource.schema.'x-dsc-outputSchema'.properties
        $output.level.PSObject.Properties.Name | Should -Be @('type')
        $output.code.PSObject.Properties.Name | Should -Be @('type')
    }

    It 'Accepts values that PowerShell accepts for <Property>' -ForEach @(
        @{ Property = 'level'; Values = @('1', '10') }
        @{ Property = 'retries'; Values = @('0', '2147483647') }
        @{ Property = 'weight'; Values = @('0.6', '10.4', '5') }
        @{ Property = 'ratio'; Values = @('0.25', '0.75') }
        @{ Property = 'ports'; Values = @('[]', '[1,100]') }
        @{ Property = 'spare'; Values = @('null', '0', '10') }
        @{ Property = 'minimum'; Values = @('1') }
        @{ Property = 'scale'; Values = @('1', '1E+10') }
        @{ Property = 'label'; Values = @('"a"') }
        @{ Property = 'aliases'; Values = @('null', '[]', '["a"]') }
        @{ Property = 'octet'; Values = @('0', '255') }
        @{ Property = 'capacity'; Values = @('0', '18446744073709551615') }
        @{ Property = 'drive'; Values = @('"C"') }
        @{ Property = 'code'; Values = @('"ab"', '"abcd"') }
        @{ Property = 'tags'; Values = @('["a"]', '["a","abcdefgh"]') }
        @{ Property = 'hostName'; Values = @('"web-01"', '"WEB-01"', '"web-01\n"') }
        @{ Property = 'phone'; Values = @('"555-1234"', '"\u0665\u0665\u0665-1234"') }
        @{ Property = 'pair'; Values = @('"ab"', '"a\r"') }
        @{ Property = 'sentence'; Values = @('"a word"', '"anything"') }
    ) {
        foreach ($value in $Values) {
            Test-Json -Json "{`"name`":`"test`",`"$Property`":$value}" -Schema $validationSchema -ErrorAction Stop | Should -BeTrue -Because $value
        }
    }

    It 'Rejects values that PowerShell rejects for <Property>' -ForEach @(
        @{ Property = 'level'; Values = @('0', '11') }
        @{ Property = 'retries'; Values = @('-1', '2147483648') }
        @{ Property = 'weight'; Values = @('0.4', '10.6') }
        @{ Property = 'ratio'; Values = @('0.2', '0.76') }
        @{ Property = 'ports'; Values = @('[0]', '[1,101]', 'null') }
        @{ Property = 'spare'; Values = @('-1', '11') }
        @{ Property = 'minimum'; Values = @('null', '0') }
        @{ Property = 'scale'; Values = @('null', '0') }
        @{ Property = 'label'; Values = @('null', '""') }
        @{ Property = 'octet'; Values = @('-1', '256') }
        @{ Property = 'capacity'; Values = @('-1') }
        @{ Property = 'drive'; Values = @('""', '"CD"') }
        @{ Property = 'code'; Values = @('"a"', '"abcde"') }
        @{ Property = 'tags'; Values = @('[]', '["a","b","c"]', '[""]', '["abcdefghi"]') }
        @{ Property = 'hostName'; Values = @('"1web"', '"w"', '"web_01"') }
        @{ Property = 'phone'; Values = @('"5551234"', '"555-12345"') }
        @{ Property = 'pair'; Values = @('"a"', '"abc"', '"a\n"') }
    ) {
        foreach ($value in $Values) {
            Test-Json -Json "{`"name`":`"test`",`"$Property`":$value}" -Schema $validationSchema -ErrorAction Ignore | Should -BeFalse -Because $value
        }
    }

    It 'Maps a <Kind> range to <Expected>' -ForEach @(
        @{ Kind = 'Positive'; Type = 'int'; Expected = '{"minimum":1,"maximum":2147483647}' }
        @{ Kind = 'NonNegative'; Type = 'long'; Expected = '{"minimum":0,"maximum":9223372036854775807}' }
        @{ Kind = 'Negative'; Type = 'sbyte'; Expected = '{"minimum":-128,"maximum":-1}' }
        @{ Kind = 'NonPositive'; Type = 'short'; Expected = '{"minimum":-32768,"maximum":0}' }
        @{ Kind = 'Positive'; Type = 'double'; Expected = '{"exclusiveMinimum":0}' }
        @{ Kind = 'NonPositive'; Type = 'double'; Expected = '{"maximum":0}' }
    ) {
        $validation = @(@{ Kind = 'Range'; Arguments = @($Kind); ArgumentTypes = @('String') })
        $rangeSchema = ConvertTo-PropertySchema -PropertyType $Type -Validation $validation
        $expectedSchema = $Expected | ConvertFrom-Json
        foreach ($keyword in $expectedSchema.PSObject.Properties) {
            $rangeSchema[$keyword.Name] | Should -Be $keyword.Value
        }
        @($rangeSchema.Keys | Where-Object { $_ -ne 'type' }) | Should -HaveCount @($expectedSchema.PSObject.Properties).Count
    }

    It 'Leaves <Case> to PowerShell' -ForEach @(
        @{ Case = 'a range on a single'; Type = 'single'; Validation = @{ Kind = 'Range'; Arguments = @('1', '10'); ArgumentTypes = @('Int32', 'Int32') } }
        @{ Case = 'a range on a decimal'; Type = 'decimal'; Validation = @{ Kind = 'Range'; Arguments = @('1', '10'); ArgumentTypes = @('Int32', 'Int32') } }
        @{ Case = 'a decimal range on a double'; Type = 'double'; Validation = @{ Kind = 'Range'; Arguments = @('0.1', '0.9'); ArgumentTypes = @('Decimal', 'Decimal') } }
        @{ Case = 'a single range on a double'; Type = 'double'; Validation = @{ Kind = 'Range'; Arguments = @('-3.40282347E+38', '3.40282347E+38'); ArgumentTypes = @('Single', 'Single') } }
        @{ Case = 'a range on a string'; Type = 'string'; Validation = @{ Kind = 'Range'; Arguments = @('1', '10'); ArgumentTypes = @('Int32', 'Int32') } }
        @{ Case = 'a string range'; Type = 'int'; Validation = @{ Kind = 'Range'; Arguments = @('a', 'z'); ArgumentTypes = @('String', 'String') }; Keywords = @('maximum', 'minimum', 'type') }
        @{ Case = 'a length on an integer'; Type = 'int'; Validation = @{ Kind = 'Length'; Arguments = @('1', '2'); ArgumentTypes = @('Int32', 'Int32') }; Keywords = @('maximum', 'minimum', 'type') }
        @{ Case = 'a pattern on an integer'; Type = 'int'; Validation = @{ Kind = 'Pattern'; Arguments = @('^\d+$'); ArgumentTypes = @('String') }; Keywords = @('maximum', 'minimum', 'type') }
        @{ Case = 'a count on a scalar'; Type = 'string'; Validation = @{ Kind = 'Count'; Arguments = @('1', '2'); ArgumentTypes = @('Int32', 'Int32') } }
    ) {
        $unmapped = ConvertTo-PropertySchema -PropertyType $Type -Validation @($Validation)
        $expectedKeywords = if ($Keywords) { $Keywords } else { @('type') }
        @($unmapped.Keys | Sort-Object) | Should -Be $expectedKeywords
    }

    It 'Keeps integer bounds exact when the range uses <Case>' -ForEach @(
        @{ Case = 'fractional bounds'; Type = 'int'; Arguments = @('1.5', '2.5'); Types = @('Double', 'Double'); Minimum = 2; Maximum = 2 }
        @{ Case = 'bounds wider than the type'; Type = 'byte'; Arguments = @('-5', '1000'); Types = @('Int32', 'Int32'); Minimum = 0; Maximum = 255 }
        @{ Case = 'mixed integer types'; Type = 'long'; Arguments = @('1', '4294967296'); Types = @('Int32', 'Int64'); Minimum = 1; Maximum = 4294967296 }
        @{ Case = 'a double beyond 2^53'; Type = 'long'; Arguments = @('0', '1E+17'); Types = @('Double', 'Double'); Minimum = 0; Maximum = [long]::MaxValue }
        @{ Case = 'a double of exactly 2^53'; Type = 'long'; Arguments = @('0', '9007199254740992'); Types = @('Double', 'Double'); Minimum = 0; Maximum = [long]::MaxValue }
        @{ Case = 'a double of exactly -2^53'; Type = 'long'; Arguments = @('-9007199254740992', '0'); Types = @('Double', 'Double'); Minimum = [long]::MinValue; Maximum = 0 }
        @{ Case = 'a double just below 2^53'; Type = 'long'; Arguments = @('0', '9007199254740990'); Types = @('Double', 'Double'); Minimum = 0; Maximum = 9007199254740990 }
        @{ Case = 'an integer of exactly 2^53'; Type = 'long'; Arguments = @('0', '9007199254740992'); Types = @('Int64', 'Int64'); Minimum = 0; Maximum = 9007199254740992 }
        @{ Case = 'an empty range'; Type = 'byte'; Arguments = @('300', '400'); Types = @('Int32', 'Int32'); Minimum = 255; Maximum = 255 }
    ) {
        $validation = @(@{ Kind = 'Range'; Arguments = $Arguments; ArgumentTypes = $Types })
        $rangeSchema = ConvertTo-PropertySchema -PropertyType $Type -Validation $validation
        $rangeSchema.minimum | Should -Be $Minimum
        $rangeSchema.maximum | Should -Be $Maximum
    }

    It 'Allows null with validation attributes only when PowerShell does for <Case>' -ForEach @(
        @{ Case = 'a range that holds zero'; Type = 'int'; Validation = @{ Kind = 'Range'; Arguments = @('0', '5'); ArgumentTypes = @('Int32', 'Int32') }; AllowsNull = $true }
        @{ Case = 'a range without zero'; Type = 'int'; Validation = @{ Kind = 'Range'; Arguments = @('1', '5'); ArgumentTypes = @('Int32', 'Int32') }; AllowsNull = $false }
        @{ Case = 'a minimum above zero and a maximum beyond decimal'; Type = 'double'; Validation = @{ Kind = 'Range'; Arguments = @('1', '1.7976931348623157E+308'); ArgumentTypes = @('Double', 'Double') }; AllowsNull = $false }
        @{ Case = 'a maximum below zero and a minimum beyond decimal'; Type = 'double'; Validation = @{ Kind = 'Range'; Arguments = @('-1.7976931348623157E+308', '-1'); ArgumentTypes = @('Double', 'Double') }; AllowsNull = $false }
        @{ Case = 'bounds beyond decimal that hold zero'; Type = 'double'; Validation = @{ Kind = 'Range'; Arguments = @('-1.7976931348623157E+308', '1.7976931348623157E+308'); ArgumentTypes = @('Double', 'Double') }; AllowsNull = $true }
        @{ Case = 'a positive range'; Type = 'int'; Validation = @{ Kind = 'Range'; Arguments = @('Positive'); ArgumentTypes = @('String') }; AllowsNull = $false }
        @{ Case = 'a nonnegative range'; Type = 'int'; Validation = @{ Kind = 'Range'; Arguments = @('NonNegative'); ArgumentTypes = @('String') }; AllowsNull = $true }
        @{ Case = 'a nullable integer'; Type = 'Nullable[int]'; Validation = @{ Kind = 'Range'; Arguments = @('0', '5'); ArgumentTypes = @('Int32', 'Int32') }; AllowsNull = $false }
        @{ Case = 'a length that allows an empty string'; Type = 'string'; Validation = @{ Kind = 'Length'; Arguments = @('0', '5'); ArgumentTypes = @('Int32', 'Int32') }; AllowsNull = $true }
        @{ Case = 'a length that requires a character'; Type = 'string'; Validation = @{ Kind = 'Length'; Arguments = @('1', '5'); ArgumentTypes = @('Int32', 'Int32') }; AllowsNull = $false }
        @{ Case = 'a pattern that matches an empty string'; Type = 'string'; Validation = @{ Kind = 'Pattern'; Arguments = @('^a*$'); ArgumentTypes = @('String') }; AllowsNull = $true }
        @{ Case = 'a pattern that requires a character'; Type = 'string'; Validation = @{ Kind = 'Pattern'; Arguments = @('^a+$'); ArgumentTypes = @('String') }; AllowsNull = $false }
        @{ Case = 'an array with a count'; Type = 'string[]'; Validation = @{ Kind = 'Count'; Arguments = @('0', '5'); ArgumentTypes = @('Int32', 'Int32') }; AllowsNull = $true }
        @{ Case = 'an array with a count that requires an item'; Type = 'string[]'; Validation = @{ Kind = 'Count'; Arguments = @('1', '5'); ArgumentTypes = @('Int32', 'Int32') }; AllowsNull = $false }
        @{ Case = 'an array with a count and an element length'; Type = 'string[]'; Validation = @(@{ Kind = 'Count'; Arguments = @('0', '5'); ArgumentTypes = @('Int32', 'Int32') }, @{ Kind = 'Length'; Arguments = @('0', '5'); ArgumentTypes = @('Int32', 'Int32') }); AllowsNull = $false }
        @{ Case = 'an array with an element range'; Type = 'int[]'; Validation = @{ Kind = 'Range'; Arguments = @('0', '5'); ArgumentTypes = @('Int32', 'Int32') }; AllowsNull = $false }
    ) {
        $nullSchema = ConvertTo-PropertySchema -PropertyType $Type -AllowNull $true -Validation @($Validation) | ConvertTo-Json -Depth 100
        Test-Json -Json 'null' -Schema $nullSchema -ErrorAction Ignore | Should -Be $AllowsNull
    }

    It 'Translates the pattern <Pattern> with options <Options>' -ForEach @(
        @{ Pattern = '^abc$'; Options = 'None'; Expected = '^abc(?=\n?$)' }
        @{ Pattern = '^abc$'; Options = ''; Expected = '(?i:^abc(?=\n?$))' }
        @{ Pattern = '^abc$'; Options = 'IgnoreCase, CultureInvariant'; Expected = '(?i:^abc(?=\n?$))' }
        @{ Pattern = '^i\d$'; Options = ''; Expected = '(?i:^[i\u0130]\p{Nd}(?=\n?$))' }
        @{ Pattern = '^[a-z]+$'; Options = ''; Expected = '(?i:^[a-z\u0130]+(?=\n?$))' }
        @{ Pattern = '^[^i]$'; Options = 'None'; Expected = '(?:^[^i](?=\n?$))|[^\x00-\uFFFF]' }
        @{ Pattern = '^[^\s/]+$'; Options = ''; Expected = '(?i:^[^\x09-\x0D\x85\p{Z}/]+(?=\n?$))|[^\x00-\uFFFF]' }
        @{ Pattern = '^\P{Nd}+$'; Options = ''; Expected = '(?i:^\P{Nd}+(?=\n?$))|[^\x00-\uFFFF]' }
        @{ Pattern = '^\w+@\w+\.\w+$'; Options = 'None'; Expected = '^[\p{L}\p{Mn}\p{Nd}\p{Pc}]+@[\p{L}\p{Mn}\p{Nd}\p{Pc}]+\.[\p{L}\p{Mn}\p{Nd}\p{Pc}]+(?=\n?$)' }
        @{ Pattern = '^\s*\S+$'; Options = 'None'; Expected = '(?:^[\x09-\x0D\x85\p{Z}]*[^\x09-\x0D\x85\p{Z}]+(?=\n?$))|[^\x00-\uFFFF]' }
        @{ Pattern = '^[\w.-]+$'; Options = 'None'; Expected = '^[\p{L}\p{Mn}\p{Nd}\p{Pc}.\-]+(?=\n?$)' }
        @{ Pattern = '^\p{Lu}\P{Lu}$'; Options = 'None'; Expected = '(?:^\p{Lu}\P{Lu}(?=\n?$))|[^\x00-\uFFFF]' }
        @{ Pattern = '^\p{Lu}+$'; Options = ''; Expected = '(?i:^[\p{Lu}\p{Ll}\p{Lt}]+(?=\n?$))' }
        @{ Pattern = '^(?<major>\d+)\.(?<minor>\d+)$'; Options = 'None'; Expected = '^(?:\p{Nd}+)\.(?:\p{Nd}+)(?=\n?$)' }
        @{ Pattern = '^(?=.*[A-Z])(?=.*\d).{8,}$'; Options = 'None'; Expected = '(?:^(?=[^\n]*[A-Z])(?=[^\n]*\p{Nd})[^\n]{8,}(?=\n?$))|[^\x00-\uFFFF]' }
        @{ Pattern = '\Aa\tb\e\cA\x41\u00E9\z'; Options = 'None'; Expected = '^a\x09b\x1B\x01A\xE9$' }
        @{ Pattern = '^a\Z'; Options = 'None'; Expected = '^a(?=\n?$)' }
        @{ Pattern = '^a$\n'; Options = 'None'; Expected = '^a(?=\n?$)\x0A' }
        @{ Pattern = '^a\Z\n'; Options = 'None'; Expected = '^a(?=\n?$)\x0A' }
        @{ Pattern = '^(a|b$)c?$'; Options = 'None'; Expected = '^(a|b(?=\n?$))c?(?=\n?$)' }
        @{ Pattern = '^[\s\S]*x$'; Options = 'None'; Expected = '(?:^[\s\S]*x(?=\n?$))|[^\x00-\uFFFF]' }
        @{ Pattern = '^a{,3}{b}]$'; Options = 'None'; Expected = '^a\{,3\}\{b\}\](?=\n?$)' }
        @{ Pattern = '^[a&&b~~c[\]^-]+$'; Options = 'None'; Expected = '^[a\x26\x26b\x7E\x7Ec\[\]\^\-]+(?=\n?$)' }
        @{ Pattern = '^a{2,3}?b*?c+?d??$'; Options = 'None'; Expected = '^a{2,3}?b*?c+?d??(?=\n?$)' }
        @{ Pattern = '^\u03C5$'; Options = ''; Expected = '(?i:^[\u03C5\u03D2](?=\n?$))' }
    ) {
        $translated = ConvertTo-SchemaPattern -Pattern $Pattern -Options $Options
        $translated | Should -BeExactly $Expected
    }

    It 'Leaves the pattern <Pattern> to PowerShell because of <Reason>' -ForEach @(
        @{ Pattern = '^(a)\1$'; Options = ''; Reason = 'a backreference' }
        @{ Pattern = '^\k<name>(?<name>a)$'; Options = ''; Reason = 'a named backreference' }
        @{ Pattern = '\bword\b'; Options = ''; Reason = 'a word boundary' }
        @{ Pattern = '(?<=a)b'; Options = ''; Reason = 'a lookbehind' }
        @{ Pattern = '^(?!\d)'; Options = 'None'; Reason = 'a negative lookahead' }
        @{ Pattern = '^(?!i).+$'; Options = 'IgnoreCase, CultureInvariant'; Reason = 'a negative lookahead with a case-insensitive literal' }
        @{ Pattern = '^(?=.*[A-Z])(?!.*\s).{8,}$'; Options = 'None'; Reason = 'a negative lookahead after a lookahead' }
        @{ Pattern = '^(?i)abc$'; Options = 'None'; Reason = 'an inline option' }
        @{ Pattern = '^(?>a+)b$'; Options = ''; Reason = 'an atomic group' }
        @{ Pattern = '^(?#comment)a$'; Options = ''; Reason = 'a comment group' }
        @{ Pattern = '^[a-z-[aeiou]]+$'; Options = ''; Reason = 'class subtraction' }
        @{ Pattern = '^[]a]+$'; Options = ''; Reason = 'a class that starts with a bracket' }
        @{ Pattern = '^[^\W\d]+$'; Options = ''; Reason = 'a negated set in a class' }
        @{ Pattern = '^[^s]$'; Options = ''; Reason = 'a case-insensitive negated letter' }
        @{ Pattern = '^[^0-z]$'; Options = ''; Reason = 'a case-insensitive negated range with letters' }
        @{ Pattern = '^[^\u00E9]$'; Options = ''; Reason = 'a case-insensitive negated character outside ASCII' }
        @{ Pattern = '^[^\p{L}]$'; Options = ''; Reason = 'a case-insensitive negated class with a letter category' }
        @{ Pattern = '^\P{Mn}+$'; Options = ''; Reason = 'a case-insensitive negated mark category' }
        @{ Pattern = '^\P{Lu}+$'; Options = ''; Reason = 'a case-insensitive negated letter category' }
        @{ Pattern = '^\p{IsGreek}+$'; Options = ''; Reason = 'a Unicode block' }
        @{ Pattern = '^\p{Cs}$'; Options = ''; Reason = 'the surrogate category' }
        @{ Pattern = '^\101$'; Options = ''; Reason = 'an octal escape' }
        @{ Pattern = '^\uD83D\uDE00$'; Options = ''; Reason = 'a surrogate escape' }
        @{ Pattern = "^$([char]::ConvertFromUtf32(0x1F600))`$"; Options = ''; Reason = 'a character outside the Basic Multilingual Plane' }
        @{ Pattern = '^a$'; Options = 'Multiline'; Reason = 'the Multiline option' }
        @{ Pattern = '^a.b$'; Options = 'Singleline'; Reason = 'the Singleline option' }
        @{ Pattern = '^a b$'; Options = 'IgnorePatternWhitespace'; Reason = 'the IgnorePatternWhitespace option' }
        @{ Pattern = '^\d+$'; Options = 'ECMAScript'; Reason = 'the ECMAScript option' }
        @{ Pattern = '^\w{0,254}$'; Options = ''; Reason = 'a repetition too large for the validator' }
        @{ Pattern = '^(?:[a-z]{100}){200}$'; Options = ''; Reason = 'a nested repetition too large for the validator' }
        @{ Pattern = '^a{100000}$'; Options = ''; Reason = 'a repetition count with too many digits' }
        @{ Pattern = '^(a$'; Options = ''; Reason = 'an invalid pattern' }
        @{ Pattern = '^a$'; Options = 'NoSuchOption'; Reason = 'invalid options' }
    ) {
        ConvertTo-SchemaPattern -Pattern $Pattern -Options $Options | Should -BeNullOrEmpty
    }

    It 'Accepts U+<CodePoint> for the case-insensitive negated pattern <Pattern>' -ForEach @(
        @{ Pattern = '^[^s]$'; CodePoint = '017F' }
        @{ Pattern = '^\P{Mn}+$'; CodePoint = '03B9' }
        @{ Pattern = '^\P{L}$'; CodePoint = '0345' }
        @{ Pattern = '^[^\p{L}]$'; CodePoint = '0345' }
    ) {
        $character = [string][char][Convert]::ToInt32($CodePoint, 16)
        [regex]::IsMatch($character, $Pattern, 'IgnoreCase') | Should -BeTrue -Because 'PowerShell accepts the character'
        $validation = @(@{ Kind = 'Pattern'; Arguments = @($Pattern); ArgumentTypes = @('String') })
        $patternSchema = ConvertTo-PropertySchema -PropertyType 'string' -Validation $validation
        $patternSchema.Keys | Should -Be @('type')
        Test-Json -Json "`"\u$CodePoint`"" -Schema ($patternSchema | ConvertTo-Json) -ErrorAction Stop | Should -BeTrue
    }

    It 'Leaves a case-insensitive pattern to PowerShell in a culture that pairs I with a dotless i' {
        $previousCulture = [cultureinfo]::CurrentCulture
        try {
            [cultureinfo]::CurrentCulture = [cultureinfo]::GetCultureInfo('tr-TR')
            ConvertTo-SchemaPattern -Pattern '^abc$' -Options '' | Should -BeNullOrEmpty
            ConvertTo-SchemaPattern -Pattern '^abc$' -Options 'None' | Should -BeExactly '^abc(?=\n?$)'
            ConvertTo-SchemaPattern -Pattern '^abc$' -Options 'IgnoreCase, CultureInvariant' | Should -BeExactly '(?i:^abc(?=\n?$))'
        } finally {
            [cultureinfo]::CurrentCulture = $previousCulture
        }
    }

    It 'Omits only unset numbers that fail their range from exported state' {
        $range = @(@{ Kind = 'Range'; Arguments = @('1', '10'); ArgumentTypes = @('Int32', 'Int32') })
        $properties = @(
            [pscustomobject]@{ Name = 'Level'; PropertyType = 'int'; Validation = $range }
            [pscustomobject]@{ Name = 'Weight'; PropertyType = '[double]'; Validation = $range }
            [pscustomobject]@{ Name = 'Required'; PropertyType = 'int'; IsMandatory = $true; Validation = $range }
            [pscustomobject]@{ Name = 'Spare'; PropertyType = 'int'; Validation = @(@{ Kind = 'Range'; Arguments = @('0', '10'); ArgumentTypes = @('Int32', 'Int32') }) }
            [pscustomobject]@{ Name = 'Plain'; PropertyType = 'int' }
        )
        $state = @{ Level = 0; Weight = [double]0; Required = 0; Spare = 0; Plain = 0 }
        $exported = ConvertTo-ResourceState -State $state -Properties $properties -ForExport
        @($exported.Keys | Sort-Object) | Should -Be @('plain', 'required', 'spare')
        # Observed state from get and test keeps the value that the resource reports.
        (ConvertTo-ResourceState -State $state -Properties $properties).Keys | Should -HaveCount 5
        (ConvertTo-ResourceState -State @{ Level = 5; Weight = 2.5 } -Properties $properties -ForExport).Keys | Should -HaveCount 2
    }

    It 'Omits only unset nulls that the desired-state schema rejects from exported state' {
        $count = @{ Kind = 'Count'; Arguments = @('0', '5'); ArgumentTypes = @('Int32', 'Int32') }
        $length = @{ Kind = 'Length'; Arguments = @('1', '8'); ArgumentTypes = @('Int32', 'Int32') }
        $range = @{ Kind = 'Range'; Arguments = @('1', '1.7976931348623157E+308'); ArgumentTypes = @('Double', 'Double') }
        $properties = @(
            [pscustomobject]@{ Name = 'Label'; PropertyType = 'string'; AllowNull = $true; Validation = @($length) }
            [pscustomobject]@{ Name = 'Tags'; PropertyType = '[string[]]'; AllowNull = $true; Validation = @($count, $length) }
            [pscustomobject]@{ Name = 'Limit'; PropertyType = 'Nullable[double]'; AllowNull = $true; Validation = @($range) }
            [pscustomobject]@{ Name = 'Choice'; PropertyType = 'string'; AllowNull = $true; Values = @('One', 'Two'); HasValidateSet = $true }
            [pscustomobject]@{ Name = 'Aliases'; PropertyType = 'string[]'; AllowNull = $true; Validation = @($count) }
            [pscustomobject]@{ Name = 'Plain'; PropertyType = 'string'; AllowNull = $true }
            [pscustomobject]@{ Name = 'Scale'; PropertyType = 'double'; Validation = @($range) }
        )
        $state = @{ Label = $null; Tags = $null; Limit = $null; Choice = $null; Aliases = $null; Plain = $null; Scale = [double]0 }
        $exported = ConvertTo-ResourceState -State $state -Properties $properties -ForExport
        @($exported.Keys | Sort-Object) | Should -Be @('aliases', 'plain')
        # Observed state from get and test keeps every value that the resource reports.
        (ConvertTo-ResourceState -State $state -Properties $properties).Keys | Should -HaveCount 7
        $schema = (ConvertTo-ResourceSchema -ResourceInfo @{ Properties = $properties } -Type 'Test/Nulls') | ConvertTo-Json -Depth 100
        Test-Json -Json ($exported | ConvertTo-Json) -Schema $schema -ErrorAction Stop | Should -BeTrue
    }

    It 'Reads validation attributes through the <AdapterModule> AST reader' -ForEach @(
        @{ AdapterModule = 'psDscAdapter.psm1'; ReaderName = 'Add-AstMember' }
        @{ AdapterModule = 'win_psDscAdapter.psm1'; ReaderName = 'GetClassBasedProperties' }
    ) {
        $validatedPath = Join-Path $TestDrive 'Validated.psm1'
        @'
class Validated {
    [DscProperty(Key)] [string] $Name
    [DscProperty()] [ValidateRange(-5, 5)] [int] $Short
    [DscProperty()] [System.Management.Automation.ValidateRange(0, [int]::MaxValue)] [int] $Qualified
    [DscProperty()] [System.Management.Automation.ValidateRangeAttribute(0.5, 1.5)] [double] $Suffixed
    [DscProperty()] [ValidateRange([single]::MinValue, [single]::MaxValue)] [double] $SingleBounds
    [DscProperty()] [ValidateRange([System.Management.Automation.ValidateRangeKind]::Positive)] [int] $Kind
    [DscProperty()] [ValidateLength(1, 8)] [ValidateCount(1, 2)] [string[]] $Tags
    [DscProperty()] [ValidatePattern('^a$', Options = [System.Text.RegularExpressions.RegexOptions]::None)] [string] $Exact
    [DscProperty()] [ValidatePattern('^a$', Options = 'IgnoreCase, CultureInvariant')] [string] $Invariant
    [DscProperty()] [ValidateLength(1, $env:DSC_DYNAMIC_LENGTH)] [string] $Dynamic
    [DscProperty()] [ValidateRange(0, [int]::Parse('5'))] [int] $Invoked
}
'@ | Set-Content $validatedPath
        $moduleAst = [System.Management.Automation.Language.Parser]::ParseFile((Join-Path $adapterPath "psDscAdapter/$AdapterModule"), [ref]$null, [ref]$null)
        $propertyClass = $moduleAst.Find({ param($node) $node -is [System.Management.Automation.Language.TypeDefinitionAst] -and $node.Name -eq 'DscResourcePropertyInfo' }, $true)
        $reader = $moduleAst.Find({ param($node) $node -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -eq $ReaderName }, $true)
        $validationReader = $moduleAst.Find({ param($node) $node -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -eq 'Get-PropertyValidation' }, $true)
        $readMetadata = [scriptblock]::Create('param($ReaderName, $Path)' + "`n" + $propertyClass.Extent.Text + "`n" + $validationReader.Extent.Text + "`n" + $reader.Extent.Text + @'

if ($ReaderName -eq 'Add-AstMember') {
    $typeAst = [System.Management.Automation.Language.Parser]::ParseFile($Path, [ref]$null, [ref]$null).
        Find({ param($node) $node -is [System.Management.Automation.Language.TypeDefinitionAst] -and $node.Name -eq 'Validated' }, $true)
    $properties = [System.Collections.Generic.List[DscResourcePropertyInfo]]::new()
    Add-AstMember -TypeDefinitionsByName @{ Validated = $typeAst } -TypeAst $typeAst -Properties $properties
    return $properties
}
GetClassBasedProperties -filePath ($Path -replace '\.psm1$', '.psd1') -className Validated
'@)
        Mock Import-Module { [pscustomobject]@{ Path = $validatedPath } }
        $output = @(& $readMetadata $ReaderName $validatedPath 3>&1)
        $warnings = @($output | Where-Object { $_ -is [System.Management.Automation.WarningRecord] -and $_.Message -like 'Cannot resolve *' })
        $properties = @($output | Where-Object { $_ -isnot [System.Management.Automation.WarningRecord] })
        $warnings | Should -HaveCount 2
        $warnings[0].Message | Should -Match 'Cannot resolve ValidateLength.*Validated.Dynamic'
        $warnings[1].Message | Should -Match 'Cannot resolve ValidateRange.*Validated.Invoked'
        foreach ($name in 'Dynamic', 'Invoked') {
            ($properties | Where-Object Name -EQ $name).Validation | Should -BeNullOrEmpty
        }

        # The metadata must survive the JSON cache of the adapter.
        $cached = $properties | ConvertTo-Json -Depth 10 | ConvertFrom-Json
        $validatedSchema = ConvertTo-ResourceSchema -ResourceInfo @{ Properties = $cached } -Type 'Test/Validated'
        $validatedSchema.properties.short.minimum | Should -Be -5
        $validatedSchema.properties.short.maximum | Should -Be 5
        $validatedSchema.properties.qualified.minimum | Should -Be 0
        $validatedSchema.properties.qualified.maximum | Should -Be ([int]::MaxValue)
        $validatedSchema.properties.suffixed.minimum | Should -Be 0.5
        $validatedSchema.properties.suffixed.maximum | Should -Be 1.5
        ($properties | Where-Object Name -EQ 'Suffixed').Validation.ArgumentTypes | Should -Be @('Double', 'Double')
        ($properties | Where-Object Name -EQ 'SingleBounds').Validation.ArgumentTypes | Should -Be @('Single', 'Single')
        $validatedSchema.properties.singleBounds.Keys | Should -Be @('type')
        $validatedSchema.properties.kind.minimum | Should -Be 1
        $validatedSchema.properties.tags.minItems | Should -Be 1
        $validatedSchema.properties.tags.maxItems | Should -Be 2
        $validatedSchema.properties.tags.items.maxLength | Should -Be 8
        $validatedSchema.properties.exact.pattern | Should -BeExactly '^a(?=\n?$)'
        $validatedSchema.properties.invariant.pattern | Should -BeExactly '(?i:^a(?=\n?$))'
        $validatedSchema.properties.dynamic.Keys | Should -Be @('type')
    }

    It 'Returns the same schema when listing cached resources' {
        $cachedResources = & $scriptPath -Operation List -ResourceType Single | ConvertFrom-Json
        $cachedValidation = $cachedResources | Where-Object -Property type -EQ 'TestSchemaResource/TestValidationResource'
        $cachedValidation.schema.properties.level.maximum | Should -Be 10
        $cachedValidation.schema.properties.tags.maxItems | Should -Be 2
        $cachedValidation.schema.properties.code.anyOf[0].minLength | Should -Be 2
        $cachedValidation.schema.properties.hostName.pattern | Should -BeExactly $validationResource.schema.properties.hostName.pattern
        $cached = $cachedResources | Where-Object -Property type -EQ 'TestSchemaResource/TestSchemaResource'
        Test-Json -Json '{"name":"test","requiredValue":"value","count":"bad"}' -Schema ($cached.schema | ConvertTo-Json -Depth 100) -ErrorAction Ignore |
            Should -BeFalse
        $cachedNullable = $cachedResources | Where-Object -Property type -EQ 'TestSchemaResource/TestNullableResource'
        $cachedNullableSchema = $cachedNullable.schema | ConvertTo-Json -Depth 100
        Test-Json -Json '{"name":"test","requiredCount":1,"requiredEnsure":null,"choice":"One","choices":["Two"]}' -Schema $cachedNullableSchema -ErrorAction Stop |
            Should -BeTrue
        Test-Json -Json '{"name":"test","requiredCount":null,"requiredEnsure":null,"choice":null,"choices":null}' -Schema $cachedNullableSchema -ErrorAction Ignore |
            Should -BeFalse
        Test-Json -Json '{"name":"test","requiredCount":1,"requiredEnsure":null,"enabled":null}' -Schema $cachedNullableSchema -ErrorAction Ignore |
            Should -BeFalse
        $cached.schema.properties.Ensure.anyOf[0].enum | Should -Be @('Present', 'Absent')
    }

    It 'Embeds schemas for both deprecated and single-resource adapters' {
        $legacy = & $scriptPath -Operation List | ConvertFrom-Json |
            Where-Object -Property type -EQ 'TestSchemaResource/TestSchemaResource'
        $legacy.requireAdapter | Should -BeExactly 'Microsoft.DSC/PowerShell'
        Test-Json -Json '{"name":"test","requiredValue":"value","count":"bad"}' -Schema ($legacy.schema | ConvertTo-Json -Depth 100) -ErrorAction Ignore |
            Should -BeFalse
    }

    It 'Produces usable platform-compatible schemas from live and cached metadata' {
        try {
            $windowsModuleRoot = Join-Path $TestDrive 'WindowsModules'
            $windowsModulePath = Join-Path $windowsModuleRoot 'TestSchemaResource'
            New-Item -Path $windowsModuleRoot -ItemType Directory | Out-Null
            Copy-Item -Path $modulePath -Destination $windowsModulePath -Recurse
            # The MOF compiler rejects shadowed keys, hyphenated names and nullable module enums.
            $windowsModuleFile = Join-Path $windowsModulePath 'TestSchemaResource.psm1'
            $windowsModule = (Get-Content -Raw $windowsModuleFile).Replace('${Resource-Name}', '$ResourceName').
                Replace('[Nullable[SchemaEnsure]]', '[SchemaEnsure]')
            $windowsModule -replace '(?s)(class TestSchemaResource : SchemaBase \{)\s*\[DscProperty\(Key\)\]\s*\[string\] \$Name = ''default-key''', '$1' |
                Set-Content -Path $windowsModuleFile
            if ($IsWindows) {
                $mofModulePath = Join-Path $windowsModuleRoot 'TestMofResource'
                $mofResourcePath = Join-Path $mofModulePath 'DSCResources' 'Schema_ObservedResource'
                New-Item -Path $mofResourcePath -ItemType Directory -Force | Out-Null
                @'
@{
    RootModule = 'TestMofResource.psm1'
    ModuleVersion = '1.0.0'
    DscResourcesToExport = @('ObservedResource')
}
'@ | Set-Content -Path (Join-Path $mofModulePath 'TestMofResource.psd1')
                '' | Set-Content -Path (Join-Path $mofModulePath 'TestMofResource.psm1')
                @'
function Get-TargetResource { param([string]$Name, [PSCredential]$Credential) return @{ Name = $Name; Result = 'observed' } }
function Set-TargetResource { param([string]$Name, [PSCredential]$Credential) }
function Test-TargetResource { param([string]$Name, [PSCredential]$Credential) return $true }
'@ | Set-Content -Path (Join-Path $mofResourcePath 'Schema_ObservedResource.psm1')
                @'
[ClassVersion("1.0.0.0"), FriendlyName("ObservedResource")]
class Schema_ObservedResource : OMI_BaseResource
{
    [Key] string Name;
    [Required, EmbeddedInstance("MSFT_Credential")] string Credential;
    [Read] string Result;
};
'@ | Set-Content -Path (Join-Path $mofResourcePath 'Schema_ObservedResource.schema.mof')
            }
            $env:PSModulePath = $windowsModuleRoot + [IO.Path]::PathSeparator + $PSScriptRoot
            $executable = if ($IsWindows) { 'powershell' } else { 'pwsh' }
            $expectedAdapter = if ($IsWindows) { 'Microsoft.Adapter/WindowsPowerShell' } else { 'Microsoft.Adapter/PowerShell' }
            foreach ($iteration in 1..2) {
                $windowsResources = & $executable -NoProfile -ExecutionPolicy Bypass -File $scriptPath -Operation List -ResourceType Single 2> (Join-Path $TestDrive 'windows-schema-error.log')
                $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw (Join-Path $TestDrive 'windows-schema-error.log'))
                $windowsResource = $windowsResources | ConvertFrom-Json |
                    Where-Object -Property type -EQ 'TestSchemaResource/TestSchemaResource'
                $windowsResource.requireAdapter | Should -BeExactly $expectedAdapter
                $windowsResource.schema.properties.Count.type | Should -BeExactly 'integer'
                $windowsResource.schema.properties.Names.items.type | Should -Contain 'string'
                $windowsResource.schema.required | Should -Contain 'name'
                $windowsResource.schema.properties.observed.readOnly | Should -BeTrue
                $windowsSchema = $windowsResource.schema | ConvertTo-Json -Depth 100
                Test-Json -Json '{"name":"test","requiredValue":"value","ensure":"present"}' -Schema $windowsSchema -ErrorAction Stop |
                    Should -BeTrue
                $windowsValidationText = $windowsResources |
                    Where-Object { ($_ | ConvertFrom-Json).type -eq 'TestSchemaResource/TestValidationResource' }
                $windowsValidationText | Should -HaveCount 1
                # Checked as text, because parsing the JSON could hide a rounded number.
                $windowsValidationText | Should -Match '"maximum":18446744073709551615[,}]'
                $windowsProperties = ($windowsValidationText | ConvertFrom-Json).schema.properties
                $windowsProperties.level.minimum | Should -Be 1
                $windowsProperties.level.maximum | Should -Be 10
                $windowsProperties.octet.minimum | Should -Be 0
                $windowsProperties.octet.maximum | Should -Be 255
                $windowsProperties.capacity.minimum | Should -Be 0
                $windowsProperties.ratio.minimum | Should -Be 0.25
                $windowsProperties.ratio.maximum | Should -Be 0.75
                $windowsProperties.tags.minItems | Should -Be 1
                $windowsProperties.tags.maxItems | Should -Be 2
                $windowsProperties.tags.items.maxLength | Should -Be 8
                foreach ($name in 'hostName', 'phone', 'pair') {
                    $windowsProperties.$name.pattern | Should -Not -BeNullOrEmpty
                    $windowsProperties.$name.pattern | Should -BeExactly $validationResource.schema.properties.$name.pattern
                }
                $windowsNullable = $windowsResources | ConvertFrom-Json |
                    Where-Object -Property type -EQ 'TestSchemaResource/TestNullableResource'
                $windowsNullableSchema = $windowsNullable.schema | ConvertTo-Json -Depth 100
                $windowsNullable.schema.properties.requiredEnsure.anyOf[0].enum | Should -Be @('Present', 'Absent')
                Test-Json -Json '{"name":"test","requiredCount":1,"requiredEnsure":"Present","choice":"One","choices":["Two"]}' -Schema $windowsNullableSchema -ErrorAction Stop |
                    Should -BeTrue
                Test-Json -Json '{"name":"test","requiredCount":null,"requiredEnsure":"Present","choice":null,"choices":null}' -Schema $windowsNullableSchema -ErrorAction Ignore |
                    Should -BeFalse
                Test-Json -Json '{"name":"test","requiredCount":1,"requiredEnsure":"Present","enabled":null}' -Schema $windowsNullableSchema -ErrorAction Ignore |
                    Should -BeFalse
                Test-Json -Json '{"name":"test","requiredCount":1,"requiredEnsure":null}' -Schema $windowsNullableSchema -ErrorAction Ignore |
                    Should -BeFalse
                Test-Json -Json '{"name":"test","requiredValue":"value","count":"bad"}' -Schema $windowsSchema -ErrorAction Ignore |
                    Should -BeFalse
                if ($IsWindows) {
                    $scriptResource = $windowsResources | ConvertFrom-Json |
                        Where-Object -Property type -EQ 'TestMofResource/ObservedResource'
                    $scriptResource | Should -Not -BeNullOrEmpty -Because 'the MOF resource must be discovered before validating its schema'
                    (Get-Content -Raw (Join-Path $TestDrive 'windows-schema-error.log')) |
                        Should -Not -Match "Cannot read MOF output metadata for 'TestMofResource/ObservedResource'"
                    $scriptResource.schema.properties.Credential.type | Should -Contain 'object'
                    $scriptResource.schema.properties.result.readOnly | Should -BeTrue
                    $scriptResource.schema.'x-dsc-getRequired' | Should -Be @('name')
                    $scriptResource.schema.properties.PSObject.Properties.Name | Should -Not -Contain 'dependsOn'
                    $scriptResource.schema.properties.PSObject.Properties.Name | Should -Not -Contain 'psDscRunAsCredential'
                    $scriptSchema = $scriptResource.schema | ConvertTo-Json -Depth 100
                    Test-Json -Json '{"name":"test","credential":{"username":"user","password":"secret"}}' -Schema $scriptSchema -ErrorAction Stop |
                        Should -BeTrue
                    Test-Json -Json '{"name":"test"}' -Schema $scriptSchema -ErrorAction Ignore |
                        Should -BeFalse
                    $scriptOutputSchema = $scriptResource.schema.'x-dsc-outputSchema' | ConvertTo-Json -Depth 100
                    Test-Json -Json '{"name":"test","result":"observed"}' -Schema $scriptOutputSchema -ErrorAction Stop |
                        Should -BeTrue
                    Test-Json -Json '{"name":"test","result":"observed","unknown":"invalid"}' -Schema $scriptOutputSchema -ErrorAction Ignore |
                        Should -BeFalse
                }
            }
        } finally {
            $env:PSModulePath = $TestDrive
        }
    }

    It 'Provides the embedded schema through the DSC CLI' {
        $out = dsc resource schema -r 'TestSchemaResource/TestSchemaResource' 2> (Join-Path $TestDrive 'schema-error.log')
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw (Join-Path $TestDrive 'schema-error.log'))
        ($out | ConvertFrom-Json).properties.Count.type | Should -BeExactly 'integer'
    }

    It 'Preserves embedded schemas in adapter-filtered CLI listing' {
        $out = dsc resource list 'TestSchemaResource/TestSchemaResource' --adapter Microsoft.Adapter/PowerShell 2> (Join-Path $TestDrive 'list-error.log')
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw (Join-Path $TestDrive 'list-error.log'))
        $listed = $out | ConvertFrom-Json
        $listed.schema.type | Should -BeExactly 'object'
        $listed.schema.required | Should -Be @('name', 'requiredValue')
    }

    It 'Exports canonical schema-conforming instances with <FilterName>' -ForEach @(
        @{ FilterName = 'no filter'; Arguments = @(); ExpectedName = 'export' }
        @{ FilterName = 'a partial filter'; Arguments = @('-i', '{"name":"filtered"}'); ExpectedName = 'filtered' }
    ) {
        $out = dsc resource export -r 'TestSchemaResource/TestSchemaResource' @Arguments 2> (Join-Path $TestDrive 'export-error.log')
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw (Join-Path $TestDrive 'export-error.log'))
        $exported = ($out | ConvertFrom-Json).resources[0].properties
        $exported.name | Should -BeExactly $ExpectedName
        $exported.PSObject.Properties.Name -ccontains 'Name' | Should -BeFalse
        Test-Json -Json ($exported | ConvertTo-Json -Depth 100) -Schema $schema -ErrorAction Stop | Should -BeTrue
    }

    It 'Does not trace returned secrets for <ExportName>' -ForEach @(
        @{ ExportName = 'sensitive-export'; Invalid = $false }
        @{ ExportName = 'invalid-sensitive-export'; Invalid = $true }
    ) {
        $out = dsc -l trace resource export -r 'TestSchemaResource/TestSchemaResource' -i "{`"name`":`"$ExportName`"}" 2> (Join-Path $TestDrive 'sensitive-export.log')
        $diagnostic = Get-Content -Raw (Join-Path $TestDrive 'sensitive-export.log')
        if ($Invalid) {
            $LASTEXITCODE | Should -Not -Be 0
            $diagnostic | Should -Match 'redacted'
        } else {
            $LASTEXITCODE | Should -Be 0 -Because $diagnostic
            ($out | ConvertFrom-Json).resources[0].properties.secret | Should -BeExactly 'returned-export-canary'
        }
        $diagnostic | Should -Not -Match 'returned-export-canary'
    }

    It 'Rejects exported instances with <Reason>' -ForEach @(
        @{ Reason = 'a missing key'; Name = 'missing-key'; ErrorText = 'null is not of type "string"' }
        @{ Reason = 'an invalid value'; Name = 'invalid-value'; ErrorText = 'integer' }
        @{ Reason = 'a desired-state constraint violation'; Name = 'invalid-desired'; ErrorText = 'not one of' }
    ) {
        $null = dsc resource export -r 'TestSchemaResource/TestSchemaResource' -i "{`"name`":`"$Name`"}" 2> (Join-Path $TestDrive 'invalid-export.log')
        $LASTEXITCODE | Should -Not -Be 0
        Get-Content -Raw (Join-Path $TestDrive 'invalid-export.log') | Should -Match $ErrorText
    }

    It 'Accepts key-only get filters but requires mandatory desired-state values' {
        $out = dsc resource get -r 'TestSchemaResource/TestSchemaResource' -i '{"name":"test"}' 2> (Join-Path $TestDrive 'get-filter.log')
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw (Join-Path $TestDrive 'get-filter.log'))
        ($out | ConvertFrom-Json).actualState.name | Should -BeExactly 'test'
        ($out | ConvertFrom-Json).actualState.requiredValue | Should -BeNullOrEmpty
        foreach ($operation in 'get', 'set', 'test') {
            $inputJson = if ($operation -eq 'get') { '{"count":1}' } else { '{"name":"test"}' }
            $null = dsc resource $operation -r 'TestSchemaResource/TestSchemaResource' -i $inputJson 2> (Join-Path $TestDrive 'missing-required.log')
            $LASTEXITCODE | Should -Not -Be 0
            Get-Content -Raw (Join-Path $TestDrive 'missing-required.log') | Should -Match 'required'
        }
    }

    It 'Rejects absent get keys for <InputCase>' -ForEach @(
        @{ InputCase = 'no input'; Arguments = @() }
        @{ InputCase = 'an empty object'; Arguments = @('-i', '{}') }
    ) {
        $null = dsc resource get -r 'TestSchemaResource/TestSchemaResource' @Arguments 2> (Join-Path $TestDrive 'absent-key.log')
        $LASTEXITCODE | Should -Not -Be 0
        Get-Content -Raw (Join-Path $TestDrive 'absent-key.log') | Should -Match 'name.*required|required.*name'
    }

    It 'Accepts observed defaults without weakening desired input for <Operation>' -ForEach @(
        @{ Operation = 'get' }
        @{ Operation = 'test' }
    ) {
        $out = dsc resource $Operation -r 'TestSchemaResource/TestSchemaResource' -i '{"name":"observed-defaults","requiredValue":"value"}' 2> (Join-Path $TestDrive 'observed-defaults.log')
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw (Join-Path $TestDrive 'observed-defaults.log'))
        $observed = ($out | ConvertFrom-Json).actualState
        $observed.requiredValue | Should -BeNullOrEmpty
        $observed.selection | Should -Be 0
        $observedJson = $observed | ConvertTo-Json -Depth 100
        Test-Json -Json $observedJson -Schema ($resource.schema.'x-dsc-outputSchema' | ConvertTo-Json -Depth 100) -ErrorAction Stop |
            Should -BeTrue
        Test-Json -Json $observedJson -Schema $schema -ErrorAction Ignore | Should -BeFalse
    }

    It 'Redacts rejected sensitive values in <Property> diagnostics at <TraceLevel> level' -ForEach @(
        @{ Property = 'credential'; JsonValue = '"diagnostic-canary-credential"'; Canary = 'diagnostic-canary-credential'; TraceLevel = 'error' }
        @{ Property = 'credential'; JsonValue = '"diagnostic-canary-credential"'; Canary = 'diagnostic-canary-credential'; TraceLevel = 'trace' }
        @{ Property = 'secret'; JsonValue = '{"Length":"diagnostic-canary-secret"}'; Canary = 'diagnostic-canary-secret'; TraceLevel = 'error' }
        @{ Property = 'secret'; JsonValue = '{"Length":"diagnostic-canary-secret"}'; Canary = 'diagnostic-canary-secret'; TraceLevel = 'trace' }
        @{ Property = 'secrets'; JsonValue = '"diagnostic-canary-array"'; Canary = 'diagnostic-canary-array'; TraceLevel = 'error' }
        @{ Property = 'secrets'; JsonValue = '"diagnostic-canary-array"'; Canary = 'diagnostic-canary-array'; TraceLevel = 'trace' }
        @{ Property = 'credentials'; JsonValue = '"diagnostic-canary-array"'; Canary = 'diagnostic-canary-array'; TraceLevel = 'error' }
        @{ Property = 'credentials'; JsonValue = '"diagnostic-canary-array"'; Canary = 'diagnostic-canary-array'; TraceLevel = 'trace' }
        @{ Property = 'count'; JsonValue = '{"secureString":"diagnostic-canary-wrapper"}'; Canary = 'diagnostic-canary-wrapper'; TraceLevel = 'trace' }
        @{ Property = 'count'; JsonValue = '{"secureObject":{"token":"diagnostic-canary-wrapper"}}'; Canary = 'diagnostic-canary-wrapper'; TraceLevel = 'trace' }
    ) {
        $json = '{"name":"test","' + $Property + '":' + $JsonValue + '}'
        $null = dsc -l $TraceLevel resource get -r 'TestSchemaResource/TestSchemaResource' -i $json 2> (Join-Path $TestDrive 'sensitive-error.log')
        $LASTEXITCODE | Should -Not -Be 0
        $diagnostic = Get-Content -Raw (Join-Path $TestDrive 'sensitive-error.log')
        $diagnostic | Should -Match 'redacted|secureString.*not compatible'
        $diagnostic | Should -Not -Match $Canary
    }

    It 'Redacts configuration <Operation> diagnostics at <TraceLevel> level <MetadataCase>' -ForEach @(
        @{ Operation = 'validate'; TraceLevel = 'error'; MetadataCase = 'without metadata'; Metadata = '' }
        @{ Operation = 'validate'; TraceLevel = 'trace'; MetadataCase = 'without metadata'; Metadata = '' }
        @{ Operation = 'get'; TraceLevel = 'error'; MetadataCase = 'with metadata'; Metadata = ',"metadata":{"test":"value"}' }
        @{ Operation = 'get'; TraceLevel = 'trace'; MetadataCase = 'with metadata'; Metadata = ',"metadata":{"test":"value"}' }
    ) {
        $json = '{"$schema":"https://aka.ms/dsc/schemas/v3/bundled/config/document.json","resources":[{"name":"test","type":"TestSchemaResource/TestSchemaResource"' +
            $Metadata + ',"properties":{"name":"test","requiredValue":"value","credential":"config-diagnostic-canary"}}]}'
        if ($TraceLevel -eq 'trace') {
            $configuration = $json | ConvertFrom-Json
            $configuration | Add-Member -NotePropertyName parameters -NotePropertyValue @{
                credential = @{ type = 'secureString'; defaultValue = @{ secureString = 'config-diagnostic-canary' } }
            }
            $configuration.resources[0].properties.credential = "[parameters('credential').secureString]"
            $json = $configuration | ConvertTo-Json -Depth 20
        }
        $out = dsc -l $TraceLevel config $Operation -i $json 2> (Join-Path $TestDrive 'config-sensitive-error.log')
        if ($Operation -eq 'validate') {
            ($out | ConvertFrom-Json).valid | Should -BeFalse
        } else {
            $LASTEXITCODE | Should -Not -Be 0
        }
        $diagnostic = ($out -join "`n") + (Get-Content -Raw (Join-Path $TestDrive 'config-sensitive-error.log'))
        $diagnostic | Should -Match 'redacted'
        $diagnostic | Should -Not -Match 'config-diagnostic-canary'
    }

    It 'Rejects <Reason> through the DSC CLI before invoking the resource' -ForEach @(
        @{ Reason = 'a value outside a range'; Json = '{"name":"test","level":11}'; ErrorText = '11 is greater than the maximum of 10' }
        @{ Reason = 'a value outside the type bounds'; Json = '{"name":"test","octet":256}'; ErrorText = '256 is greater than the maximum of 255' }
        @{ Reason = 'a string that is too long'; Json = '{"name":"test","code":"abcde"}'; ErrorText = 'longer than 4 characters' }
        @{ Reason = 'an array with too many items'; Json = '{"name":"test","tags":["a","b","c"]}'; ErrorText = 'more than 2 items' }
        @{ Reason = 'a string that does not match a pattern'; Json = '{"name":"test","hostName":"1web"}'; ErrorText = 'does not match' }
    ) {
        $null = dsc resource get -r 'TestSchemaResource/TestValidationResource' -i $Json 2> (Join-Path $TestDrive 'validation-error.log')
        $LASTEXITCODE | Should -Not -Be 0
        $diagnostic = Get-Content -Raw (Join-Path $TestDrive 'validation-error.log')
        $diagnostic | Should -Match "ERROR Schema: .*$ErrorText" -Because $diagnostic
        $diagnostic | Should -Not -Match 'Script failed with terminating error'
    }

    It 'Accepts valid input with validation attributes through the DSC CLI' {
        $json = '{"name":"test","level":10,"weight":10.4,"ports":[1,100],"octet":255,"drive":"C","code":"ab","tags":["a","b"],"hostName":"WEB-01","phone":"555-1234","pair":"ab"}'
        $out = dsc resource get -r 'TestSchemaResource/TestValidationResource' -i $json 2> (Join-Path $TestDrive 'validation-valid.log')
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw (Join-Path $TestDrive 'validation-valid.log'))
        $state = ($out | ConvertFrom-Json).actualState
        $state.level | Should -Be 10
        $state.hostName | Should -BeExactly 'WEB-01'
    }

    It 'Accepts <Reason> through the DSC validator' -ForEach @(
        @{ Reason = 'a final newline after a pattern'; Property = 'hostName'; Value = 'web-01\n' }
        @{ Reason = 'Unicode digits for a digit pattern'; Property = 'phone'; Value = '\u0665\u0665\u0665-1234' }
        @{ Reason = 'an emoji as two code units of a length'; Property = 'code'; Value = [char]::ConvertFromUtf32(0x1F600) }
        @{ Reason = 'an emoji as two characters of a pattern'; Property = 'pair'; Value = [char]::ConvertFromUtf32(0x1F600) }
    ) {
        # Validation doesn't start the resource, so the code page that PowerShell reads stdin with plays no part.
        $template = '{"$schema":"https://aka.ms/dsc/schemas/v3/bundled/config/document.json","resources":[{"name":"test","type":"TestSchemaResource/TestValidationResource","properties":{"name":"test","PROPERTY":"VALUE"}}]}'
        $config = $template.Replace('PROPERTY', $Property).Replace('VALUE', $Value)
        $out = dsc config validate -i $config 2> (Join-Path $TestDrive 'validation-unicode.log')
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw (Join-Path $TestDrive 'validation-unicode.log'))
        ($out | ConvertFrom-Json).valid | Should -BeTrue
        # The validator must have applied the schema of the property.
        $out = dsc config validate -i $template.Replace('PROPERTY', $Property).Replace('VALUE', 'x') 2> (Join-Path $TestDrive 'validation-unicode.log')
        ($out | ConvertFrom-Json).valid | Should -BeFalse
    }

    It 'Passes non-ASCII values unchanged through <Manifest> for <Operation>' -ForEach @(
        foreach ($name in @('PowerShell_adapter.dsc.resource.json'; if ($IsWindows) { 'WindowsPowerShell_adapter.dsc.resource.json' })) {
            # The Windows PowerShell adapter calls Export without a filter, so the input has no effect there.
            foreach ($operation in @('get', 'set', 'test'; if ($name -notlike 'Windows*') { 'export' })) {
                @{ Manifest = $name; Operation = $operation }
            }
        }
    ) {
        $encodingRoot = Join-Path $TestDrive 'EncodingModules'
        $encodingModule = Join-Path $encodingRoot 'EncodingModule'
        New-Item -Path $encodingModule -ItemType Directory -Force | Out-Null
        "@{ RootModule = 'EncodingModule.psm1'; ModuleVersion = '1.0.0'; DscResourcesToExport = @('EncodingResource') }" |
            Set-Content -Path (Join-Path $encodingModule 'EncodingModule.psd1')
        @'
[DscResource()]
class EncodingResource {
    [DscProperty(Key)]
    [string] $Name

    [DscProperty()]
    [string] $Text

    [DscProperty(NotConfigurable)]
    [int] $TextLength

    [EncodingResource] Get() { $this.TextLength = $this.Text.Length; return $this }
    [void] Set() {}
    [bool] Test() { return $true }
    static [EncodingResource[]] Export([EncodingResource] $Filter) { return @($Filter.Get()) }
}
'@ | Set-Content -Path (Join-Path $encodingModule 'EncodingModule.psm1')

        # Runs the command of the manifest as DSC does, with UTF-8 in stdin.
        $command = (Get-Content -Raw (Join-Path $adapterPath $Manifest) | ConvertFrom-Json).$Operation
        $arguments = foreach ($argument in $command.args) {
            if ($argument -is [string]) { $argument } elseif ($argument.resourceTypeArg) { $argument.resourceTypeArg; 'EncodingModule/EncodingResource' }
        }
        $text = [string][char]0xE9 + [char]0x665 + [char]::ConvertFromUtf32(0x1F600)
        $files = @{}
        foreach ($name in 'input', 'output', 'error') { $files[$name] = Join-Path $TestDrive "encoding-$name.txt" }
        [System.IO.File]::WriteAllText($files.input, "{`"name`":`"test`",`"text`":`"$text`"}")
        $shellCommand = "$($command.executable) $($arguments -join ' ') < `"$($files.input)`" > `"$($files.output)`" 2> `"$($files.error)`""
        $previous = @{ ModulePath = $env:PSModulePath; LocalAppData = $env:LOCALAPPDATA; Home = $env:HOME }
        try {
            $env:PSModulePath = $encodingRoot
            $env:LOCALAPPDATA = $env:HOME = $encodingRoot
            if ($IsWindows) {
                # A hidden window has its own console, so the code page doesn't depend on where the tests run.
                $process = Start-Process -FilePath 'cmd.exe' -ArgumentList "/s /c `"chcp 437 > nul & $shellCommand`"" -WorkingDirectory $adapterPath -WindowStyle Hidden -Wait -PassThru
                $exitCode = $process.ExitCode
            } else {
                Push-Location $adapterPath
                try { sh -c $shellCommand } finally { Pop-Location }
                $exitCode = $LASTEXITCODE
            }
        } finally {
            $env:PSModulePath = $previous.ModulePath
            $env:LOCALAPPDATA = $previous.LocalAppData
            $env:HOME = $previous.Home
        }
        $exitCode | Should -Be 0 -Because (Get-Content -Raw $files.error)
        $output = Get-Content -Raw $files.output
        $output | Should -Not -Match '[^\x00-\x7F]' -Because 'the output must not depend on the code page'
        $state = $output | ConvertFrom-Json
        $state.text | Should -BeExactly $text
        # Garbled input could still round-trip, so check what the resource received.
        $state.textLength | Should -Be $text.Length
    }

    It 'Exports instances without unset values that fail their validation' {
        $out = dsc resource export -r 'TestSchemaResource/TestValidationResource' 2> (Join-Path $TestDrive 'validation-export.log')
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw (Join-Path $TestDrive 'validation-export.log'))
        $exported = ($out | ConvertFrom-Json).resources[0].properties
        $exported.name | Should -BeExactly 'export'
        $exported.retries | Should -Be 3
        $exported.spare | Should -Be 0
        foreach ($unset in 'level', 'weight', 'ratio', 'minimum', 'scale', 'label') {
            $exported.PSObject.Properties.Name | Should -Not -Contain $unset
        }
    }

    It 'Rejects invalid resource input through the DSC CLI' {
        $null = dsc resource get -r 'TestSchemaResource/TestSchemaResource' -i '{"name":"test","requiredValue":"value","count":"bad"}' 2> (Join-Path $TestDrive 'invalid-error.log')
        $LASTEXITCODE | Should -Not -Be 0
        Get-Content -Raw (Join-Path $TestDrive 'invalid-error.log') | Should -Match 'integer'
    }

    It 'Retains legacy wrapper input compatibility for <Case>' -ForEach @(
        @{ Case = 'PowerShell casing'; Json = '{"Resources":[{"Name":"legacy","Type":"TestSchemaResource/TestSchemaResource"}]}' }
        @{ Case = 'omitted nested name'; Json = '{"resources":[{"type":"TestSchemaResource/TestSchemaResource"}]}' }
        @{ Case = 'null properties'; Json = '{"resources":[{"type":"TestSchemaResource/TestSchemaResource","properties":null}]}' }
    ) {
        $out = & pwsh -NoLogo -NoProfile -File $scriptPath -Operation Get -jsonInput $Json 2> (Join-Path $TestDrive 'legacy-input-error.log')
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw (Join-Path $TestDrive 'legacy-input-error.log'))
        $out -join "`n" | Should -Match '"Name"\s*:\s*"default-key"'
    }

    It 'Rejects null <Property> through schema validation before adapter assignment fails' -ForEach @(
        @{ Property = 'choice' }
        @{ Property = 'choices' }
        @{ Property = 'requiredCount' }
    ) {
        $inputValue = @{ name = 'test'; requiredCount = 1; requiredEnsure = $null }
        $inputValue[$Property] = $null
        $null = dsc resource test -r 'TestSchemaResource/TestNullableResource' -i ($inputValue | ConvertTo-Json -Compress) 2> (Join-Path $TestDrive 'null-set-error.log')
        $LASTEXITCODE | Should -Not -Be 0
        Get-Content -Raw (Join-Path $TestDrive 'null-set-error.log') | Should -Match 'ERROR Schema: null'
    }

    It 'Accepts null when its converted scalar value belongs to ValidateSet during adapter invocation' {
        $json = '{"name":"test","requiredValue":"value","emptyChoice":null,"zeroCount":null,"disabled":null}'
        $out = dsc resource get -r 'TestSchemaResource/TestSchemaResource' -i $json 2> (Join-Path $TestDrive 'converted-null-error.log')
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw (Join-Path $TestDrive 'converted-null-error.log'))
        $state = ($out | ConvertFrom-Json).actualState
        $state.emptyChoice | Should -BeExactly ''
        $state.zeroCount | Should -Be 0
        $state.disabled | Should -BeFalse
    }

    It 'Omits write-only test differences and keeps valid secret input out of trace diagnostics' {
        $json = '{"name":"test","requiredValue":"value","secret":"input-secret-trace-canary","credential":{"username":"user","password":"input-password-trace-canary"}}'
        $output = dsc -l trace resource test -r 'TestSchemaResource/TestSchemaResource' -i $json 2> (Join-Path $TestDrive 'sensitive-test-trace.log')
        $diagnostic = Get-Content -Raw (Join-Path $TestDrive 'sensitive-test-trace.log')
        $LASTEXITCODE | Should -Be 0 -Because $diagnostic
        $result = $output | ConvertFrom-Json
        $result.inDesiredState | Should -BeTrue
        $result.differingProperties | Should -BeNullOrEmpty
        $diagnostic | Should -Not -Match 'input-secret-trace-canary|input-password-trace-canary'
    }

    It 'Accepts key-only configuration get <MetadataCase>' -ForEach @(
        @{ MetadataCase = 'with metadata'; Metadata = ',"metadata":{"test":"value"}' }
        @{ MetadataCase = 'without metadata'; Metadata = '' }
    ) {
        $json = '{"$schema":"https://aka.ms/dsc/schemas/v3/bundled/config/document.json","resources":[{"name":"test","type":"TestSchemaResource/TestSchemaResource"' +
            $Metadata + ',"properties":{"name":"test"}}]}'
        $out = dsc config get -i $json 2> (Join-Path $TestDrive 'metadata-error.log')
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw (Join-Path $TestDrive 'metadata-error.log'))
        ($out | ConvertFrom-Json).results[0].result.actualState.name | Should -BeExactly 'test'
    }

    It 'Returns schema-conforming canonical state for <Operation>' -ForEach @(
        @{ Operation = 'get'; State = 'actualState' }
        @{ Operation = 'test'; State = 'actualState' }
        @{ Operation = 'set'; State = 'afterState' }
    ) {
        $json = '{"name":"test","requiredValue":"value","selection":1,"choice":"One","ipAddress":"192.0.2.1","Resource-Name":"unchanged","names":[],"choices":["One"],"ensures":["Present","Absent"],"access":"Read, Write"}'
        $out = dsc resource $Operation -r 'TestSchemaResource/TestSchemaResource' -i $json 2> (Join-Path $TestDrive 'operation-error.log')
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw (Join-Path $TestDrive 'operation-error.log'))
        $actualState = ($out | ConvertFrom-Json).$State
        $actualState.PSObject.Properties.Name -ccontains 'name' | Should -BeTrue
        $actualState.PSObject.Properties.Name -ccontains 'ipAddress' | Should -BeTrue
        $actualState.'Resource-Name' | Should -BeExactly 'unchanged'
        $actualState.PSObject.Properties.Name | Should -Not -Contain 'options'
        $actualState.names | Should -HaveCount 0
        $actualState.PSObject.Properties.Name | Should -Contain 'names'
        $actualState.choices | Should -Be @('One')
        $actualState.ensures | Should -Be @('Present', 'Absent')
        $actualState.access | Should -Match 'Read.*Write'
        Test-Json -Json ($actualState | ConvertTo-Json -Depth 100) -Schema $schema -ErrorAction Stop | Should -BeTrue
        if ($Operation -eq 'test') {
            $actualState._inDesiredState | Should -BeTrue
        }
    }

    It 'Preserves explicitly allowed nulls and omits unset optional nullable values in output' {
        $json = '{"name":"test","requiredCount":2,"requiredEnsure":null,"choice":"One"}'
        $out = dsc resource test -r 'TestSchemaResource/TestNullableResource' -i $json 2> (Join-Path $TestDrive 'nullable-output-error.log')
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw (Join-Path $TestDrive 'nullable-output-error.log'))
        $actualState = ($out | ConvertFrom-Json).actualState
        $propertyNames = $actualState.PSObject.Properties.Name
        $actualState.requiredCount | Should -Be 2
        foreach ($name in 'requiredEnsure', 'choices') {
            $propertyNames -ccontains $name | Should -BeTrue
            $actualState.$name | Should -BeNullOrEmpty
        }
        foreach ($name in 'enabled', 'selection', 'ensure') {
            $propertyNames | Should -Not -Contain $name
        }
        Test-Json -Json ($actualState | ConvertTo-Json -Depth 100) -Schema ($nullableResource.schema.'x-dsc-outputSchema' | ConvertTo-Json -Depth 100) -ErrorAction Stop | Should -BeTrue
    }
}

Describe 'Single-input adapter state validation' {
    BeforeAll {
        $oldRestrictedPath = $env:DSC_RESTRICTED_PATH
        $oldResourcePath = $env:DSC_RESOURCE_PATH
        $resourcePath = Join-Path $TestDrive 'single-adapter'
        New-Item -ItemType Directory -Path $resourcePath | Out-Null
        $env:DSC_RESTRICTED_PATH = $resourcePath + [IO.Path]::PathSeparator + $PSHOME
        $env:DSC_RESOURCE_PATH = $null
        $fixture = Join-Path $resourcePath 'adapter.ps1'
        $marker = Join-Path $resourcePath 'mutation.txt'
        @'
param($Operation, $InvalidOperation, $ReturnKind, $JsonInput, [switch]$MissingDesiredProperty)
if ($Operation -eq 'validate') {
    '{"valid":true}'
    return
}
if ($Operation -eq 'list') {
    Get-Content -Raw (Join-Path $PSScriptRoot 'target.json')
    return
}
if ($Operation -eq 'set') {
    'mutated' | Set-Content (Join-Path $PSScriptRoot 'mutation.txt')
}
if ($Operation -eq 'get') {
    $PSBoundParameters.ContainsKey('JsonInput') | ConvertTo-Json | Set-Content (Join-Path $PSScriptRoot 'get-input.json')
}
$state = @{ name = 'test'; requiredValue = 'value'; count = 1 }
if ($MissingDesiredProperty) { $state.Remove('requiredValue') }
if ($Operation -eq $InvalidOperation) { $state.count = 'output-sensitivity-canary' }
$state | ConvertTo-Json -Compress
if ($Operation -ne 'get' -and $ReturnKind -eq 'stateAndDiff') { '[]' }
'@ | Set-Content $fixture
        $properties = @{ name = @{ type = 'string' }; requiredValue = @{ type = 'string' }; count = @{ type = 'integer' } }
        @{
            type = 'Test/StateTarget'; kind = 'resource'; version = '1.0.0'
            requireAdapter = 'Test/StateAdapter'; capabilities = @('get', 'set', 'test')
            implementedAs = 'Command'
            schema = @{
                type = 'object'; properties = $properties; required = @('name', 'requiredValue')
                'x-dsc-getRequired' = @('name')
                'x-dsc-outputSchema' = @{ type = 'object'; properties = $properties; required = @('name') }
            }
        } | ConvertTo-Json -Depth 20 -Compress | Set-Content (Join-Path $resourcePath 'target.json')
    }

    AfterAll {
        $env:DSC_RESTRICTED_PATH = $oldRestrictedPath
        $env:DSC_RESOURCE_PATH = $oldResourcePath
    }

    It 'Limits reverse-diff changes to adapted targets for <ResourceKind> with <ReturnKind> returns' -ForEach @(
        @{ ResourceKind = 'adapter'; ReturnKind = 'state' }
        @{ ResourceKind = 'resource'; ReturnKind = 'state' }
        @{ ResourceKind = 'adapter'; ReturnKind = 'get-after-set' }
        @{ ResourceKind = 'resource'; ReturnKind = 'get-after-set' }
    ) {
        $diffFixture = Join-Path $resourcePath 'diff.ps1'
        @'
param($Operation)
if ($Operation -eq 'list') { Get-Content -Raw (Join-Path $PSScriptRoot 'diff-target.json'); return }
if ($Operation -eq 'get' -and -not (Test-Path (Join-Path $PSScriptRoot 'diff-state.txt'))) {
    '{"count":1,"optional":"value","nested":{"removed":1},"secret":[],"sensitive":{"removed-sensitive-key-canary":"value"}}'
} else {
    if ($Operation -ne 'get') { 'changed' | Set-Content (Join-Path $PSScriptRoot 'diff-state.txt') }
    '{"count":2,"nested":{},"secret":{"secureString":"reverse-diff-canary"}}'
}
'@ | Set-Content $diffFixture
        $commands = @{}
        foreach ($method in 'get', 'set', 'whatIf', 'list') {
            $commands[$method] = @{
                executable = 'pwsh'
                args = @('-NoLogo', '-NoProfile', '-File', $diffFixture, '-Operation', $method)
            }
        }
        if ($ReturnKind -eq 'state') {
            $commands.set.return = 'state'
            $commands.whatIf.return = 'state'
        }
        $manifest = @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json'
            type = 'Test/ReverseDiff'; kind = $ResourceKind; version = '1.0.0'
            get = $commands.get; set = $commands.set; whatIf = $commands.whatIf
            schema = @{ embedded = @{ type = 'object' } }
        }
        $targetType = 'Test/ReverseDiff'
        if ($ResourceKind -eq 'adapter') {
            $manifest.adapter = @{ inputKind = 'single'; list = $commands.list }
            $targetType = 'Test/ReverseDiffTarget'
            @{
                type = $targetType; kind = 'resource'; version = '1.0.0'
                requireAdapter = 'Test/ReverseDiff'; capabilities = @('get', 'set')
                schema = @{ type = 'object'; properties = @{ sensitive = @{ type = 'object'; writeOnly = $true } } }
            } | ConvertTo-Json -Depth 20 -Compress | Set-Content (Join-Path $resourcePath 'diff-target.json')
        }
        $manifest | ConvertTo-Json -Depth 20 | Set-Content (Join-Path $resourcePath 'diff.dsc.resource.json')
        foreach ($whatIf in $false, $true) {
            Remove-Item -LiteralPath (Join-Path $resourcePath 'diff-state.txt') -ErrorAction Ignore
            $setArgs = @('resource', 'set', '-r', $targetType, '-i', '{}')
            if ($whatIf) { $setArgs += '--what-if' }
            $output = dsc -l info @setArgs 2> (Join-Path $TestDrive 'diff-info.log') | ConvertFrom-Json
            $diagnostic = Get-Content -Raw (Join-Path $TestDrive 'diff-info.log')
            $LASTEXITCODE | Should -Be 0 -Because $diagnostic
            if ($ResourceKind -eq 'adapter') {
                $output.changedProperties | Should -Be @('count', 'optional', 'nested', 'secret', 'sensitive')
            } else {
                $output.changedProperties | Should -Be @('count')
                $diagnostic | Should -Not -Match "diff: 'secret' is not an array"
            }
            $diagnostic | Should -Not -Match 'reverse-diff-canary'
            $diagnostic | Should -Not -Match "diff: 'secret' is not an array|removed-sensitive-key-canary"
        }
    }

    It 'Validates get-as-export desired state with missing mandatory property <MissingDesiredProperty>' -ForEach @(
        @{ MissingDesiredProperty = $false }
        @{ MissingDesiredProperty = $true }
    ) {
        $getArgs = @('-NoLogo', '-NoProfile', '-File', $fixture, '-Operation', 'get')
        if ($MissingDesiredProperty) { $getArgs += '-MissingDesiredProperty' }
        @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json'
            type = 'Test/StateAdapter'; kind = 'adapter'; version = '1.0.0'
            adapter = @{ inputKind = 'single'; list = @{ executable = 'pwsh'; args = @('-NoLogo', '-NoProfile', '-File', $fixture, '-Operation', 'list') } }
            get = @{ executable = 'pwsh'; args = $getArgs }
            schema = @{ embedded = @{ type = 'object' } }
        } | ConvertTo-Json -Depth 20 | Set-Content (Join-Path $resourcePath 'adapter.dsc.resource.json')
        $get = dsc resource get -r Test/StateTarget -i '{"name":"test"}' 2> (Join-Path $TestDrive 'fallback-get.log')
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw (Join-Path $TestDrive 'fallback-get.log'))
        (($get | ConvertFrom-Json).actualState.PSObject.Properties.Name -contains 'requiredValue') | Should -Be (-not $MissingDesiredProperty)
        $export = dsc resource export -r Test/StateTarget -i '{"name":"test"}' 2> (Join-Path $TestDrive 'fallback-export.log')
        $diagnostic = Get-Content -Raw (Join-Path $TestDrive 'fallback-export.log')
        if ($MissingDesiredProperty) {
            $LASTEXITCODE | Should -Not -Be 0
            $diagnostic | Should -Match 'requiredValue'
        } else {
            $LASTEXITCODE | Should -Be 0 -Because $diagnostic
            ($export | ConvertFrom-Json).resources[0].properties.requiredValue | Should -BeExactly 'value'
        }
    }

    It 'Preserves absent get argument semantics with annotation opt-in <OptIn>' -ForEach @(
        @{ OptIn = $false }
        @{ OptIn = $true }
    ) {
        $targetFile = Join-Path $resourcePath 'target.json'
        $originalTarget = Get-Content -Raw $targetFile
        try {
            $target = $originalTarget | ConvertFrom-Json -AsHashtable
            if ($OptIn) {
                $target.schema.'x-dsc-getRequired' = @()
            } else {
                $target.schema.Remove('x-dsc-getRequired')
            }
            $target | ConvertTo-Json -Depth 20 -Compress | Set-Content $targetFile
            @{
                '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json'
                type = 'Test/StateAdapter'; kind = 'adapter'; version = '1.0.0'
                adapter = @{ inputKind = 'single'; list = @{ executable = 'pwsh'; args = @('-NoLogo', '-NoProfile', '-File', $fixture, '-Operation', 'list') } }
                get = @{ executable = 'pwsh'; args = @('-NoLogo', '-NoProfile', '-File', $fixture, '-Operation', 'get', @{ jsonInputArg = '-JsonInput'; mandatory = $false }) }
                schema = @{ embedded = @{ type = 'object' } }
            } | ConvertTo-Json -Depth 20 | Set-Content (Join-Path $resourcePath 'adapter.dsc.resource.json')
            $output = dsc resource get -r Test/StateTarget 2> (Join-Path $TestDrive 'absent-get.log') | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw (Join-Path $TestDrive 'absent-get.log'))
            $output.actualState.name | Should -BeExactly 'test'
            Get-Content -Raw (Join-Path $resourcePath 'get-input.json') | ConvertFrom-Json | Should -Be $OptIn
        } finally {
            $originalTarget | Set-Content $targetFile
        }
    }

    It 'Redacts <SensitiveSchema> sensitivity when validating returned state at trace level' -ForEach @(
        @{ SensitiveSchema = 'input' }
        @{ SensitiveSchema = 'output' }
        @{ SensitiveSchema = 'additionalProperties' }
        @{ SensitiveSchema = 'patternProperties' }
    ) {
        $targetFile = Join-Path $resourcePath 'target.json'
        $originalTarget = Get-Content -Raw $targetFile
        try {
            $target = $originalTarget | ConvertFrom-Json -AsHashtable
            $observed = $target.schema.'x-dsc-outputSchema'
            switch ($SensitiveSchema) {
                'input' { $target.schema.properties.count.writeOnly = $true }
                'output' { $observed.properties.count.writeOnly = $true }
                'additionalProperties' {
                    $observed.properties.Remove('count')
                    $observed.additionalProperties = @{ '$ref' = '#/$defs/secret' }
                }
                'patternProperties' {
                    $observed.patternProperties = @{ '^c' = @{}; 'count$' = @{ '$ref' = '#/$defs/secret' } }
                }
            }
            $target.schema.'$defs' = @{ secret = @{ type = 'integer'; writeOnly = $true } }
            $target | ConvertTo-Json -Depth 20 -Compress | Set-Content $targetFile
            @{
                '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json'
                type = 'Test/StateAdapter'; kind = 'adapter'; version = '1.0.0'
                adapter = @{ inputKind = 'single'; list = @{ executable = 'pwsh'; args = @('-NoLogo', '-NoProfile', '-File', $fixture, '-Operation', 'list') } }
                get = @{ executable = 'pwsh'; args = @('-NoLogo', '-NoProfile', '-File', $fixture, '-Operation', 'get', '-InvalidOperation', 'get') }
                schema = @{ embedded = @{ type = 'object' } }
            } | ConvertTo-Json -Depth 20 | Set-Content (Join-Path $resourcePath 'adapter.dsc.resource.json')
            $null = dsc -l trace resource get -r Test/StateTarget -i '{"name":"test","requiredValue":"value"}' 2> (Join-Path $TestDrive 'sensitivity-trace.log')
            $LASTEXITCODE | Should -Not -Be 0
            $diagnostic = Get-Content -Raw (Join-Path $TestDrive 'sensitivity-trace.log')
            $diagnostic | Should -Match 'redacted'
            $diagnostic | Should -Match "instance path '/count'"
            $diagnostic | Should -Not -Match 'output-sensitivity-canary'
        } finally {
            $originalTarget | Set-Content $targetFile
        }
    }

    It 'Uses parent definitions for get, set, and test output without requiring desired-only properties' {
        $targetFile = Join-Path $resourcePath 'target.json'
        $originalTarget = Get-Content -Raw $targetFile
        try {
            $target = $originalTarget | ConvertFrom-Json -AsHashtable
            $target.schema.'$schema' = 'https://json-schema.org/draft/2020-12/schema'
            $target.schema.'$defs' = @{ observed = $target.schema.'x-dsc-outputSchema' }
            $target.schema.'x-dsc-outputSchema' = @{ '$ref' = '#/$defs/observed' }
            $target | ConvertTo-Json -Depth 20 -Compress | Set-Content $targetFile
            $commands = @{}
            foreach ($method in 'get', 'set', 'test', 'list') {
                $commands[$method] = @{
                    executable = 'pwsh'
                    args = @('-NoLogo', '-NoProfile', '-File', $fixture, '-Operation', $method, '-MissingDesiredProperty')
                }
            }
            $commands.set.return = 'state'
            $commands.test.return = 'state'
            @{
                '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json'
                type = 'Test/StateAdapter'; kind = 'adapter'; version = '1.0.0'
                adapter = @{ inputKind = 'single'; list = $commands.list }
                get = $commands.get; set = $commands.set; test = $commands.test
                schema = @{ embedded = @{ type = 'object' } }
            } | ConvertTo-Json -Depth 20 | Set-Content (Join-Path $resourcePath 'adapter.dsc.resource.json')
            $log = Join-Path $TestDrive 'authored-output.log'
            foreach ($method in 'get', 'set', 'test') {
                $output = dsc resource $method -r Test/StateTarget -i '{"name":"test","requiredValue":"value"}' 2> $log
                $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $log)
                $result = $output | ConvertFrom-Json
                $observed = $method -eq 'set' ? $result.afterState : $result.actualState
                $observed.name | Should -BeExactly 'test'
                $observed.PSObject.Properties.Name | Should -Not -Contain 'requiredValue'
            }
            $null = dsc resource set -r Test/StateTarget -i '{"name":"test"}' 2> $log
            $LASTEXITCODE | Should -Not -Be 0
            Get-Content -Raw $log | Should -Match 'requiredValue'
            $null = dsc resource export -r Test/StateTarget -i '{"name":"test"}' 2> $log
            $LASTEXITCODE | Should -Not -Be 0
            Get-Content -Raw $log | Should -Match 'requiredValue'
        } finally {
            $originalTarget | Set-Content $targetFile
        }
    }

    It 'Rejects invalid <Phase> state for <Operation> with <ReturnKind> without an unexpected mutation' -ForEach @(
        @{ Phase = 'before'; Operation = 'set'; ReturnKind = 'state'; InvalidOperation = 'get'; Mutated = $false }
        @{ Phase = 'after'; Operation = 'set'; ReturnKind = 'state'; InvalidOperation = 'set'; Mutated = $true }
        @{ Phase = 'after'; Operation = 'set'; ReturnKind = 'stateAndDiff'; InvalidOperation = 'set'; Mutated = $true }
        @{ Phase = 'actual'; Operation = 'test'; ReturnKind = 'stateAndDiff'; InvalidOperation = 'test'; Mutated = $false }
    ) {
        if (Test-Path $marker) { Remove-Item -LiteralPath $marker }
        $commands = @{}
        foreach ($method in 'get', 'set', 'test') {
            $commands[$method] = @{
                executable = 'pwsh'
                args = @('-NoLogo', '-NoProfile', '-File', $fixture, '-Operation', $method, '-InvalidOperation', $InvalidOperation, '-ReturnKind', $ReturnKind)
            }
            if ($method -ne 'get') { $commands[$method].return = $ReturnKind }
        }
        @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json'
            type = 'Test/StateAdapter'; kind = 'adapter'; version = '1.0.0'
            adapter = @{ inputKind = 'single'; list = @{ executable = 'pwsh'; args = @('-NoLogo', '-NoProfile', '-File', $fixture, '-Operation', 'list') } }
            get = $commands.get; set = $commands.set; test = $commands.test
            validate = @{ executable = 'pwsh'; args = @('-NoLogo', '-NoProfile', '-File', $fixture, '-Operation', 'validate') }
            schema = @{ embedded = @{ type = 'object' } }
        } | ConvertTo-Json -Depth 20 | Set-Content (Join-Path $resourcePath 'adapter.dsc.resource.json')
        $null = dsc resource $Operation -r Test/StateTarget -i '{"name":"test","requiredValue":"value"}' 2> (Join-Path $TestDrive 'state-error.log')
        $LASTEXITCODE | Should -Not -Be 0
        Get-Content -Raw (Join-Path $TestDrive 'state-error.log') | Should -Match 'integer'
        Test-Path $marker | Should -Be $Mutated -Because (Get-Content -Raw (Join-Path $TestDrive 'state-error.log'))
    }
}

# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.
[CmdletBinding()]
[Diagnostics.CodeAnalysis.SuppressMessageAttribute(
    'PSUseProcessBlockForPipelineCommand',
    ''
)]
param(
    [Parameter(Mandatory = $true, Position = 0, HelpMessage = 'Operation to perform. Choose from List, Get, Set, Test, Export, ClearCache.')]
    [ValidateSet('List', 'Get', 'Set', 'Test', 'Export', 'ClearCache')]
    [string]$Operation,
    [Parameter(Mandatory = $false, Position = 1, ValueFromPipeline = $true, HelpMessage = 'Configuration or resource input in JSON format.')]
    [string]$jsonInput = '{}',
    [Parameter()]
    [string]$ResourceType,
    [Parameter()]
    [string]$ResourcePath
)

$traceQueue = [System.Collections.Concurrent.ConcurrentQueue[object]]::new()
$hadErrors = [System.Collections.Concurrent.ConcurrentQueue[bool]]::new()

function Write-DscTrace {
    param(
        [Parameter(Mandatory = $true)]
        [ValidateSet('Error', 'Warn', 'Info', 'Debug', 'Trace')]
        [string]$Operation,
        [Parameter(Mandatory = $true, ValueFromPipeline = $true)]
        [string]$Message,
        [switch]$Now
    )

    process {
    $trace = @{$Operation.ToLower() = $Message }

    if ($Now) {
        $host.ui.WriteErrorLine(($trace | ConvertTo-Json -Compress -Depth 10))
    } else {
        $traceQueue.Enqueue($trace)
    }
    }
}

trap {
    Write-DscTrace -Operation Error -Message ($_ | Format-List -Force | Out-String) -Now
}

function Write-TraceQueue() {
    $trace = $null
    while (!$traceQueue.IsEmpty) {
        if ($traceQueue.TryDequeue([ref] $trace)) {
            $host.ui.WriteErrorLine(($trace | ConvertTo-Json -Compress -Depth 10))
        }
    }
}

function Clear-EventSubscribers {
    Get-EventSubscriber | Where-Object { $_.SourceIdentifier -like 'PSAdapter.*' } | ForEach-Object { Unregister-Event -SourceIdentifier $_.SourceIdentifier }
}

$ps = [PowerShell]::Create().AddScript({
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true, Position = 0, HelpMessage = 'Operation to perform. Choose from List, Get, Set, Test, Export, ClearCache.')]
        [ValidateSet('List', 'Get', 'Set', 'Test', 'Export', 'ClearCache')]
        [string]$Operation,
        [Parameter(Mandatory = $false, Position = 1, ValueFromPipeline = $true, HelpMessage = 'Configuration or resource input in JSON format.')]
        [string]$jsonInput = '{}',
        [Parameter()]
        [string]$ResourceType,
        [Parameter()]
        [string]$ResourcePath,
        [Parameter()]
        [string]$ScriptRoot,
        [Parameter()]
        [string]$ScriptPath
    )

    process {
        # NOTE:
        # The adapter explicitly suppresses Debug and Verbose output by default to avoid
        # excessively noisy logs from DSC resources that call Write-Debug / Write-Verbose.
        # As a result, plain:
        #   Write-Verbose -Message "message"
        #   Write-Debug   -Message "message"
        # will NOT emit any output when invoked through this adapter.
        #
        # Resource authors who need to guarantee that diagnostic output is emitted MUST
        # use the -Verbose / -Debug switches, for example:
        #   Write-Verbose -Verbose -Message "message"
        #   Write-Debug   -Debug   -Message "message"
        #
        # See the adapter's own usage below (e.g. Write-Debug -Debug 'PSVersion=...') for
        # an example of this pattern.
        $DebugPreference = 'SilentlyContinue'
        $VerbosePreference = 'SilentlyContinue'
        $ErrorActionPreference = 'Stop'
        $InformationPreference = 'Continue'
        $ProgressPreference = 'SilentlyContinue'

        if ($Operation -eq 'ClearCache') {
            $cacheFilePath = if ($IsWindows) {
                # PS 6+ on Windows
                Join-Path -Path $env:LocalAppData -ChildPath "dsc\PSAdapterCache.json"
            } else {
                # either WinPS or PS 6+ on Linux/Mac
                if ($PSVersionTable.PSVersion.Major -le 5) {
                    Join-Path -Path $env:LocalAppData -ChildPath "dsc\WindowsPSAdapterCache.json"
                } else {
                    Join-Path -Path $env:HOME -ChildPath ".dsc\PSAdapterCache.json"
                }
            }

            Remove-Item -Force -ErrorAction Ignore -Path $cacheFilePath
            return
        }

        # Adding some debug info to STDERR
        Write-Debug -Debug -Message "PSVersion=$($PSVersionTable.PSVersion.ToString())"
        Write-Debug -Debug -Message "PSHome=$PSHome"
        Write-Debug -Debug -Message "PSModulePath=$env:PSModulePath"

        if ($PSVersionTable.PSVersion.Major -le 5) {
            # For Windows PowerShell, we want to remove any PowerShell 7 paths from PSModulePath
            if ($pwshPath = Get-Command 'pwsh' -ErrorAction Ignore | Select-Object -ExpandProperty Source) {
                $pwshDefaultModulePaths = @(
                    "$HOME\Documents\PowerShell\Modules"                # CurrentUser
                    "$Env:ProgramFiles\PowerShell\Modules"              # AllUsers
                    Join-Path $(Split-Path $pwshPath -Parent) 'Modules' # Builtin
                )
                $env:PSModulePath = ($env:PSModulePath -split ';' | Where-Object { $_ -notin $pwshDefaultModulePaths }) -join ';'
            }
        }

        # load private functions of psDscAdapter stub module
        if ($PSVersionTable.PSVersion.Major -le 5) {
            $psDscAdapter = Import-Module "$ScriptRoot/win_psDscAdapter.psd1" -Force -PassThru
        }
        else {
            $psDscAdapter = Import-Module "$ScriptRoot/psDscAdapter.psd1" -Force -PassThru
        }

        # initialize OUTPUT as array
        $result = [System.Collections.Generic.List[Object]]::new()

        function ConvertTo-CanonicalPropertyName {
            param([string]$Name)

            if ($Name -cmatch '^[A-Za-z0-9]+$') {
                # Preserve acronym boundaries, for example IPAddress -> ipAddress.
                $prefix = [regex]::Match($Name, '^[A-Z]+(?=[A-Z][a-z]|[0-9]|$)|^[A-Z]').Value
                return $prefix.ToLowerInvariant() + $Name.Substring($prefix.Length)
            }
            return $Name
        }

        function Test-PropertyAllowsNull {
            param($Property)

            $typeName = $Property.PropertyType -replace '^\[(.*)\]$', '$1'
            return $Property.AllowNull -or ($Property.IsMandatory -and -not $typeName.EndsWith('[]') -and $typeName -match '^(?:System\.)?Nullable\[')
        }

        function Test-LcmResource {
            param($ResourceInfo)

            # JSON caches serialize ScriptBased and Binary enum members as 0 and 2.
            return $ResourceInfo.ImplementationDetail -in @('ScriptBased', 'Binary', 0, 2)
        }

        function Test-LcmProperty {
            param([string]$Name)

            return $Name -in @(
                'DependsOn', 'PsDscRunAsCredential', 'PSComputerName', 'PSShowComputerName',
                'RunspaceId', 'ModuleName', 'ModuleVersion', 'ResourceId', 'SourceInfo', 'ConfigurationName'
            )
        }

        function ConvertTo-ResourceState {
            param(
                $State,
                $Properties,
                [bool]$ExcludeLcmProperties,
                $KeyValues
            )

            $canonicalState = @{}
            $stateProperties = @(if ($State -is [System.Collections.IDictionary]) { $State.PSBase.Keys } else { $State.PSObject.Properties.Name })
            if ($ExcludeLcmProperties -and $null -ne $KeyValues) {
                $stateProperties += @($Properties | Where-Object {
                    ($_.IsKey -or ($null -eq $_.IsKey -and $_.IsMandatory)) -and $_.Name -notin $stateProperties
                } | Select-Object -ExpandProperty Name)
            }
            foreach ($name in $stateProperties) {
                if ($ExcludeLcmProperties -and (Test-LcmProperty -Name $name)) {
                    continue
                }
                if ($State -is [System.Collections.IDictionary]) {
                    $value = $State[$name]
                } else {
                    $value = $State.$name
                }
                $property = $Properties | Where-Object -Property Name -EQ $name | Select-Object -First 1
                if ($null -eq $value -and $ExcludeLcmProperties -and
                    ($property.IsKey -or ($null -eq $property.IsKey -and $property.IsMandatory))) {
                    $value = $KeyValues.$name
                }
                if ($null -eq $value -and -not $property.IsMandatory -and -not (Test-PropertyAllowsNull -Property $property)) {
                    continue
                }
                if ($value -is [array]) {
                    $value = @($value | ForEach-Object {
                        if ($_ -is [System.Enum]) { $_.ToString() } else { ,$_ }
                    })
                } elseif ($value -is [System.Enum]) {
                    $value = $value.ToString()
                }
                $propertyName = if ($property) { $property.Name } else { $name }
                $canonicalState[(ConvertTo-CanonicalPropertyName -Name $propertyName)] = $value
            }
            return $canonicalState
        }

        function ConvertTo-PropertySchema {
            [CmdletBinding()]
            param(
                [string]$PropertyType,
                [string[]]$Values,
                [bool]$AllowNull,
                [bool]$IsClass,
                [bool]$IsEnum,
                [switch]$ForOutput,
                [bool]$IgnoreCase = $true,
                [bool]$HasValidateSet = $true
            )

            # Windows PowerShell metadata can wrap type names in brackets.
            $typeName = $PropertyType -replace '^\[(.*)\]$', '$1'
            if ($AllowNull -and -not $ForOutput -and $HasValidateSet -and $Values.Count -gt 0) {
                if ($typeName.EndsWith('[]') -or $typeName -match '^(?:System\.)?Nullable\[') {
                    $AllowNull = $false
                } else {
                    $nullType = [System.Management.Automation.PSTypeName]::new($typeName).Type
                    if ($null -eq $nullType -and $IsEnum) {
                        Write-Warning -Message "Cannot resolve null conversion for enum '$PropertyType'. PowerShell will validate this constraint."
                    } else {
                        $AllowNull = $false
                        if ($nullType -and ($nullType.IsPrimitive -or $nullType.IsEnum -or
                            $nullType -in @([string], [decimal], [datetime], [datetimeoffset], [guid], [timespan]))) {
                            try {
                                $convertedNull = [System.Management.Automation.LanguagePrimitives]::ConvertTo($null, $nullType)
                                if ($null -ne $convertedNull) {
                                    $AllowNull = if ($IgnoreCase) { $Values -contains [string]$convertedNull } else { $Values -ccontains [string]$convertedNull }
                                }
                            } catch [System.Management.Automation.PSInvalidCastException] {
                                # Some value types reject null before validation runs.
                                $AllowNull = $false
                            }
                        }
                    }
                }
            }
            if ($typeName.EndsWith('[]')) {
                $elementType = $typeName.Substring(0, $typeName.Length - 2)
                $itemSchema = ConvertTo-PropertySchema -PropertyType $elementType -Values $Values -IsClass $IsClass -IsEnum $IsEnum -ForOutput:$ForOutput -IgnoreCase $IgnoreCase -HasValidateSet $HasValidateSet -AllowNull ($elementType -match '^(?:System\.)?Nullable\[.*\]$')
                $arraySchema = @{
                    type = if ($AllowNull) { @('array', 'null') } else { 'array' }
                    items = $itemSchema
                }
                if ($itemSchema.writeOnly) { $arraySchema.writeOnly = $true }
                return $arraySchema
            }
            $typeName = $typeName -replace '^(?:System\.)?Nullable\[(.*)\]$', '$1'

            $schema = switch -Regex ($typeName -replace '^System\.', '') {
                '^(string|char|datetime|datetimeoffset|guid|uri)$' {
                    @{ type = 'string' }
                    break
                }
                '^(securestring|security\.securestring)$' {
                    @{ type = if ($ForOutput) { 'object' } else { 'string' }; writeOnly = $true }
                    break
                }
                '^(timespan|version)$' {
                    # These accept string input but serialize as objects in resource output.
                    @{ type = @('string', 'object') }
                    break
                }
                '^(bool|boolean)$' {
                    @{ type = 'boolean' }
                    break
                }
                '^(byte|sbyte|short|ushort|int|uint|long|ulong|int16|uint16|int32|uint32|int64|uint64)$' {
                    @{ type = 'integer' }
                    break
                }
                '^(float|single|double|decimal)$' {
                    @{ type = 'number' }
                    break
                }
                '^(hashtable|collections\.hashtable|pscredential|management\.automation\.pscredential|ciminstance|microsoft\.management\.infrastructure\.ciminstance)$' {
                    $objectSchema = @{ type = 'object' }
                    if ($typeName -match '(^|\.)pscredential$') { $objectSchema.writeOnly = $true }
                    $objectSchema
                    break
                }
                default {
                    # Custom and embedded types can have resource-specific JSON representations.
                    if ($IsEnum) { @{ type = 'string' } } elseif ($IsClass) { @{ type = 'object' } } else { @{} }
                }
            }

            if ($AllowNull -and $schema.ContainsKey('type')) {
                $schema.type = @($schema.type) + 'null'
            }

            if (-not $ForOutput -and $Values.Count -gt 0) {
                if ($schema.type -contains 'integer' -or $schema.type -contains 'number') {
                    $numericValues = [System.Collections.Generic.List[decimal]]::new()
                    foreach ($value in $Values) {
                        $parsed = [decimal]0
                        if (-not [decimal]::TryParse($value, [Globalization.NumberStyles]::Number, [Globalization.CultureInfo]::InvariantCulture, [ref]$parsed)) {
                            Write-Warning -Message "Ignoring nonnumeric value map for property type '$PropertyType': '$value'. Numeric type validation is retained."
                            return $schema
                        }
                        $numericValues.Add($parsed)
                    }
                    $schema.enum = @($numericValues)
                    if ($AllowNull) { $schema.enum += $null }
                } elseif ($schema.type -contains 'boolean') {
                    $booleanValues = @(
                        foreach ($value in @($true, $false)) {
                            if (($IgnoreCase -and $Values -contains $value.ToString()) -or
                                (-not $IgnoreCase -and $Values -ccontains $value.ToString())) {
                                $value
                            }
                        }
                    )
                    if ($AllowNull) { $booleanValues += $null }
                    if ($booleanValues.Count -gt 0) {
                        $schema.enum = $booleanValues
                    } else {
                        $schema.not = @{}
                    }
                } else {
                    # Enum values provide editor completions; the pattern accepts case variants.
                    $schema.anyOf = @(@{ enum = @($Values) })
                    if ($IgnoreCase) {
                        $schema.anyOf += @{ type = 'string'; pattern = '^(?i:' + (($Values | ForEach-Object { [regex]::Escape($_) }) -join '|') + ')$' }
                    }
                    if ($AllowNull) {
                        $schema.anyOf += @{ type = 'null' }
                    }
                }
            }
            return $schema
        }

        function ConvertTo-ResourceSchema {
            [CmdletBinding()]
            param($ResourceInfo, [string]$Type)

            try {
                $propertySchemas = @{
                    '_inDesiredState' = @{ type = 'boolean'; readOnly = $true }
                }
                $outputProperties = @{
                    '_inDesiredState' = @{ type = 'boolean'; readOnly = $true }
                }
                $requiredProperties = @()
                $keyProperties = @()
                $isLcmResource = Test-LcmResource -ResourceInfo $ResourceInfo
                $incompleteMofMetadata = $isLcmResource -and $ResourceInfo.OutputSchemaComplete -ne $true
                foreach ($prop in $ResourceInfo.Properties) {
                    if ($isLcmResource -and (Test-LcmProperty -Name $prop.Name)) {
                        continue
                    }
                    $propertyName = ConvertTo-CanonicalPropertyName -Name $prop.Name
                    $allowNull = Test-PropertyAllowsNull -Property $prop
                    $isKey = $prop.IsKey -or ($null -eq $prop.IsKey -and $prop.IsMandatory)
                    $propertySchemas[$propertyName] = ConvertTo-PropertySchema -PropertyType $prop.PropertyType -Values $prop.Values -AllowNull $allowNull -IsClass ([bool]$prop.IsClass) -IsEnum ([bool]$prop.IsEnum) -IgnoreCase ($null -eq $prop.IgnoreCase -or $prop.IgnoreCase) -HasValidateSet ([bool]$prop.HasValidateSet)
                    $outputProperties[$propertyName] = ConvertTo-PropertySchema -PropertyType $prop.PropertyType -AllowNull (-not $isKey) -IsClass ([bool]$prop.IsClass) -IsEnum ([bool]$prop.IsEnum) -ForOutput
                    if ($prop.IsReadOnly) {
                        $propertySchemas[$propertyName].readOnly = $true
                        $outputProperties[$propertyName].readOnly = $true
                    }
                    if ($prop.IsMandatory -and $propertyName -notin $requiredProperties) {
                        $requiredProperties += $propertyName
                    }
                    if ($isKey -and $propertyName -notin $keyProperties) {
                        $keyProperties += $propertyName
                    }
                }
                $schema = @{
                    '$schema' = 'https://json-schema.org/draft/2020-12/schema'
                    type = 'object'
                    properties = $propertySchemas
                    additionalProperties = $false
                    writeOnly = $incompleteMofMetadata
                    'x-dsc-getRequired' = @($keyProperties)
                    'x-dsc-outputSchema' = @{
                        type = 'object'
                        properties = $outputProperties
                        required = @($keyProperties)
                        additionalProperties = $incompleteMofMetadata
                        writeOnly = $incompleteMofMetadata
                    }
                }
                if ($requiredProperties.Count -gt 0) {
                    $schema.required = @($requiredProperties)
                }
                return $schema
            } catch {
                Write-Warning -Message "Failed to generate schema for '$Type': $_"
                return @{
                    '$schema' = 'https://json-schema.org/draft/2020-12/schema'
                    type = 'object'
                    properties = @{ '_metadata' = $false }
                    writeOnly = $true
                }
            }
        }

        <#
        .SYNOPSIS
            Returns an identifier for the code that generates resource schemas.

        .DESCRIPTION
            A cache entry stores its schema together with this identifier. The identifier is the
            hash of this script, which holds every schema function, so a schema that another version
            of the adapter generated is never reused. Returns an empty string when the script can't
            be read, which disables schema caching for the listing.
        #>
        function Get-SchemaGeneratorId {
            [CmdletBinding()]
            [OutputType([string])]
            param([string]$Path)

            try {
                return (Get-FileHash -LiteralPath $Path -Algorithm SHA256 -ErrorAction Stop).Hash
            } catch {
                Write-Debug -Debug -Message "Cannot identify the schema generator '$Path': $_. Schemas are not cached."
                return ''
            }
        }

        <#
        .SYNOPSIS
            Returns the schema of a cached resource as compressed JSON.

        .DESCRIPTION
            Reuses the schema stored with the cache entry when the current adapter generated it.
            Otherwise generates the schema from the cached metadata and stores it on the entry.
            A schema that was generated with warnings isn't stored, so every listing repeats the
            warning for that resource.

        .OUTPUTS
            A hashtable with the schema JSON and whether the cache entry changed.
        #>
        function Get-ResourceSchemaJson {
            [CmdletBinding()]
            [OutputType([hashtable])]
            param(
                [Parameter(Mandatory = $true)]
                $CacheEntry,
                [string]$GeneratorId
            )

            if ($GeneratorId -and $CacheEntry.SchemaGenerator -ceq $GeneratorId -and $CacheEntry.SchemaJson) {
                return @{ Json = [string]$CacheEntry.SchemaJson; Stored = $false }
            }

            $schemaWarnings = @()
            $schema = ConvertTo-ResourceSchema -ResourceInfo $CacheEntry.DscResourceInfo -Type $CacheEntry.Type -WarningVariable schemaWarnings
            $schemaJson = $schema | ConvertTo-Json -Depth 100 -Compress
            $canStore = $GeneratorId -and $schemaWarnings.Count -eq 0 -and
                $null -ne $CacheEntry.PSObject.Properties['SchemaJson'] -and
                $null -ne $CacheEntry.PSObject.Properties['SchemaGenerator']
            if ($canStore) {
                $CacheEntry.SchemaJson = $schemaJson
                $CacheEntry.SchemaGenerator = $GeneratorId
            }
            return @{ Json = $schemaJson; Stored = [bool]$canStore }
        }

        if ($jsonInput) {
            if ($jsonInput -ne '{}') {
                $inputobj_pscustomobj = $jsonInput | ConvertFrom-Json
            }
            $new_psmodulepath = $inputobj_pscustomobj.psmodulepath
            if ($new_psmodulepath)
            {
                $env:PSModulePath = $ExecutionContext.InvokeCommand.ExpandString($new_psmodulepath)
            }
        }

        # process the operation requested to the script
        switch ($Operation) {
            'List' {
                $dscResourceCache = Invoke-DscCacheRefresh
                $schemaGeneratorId = Get-SchemaGeneratorId -Path $ScriptPath
                $schemaStored = $false
                # Resources of one module share the module lookup, which is the slowest step of a listing.
                $availableModules = @{}

                # cache was refreshed on script load
                foreach ($dscResource in $dscResourceCache) {

                    # https://learn.microsoft.com/dotnet/api/system.management.automation.dscresourceinfo
                    $DscResourceInfo = $dscResource.DscResourceInfo

                    # Provide a way for existing resources to specify their capabilities, or default to Get, Set, Test
                    # TODO: for perf, it is better to take capabilities from psd1 in Invoke-DscCacheRefresh, not by extra call to Get-Module
                    if ($DscResourceInfo.ModuleName) {
                        if (-not $availableModules.ContainsKey($DscResourceInfo.ModuleName)) {
                            $availableModules[$DscResourceInfo.ModuleName] = Get-Module -Name $DscResourceInfo.ModuleName -ListAvailable | Sort-Object -Property Version -Descending | Select-Object -First 1
                        }
                        $module = $availableModules[$DscResourceInfo.ModuleName]
                        # If the DscResourceInfo does have capabilities, use them or else use the module's capabilities
                        if ($DscResourceInfo.Capabilities) {
                            $capabilities = $DscResourceInfo.Capabilities
                        } elseif ($module.PrivateData.PSData.DscCapabilities) {

                            $capabilities = $module.PrivateData.PSData.DscCapabilities
                        } else {
                            $capabilities = @('get', 'set', 'test')
                        }
                    }

                    # this text comes directly from the resource manifest for v3 native resources
                    if ($DscResourceInfo.Description) {
                        $description = $DscResourceInfo.Description
                    }
                    elseif ($module.Description) {
                        # some modules have long multi-line descriptions. to avoid issue, use only the first line.
                        $description = ($module.Description -split '\r?\n')[0]
                    }
                    else {
                        $description = ''
                    }

                    # match adapter to version of powershell
                    if ($PSVersionTable.PSVersion.Major -le 5) {
                        if ($ResourceType) {
                            $requireAdapter = 'Microsoft.Adapter/WindowsPowerShell'
                        } else {
                            $requireAdapter = 'Microsoft.Windows/WindowsPowerShell'
                        }
                    }
                    else {
                        if ($ResourceType) {
                            $requireAdapter = 'Microsoft.Adapter/PowerShell'
                        } else {
                            $requireAdapter = 'Microsoft.DSC/PowerShell'
                        }
                    }

                    $properties = @()
                    foreach ($prop in $DscResourceInfo.Properties) {
                        if ((Test-LcmResource -ResourceInfo $DscResourceInfo) -and (Test-LcmProperty -Name $prop.Name)) {
                            continue
                        }
                        $properties += ConvertTo-CanonicalPropertyName -Name $prop.Name
                    }
                    $resourceSchema = Get-ResourceSchemaJson -CacheEntry $dscResource -GeneratorId $schemaGeneratorId
                    if ($resourceSchema.Stored) {
                        $schemaStored = $true
                    }

                    # OUTPUT dsc is expecting the following properties
                    $listedResource = [resourceOutput]@{
                        type           = $dscResource.Type
                        kind           = 'resource'
                        version        = [string]$DscResourceInfo.version
                        capabilities   = $capabilities
                        path           = $DscResourceInfo.Path
                        directory      = $DscResourceInfo.ParentPath
                        implementedAs  = $DscResourceInfo.ImplementationDetail
                        author         = $DscResourceInfo.CompanyName
                        properties     = $properties
                        requireAdapter = $requireAdapter
                        description    = $description
                    } | ConvertTo-Json -Depth 5 -Compress

                    # The schema is already JSON, so it's appended as the last member without parsing it.
                    $listedResource.Substring(0, $listedResource.Length - 1) + ',"schema":' + $resourceSchema.Json + '}'
                }

                if ($schemaStored) {
                    try {
                        $psDscAdapter.Invoke( { Save-DscResourceCache } )
                    } catch {
                        # The listing is complete without the stored schemas, the next listing generates them again.
                        Write-Warning -Message "Failed to save the generated schemas to the adapter cache: $_"
                    }
                }
            }
            { @('Get','Set','Test','Export') -contains $_ } {
                if ($ResourceType) {
                    Write-Debug -Debug -Message "Using resource type override: $ResourceType"
                    if ($ResourcePath) {
                        Write-Debug -Debug -Message "Using resource path override: $ResourcePath"
                        Import-Module -Name $ResourcePath -Global -Force -ErrorAction Stop
                    }

                    $dscResourceCache = Invoke-DscCacheRefresh -Module $ResourceType.Split('/')[0]
                    if ($null -eq $dscResourceCache) {
                        throw ("DSC resource '{0}' module not found." -f $ResourceType)
                    }
                    $resourceInfo = ($dscResourceCache | Where-Object -Property Type -EQ $ResourceType |
                        Select-Object -First 1).DscResourceInfo
                    $resourceProperties = $resourceInfo.Properties
                    $excludeLcmProperties = Test-LcmResource -ResourceInfo $resourceInfo

                    $desiredState = $psDscAdapter.invoke(   { param($jsonInput, $type) Get-DscResourceObject -jsonInput $jsonInput -type $type }, $jsonInput, $ResourceType )
                    if ($null -eq $desiredState) {
                        Write-Error 'Failed to create configuration object from provided input JSON.'
                        exit 1
                    }

                    $desiredState.Type = $ResourceType
                    $inDesiredState = $true
                    $actualState = $psDscAdapter.invoke( { param($op, $ds, $dscResourceCache) Invoke-DscOperation -Operation $op -DesiredState $ds -dscResourceCache $dscResourceCache }, $Operation, $desiredState, $dscResourceCache)
                    if ($null -eq $actualState) {
                        Write-Error -Message "Incomplete GET for resource $($desiredState.Name)"
                        exit 1
                    }
                    if ($actualState.Properties.InDesiredState -eq $false) {
                        $inDesiredState = $false
                    }

                    if ($Operation -in @('Set', 'Test')) {
                        $actualState = $psDscAdapter.Invoke( { param($ds, $dscResourceCache) Invoke-DscOperation -Operation 'Get' -DesiredState $ds -dscResourceCache $dscResourceCache }, $desiredState, $dscResourceCache)
                    }

                    if ($Operation -eq 'Export') {
                        foreach ($instance in $actualState) {
                            ConvertTo-ResourceState -State $instance -Properties $resourceProperties -ExcludeLcmProperties $excludeLcmProperties
                        }
                        exit 0
                    }
                    $result = ConvertTo-ResourceState -State $actualState.Properties -Properties $resourceProperties -ExcludeLcmProperties $excludeLcmProperties -KeyValues $inputobj_pscustomobj
                    if ($Operation -eq 'Test') {
                        $result['_inDesiredState'] = $inDesiredState
                    }
                    return $result
                }

                $desiredState = $psDscAdapter.invoke(   { param($jsonInput) Get-DscResourceObject -jsonInput $jsonInput }, $jsonInput )
                if ($null -eq $desiredState) {
                    Write-Error 'Failed to create configuration object from provided input JSON.'
                    exit 1
                }

                # only need to cache the resources that are used
                $dscResourceModules = $desiredState | ForEach-Object { $_.Type.Split('/')[0] }
                if ($null -eq $dscResourceModules) {
                    Write-Error 'Could not get list of DSC resource types from provided JSON.'
                    exit 1
                }

                # get unique module names from the desiredState input
                $moduleInput = $desiredState | Select-Object -ExpandProperty Type | Sort-Object -Unique

                # refresh the cache with the modules that are available on the system
                $dscResourceCache = Invoke-DscCacheRefresh -module $dscResourceModules

                # check if all the desired modules are in the cache
                $moduleInput | ForEach-Object {
                    if ($dscResourceCache.type -notcontains $_) {
                        Write-Error ("DSC resource '{0}' module not found." -f $_)
                        exit 1
                    }
                }

                $inDesiredState = $true
                foreach ($ds in $desiredState) {
                    # process the INPUT (desiredState) for each resource as dscresourceInfo and return the OUTPUT as actualState
                    $actualState = $psDscAdapter.invoke( { param($op, $ds, $dscResourceCache) Invoke-DscOperation -Operation $op -DesiredState $ds -dscResourceCache $dscResourceCache }, $Operation, $ds, $dscResourceCache)
                    if ($null -eq $actualState) {
                        Write-Error ("Failed to invoke operation '{0}' for resource name '{1}'." -f $Operation, $ds.Name)
                        exit 1
                    }
                    if ($null -ne $actualState.Properties -and $actualState.Properties.InDesiredState -eq $false) {
                        $inDesiredState = $false
                    }
                    $result += $actualState
                }

                # OUTPUT json to stderr for debug, and to stdout
                if ($Operation -eq 'Test') {
                    $result = @{ result = $result; _inDesiredState = $inDesiredState }
                }
                else {
                    $result = @{ result = $result }
                }
                return $result
            }
            Default {
                Write-Error 'Unsupported operation. Please use one of the following: List, Get, Set, Test, Export, ClearCache'
            }
        }

        # output format for resource list
        class resourceOutput {
            [string] $type
            [string] $kind
            [string] $version
            [string[]] $capabilities
            [string] $path
            [string] $directory
            [string] $implementedAs
            [string] $author
            [string[]] $properties
            [string] $requireAdapter
            [string] $description
        }
    }
}).AddParameter('Operation', $Operation).AddParameter('jsonInput', $jsonInput).AddParameter('ResourceType', $ResourceType).AddParameter('ResourcePath', $ResourcePath).AddParameter('ScriptRoot', $PSScriptRoot).AddParameter('ScriptPath', $PSCommandPath)

enum DscTraceLevel {
    Error
    Warn
    Info
    Debug
    Trace
}

$traceLevel = if ($env:DSC_TRACE_LEVEL) {
    try {
        [DscTraceLevel]$env:DSC_TRACE_LEVEL
    } catch {
        Write-DscTrace -Operation Warn -Message ("Invalid DSC_TRACE_LEVEL value '{0}'. Defaulting to 'Warn'." -f $env:DSC_TRACE_LEVEL) -Now
        [DscTraceLevel]::Warn
    }
} else {
    [DscTraceLevel]::Warn
}

$null = Register-ObjectEvent -SourceIdentifier 'PSAdapter.Error' -InputObject $ps.Streams.Error -EventName DataAdding -MessageData @{traceQueue=$traceQueue; hadErrors=$hadErrors} -Action {
    $traceQueue = $Event.MessageData.traceQueue
    # convert error to string since it's an ErrorRecord
    $traceQueue.Enqueue(@{ error = [string]$EventArgs.ItemAdded })
    $Event.MessageData.hadErrors.Enqueue($true)
}

if ($traceLevel -ge [DscTraceLevel]::Warn) {
    $null = Register-ObjectEvent -SourceIdentifier 'PSAdapter.Warning' -InputObject $ps.Streams.Warning -EventName DataAdding -MessageData @{traceQueue=$traceQueue} -Action {
        $traceQueue = $Event.MessageData.traceQueue
        $traceQueue.Enqueue(@{ warn = $EventArgs.ItemAdded.Message })
    }
}

if ($traceLevel -ge [DscTraceLevel]::Info) {
    $null = Register-ObjectEvent -SourceIdentifier 'PSAdapter.Information' -InputObject $ps.Streams.Information -EventName DataAdding -MessageData @{traceQueue=$traceQueue} -Action {
        $traceQueue = $Event.MessageData.traceQueue
        if ($null -ne $EventArgs.ItemAdded.MessageData) {
            $traceQueue.Enqueue(@{ info = [string]$EventArgs.ItemAdded.MessageData })
        }
    }
}

if ($traceLevel -ge [DscTraceLevel]::Debug) {
    $null = Register-ObjectEvent -SourceIdentifier 'PSAdapter.Debug' -InputObject $ps.Streams.Verbose -EventName DataAdding -MessageData @{traceQueue=$traceQueue} -Action {
        $traceQueue = $Event.MessageData.traceQueue
        # Verbose messages tend to be in large quantity and more useful to developers, so log as Debug
        $traceQueue.Enqueue(@{ debug = $EventArgs.ItemAdded.Message })
    }
}

if ($traceLevel -ge [DscTraceLevel]::Trace) {
    $null = Register-ObjectEvent -SourceIdentifier 'PSAdapter.Trace' -InputObject $ps.Streams.Debug -EventName DataAdding -MessageData @{traceQueue=$traceQueue} -Action {
        $traceQueue = $Event.MessageData.traceQueue
        # Debug messages may contain raw info, so log as Trace
        $traceQueue.Enqueue(@{ trace = $EventArgs.ItemAdded.Message })
    }
}

try {
    $asyncResult = $ps.BeginInvoke()
    while (-not $asyncResult.IsCompleted) {
        Write-TraceQueue
        Start-Sleep -Milliseconds 100
    }

    if ($ps.InvocationStateInfo.State -eq 'Failed') {
        $record  = $ps.InvocationStateInfo.Reason.ErrorRecord
        $recordException = if ($PSVersionTable.PSVersion.Major -ge 7) {
            (Get-Error $record | Out-String)
        } else {
            $record.Exception.ToString()
        }
        $message = if ($null -ne $record) {
            "Script failed with terminating error at line {0} for statement ``{1}`` - {2}" -f @(
                $record.InvocationInfo.ScriptLineNumber,
                $record.InvocationInfo.Line,
                $recordException
            )
        } else {
            "Script failed with terminating error: $($ps.InvocationStateInfo.Reason)"
        }
        Clear-EventSubscribers
        Write-TraceQueue
        Write-DscTrace -Now -Operation Error -Message $message
        exit 1
    }

    $outputCollection = $ps.EndInvoke($asyncResult)
}
catch {
    Clear-EventSubscribers
    Write-TraceQueue
    Write-DscTrace -Now -Operation Error -Message $_
    exit 1
}

if ($hadErrors.Count -gt 0) {
    Write-DscTrace -Now -Operation Debug -Message 'Errors were captured during script execution. Check previous error traces for details.'
}

Start-Sleep -Milliseconds 200  # wait a bit to ensure all events are processed before unregistering
Clear-EventSubscribers
Write-TraceQueue

$serializationDepth = if ($Operation -eq 'List') { 100 } else { 10 }
foreach ($obj in $outputCollection) {
    if ($Operation -eq 'List' -and $obj -is [string]) {
        # The List operation returns each resource as JSON, because it embeds a schema that is cached as JSON.
        $obj
    } else {
        $obj | ConvertTo-Json -Depth $serializationDepth -Compress
    }
}

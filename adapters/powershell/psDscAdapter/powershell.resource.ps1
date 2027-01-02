# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.
[CmdletBinding()]
[Diagnostics.CodeAnalysis.SuppressMessageAttribute(
    'PSUseProcessBlockForPipelineCommand',
    ''
)]
param(
    [Parameter(Mandatory = $true, Position = 0, HelpMessage = 'Operation to perform. Choose from List, Get, Set, Test, Delete, Export, ClearCache, JsonRpc.')]
    [ValidateSet('List', 'Get', 'Set', 'Test', 'Delete', 'Export', 'ClearCache', 'JsonRpc')]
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
        [AllowEmptyString()]
        [string]$Message,
        [switch]$Now
    )

    process {
    $trace = @{$Operation.ToLower() = $Message }

    if ($Now) {
        $line = $trace | ConvertTo-Json -Compress -Depth 10
        if ($script:Operation -eq 'JsonRpc') {
            # Resource stdout shares stderr and may leave a partial line.
            $line = "`n$line"
        }
        $host.ui.WriteErrorLine($line)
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

$operationScript = {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true, Position = 0, HelpMessage = 'Operation to perform. Choose from List, Get, Set, Test, Delete, Export, ClearCache.')]
        [ValidateSet('List', 'Get', 'Set', 'Test', 'Delete', 'Export', 'ClearCache')]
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
        [pscustomobject]$RpcProperties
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

        if ($PSBoundParameters.ContainsKey('RpcProperties')) {
            $inputobj_pscustomobj = $RpcProperties
        } elseif ($jsonInput) {
            if ($jsonInput -ne '{}') {
                $inputobj_pscustomobj = $jsonInput | ConvertFrom-Json
            }
        }
        $new_psmodulepath = $inputobj_pscustomobj.psmodulepath
        if ($new_psmodulepath) {
            $env:PSModulePath = $ExecutionContext.InvokeCommand.ExpandString($new_psmodulepath)
        }

        # process the operation requested to the script
        switch ($Operation) {
            'List' {
                $dscResourceCache = Invoke-DscCacheRefresh

                # cache was refreshed on script load
                foreach ($dscResource in $dscResourceCache) {

                    # https://learn.microsoft.com/dotnet/api/system.management.automation.dscresourceinfo
                    $DscResourceInfo = $dscResource.DscResourceInfo

                    # Provide a way for existing resources to specify their capabilities, or default to Get, Set, Test
                    # TODO: for perf, it is better to take capabilities from psd1 in Invoke-DscCacheRefresh, not by extra call to Get-Module
                    if ($DscResourceInfo.ModuleName) {
                        $module = Get-Module -Name $DscResourceInfo.ModuleName -ListAvailable | Sort-Object -Property Version -Descending | Select-Object -First 1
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
                    $resourceSchema = ConvertTo-ResourceSchema -ResourceInfo $DscResourceInfo -Type $dscResource.Type

                    # OUTPUT dsc is expecting the following properties
                    [resourceOutput]@{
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
                        schema         = $resourceSchema
                    }
                }
            }
            { @('Get','Set','Test','Delete','Export') -contains $_ } {
                if ($ResourceType) {
                    Write-Debug -Debug -Message "Using resource type override: $ResourceType"
                    if ($ResourcePath) {
                        Write-Debug -Debug -Message "Using resource path override: $ResourcePath"
                        Import-Module -Name $ResourcePath -Global -Force -ErrorAction Stop
                    }

                    $dscResourceCache = Invoke-DscCacheRefresh -Module $ResourceType.Split('/')[0]
                    if ($dscResourceCache.Type -notcontains $ResourceType) {
                        throw ("DSC resource '{0}' module not found." -f $ResourceType)
                    }
                    $resourceInfo = ($dscResourceCache | Where-Object -Property Type -EQ $ResourceType |
                        Select-Object -First 1).DscResourceInfo
                    $resourceProperties = $resourceInfo.Properties
                    $excludeLcmProperties = Test-LcmResource -ResourceInfo $resourceInfo

                    $desiredState = if ($PSBoundParameters.ContainsKey('RpcProperties')) {
                        $psDscAdapter.Invoke({
                            param($Properties, $Type)
                            $copy = [ordered]@{}
                            foreach ($property in $Properties.PSObject.Properties) {
                                $copy[$property.Name] = $property.Value
                            }
                            [dscResourceObject]@{ name = ''; type = $Type; properties = [pscustomobject]$copy }
                        }, $RpcProperties, $ResourceType)
                    } else {
                        $psDscAdapter.Invoke({ param($jsonInput, $type) Get-DscResourceObject -jsonInput $jsonInput -type $type }, $jsonInput, $ResourceType)
                    }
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
                    if ($Operation -eq 'Delete') {
                        # the delete operation returns no data
                        return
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
                        return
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
                Write-Error 'Unsupported operation. Please use one of the following: List, Get, Set, Test, Delete, Export, ClearCache'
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
            [hashtable] $schema
        }
    }
}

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

function Format-InvocationFailure {
    param($Reason)

    $record = $Reason.ErrorRecord
    if ($null -eq $record) {
        return "Script failed with terminating error: $Reason"
    }
    $recordException = if ($PSVersionTable.PSVersion.Major -ge 7) {
        Get-Error $record | Out-String
    } else {
        $record.Exception.ToString()
    }
    "Script failed with terminating error at line {0} for statement ``{1}`` - {2}" -f @(
        $record.InvocationInfo.ScriptLineNumber, $record.InvocationInfo.Line, $recordException
    )
}

function Invoke-DscRpcOperation {
    param($RequestParams, [hashtable]$Response)

    $operationName = $RequestParams.operation
    $executionType = $RequestParams.executionType
    $typeName = $RequestParams.resourceType
    $target = $RequestParams.context.targetResource
    $properties = $RequestParams.properties

    if ($RequestParams -isnot [pscustomobject] -or $operationName -isnot [string] -or
        $operationName -cnotin @('get', 'set', 'test', 'delete', 'export') -or
        $executionType -isnot [string] -or $executionType -cne 'actual' -or
        $typeName -isnot [string] -or $typeName -notmatch '^[^/]+/[^/]+$' -or
        $target -isnot [pscustomobject] -or $target.type -isnot [string] -or $typeName -ine $target.type -or
        ($null -ne $target.path -and $target.path -isnot [string]) -or
        ($null -ne $properties -and $properties -isnot [pscustomobject])) {
        $Response.error = @{ code = -32602; message = 'Invalid or unsupported PowerShell adapter invocation.' }
        return
    }

    $previousEnvironment = [Environment]::GetEnvironmentVariables()
    $previousDirectory = [Environment]::CurrentDirectory
    # Keep module imports and process-wide changes from carrying over to the next invocation.
    $worker = [PowerShell]::Create()
    $streamOffsets = @{}
    $streams = [ordered]@{
        Error = $worker.Streams.Error
        Warn = $worker.Streams.Warning
        Info = $worker.Streams.Information
        Debug = $worker.Streams.Verbose
        Trace = $worker.Streams.Debug
    }
    function Write-WorkerTrace {
        foreach ($level in $streams.Keys) {
            if ($traceLevel -lt [DscTraceLevel]$level) {
                continue
            }
            $stream = $streams[$level]
            $count = $stream.Count
            for ($index = [int]$streamOffsets[$level]; $index -lt $count; $index++) {
                $record = $stream[$index]
                $message = switch ($level) {
                    Error { [string]$record }
                    Info { [string]$record.MessageData }
                    default { $record.Message }
                }
                if ($null -ne $message) {
                    Write-DscTrace -Now -Operation $level -Message $message
                }
            }
            $streamOffsets[$level] = $count
        }
    }

    try {
        $arguments = @{
            Operation = $operationName
            ResourceType = $typeName
            ScriptRoot = $PSScriptRoot
            RpcProperties = $(if ($null -eq $properties) { [pscustomobject]@{} } else { $properties })
        }
        # Windows PowerShell resolves the resource through its own DSC discovery and module path.
        if ($PSVersionTable.PSVersion.Major -ge 7) {
            $arguments.ResourcePath = $target.path
        }
        $null = $worker.AddScript($operationScript).AddParameters($arguments)
        $pending = $worker.BeginInvoke()
        while (-not $pending.AsyncWaitHandle.WaitOne(50)) {
            Write-WorkerTrace
        }
        if ($worker.InvocationStateInfo.State -eq 'Failed') {
            throw (Format-InvocationFailure $worker.InvocationStateInfo.Reason)
        }
        $items = $worker.EndInvoke($pending)
        if ($operationName -ceq 'export') {
            $Response.result = @($items)
        } elseif ($operationName -ceq 'delete') {
            # the delete operation returns no data
            $Response.result = $null
        } elseif ($items.Count -eq 1) {
            $Response.result = $items[0]
        } else {
            throw "Expected a single state object from the '$operationName' operation."
        }
    } catch {
        Write-DscTrace -Now -Operation Error -Message $_
        $Response.error = @{ code = -32000; message = 'PowerShell adapted resource operation failed. See adapter diagnostics.' }
    } finally {
        Write-WorkerTrace
        $worker.Dispose()
        $currentEnvironment = [Environment]::GetEnvironmentVariables()
        foreach ($key in $currentEnvironment.Keys) {
            if (-not $previousEnvironment.ContainsKey($key)) {
                [Environment]::SetEnvironmentVariable($key, $null)
            }
        }
        foreach ($key in $previousEnvironment.Keys) {
            if ($currentEnvironment[$key] -cne $previousEnvironment[$key]) {
                [Environment]::SetEnvironmentVariable($key, $previousEnvironment[$key])
            }
        }
        if ([Environment]::CurrentDirectory -cne $previousDirectory) {
            [Environment]::CurrentDirectory = $previousDirectory
        }
    }
}

function ConvertTo-RpcResourceJson {
    param($Value)

    ConvertTo-Json -InputObject $Value -Compress -Depth 10 -WarningAction SilentlyContinue -WarningVariable serializationWarning
    if ($traceLevel -ge [DscTraceLevel]::Warn) {
        foreach ($warning in $serializationWarning) {
            Write-DscTrace -Now -Operation Warn -Message $warning.Message
        }
    }
}

function Start-DscJsonRpc {
    $ErrorActionPreference = 'Stop'
    # Reserve the protocol pipes for the server, including when a resource starts a native command.
    Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.IO;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;

public sealed class DscAdapterRpcStreams : IDisposable
{
    [DllImport("libc", SetLastError = true)] private static extern int dup(int fd);
    [DllImport("libc", SetLastError = true)] private static extern int dup2(int source, int destination);
    [DllImport("libc", SetLastError = true)] private static extern int ioctl(int fd, UIntPtr request);
    [DllImport("kernel32.dll", SetLastError = true)] private static extern IntPtr GetStdHandle(int id);
    [DllImport("kernel32.dll", SetLastError = true)] private static extern bool SetStdHandle(int id, IntPtr handle);
    [DllImport("kernel32.dll", SetLastError = true)] private static extern bool GetHandleInformation(IntPtr handle, out uint flags);
    [DllImport("kernel32.dll", SetLastError = true)] private static extern bool SetHandleInformation(IntPtr handle, uint mask, uint flags);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, ExactSpelling = true, SetLastError = true)]
    private static extern SafeFileHandle CreateFileW(string path, uint access, int share, IntPtr security, int mode, int flags, IntPtr template);
    [DllImport("kernel32.dll")] private static extern IntPtr GetCurrentProcess();
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool DuplicateHandle(IntPtr source, IntPtr handle, IntPtr target,
        out SafeFileHandle duplicate, uint access, bool inherit, uint options);
    [DllImport("kernelbase.dll")] private static extern bool CompareObjectHandles(IntPtr first, IntPtr second);
    [DllImport("kernel32.dll")] private static extern int PssCaptureSnapshot(IntPtr process, int flags, int contextFlags, out IntPtr snapshot);
    [DllImport("kernel32.dll")] private static extern int PssFreeSnapshot(IntPtr process, IntPtr snapshot);
    [DllImport("kernel32.dll")] private static extern int PssWalkMarkerCreate(IntPtr allocator, out IntPtr marker);
    [DllImport("kernel32.dll")] private static extern int PssWalkMarkerFree(IntPtr marker);
    [DllImport("kernel32.dll")] private static extern int PssWalkSnapshot(IntPtr snapshot, int informationClass,
        IntPtr marker, out PssHandleEntry entry, int bufferLength);

    [StructLayout(LayoutKind.Sequential)]
    private struct PssHandleEntry
    {
        public IntPtr Handle;
        public uint Flags, ObjectType;
        public System.Runtime.InteropServices.ComTypes.FILETIME CaptureTime;
        public uint Attributes, GrantedAccess, HandleCount, PointerCount, PagedPoolCharge, NonPagedPoolCharge;
        public System.Runtime.InteropServices.ComTypes.FILETIME CreationTime;
        public ushort TypeNameLength;
        public IntPtr TypeName;
        public ushort ObjectNameLength;
        public IntPtr ObjectName;
        public PssHandleTypeInformation TypeSpecificInformation;
    }

    [StructLayout(LayoutKind.Explicit)]
    private struct PssHandleTypeInformation
    {
        // Thread determines the union size; Section preserves LARGE_INTEGER alignment.
        [FieldOffset(0)] public PssThreadInformation Thread;
        [FieldOffset(0)] public PssSectionInformation Section;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct PssThreadInformation
    {
        public uint ExitStatus;
        public IntPtr TebBaseAddress;
        public uint ProcessId, ThreadId;
        public UIntPtr AffinityMask;
        public int Priority, BasePriority;
        public IntPtr Win32StartAddress;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct PssSectionInformation
    {
        public IntPtr BaseAddress;
        public uint AllocationAttributes;
        public long MaximumSize;
    }

    private readonly bool windows = Environment.OSVersion.Platform == PlatformID.Win32NT;
    private SafeFileHandle inputHandle, outputHandle, nullHandle;
    private Stream nullStream;
    private IntPtr originalInput, originalOutput;
    private bool inputReplaced, outputReplaced;
    public Stream Input { get; private set; }
    public Stream Output { get; private set; }

    private static void Check(bool success)
    {
        if (!success) throw new Win32Exception(Marshal.GetLastWin32Error());
    }

    private static SafeFileHandle CopyUnixHandle(int descriptor, bool macOS)
    {
        int copy = dup(descriptor);
        Check(copy >= 0);
        var handle = new SafeFileHandle(new IntPtr(copy), true);
        // FIOCLEX needs no variadic argument, including on Apple Silicon.
        uint closeOnExec = macOS ? 0x20006601u : 0x5451u;
        if (ioctl(copy, new UIntPtr(closeOnExec)) != 0) {
            var error = new Win32Exception(Marshal.GetLastWin32Error());
            handle.Dispose();
            throw error;
        }
        return handle;
    }

    private static void PreventPipeHandleInheritance(IntPtr process, IntPtr input, IntPtr output)
    {
        // Windows PowerShell can retain inheritable aliases of the startup handles.
        const int CaptureHandles = 4;
        const int WalkHandles = 2;
        const int NoMoreItems = 259;
        IntPtr snapshot;
        int error = PssCaptureSnapshot(process, CaptureHandles, 0, out snapshot);
        if (error != 0) throw new Win32Exception(error);
        try {
            IntPtr marker;
            error = PssWalkMarkerCreate(IntPtr.Zero, out marker);
            if (error != 0) throw new Win32Exception(error);
            try {
                int entrySize = Marshal.SizeOf(typeof(PssHandleEntry));
                PssHandleEntry entry;
                while ((error = PssWalkSnapshot(snapshot, WalkHandles, marker, out entry, entrySize)) == 0) {
                    uint flags;
                    if (GetHandleInformation(entry.Handle, out flags) && (flags & 1) != 0 &&
                        (CompareObjectHandles(entry.Handle, input) || CompareObjectHandles(entry.Handle, output)))
                        Check(SetHandleInformation(entry.Handle, 1, 0));
                }
                if (error != NoMoreItems) throw new Win32Exception(error);
            } finally { PssWalkMarkerFree(marker); }
        } finally { PssFreeSnapshot(process, snapshot); }
    }

    public DscAdapterRpcStreams(bool macOS)
    {
        try {
            if (windows) {
                originalInput = GetStdHandle(-10);
                originalOutput = GetStdHandle(-11);
                IntPtr self = GetCurrentProcess();
                Check(DuplicateHandle(self, originalInput, self, out inputHandle, 0, false, 2));
                Check(DuplicateHandle(self, originalOutput, self, out outputHandle, 0, false, 2));
                PreventPipeHandleInheritance(self, originalInput, originalOutput);
                Input = new FileStream(inputHandle, FileAccess.Read);
                Output = new FileStream(outputHandle, FileAccess.Write);
                nullHandle = CreateFileW("NUL", 0x80000000, 3, IntPtr.Zero, 3, 0, IntPtr.Zero);
                Check(!nullHandle.IsInvalid);
                Check(SetHandleInformation(nullHandle.DangerousGetHandle(), 1, 1));
                Check(SetStdHandle(-10, nullHandle.DangerousGetHandle()));
                inputReplaced = true;
                Check(SetStdHandle(-11, GetStdHandle(-12)));
                outputReplaced = true;
            } else {
                inputHandle = CopyUnixHandle(0, macOS);
                outputHandle = CopyUnixHandle(1, macOS);
                Input = new FileStream(inputHandle, FileAccess.Read);
                Output = new FileStream(outputHandle, FileAccess.Write);
                var device = File.OpenRead("/dev/null");
                nullStream = device;
                Check(dup2(device.SafeFileHandle.DangerousGetHandle().ToInt32(), 0) >= 0);
                Check(dup2(2, 1) >= 0);
            }
        } catch {
            Dispose();
            throw;
        }
    }

    public void Dispose()
    {
        if (windows) {
            if (inputReplaced) SetStdHandle(-10, originalInput);
            if (outputReplaced) SetStdHandle(-11, originalOutput);
        } else {
            if (inputHandle != null) dup2(inputHandle.DangerousGetHandle().ToInt32(), 0);
            if (outputHandle != null) dup2(outputHandle.DangerousGetHandle().ToInt32(), 1);
        }
        if (Input != null) Input.Dispose();
        if (Output != null) Output.Dispose();
        if (inputHandle != null) inputHandle.Dispose();
        if (outputHandle != null) outputHandle.Dispose();
        if (nullStream != null) nullStream.Dispose();
        if (nullHandle != null) nullHandle.Dispose();
    }
}
'@
    $streams = [DscAdapterRpcStreams]::new([bool]$IsMacOS)
    $encoding = [Text.UTF8Encoding]::new($false, $true)
    $reader = [IO.StreamReader]::new($streams.Input, $encoding, $false, 4096, $true)
    $writer = [IO.StreamWriter]::new($streams.Output, $encoding, 4096, $true)
    $writer.AutoFlush = $true
    $writer.NewLine = "`n"
    $previousInput = [Console]::In
    $previousOutput = [Console]::Out
    [Console]::SetIn([IO.TextReader]::Null)
    [Console]::SetOut([Console]::Error)

    $state = 'uninitialized'
    try {
        while ($null -ne ($line = $reader.ReadLine())) {
            $response = @{ jsonrpc = '2.0'; id = $null }
            try {
                $request = ConvertFrom-Json -InputObject $line
            } catch {
                $response.error = @{ code = -32700; message = 'Invalid JSON.' }
                $writer.WriteLine((ConvertTo-Json -InputObject $response -Compress))
                continue
            }

            $hasId = $request -is [pscustomobject] -and $null -ne $request.PSObject.Properties['id']
            if ($line -notmatch '^\s*\{' -or $request -isnot [pscustomobject] -or
                $request.jsonrpc -isnot [string] -or $request.jsonrpc -cne '2.0' -or
                $request.method -isnot [string] -or
                ($hasId -and $request.id -isnot [long] -and $request.id -isnot [int]) -or
                $null -ne $request.PSObject.Properties['result'] -or $null -ne $request.PSObject.Properties['error']) {
                $response.error = @{ code = -32600; message = 'Invalid JSON-RPC request.' }
            } elseif (-not $hasId) {
                if ($request.method -ceq 'exit') {
                    if ($state -ne 'shutdown') {
                        throw 'JSON-RPC exit received before shutdown.'
                    }
                    return
                }
                continue
            } else {
                $response.id = $request.id
                switch -CaseSensitive ($request.method) {
                    'initialize' {
                        $versions = $request.params.protocolVersions
                        if ($state -ne 'uninitialized') {
                            $response.error = @{ code = -32600; message = 'JSON-RPC is already initialized.' }
                        } elseif ($versions -isnot [array] -or 1 -notin $versions -or
                            @($versions | Where-Object { ($_ -isnot [int] -and $_ -isnot [long]) -or $_ -lt 0 }).Count -gt 0) {
                            $response.error = @{ code = -32602; message = 'JSON-RPC protocol version 1 is required.' }
                        } else {
                            $state = 'running'
                            $response.result = @{ protocolVersion = 1 }
                        }
                    }
                    { $_ -cin @('dsc_invoke', 'shutdown') } {
                        if ($state -ne 'running') {
                            $response.error = @{ code = -32600; message = 'JSON-RPC is not running.' }
                        } elseif ($_ -ceq 'dsc_invoke') {
                            Invoke-DscRpcOperation -RequestParams $request.params -Response $response
                        } else {
                            $state = 'shutdown'
                            $response.result = $null
                        }
                    }
                    default {
                        $response.error = @{ code = -32601; message = 'Unknown JSON-RPC method.' }
                    }
                }
            }
            try {
                if ($hasId -and $request.method -ceq 'dsc_invoke' -and $response.ContainsKey('result')) {
                    # Serialize resource states at the same depth as the executable transport, before wrapping them.
                    $resultJson = if ($request.params.operation -ceq 'export') {
                        $instances = foreach ($instance in $response.result) {
                            ConvertTo-RpcResourceJson $instance
                        }
                        '[' + ($instances -join ',') + ']'
                    } else {
                        ConvertTo-RpcResourceJson $response.result
                    }
                    $serialized = '{{"jsonrpc":"2.0","id":{0},"result":{1}}}' -f $response.id, $resultJson
                } else {
                    $serialized = ConvertTo-Json -InputObject $response -Compress
                }
            } catch {
                Write-DscTrace -Now -Operation Error -Message $_
                $serialized = ConvertTo-Json -Compress -InputObject @{
                    jsonrpc = '2.0'; id = $response.id
                    error = @{ code = -32603; message = 'Failed to serialize the PowerShell adapter response.' }
                }
            }
            $writer.WriteLine($serialized)
        }
        throw 'JSON-RPC input closed before exit.'
    } finally {
        [Console]::SetIn($previousInput)
        [Console]::SetOut($previousOutput)
        $reader.Dispose()
        $writer.Dispose()
        $streams.Dispose()
    }
}

if ($Operation -eq 'JsonRpc') {
    try {
        Start-DscJsonRpc
    } catch {
        Write-DscTrace -Now -Operation Error -Message $_
        exit 1
    }
    return
}

$ps = [PowerShell]::Create().AddScript($operationScript).AddParameter('Operation', $Operation).AddParameter('jsonInput', $jsonInput).AddParameter('ResourceType', $ResourceType).AddParameter('ResourcePath', $ResourcePath).AddParameter('ScriptRoot', $PSScriptRoot)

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
        $message = Format-InvocationFailure $ps.InvocationStateInfo.Reason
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
    $obj | ConvertTo-Json -Depth $serializationDepth -Compress
}

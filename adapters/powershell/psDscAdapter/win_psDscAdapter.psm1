# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

$global:ProgressPreference = 'SilentlyContinue'
$ErrorActionPreference = 'Stop'
$script:CurrentCacheSchemaVersion = 9

trap {
    Write-Error -Message ($_ | Format-List -Force | Out-String)
}

# if the version of PowerShell is greater than 5, import the PSDesiredStateConfiguration module
# this is necessary because the module is not included in the PowerShell 7.0+ releases;
# In Windows PowerShell, we should always use version 1.1 that ships in Windows.
if ($PSVersionTable.PSVersion.Major -gt 5) {
    $m = Get-Module PSDesiredStateConfiguration -ListAvailable | Sort-Object -Descending | Select-Object -First 1
    if (-not $m) {
        throw "PSDesiredStateConfiguration module not found. Please install PSDesiredStateConfiguration from PowerShell Gallery or ensure it is available in the PSModulePath."
    }
    Import-Module $m -Force
} else {
    $env:PSModulePath = "$env:windir\System32\WindowsPowerShell\v1.0\Modules;$env:PSModulePath"
    Import-Module -Name 'PSDesiredStateConfiguration' -RequiredVersion '1.1' -Force -ErrorAction stop -ErrorVariable importModuleError
    if (-not [string]::IsNullOrEmpty($importModuleError)) {
        Write-Error -Message "Could not import PSDesiredStateConfiguration 1.1 in Windows PowerShell. $importModuleError"
    }
}

function ConvertTo-SemanticVersionString {
    [cmdletbinding()]
    param([version]$version)

    $patch = if ($version.Build -ne -1) { $version.Build } else { 0 }

    "{0}.{1}.{2}" -f @(
        $version.Major,
        $version.Minor,
        $patch
    )
}

function Merge-MofPropertyMetadata {
    param($Properties, $CimProperties)

    foreach ($property in $Properties) {
        $cimProperty = $CimProperties | Where-Object -Property Name -EQ $property.Name | Select-Object -First 1
        [pscustomobject]@{
            Name = $property.Name
            PropertyType = $property.PropertyType
            IsMandatory = $property.IsMandatory
            IsKey = if ($cimProperty) { [bool]$cimProperty.Qualifiers['Key'].Value } else { $property.IsMandatory }
            Values = $property.Values
        }
    }
    foreach ($property in $CimProperties) {
        if ($Properties.Name -contains $property.Name -or
            -not $property.Qualifiers['Read'].Value -or $property.Qualifiers['Write'].Value) {
            continue
        }
        $typeName = [string]$property.CimType
        $isArray = $typeName.EndsWith('Array')
        $typeName = switch ($typeName -replace 'Array$', '') {
            'SInt8' { 'sbyte' }
            'SInt16' { 'short' }
            'SInt32' { 'int' }
            'SInt64' { 'long' }
            'UInt8' { 'byte' }
            'Real32' { 'single' }
            'Real64' { 'double' }
            'Char16' { 'char' }
            'Instance' { 'CimInstance' }
            'Reference' { 'CimInstance' }
            default { $_ }
        }
        if ($property.Qualifiers['EmbeddedInstance'].Value -eq 'MSFT_Credential') {
            $typeName = 'PSCredential'
        }
        [pscustomobject]@{
            Name = $property.Name
            PropertyType = $typeName + $(if ($isArray) { '[]' })
            IsMandatory = $false
            IsKey = $false
            IsReadOnly = $true
            Values = @()
        }
    }
}

<# public function Invoke-DscCacheRefresh
.SYNOPSIS
    This function caches the results of the Get-DscResource call to optimize performance.

.DESCRIPTION
    This function is designed to improve the performance of DSC operations by caching the results of the Get-DscResource call.
    By storing the results, subsequent calls to Get-DscResource can retrieve the cached data instead of making a new call each time.
    This can significantly speed up operations that need to repeatedly access DSC resources.

.EXAMPLE
    Invoke-DscCacheRefresh -Module "PSDesiredStateConfiguration"
#>
function Invoke-DscCacheRefresh {
    [CmdletBinding(HelpUri = '')]
    param(
        [Parameter(ValueFromPipeline = $true, ValueFromPipelineByPropertyName = $true)]
        [Object[]]
        $Module
    )

    process {
        $refreshCache = $false
        $namedModules = [System.Collections.Generic.List[Object]]::new()
        $cacheFilePath = Join-Path $env:LocalAppData "dsc\WindowsPSAdapterCache.json"

        # Repair PSModulePath to not contain empty entries
        Repair-ValidPSModulePath

        if (Test-Path $cacheFilePath) {
            Write-Verbose -Verbose -Message "Reading from Get-DscResource cache file $cacheFilePath"

            $cache = Get-Content -Raw $cacheFilePath | ConvertFrom-Json
            if ($cache.CacheSchemaVersion -ne $script:CurrentCacheSchemaVersion) {
                $refreshCache = $true
                $msg = "Incompatible version of cache in file '{0}' (expected '{1}')" -f @(
                    $cache.CacheSchemaVersion
                    $script:CurrentCacheSchemaVersion
                )
                Write-Verbose -Verbose -Message $msg
            } else {
                $dscResourceCacheEntries = $cache.ResourceCache

                if ($dscResourceCacheEntries.Count -eq 0) {
                    # if there is nothing in the cache file - refresh cache
                    $refreshCache = $true
                    Write-Debug -Debug -Message "Filtered DscResourceCache cache is empty"
                } else {
                    Write-Debug -Debug -Message "Checking cache for stale PSModulePath"
                    $m = $env:PSModulePath.Split([IO.Path]::PathSeparator, [System.StringSplitOptions]::RemoveEmptyEntries) | ForEach-Object { Get-ChildItem -Directory -Path $_ -Depth 1 -ErrorAction Ignore }

                    $hs_cache = [System.Collections.Generic.HashSet[string]]($cache.PSModulePaths)
                    $hs_live = [System.Collections.Generic.HashSet[string]]($m.FullName)
                    $hs_cache.SymmetricExceptWith($hs_live)
                    $diff = $hs_cache

                    Write-Debug -Debug -Message "PSModulePath diff '$diff'"
                    # TODO: Optimise for named module refresh
                    if ($diff.Count -gt 0) {
                        $refreshCache = $true
                    }

                    if (-not $refreshCache) {
                        Write-Debug -Debug -Message "Checking cache for stale entries"

                        foreach ($cacheEntry in $dscResourceCacheEntries) {

                            foreach ($cacheEntryItem in $cacheEntry.LastWriteTimes.PSObject.Properties) {

                                if (Test-Path $cacheEntryItem.Name) {
                                    $file_LastWriteTime = (Get-Item $cacheEntryItem.Name).LastWriteTime.ToFileTime()
                                    $cache_LastWriteTime = [long]$cacheEntryItem.Value

                                    if ($file_LastWriteTime -ne $cache_LastWriteTime) {
                                        Write-Debug -Debug -Message "Detected stale cache entry '$($cacheEntryItem.Name)'"
                                        $namedModules.Add($cacheEntry.DscResourceInfo.ModuleName)
                                        break
                                    }
                                } else {
                                    Write-Debug -Debug -Message "Detected non-existent cache entry '$($cacheEntryItem.Name)'"
                                    $namedModules.Add($cacheEntry.DscResourceInfo.ModuleName)
                                    break
                                }
                            }
                        }
                    }
                    if ($namedModules.Count -gt 0) {
                        $refreshCache = $true
                        if ($null -ne $Module) {
                            $namedModules.AddRange(@($Module))
                        }
                        $namedModules = $namedModules | Sort-Object -Unique
                        Write-Debug -Debug -Message "Module list: $($namedModules -join ', ')"
                    }
                }
            }
        } else {
            Write-Verbose -Verbose -Message "Cache file not found '$cacheFilePath'"
            $refreshCache = $true
        }

        if ($refreshCache) {
            Write-Verbose -Verbose -Message "Constructing Get-DscResource cache"

            # create a list object to store cache of Get-DscResource
            $dscResourceCacheEntries = [System.Collections.Generic.List[dscResourceCacheEntry]]::new()

            # improve by performance by having the option to only get details for named modules
            # workaround for File and SignatureValidation resources that ship in Windows
            Write-Debug -Debug -Message "Named module count: $($namedModules.Count)"
            if ($namedModules.Count -gt 0) {
                Write-Debug -Debug -Message "Modules specified, getting DSC resources from modules: $($namedModules -join ', ')"
                $DscResources = [System.Collections.Generic.List[Object]]::new()
                $Modules = [System.Collections.Generic.List[Object]]::new()
                $filteredResources = @()
                foreach ($m in $namedModules) {
                    Write-Debug -Debug -Message "Getting DSC resources for module '$($m | Out-String)'"
                    $DscResources.AddRange(@(Get-DscResource -Module $m))
                    $Modules.AddRange(@(Get-Module -Name $m -ListAvailable))
                }

                if ('PSDesiredStateConfiguration' -in $namedModules -and $PSVersionTable.PSVersion.Major -le 5 ) {
                    # the resources in Windows should only load in Windows PowerShell
                    # workaround: the binary modules don't have a module name, so we have to special case File and SignatureValidation resources that ship in Windows
                    $DscResources.AddRange(@(Get-DscResource | Where-Object -Property ParentPath -eq "$env:windir\system32\Configuration\BaseRegistration"))
                    $filteredResources = @(
                        'PSDesiredStateConfiguration/File'
                        'PSDesiredStateConfiguration/SignatureValidation'
                    )
                }
                # Grab all DSC resources to filter out of the cache
                $filteredResources += $dscResources | Where-Object -Property ModuleName -NE $null | ForEach-Object { [System.String]::Concat($_.ModuleName, '/', $_.Name) }
                # Exclude the one module that was passed in as a parameter
                $existingDscResourceCacheEntries = @($cache.ResourceCache | Where-Object -Property Type -NotIn $filteredResources)
            } else {
                Write-Debug -Debug -Message "No modules specified, getting all DSC resources"
                $DscResources = Get-DscResource
                $Modules = Get-Module -ListAvailable
            }

            $psdscVersion = Get-Module PSDesiredStateConfiguration | Sort-Object -descending | Select-Object -First 1 | ForEach-Object Version

            foreach ($dscResource in $DscResources) {
                # resources that shipped in Windows should only be used with Windows PowerShell
                if ($dscResource.ParentPath -like "$env:windir\System32\*" -and $PSVersionTable.PSVersion.Major -gt 5) {
                    continue
                }

                # we can't run this check in PSDesiredStateConfiguration 1.1 because the property doesn't exist
                if ( $psdscVersion -ge '2.0.7' ) {
                    # only support known dscResourceType
                    if ([dscResourceType].GetEnumNames() -notcontains $dscResource.ImplementationDetail) {
                        Write-Warning -Message "Implementation detail not found: $($dscResource.ImplementationDetail)"
                        continue
                    }
                }

                # workaround: if the resource does not have a module name, get it from parent path
                # workaround: modulename is not settable, so clone the object without being read-only
                # workaround: we have to special case File and SignatureValidation resources that ship in Windows
                $binaryBuiltInModulePaths = @(
                    "$env:windir\system32\Configuration\Schema\MSFT_FileDirectoryConfiguration"
                    "$env:windir\system32\Configuration\BaseRegistration"
                )
                $DscResourceInfo = [DscResourceInfo]::new()
                $dscResource.PSObject.Properties | ForEach-Object -Process {
                    if ($null -ne $_.Value) {
                        # Handle version specially to munge as semantic version
                        if ($_.Name -eq 'Version') {
                            $DscResourceInfo.$($_.Name) = ConvertTo-SemanticVersionString $_.Value
                        } else {
                            $DscResourceInfo.$($_.Name) = $_.Value
                        }
                    } else {
                        $DscResourceInfo.$($_.Name) = ''
                    }
                }

                if ($dscResource.ModuleName) {
                    $moduleName = $dscResource.ModuleName
                } elseif ($binaryBuiltInModulePaths -contains $dscResource.ParentPath) {
                    $moduleName = 'PSDesiredStateConfiguration'
                    $DscResourceInfo.Module = 'PSDesiredStateConfiguration'
                    $DscResourceInfo.ModuleName = 'PSDesiredStateConfiguration'
                    $DscResourceInfo.CompanyName = 'Microsoft Corporation'
                    $DscResourceInfo.Version = '1.0.0'
                    if ($PSVersionTable.PSVersion.Major -le 5 -and $DscResourceInfo.ImplementedAs -eq 'Binary') {
                        $DscResourceInfo.ImplementationDetail = 'Binary'
                    }
                } elseif ($binaryBuiltInModulePaths -notcontains $dscResource.ParentPath -and $null -ne $dscResource.ParentPath) {
                    # workaround: populate module name from parent path that is three levels up
                    $moduleName = Split-Path $dscResource.ParentPath | Split-Path | Split-Path -Leaf
                    $DscResourceInfo.Module = $moduleName
                    $DscResourceInfo.ModuleName = $moduleName
                    # workaround: populate module version from psmoduleinfo if available
                    if ($moduleInfo = $Modules | Where-Object { $_.Name -eq $moduleName }) {
                        $moduleInfo = $moduleInfo | Sort-Object -Property Version -Descending | Select-Object -First 1
                        $DscResourceInfo.Version = ConvertTo-SemanticVersionString $moduleInfo.Version
                    }
                }

                # workaround: Use GetTypeInstanceFromModule to get the type instance from the module and validate if it is a class-based resource
                try {
                    $classBased = GetTypeInstanceFromModule -modulename $moduleName -classname $dscResource.Name
                }
                catch {
                    Write-Warning -Message "Failed to get type instance from module '$moduleName': $_"
                }
                if ($classBased -and ($classBased.CustomAttributes.AttributeType.Name -eq 'DscResourceAttribute')) {
                    Write-Debug -Debug -Message "Detected class-based resource: $($dscResource.Name) => Type: $($classBased.BaseType.FullName)"
                    $dscResourceInfo.ImplementationDetail = 'ClassBased'
                    $properties = GetClassBasedProperties -filePath $dscResource.Path -className $dscResource.Name
                    if ($null -ne $properties) {
                        $DscResourceInfo.Properties = $properties
                    }

                    $dscResourceInfo.Capabilities = GetClassBasedCapabilities -filePath $dscResource.Path -className $dscResource.Name
                }

                if ($dscResourceInfo.ImplementationDetail -in @('ScriptBased', 'Binary', 0, 2)) {
                    try {
                        $classes = foreach ($mof in Get-ChildItem -LiteralPath $dscResource.ParentPath -Filter '*.schema.mof' -File) {
                            # Get-DscResource normally populated this cache; importing again can report duplicate classes.
                            $cachedClasses = [Microsoft.PowerShell.DesiredStateConfiguration.Internal.DscClassCache]::GetCachedClassByFileName($mof.FullName)
                            if ($cachedClasses) {
                                $cachedClasses
                                continue
                            }
                            $mofErrors = [System.Collections.ObjectModel.Collection[System.Exception]]::new()
                            $moduleIdentity = [System.Tuple[string, version]]::new($moduleName, [version]$DscResourceInfo.Version)
                            $importedClasses = [Microsoft.PowerShell.DesiredStateConfiguration.Internal.DscClassCache]::ImportClasses($mof.FullName, $moduleIdentity, $mofErrors, $false)
                            if ($mofErrors.Count -gt 0) {
                                throw ($mofErrors.Message -join '; ')
                            }
                            $importedClasses
                        }
                        $cimClass = $classes | Where-Object { $_.CimSystemProperties.ClassName -eq $dscResource.ResourceType } |
                            Select-Object -First 1
                        if (-not $cimClass) {
                            throw "MOF class '$($dscResource.ResourceType)' not found."
                        }
                        $dscResourceInfo.Properties = @(Merge-MofPropertyMetadata -Properties $dscResourceInfo.Properties -CimProperties $cimClass.CimClassProperties)
                        $dscResourceInfo.OutputSchemaComplete = $true
                    } catch {
                        Write-Warning -Message "Cannot read MOF output metadata for '$moduleName/$($dscResource.Name)': $_. Unrecognized output properties will remain unrestricted."
                    }
                }

                # fill in resource files (and their last-write-times) that will be used for up-do-date checks
                $lastWriteTimes = @{}
                Get-ChildItem -Recurse -File -Path $dscResource.ParentPath -Include "*.ps1", "*.psd1", "*.psm1", "*.mof" -ea Ignore | ForEach-Object {
                    $lastWriteTimes.Add($_.FullName, $_.LastWriteTime.ToFileTime())
                }

                $dscResourceCacheEntries.Add([dscResourceCacheEntry]@{
                    Type            = "$moduleName/$($dscResource.Name)"
                    DscResourceInfo = $DscResourceInfo
                    LastWriteTimes  = $lastWriteTimes
                })
            }

            if ($namedModules.Count -gt 0) {
                # Make sure all resource cache entries are returned
                foreach ($entry in $existingDscResourceCacheEntries) {
                    $dscResourceCacheEntries.Add([dscResourceCacheEntry]$entry)
                }
            }

            [dscResourceCache]$cache = [dscResourceCache]::new()
            $cache.ResourceCache = $dscResourceCacheEntries.ToArray()
            $m = $env:PSModulePath.Split([IO.Path]::PathSeparator, [System.StringSplitOptions]::RemoveEmptyEntries) | ForEach-Object { Get-ChildItem -Directory -Path $_ -Depth 1 -ErrorAction Ignore }
            $cache.PSModulePaths = $m.FullName
            $cache.CacheSchemaVersion = $script:CurrentCacheSchemaVersion

            # save cache for future use
            # TODO: replace this with a high-performance serializer
            Write-Debug -Debug -Message "Saving Get-DscResource cache to '$cacheFilePath'"
            $jsonCache = $cache | ConvertTo-Json -Depth 90
            New-Item -Force -Path $cacheFilePath -Value $jsonCache -Type File | Out-Null
        }

        return $dscResourceCacheEntries
    }
}

# Convert the INPUT to a dscResourceObject object so configuration and resource are standardized as much as possible
function Get-DscResourceObject {
    param(
        [Parameter(Mandatory = $true, ValueFromPipeline = $true)]
        $jsonInput,
        [Parameter(Mandatory = $false)]
        $type
    )

    process {
        # normalize the INPUT object to an array of dscResourceObject objects
        $inputObj = $jsonInput | ConvertFrom-Json
        if ($type) {
            $desiredState = [dscResourceObject]@{
                name       = ''
                type       = $type
                properties = $inputObj
            }
        }
        else {
            $desiredState = [System.Collections.Generic.List[Object]]::new()

            $inputObj.resources | ForEach-Object -Process {
                $desiredState += [dscResourceObject]@{
                    name       = $_.name
                    type       = $_.type
                    properties = $_.properties
                }
            }
        }

        return $desiredState
    }
}


# Get the actual state using DSC Get method from any type of DSC resource
function Invoke-DscOperation {
    [Diagnostics.CodeAnalysis.SuppressMessageAttribute(
        'PSAvoidUsingConvertToSecureStringWithPlainText',
        '',
        Justification = 'Required for handling plaintext input JSON'
    )]
    param(
        [Parameter(Mandatory)]
        [ValidateSet('Get', 'Set', 'Test', 'Export')]
        [string]$Operation,
        [Parameter(Mandatory, ValueFromPipeline = $true)]
        [dscResourceObject]$DesiredState,
        [Parameter(Mandatory)]
        [dscResourceCacheEntry[]]$dscResourceCache
    )

    process {
        $osVersion = [System.Environment]::OSVersion.VersionString
        Write-Debug -Debug -Message "OS version: $osVersion"

        $psVersion = $PSVersionTable.PSVersion.ToString()
        Write-Debug -Debug -Message "PowerShell version: $psVersion"

        $moduleVersion = Get-Module PSDesiredStateConfiguration | ForEach-Object Version
        Write-Debug -Debug -Message "PSDesiredStateConfiguration module version: $moduleVersion"

        # get details from cache about the DSC resource, if it exists
        $cachedDscResourceInfo = $dscResourceCache | Where-Object Type -EQ $DesiredState.type | ForEach-Object DscResourceInfo | Select-Object -First 1

        # if the resource is found in the cache, get the actual state
        if ($cachedDscResourceInfo) {

            # formated OUTPUT of each resource
            $addToActualState = [dscResourceObject]@{}

            # set top level properties of the OUTPUT object from INPUT object
            $DesiredState.psobject.properties | ForEach-Object -Process {
                if ($_.TypeNameOfValue -EQ 'System.String') { $addToActualState.$($_.Name) = $DesiredState.($_.Name) }
            }

            Write-Debug -Debug -Message "DSC resource implementation: $([dscResourceType]$cachedDscResourceInfo.ImplementationDetail)"

            # workaround: script based resources do not validate Get parameter consistency, so we need to remove any parameters the author chose not to include in Get-TargetResource
            switch ([dscResourceType]$cachedDscResourceInfo.ImplementationDetail) {
                'ScriptBased' {

                    # For Linux/MacOS, only class based resources are supported and are called directly.
                    if ($IsLinux) {
                        Write-Error -Message 'Script based resources are only supported on Windows.'
                        exit 1
                    }

                    # imports the .psm1 file for the DSC resource as a PowerShell module and stores the list of parameters
                    Import-Module -Scope Local -Name $cachedDscResourceInfo.path -Force -ErrorAction stop
                    $validParams = (Get-Command -Module $cachedDscResourceInfo.ResourceType -Name 'Get-TargetResource').Parameters.Keys

                    if ($Operation -eq 'Get') {
                        # prune any properties that are not valid parameters of Get-TargetResource
                        $DesiredState.properties.psobject.properties | ForEach-Object -Process {
                            if ($validParams -notcontains $_.Name) {
                                $DesiredState.properties.psobject.properties.Remove($_.Name)
                            }
                        }
                    }

                    # morph the INPUT object into a hashtable named "property" for the cmdlet Invoke-DscResource
                    $DesiredState.properties.psobject.properties | ForEach-Object -Begin {
                        [Diagnostics.CodeAnalysis.SuppressMessageAttribute('PSUseDeclaredVarsMoreThanAssignments', '', Justification = 'False positive')]
                        $property = @{}
                    } -Process {
                        if ($_.Value -is [System.Management.Automation.PSCustomObject]) {
                            $validateProperty = $cachedDscResourceInfo.Properties | Where-Object -Property Name -EQ $_.Name
                            Write-Debug -Debug -Message "Property type: $($validateProperty.PropertyType)"
                            if ($validateProperty -and $validateProperty.PropertyType -eq '[PSCredential]') {

                                $hasSecureCred =
                                    $_.Value.PSObject.Properties['secureObject'] -and
                                    $_.Value.secureObject.Username -and
                                    $_.Value.secureObject.Password

                                $hasTextCred =
                                    $_.Value.Username -and
                                    $_.Value.Password

                                if (-not $hasSecureCred -and -not $hasTextCred) {
                                    Write-Error -Message "Credential object '$($_.Name)' requires both 'username' and 'password' properties"
                                    exit 1
                                }

                                if ($hasSecureCred) {
                                    Write-Debug -Debug -Message "Credential object '$($_.Name)' - SecureObject"

                                    $username = $_.Value.secureObject.Username
                                    $password = $_.Value.secureObject.Password |
                                        ConvertTo-SecureString -AsPlainText -Force

                                    $property.$($_.Name) =
                                        [System.Management.Automation.PSCredential]::new($username, $password)
                                }
                                elseif ($hasTextCred) {
                                    Write-Debug -Debug -Message "Credential object '$($_.Name)' - Text"

                                    $username = $_.Value.Username
                                    $password = $_.Value.Password |
                                        ConvertTo-SecureString -AsPlainText -Force

                                    $property.$($_.Name) =
                                        [System.Management.Automation.PSCredential]::new($username, $password)
                                }
                            } else {
                                $property.$($_.Name) = $_.Value.psobject.properties | ForEach-Object -Begin {
                                    [Diagnostics.CodeAnalysis.SuppressMessageAttribute('PSUseDeclaredVarsMoreThanAssignments', '', Justification = 'False positive')]
                                    $propertyHash = @{}
                                } -Process {
                                    $propertyHash[$_.Name] = $_.Value
                                } -End {
                                    $propertyHash
                                }
                            }
                        } else {
                            $property[$_.Name] = $_.Value
                        }
                    }

                    # using the cmdlet the appropriate dsc module, and handle errors
                    try {
                        Write-Debug -Debug -Message "Module: $($cachedDscResourceInfo.ModuleName), Name: $($cachedDscResourceInfo.Name), Property: $($property | ConvertTo-Json -Compress)"
                        $invokeResult = Invoke-DscResource -Method $Operation -ModuleName $cachedDscResourceInfo.ModuleName -Name $cachedDscResourceInfo.Name -Property $property -ErrorAction Stop

                        if ($invokeResult.GetType().Name -eq 'Hashtable') {
                            $invokeResult.keys | ForEach-Object -Begin {
                                [Diagnostics.CodeAnalysis.SuppressMessageAttribute('PSUseDeclaredVarsMoreThanAssignments', '', Justification = 'False positive')]
                                $ResultProperties = @{}
                            } -Process {
                                $ResultProperties[$_] = $invokeResult.$_
                            }
                        } else {
                            # the object returned by WMI is a CIM instance with a lot of additional data. only return DSC properties
                            $invokeResult.psobject.Properties.name | Where-Object {
                                'CimClass', 'CimInstanceProperties', 'CimSystemProperties' -notcontains $_
                            } | ForEach-Object -Begin {
                                [Diagnostics.CodeAnalysis.SuppressMessageAttribute('PSUseDeclaredVarsMoreThanAssignments', '', Justification = 'False positive')]
                                $ResultProperties = @{}
                            } -Process {
                                $ResultProperties[$_] = $invokeResult.$_
                            }
                        }

                        # set the properties of the OUTPUT object from the result of Get-TargetResource
                        $addToActualState.properties = $ResultProperties
                    } catch {
                        Write-Debug -Debug -Message ($_.Exception | Format-List * -Force | Out-String)
                        if ($_.Exception.MessageId -eq 'DscResourceNotFound') {
                            Write-Warning -Message 'For Windows PowerShell, DSC resources must be installed with scope AllUsers'
                        }
                        Write-Error -Message "Exception: $($_.Exception.Message)"
                        exit 1
                    }
                }
                'ClassBased' {
                    try {
                        # load powershell class from external module
                        $resource = GetTypeInstanceFromModule -modulename $cachedDscResourceInfo.ModuleName -classname $cachedDscResourceInfo.Name
                        $dscResourceInstance = $resource::New()

                        $ValidProperties = $cachedDscResourceInfo.Properties.Name

                        Write-Debug -Debug -Message ($ValidProperties | ConvertTo-Json)

                        if ($DesiredState.properties) {
                            # set each property of $dscResourceInstance to the value of the property in the $desiredState INPUT object
                            $DesiredState.properties.psobject.properties | ForEach-Object -Process {
                                # handle input objects by converting them to a hash table
                                if ($_.Value -is [System.Management.Automation.PSCustomObject]) {
                                    $validateProperty = $cachedDscResourceInfo.Properties | Where-Object -Property Name -EQ $_.Name
                                    Write-Debug -Debug -Message "Property type: $($validateProperty.PropertyType)"
                                    if ($validateProperty.PropertyType -eq 'PSCredential') {
                                    $hasSecureCred =
                                        $_.Value.PSObject.Properties['secureObject'] -and
                                        $_.Value.secureObject.Username -and
                                        $_.Value.secureObject.Password

                                    $hasTextCred =
                                        $_.Value.Username -and
                                        $_.Value.Password

                                    if (-not $hasSecureCred -and -not $hasTextCred) {
                                        Write-Error -Message "Credential object '$($_.Name)' requires both 'username' and 'password' properties"
                                        exit 1
                                    }

                                    if ($hasSecureCred) {
                                        $username = $_.Value.secureObject.Username
                                        $password = $_.Value.secureObject.Password |
                                            ConvertTo-SecureString -AsPlainText -Force

                                        $dscResourceInstance.$($_.Name) =
                                            [System.Management.Automation.PSCredential]::new($username, $password)
                                    }
                                    elseif ($hasTextCred) {
                                        $username = $_.Value.Username
                                        $password = $_.Value.Password |
                                            ConvertTo-SecureString -AsPlainText -Force

                                        $dscResourceInstance.$($_.Name) =
                                            [System.Management.Automation.PSCredential]::new($username, $password)
                                    }

                                    } else {

                                        $dscResourceInstance.$($_.Name) = $_.Value.psobject.properties | ForEach-Object -Begin {
                                            [Diagnostics.CodeAnalysis.SuppressMessageAttribute('PSUseDeclaredVarsMoreThanAssignments', '', Justification = 'False positive')]
                                            $propertyHash = @{}
                                        } -Process {
                                            $propertyHash[$_.Name] = $_.Value
                                        } -End {
                                            $propertyHash
                                        }
                                    }
                                } else {
                                    $dscResourceInstance.$($_.Name) = $_.Value
                                }
                            }
                        }

                        switch ($Operation) {
                            'Get' {
                                $Result = @{}
                                $raw_obj = $dscResourceInstance.Get()
                                $ValidProperties | ForEach-Object {
                                    if ($raw_obj.$_ -is [System.Enum]) {
                                        $Result[$_] = $raw_obj.$_.ToString()
                                    } else {
                                        $Result[$_] = $raw_obj.$_
                                    }
                                }
                                $addToActualState.properties = $Result
                            }
                            'Set' {
                                $dscResourceInstance.Set()
                            }
                            'Test' {
                                $Result = $dscResourceInstance.Test()
                                $addToActualState.properties = [psobject]@{'InDesiredState' = $Result }
                            }
                            'Export' {
                                $method = ValidateMethod -operation $Operation -class $dscResourceInstance
                                $resultArray = @()
                                $raw_obj_array = $method.Invoke($null, $null)
                                foreach ($raw_obj in $raw_obj_array) {
                                    $Result_obj = @{}
                                    $ValidProperties | ForEach-Object {
                                        if ($raw_obj.$_ -is [System.Enum]) {
                                            $Result_obj[$_] = $raw_obj.$_.ToString()
                                        } else {
                                            $Result_obj[$_] = $raw_obj.$_
                                        }
                                    }
                                    $resultArray += $Result_obj
                                }
                                $addToActualState = $resultArray
                            }
                        }
                    } catch {
                        Write-Debug -Debug -Message ($_.Exception | Format-List * -Force | Out-String)
                        if ($_.Exception.MessageId -eq 'DscResourceNotFound') {
                            Write-Warning -Message 'For Windows PowerShell, DSC resources must be installed with scope AllUsers'
                        }
                        Write-Error -Message "Exception: $($_.Exception.Message)"
                        exit 1
                    }
                }
                'Binary' {
                    if ($PSVersionTable.PSVersion.Major -gt 5) {
                        Write-Debug -Debug -Message 'To use a binary resource such as File, Log, or SignatureValidation, use the Microsoft.Windows/WindowsPowerShell adapter.'
                        exit 1
                    }

                    if (-not (($cachedDscResourceInfo.ImplementedAs -eq 'Binary') -and ('File', 'Log', 'SignatureValidation' -contains $cachedDscResourceInfo.Name))) {
                        Write-Debug -Debug -Message 'Only File, Log, and SignatureValidation are supported as Binary resources.'
                        exit 1
                    }

                    # morph the INPUT object into a hashtable named "property" for the cmdlet Invoke-DscResource
                    $DesiredState.properties.psobject.properties | ForEach-Object -Begin {
                        [Diagnostics.CodeAnalysis.SuppressMessageAttribute('PSUseDeclaredVarsMoreThanAssignments', '', Justification = 'False positive')]
                        $property = @{}
                    } -Process {
                        if ($_.Value -is [System.Management.Automation.PSCustomObject]) {
                            $validateProperty = $cachedDscResourceInfo.Properties | Where-Object -Property Name -EQ $_.Name
                            Write-Debug -Debug -Message "Property type: $($validateProperty.PropertyType)"
                            if ($validateProperty.PropertyType -eq '[PSCredential]') {
                                if (-not $_.Value.Username -or -not $_.Value.Password) {
                                    Write-Error -Message "Credential object '$($_.Name)' requires both 'username' and 'password' properties"
                                    exit 1
                                }
                                $property.$($_.Name) = [System.Management.Automation.PSCredential]::new($_.Value.Username, (ConvertTo-SecureString -AsPlainText $_.Value.Password -Force))
                            } else {
                                $property.$($_.Name) = $_.Value.psobject.properties | ForEach-Object -Begin {
                                    [Diagnostics.CodeAnalysis.SuppressMessageAttribute('PSUseDeclaredVarsMoreThanAssignments', '', Justification = 'False positive')]
                                    $propertyHash = @{}
                                } -Process {
                                    $propertyHash[$_.Name] = $_.Value
                                } -End {
                                    $propertyHash
                                }
                            }
                        } else {
                            $property[$_.Name] = $_.Value
                        }
                    }

                    # using the cmdlet from PSDesiredStateConfiguration module in Windows
                    try {
                        Write-Debug -Debug -Message "Module: $($cachedDscResourceInfo.ModuleName), Name: $($cachedDscResourceInfo.Name), Property: $($property | ConvertTo-Json -Compress)"
                        $invokeResult = Invoke-DscResource -Method $Operation -ModuleName $cachedDscResourceInfo.ModuleName -Name $cachedDscResourceInfo.Name -Property $property
                        if ($invokeResult.GetType().Name -eq 'Hashtable') {
                            $invokeResult.keys | ForEach-Object -Begin {
                                [Diagnostics.CodeAnalysis.SuppressMessageAttribute('PSUseDeclaredVarsMoreThanAssignments', '', Justification = 'False positive')]
                                $ResultProperties = @{}
                            } -Process {
                                $ResultProperties[$_] = $invokeResult.$_
                            }
                        } else {
                            # the object returned by WMI is a CIM instance with a lot of additional data. only return DSC properties
                            $invokeResult.psobject.Properties.name | Where-Object {
                                'CimClass', 'CimInstanceProperties', 'CimSystemProperties' -notcontains $_
                            } | ForEach-Object -Begin {
                                [Diagnostics.CodeAnalysis.SuppressMessageAttribute('PSUseDeclaredVarsMoreThanAssignments', '', Justification = 'False positive')]
                                $ResultProperties = @{}
                            } -Process {
                                $ResultProperties[$_] = $invokeResult.$_
                            }
                        }

                        # set the properties of the OUTPUT object from the result of Get-TargetResource
                        $addToActualState.properties = $ResultProperties
                    } catch {
                        Write-Error -Message "Exception: $($_.Exception.Message)"
                        exit 1
                    }
                }
                Default {
                    Write-Error -Message "Can not find implementation of type: $($cachedDscResourceInfo.ImplementationDetail)"
                    exit 1
                }
            }

            return $addToActualState
        } else {
            $dsJSON = $DesiredState | ConvertTo-Json -Depth 10
            Write-Error -Message "Can not find type '$($DesiredState.type)' for resource '$dsJSON'. Please ensure that Get-DscResource returns this resource type."
            exit 1
        }
    }

}

# GetTypeInstanceFromModule function to get the type instance from the module
function GetTypeInstanceFromModule {
    param(
        [Parameter(Mandatory = $true)]
        [string] $modulename,
        [Parameter(Mandatory = $true)]
        [string] $classname
    )
    $module = Get-Module -Name $modulename
    if ($null -eq $module) {
        # `Import-Module -Passthru` will return multiple objects if there are ScriptsToProcess, so we use `Get-Module` separately
        Import-Module -Name $modulename -Force -ErrorAction Stop
        $module = Get-Module -Name $modulename
        if ($module.Count -gt 1) {
            throw "Multiple modules imported for $modulename"
        }
    }
    $instance = $module.Invoke([scriptblock]::Create("'$classname' -as 'type'"))
    return $instance
}

# ValidateMethod checks if the specified method exists in the class
function ValidateMethod {
    param (
        [Parameter(Mandatory = $true)]
        [ValidateSet('Export', 'WhatIf')]
        [string] $operation,
        [Parameter(Mandatory = $true)]
        [object] $class
    )

    $t = $class.GetType()
    $methods = $t.GetMethods() | Where-Object -Property Name -EQ $operation
    $method = foreach ($mt in $methods) {
        if ($mt.GetParameters().Count -eq 0) {
            $mt
            break
        }
    }

    if ($null -eq $method) {
        Write-Error -Message "Method '$operation' not implemented by resource '$($t.Name)'"
        exit 1
    }

    return $method
}

function Get-PropertyValidation {
    <#
    .SYNOPSIS
        Reads a ValidateRange, ValidateLength, ValidateCount or ValidatePattern attribute of a class
        property from its AST.

    .DESCRIPTION
        Returns a hashtable with the kind of the attribute, its positional arguments as text in the
        invariant culture, the type name of each argument and the Options argument. The hashtable
        survives the JSON cache, which typed values don't. Returns nothing for any other attribute,
        and warns when an argument isn't a constant.

    .PARAMETER Attribute
        The attribute AST to read.

    .PARAMETER PropertyPath
        The class and property name, used in the warning.
    #>
    param(
        $Attribute,
        [string]$PropertyPath
    )

    if ($Attribute.TypeName.Name -notmatch '^(?:System\.Management\.Automation\.)?Validate(Range|Length|Count|Pattern)(?:Attribute)?$') {
        return
    }
    $kind = @('Range', 'Length', 'Count', 'Pattern') | Where-Object { $_ -eq $Matches[1] }
    $readArgument = {
        param($Expression)

        if ($Expression -is [System.Management.Automation.Language.MemberExpressionAst] -and
            $Expression -isnot [System.Management.Automation.Language.InvokeMemberExpressionAst] -and
            $Expression.Static -and $Expression.Expression -is [System.Management.Automation.Language.TypeExpressionAst] -and
            $Expression.Member -is [System.Management.Automation.Language.StringConstantExpressionAst]) {
            # SafeGetValue rejects member access, but [int]::MaxValue and enumeration members are constants.
            $type = $Expression.Expression.TypeName.GetReflectionType()
            $member = $Expression.Member.Value
            if ($null -eq $type -or -not ($type.IsEnum -or (($type.IsPrimitive -or $type -eq [decimal]) -and $member -in @('MinValue', 'MaxValue')))) {
                throw "'$($Expression.Extent.Text)' isn't a constant"
            }
            $value = $type::$member
        } else {
            $value = $Expression.SafeGetValue()
        }
        if ($value -is [double] -or $value -is [single]) {
            # A Single bound keeps its type name. PowerShell rounds the value to Single before it
            # compares it, which a schema bound can't express, so those ranges aren't mapped.
            return @{ Text = $value.ToString('R', [cultureinfo]::InvariantCulture); Type = $value.GetType().Name }
        }
        if ($value -is [System.IFormattable] -and $value -isnot [System.Enum]) {
            return @{ Text = $value.ToString($null, [cultureinfo]::InvariantCulture); Type = $value.GetType().Name }
        }
        return @{ Text = [string]$value; Type = 'String' }
    }
    try {
        $validation = @{ Kind = $kind; Arguments = @(); ArgumentTypes = @(); Options = $null }
        foreach ($argument in $Attribute.PositionalArguments) {
            $read = & $readArgument $argument
            $validation.Arguments += $read.Text
            $validation.ArgumentTypes += $read.Type
        }
        foreach ($argument in $Attribute.NamedArguments) {
            if ($argument.ArgumentName -eq 'Options') {
                $validation.Options = (& $readArgument $argument.Argument).Text
            }
        }
        return $validation
    } catch {
        Write-Warning -Message "Cannot resolve Validate$kind for '$PropertyPath': $_. PowerShell will validate this constraint."
    }
}

function GetClassBasedProperties {
    param (
        [Parameter(Mandatory = $true)]
        [string] $filePath,

        [Parameter(Mandatory = $true)]
        [string] $className
    )

    if (".psd1" -notcontains ([System.IO.Path]::GetExtension($filePath))) {
        return @('get', 'set', 'test')
    }

    $module = Import-Module $filePath -PassThru -Force -ErrorAction Ignore

    $properties = [System.Collections.Generic.List[DscResourcePropertyInfo]]::new()

    if (Test-Path $module.Path -ErrorAction Ignore) {
        [System.Management.Automation.Language.Token[]] $tokens = $null
        [System.Management.Automation.Language.ParseError[]] $errors = $null
        $ast = [System.Management.Automation.Language.Parser]::ParseFile($module.Path, [ref]$tokens, [ref]$errors)
        foreach ($e in $errors) {
            $e | Out-String | Write-Warning
        }

        $typeDefinitions = $ast.FindAll(
            {
                $typeAst = $args[0] -as [System.Management.Automation.Language.TypeDefinitionAst]
                return $null -ne $typeAst;
            },
            $false);

        $typeDefinitionsByName = @{}
        foreach ($definition in $typeDefinitions) {
            $typeDefinitionsByName[$definition.Name] = $definition
        }
        $typeDefinition = $typeDefinitionsByName[$className]

        $pendingTypes = [System.Collections.Generic.Queue[object]]::new()
        $pendingTypes.Enqueue($typeDefinition)
        $visitedTypes = @{}
        $orderedTypes = [System.Collections.Generic.List[object]]::new()
        while ($pendingTypes.Count -gt 0) {
            $currentType = $pendingTypes.Dequeue()
            if ($null -eq $currentType -or $visitedTypes.ContainsKey($currentType.Name)) {
                continue
            }
            $visitedTypes[$currentType.Name] = $true
            $orderedTypes.Insert(0, $currentType)
            foreach ($baseType in $currentType.BaseTypes) {
                $pendingTypes.Enqueue($typeDefinitionsByName[$baseType.TypeName.Name])
            }
        }
        foreach ($currentType in $orderedTypes) {
            foreach ($member in $currentType.Members) {
                $property = $member -as [System.Management.Automation.Language.PropertyMemberAst]
                if (($null -eq $property) -or ($property.IsStatic)) {
                    continue;
                }
                $skipProperty = $true
                $isRequiredProperty = $false
                $isKey = $false
                $isReadOnly = $false
                foreach ($attr in $property.Attributes) {
                    if ($attr.TypeName.Name -match '^(System\.Management\.Automation\.)?DscProperty(Attribute)?$') {
                        $skipProperty = $false
                        foreach ($attrArg in $attr.NamedArguments) {
                            if ($attrArg.ArgumentName -notin @('Key', 'Mandatory', 'NotConfigurable')) {
                                continue
                            }
                            try {
                                $flagValue = $attrArg.Argument.SafeGetValue()
                            } catch [System.Management.Automation.MethodInvocationException] {
                                Write-Warning -Message "Cannot resolve DscProperty flag '$($attrArg.ArgumentName)' for '$className.$($property.Name)': $_. This flag remains unset."
                                continue
                            }
                            if ($attrArg.ArgumentName -in @('Key', 'Mandatory') -and $flagValue) {
                                $isRequiredProperty = $true
                            }
                            if ($attrArg.ArgumentName -eq 'NotConfigurable' -and $flagValue) {
                                $isReadOnly = $true
                            }
                            if ($attrArg.ArgumentName -eq 'Key' -and $flagValue) {
                                $isKey = $true
                            }
                        }
                    }
                }
                if ($skipProperty) {
                    continue;
                }

                [DscResourcePropertyInfo]$prop = [DscResourcePropertyInfo]::new()
                $prop.Name = $property.Name
                $prop.PropertyType = $property.PropertyType.TypeName.Name
                $prop.IsMandatory = $isRequiredProperty
                $prop.IsReadOnly = $isReadOnly
                $prop.IsKey = $isKey
                $enumTypeName = $prop.PropertyType -replace '\[\]$', '' -replace '^(?:System\.)?Nullable\[(.*)\]$', '$1'
                $enumType = $typeDefinitionsByName[$enumTypeName]
                $prop.IsEnum = $null -ne $enumType -and $enumType.IsEnum
                $isFlags = $enumType.Attributes.TypeName.Name -match '^(System\.)?Flags(Attribute)?$'
                if ($enumType.IsEnum -and -not $isFlags) {
                    $prop.Values = @($enumType.Members.Name)
                }
                $prop.IsClass = $null -ne $enumType -and -not $enumType.IsEnum
                foreach ($attr in $property.Attributes) {
                    if ($attr.TypeName.Name -match '^(System\.Management\.Automation\.)?AllowNull(Attribute)?$') {
                        $prop.AllowNull = $true
                    }
                    if ($attr.TypeName.Name -match '^(System\.Management\.Automation\.)?ValidateSet(Attribute)?$') {
                        try {
                            $values = @($attr.PositionalArguments | ForEach-Object { $_.SafeGetValue() })
                            foreach ($argument in $attr.NamedArguments) {
                                if ($argument.ArgumentName -eq 'IgnoreCase') {
                                    $prop.IgnoreCase = $argument.Argument.SafeGetValue()
                                }
                            }
                            $prop.Values = $values
                            $prop.HasValidateSet = $true
                        } catch {
                            Write-Warning -Message "Cannot resolve ValidateSet for '$($currentType.Name).$($property.Name)': $_. PowerShell will validate this constraint."
                        }
                    }
                    $validation = Get-PropertyValidation -Attribute $attr -PropertyPath "$($currentType.Name).$($property.Name)"
                    if ($validation) {
                        $prop.Validation += $validation
                    }
                }
                [void]$properties.RemoveAll({ param($existing) $existing.Name -eq $prop.Name })
                $properties.Add($prop)
            }
        }
        return $properties
    }
}

function GetClassBasedCapabilities {
    param (
        [Parameter(Mandatory = $true)]
        [string] $filePath,

        [Parameter(Mandatory = $true)]
        [string] $className
    )

    if (".psd1" -notcontains ([System.IO.Path]::GetExtension($filePath))) {
        return @('get', 'set', 'test')
    }

    $module = $filePath.Replace('.psd1', '.psm1')

    if (Test-Path $module -ErrorAction Ignore) {
        [System.Management.Automation.Language.Token[]] $tokens = $null
        [System.Management.Automation.Language.ParseError[]] $errors = $null
        $ast = [System.Management.Automation.Language.Parser]::ParseFile($module, [ref]$tokens, [ref]$errors)
        foreach ($e in $errors) {
            $e | Out-String | Write-Error
        }

        $typeDefinitions = $ast.FindAll(
            {
                $typeAst = $args[0] -as [System.Management.Automation.Language.TypeDefinitionAst]
                return $null -ne $typeAst;
            },
            $false);


        $capabilities = [System.Collections.Generic.List[string[]]]::new()
        $availableMethods = @('get', 'set', 'setHandlesExist', 'whatIf', 'test', 'delete', 'export')
        foreach ($typeDefinitionAst in $typeDefinitions) {
            foreach ($a in $typeDefinitionAst.Attributes) {
                if ($a.TypeName.Name -eq 'DscResource' -and $a.Parent.Name -eq $className) {
                    $methods = $typeDefinitionAst.Members | Where-Object { $_ -is [System.Management.Automation.Language.FunctionMemberAst] -and $_.Name -in $availableMethods }

                    foreach ($method in $methods.Name) {
                        # We go through each method to properly case handle the method names.
                        switch ($method) {
                            'Get' { $capabilities.Add('get') }
                            'Set' { $capabilities.Add('set') }
                            'Test' { $capabilities.Add('test') }
                            'WhatIf' { $capabilities.Add('setWhatIf') }
                            'SetHandlesExist' { $capabilities.Add('setHandlesExist') }
                            'Delete' { $capabilities.Add('delete') }
                            'Export' { $capabilities.Add('export') }
                        }
                    }
                }
            }
        }

        return $capabilities
    }
}

function Repair-ValidPSModulePath {
    [CmdletBinding()]
    param()

    end {
        if (($env:PSModulePath -split [System.IO.Path]::PathSeparator) -contains '') {
            Write-Debug -Debug -Message "Removing empty entry from PSModulePath: '$env:PSModulePath'"
            $env:PSModulePath = [String]::Join([System.IO.Path]::PathSeparator, ($env:PSModulePath.Split([System.IO.Path]::PathSeparator, [System.StringSplitOptions]::RemoveEmptyEntries))).TrimEnd([System.IO.Path]::PathSeparator)
        }
    }
}


# cached resource
class dscResourceCacheEntry {
    [string] $Type
    [psobject] $DscResourceInfo
    [PSCustomObject] $LastWriteTimes
}

class dscResourceCache {
    [int] $CacheSchemaVersion
    [string[]] $PSModulePaths
    [dscResourceCacheEntry[]] $ResourceCache
}

# format expected for configuration and resource output
class dscResourceObject {
    [string] $name
    [string] $type
    [psobject] $properties
}

# dsc resource types
enum dscResourceType {
    ScriptBased
    ClassBased
    Binary
    Composite
}

class DscResourcePropertyInfo {
    [string] $Name
    [string] $PropertyType
    [bool] $IsMandatory
    [bool] $IsKey
    [bool] $AllowNull
    [bool] $IsReadOnly
    [bool] $IsClass
    [bool] $IsEnum
    [bool] $HasValidateSet
    [bool] $IgnoreCase = $true
    [System.Collections.Generic.List[string]] $Values
    # The ValidateRange, ValidateLength, ValidateCount and ValidatePattern attributes of the property.
    [hashtable[]] $Validation
}

# dsc resource type (settable clone)
class DscResourceInfo {
    [bool] $OutputSchemaComplete
    [dscResourceType] $ImplementationDetail
    [string] $ResourceType
    [string] $Name
    [string] $FriendlyName
    [string] $Module
    [string] $ModuleName
    [string] $Version
    [string] $Path
    [string] $ParentPath
    [string] $ImplementedAs
    [string] $CompanyName
    [psobject[]] $Properties
    [string[]] $Capabilities
}

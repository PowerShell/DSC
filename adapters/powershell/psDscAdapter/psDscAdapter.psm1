# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

$script:CurrentCacheSchemaVersion = 11
$ErrorActionPreference = 'Stop'

function Import-PSDSCModule {
    $m = Get-Module PSDesiredStateConfiguration -ListAvailable | Sort-Object -Descending | Select-Object -First 1
    Import-Module $m -Force
}

function Get-DscModuleManifestList {
    $listPSModuleFolders = $env:PSModulePath.Split([IO.Path]::PathSeparator)
    $dscModulePsd1List = [System.Collections.Generic.HashSet[System.String]]::new()

    # Include any imported modules that contain DSC Resources
    foreach ($importedModule in Get-Module) {
        if ($importedModule.ExportedDscResources.Count -gt 0) {
            # See if the module has a psd1 and then add that to the list, otherwise ignore
            foreach ($psd1 in (Get-ChildItem -LiteralPath $importedModule.ModuleBase -Filter "$($importedModule.Name).psd1" -ErrorAction Ignore)) {
                Write-Debug -Debug -Message "Adding imported module with DSC resources: $psd1"
                $dscModulePsd1List.Add($psd1) | Out-Null
            }
        }
    }

    foreach ($folder in $listPSModuleFolders) {
        if (!(Test-Path -LiteralPath $folder -ErrorAction Ignore)) {
            continue
        }

        foreach ($moduleFolder in Get-ChildItem -LiteralPath $folder -Directory -ErrorAction Ignore) {
            foreach ($psd1 in Get-ChildItem -Recurse -Filter "$($moduleFolder.Name).psd1" -LiteralPath $moduleFolder.fullname -Depth 2 -ErrorAction Ignore) {
                $containsDSCResource = select-string -LiteralPath $psd1 -pattern '^[^#]*\bDscResourcesToExport\b.*'
                if ($null -ne $containsDSCResource) {
                    $dscModulePsd1List.Add($psd1) | Out-Null
                }
            }
        }
    }

    return $dscModulePsd1List
}

function Add-AstMember {
    param(
        [hashtable]$TypeDefinitionsByName,
        $TypeAst,
        $Properties
    )

    foreach ($TypeConstraint in $TypeAst.BaseTypes) {
        $t = $TypeDefinitionsByName[$TypeConstraint.TypeName.Name]
        if ($t) {
            Add-AstMember -TypeDefinitionsByName $TypeDefinitionsByName -TypeAst $t -Properties $Properties
        }
    }

    foreach ($member in $TypeAst.Members) {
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
                        Write-Warning -Message "Cannot resolve DscProperty flag '$($attrArg.ArgumentName)' for '$($TypeAst.Name).$($property.Name)': $_. This flag remains unset."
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
        $enumType = $TypeDefinitionsByName[$enumTypeName]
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
                    Write-Warning -Message "Cannot resolve ValidateSet for '$($TypeAst.Name).$($property.Name)': $_. PowerShell will validate this constraint."
                }
            }
        }
        [void]$Properties.RemoveAll({ param($existing) $existing.Name -eq $prop.Name })
        $Properties.Add($prop)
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

function FindAndParseResourceDefinitions {
    [CmdletBinding(HelpUri = '')]
    param(
        [Parameter(Mandatory = $true)]
        [string]$filePath,
        [Parameter(Mandatory = $true)]
        [string]$moduleName,
        [Parameter(Mandatory = $true)]
        [version]$moduleVersion
    )

    if (-not (Test-Path $filePath)) {
        return
    }

    if (".psm1", ".ps1" -notcontains ([System.IO.Path]::GetExtension($filePath))) {
        return
    }

    Write-Debug -Debug -Message "Loading resources from file '$filePath'"
    #TODO: Ensure embedded instances in properties are working correctly
    [System.Management.Automation.Language.Token[]] $tokens = $null
    [System.Management.Automation.Language.ParseError[]] $errors = $null
    $ast = [System.Management.Automation.Language.Parser]::ParseFile($filePath, [ref]$tokens, [ref]$errors)
    foreach ($e in $errors) {
        Write-Error -Message ($e | Out-String)
    }

    $typeDefinitions = $ast.FindAll(
        {
            $typeAst = $args[0] -as [System.Management.Automation.Language.TypeDefinitionAst]
            return $null -ne $typeAst;
        },
        $false);

    $typeDefinitionsByName = @{}
    foreach ($typeDefinition in $typeDefinitions) {
        $typeDefinitionsByName[$typeDefinition.Name] = $typeDefinition
    }

    $resourceList = [System.Collections.Generic.List[DscResourceInfo]]::new()

    foreach ($typeDefinitionAst in $typeDefinitions) {
        foreach ($a in $typeDefinitionAst.Attributes) {
            if ($a.TypeName.Name -eq 'DscResource') {
                $DscResourceInfo = [DscResourceInfo]::new()
                $DscResourceInfo.Name = $typeDefinitionAst.Name
                $DscResourceInfo.ResourceType = $typeDefinitionAst.Name
                $DscResourceInfo.FriendlyName = $typeDefinitionAst.Name
                $DscResourceInfo.ImplementationDetail = 'ClassBased'
                $DscResourceInfo.Module = $filePath
                $DscResourceInfo.Path = $filePath
                #TODO: ParentPath should be taken from psd1 contents
                $DscResourceInfo.ModuleName = $moduleName
                $DscResourceInfo.ParentPath = [System.IO.Path]::GetDirectoryName($filePath)
                $DscResourceInfo.Version = ConvertTo-SemanticVersionString $moduleVersion

                $DscResourceInfo.Properties = [System.Collections.Generic.List[DscResourcePropertyInfo]]::new()
                $DscResourceInfo.Capabilities = GetClassBasedCapabilities $typeDefinitionAst.Members
                Add-AstMember -TypeDefinitionsByName $typeDefinitionsByName -TypeAst $typeDefinitionAst -Properties $DscResourceInfo.Properties

                $resourceList.Add($DscResourceInfo)
            }
        }
    }
    return $resourceList
}

function GetExportMethod ($ResourceType, $HasFilterProperties, $ResourceTypeName) {
    $methods = $ResourceType.GetMethods() | Where-Object { $_.Name -eq 'Export' }
    $method = $null

    if ($HasFilterProperties) {
        Write-Verbose -Verbose -Message "Properties provided for filtered export"
        $method = foreach ($mt in $methods) {
            if ($mt.GetParameters().Count -gt 0) {
                $mt
                break
            }
        }

        if ($null -eq $method) {
            Write-Error ("Export method with parameters not implemented by resource '$ResourceTypeName'. Filtered export is not supported.")
            exit 1
        }
    }
    else {
        Write-Verbose -Verbose -Message "No properties provided, using parameterless export"
        $method = foreach ($mt in $methods) {
            if ($mt.GetParameters().Count -eq 0) {
                $mt
                break
            }
        }

        if ($null -eq $method) {
            Write-Error ("Export method not implemented by resource '$ResourceTypeName'")
            exit 1
        }
    }

    return $method
}

<#
.SYNOPSIS
    Finds a nested module in the folder of the module that lists it.

.DESCRIPTION
    When a manifest names all of its exports, `Get-Module -ListAvailable` does not analyze the nested
    modules. A name without a folder then gets a path in the current location instead of in the
    module folder, and a nested manifest has no root module or nested modules of its own. This
    function looks for the file in the module folder and reads a nested manifest again. Any other
    nested module is returned unchanged.
#>
function Resolve-NestedModule {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)]
        [PSModuleInfo]$parentModule,
        [Parameter(Mandatory = $true)]
        [PSModuleInfo]$nestedModule
    )

    if (-not $nestedModule.Path) {
        return $nestedModule
    }

    $candidates = [System.Collections.Generic.List[string]]::new()
    # Take both folders from a file path, so that a file system root keeps its separator on both sides
    $currentLocation = (Get-Location -PSProvider FileSystem).ProviderPath
    $unresolvedFolder = [System.IO.Path]::GetDirectoryName((Join-Path $currentLocation 'module'))
    if ([System.IO.Path]::GetDirectoryName($nestedModule.Path) -eq $unresolvedFolder) {
        $basePath = Join-Path $parentModule.ModuleBase ([System.IO.Path]::GetFileName($nestedModule.Path))
        foreach ($extension in '', '.psd1', '.psm1') {
            $candidates.Add($basePath + $extension)
        }
    }
    $candidates.Add($nestedModule.Path)

    foreach ($candidate in $candidates) {
        if (-not (Test-Path -LiteralPath $candidate -PathType Leaf)) {
            continue
        }

        # The version does not show whether PowerShell read a nested manifest, its contents do
        $isManifest = [System.IO.Path]::GetExtension($candidate) -eq '.psd1'
        $isAnalyzed = -not $isManifest -or $nestedModule.RootModule -or $nestedModule.NestedModules
        if ($candidate -eq $nestedModule.Path -and $isAnalyzed) {
            return $nestedModule
        }

        $resolvedModule = Get-Module -ListAvailable -Name $candidate -ErrorAction Ignore | Select-Object -First 1
        if ($resolvedModule) {
            return $resolvedModule
        }
    }

    return $nestedModule
}

<#
.SYNOPSIS
    Returns the path of the manifest of a module, or nothing when the module has no manifest.

.DESCRIPTION
    `Get-Module -ListAvailable` reports the manifest as the path of the module. An imported module
    reports its root module file instead, so the manifest is looked up in the module folder.
#>
function Get-ModuleManifestPath {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)]
        [PSModuleInfo]$module
    )

    if (-not $module.Path) {
        return
    }

    if ([System.IO.Path]::GetExtension($module.Path) -eq '.psd1') {
        return $module.Path
    }

    $manifestPath = Join-Path $module.ModuleBase "$($module.Name).psd1"
    if (Test-Path -LiteralPath $manifestPath -PathType Leaf) {
        return $manifestPath
    }
}

<#
.SYNOPSIS
    Returns the names in `DscResourcesToExport` of a manifest, which can hold wildcards.

.DESCRIPTION
    Returns nothing when the manifest cannot be read or does not have the key. The caller then
    treats every resource as exported.
#>
function Get-DscResourceExport {
    [CmdletBinding()]
    [OutputType([string[]])]
    param(
        [Parameter(Mandatory = $true)]
        [string]$manifestPath
    )

    try {
        $manifest = Import-PowerShellDataFile -LiteralPath $manifestPath -ErrorAction Stop
    }
    catch {
        Write-Debug -Debug -Message "Cannot read the DSC resource exports of '$manifestPath': $_"
        return
    }

    if ($manifest.ContainsKey('DscResourcesToExport')) {
        # the comma keeps an empty list, which exports nothing, apart from a missing key
        return , [string[]]@($manifest.DscResourcesToExport)
    }
}

function LoadPowerShellClassResourcesFromModule {
    [CmdletBinding(HelpUri = '')]
    param(
        [Parameter(Mandatory = $true)]
        [PSModuleInfo]$moduleInfo,
        # The module that users import. Resources in nested modules belong to it, not to the nested file.
        [PSModuleInfo]$owningModule = $moduleInfo,
        # Receives, for each class file, the manifests that lead to it. A change in any of them can
        # change the resources, so the cache watches them.
        [hashtable]$manifestsByClassFile = @{},
        # The manifests between the owning module and this module, both included
        [string[]]$traversedManifests = @()
    )

    Write-Debug -Debug -Message "Loading resources from module '$($moduleInfo.Path)'"

    if ($moduleInfo.Path -and [System.IO.Path]::GetExtension($moduleInfo.Path) -eq '.psd1') {
        if ($traversedManifests -contains $moduleInfo.Path) {
            Write-Debug -Debug -Message "Manifest '$($moduleInfo.Path)' nests itself"
            return
        }
        $traversedManifests += $moduleInfo.Path
    }

    if ($moduleInfo.RootModule) {
        if (".psm1", ".ps1" -notcontains ([System.IO.Path]::GetExtension($moduleInfo.RootModule)) -and
            (-not $moduleInfo.NestedModules)) {
            Write-Debug -Debug -Message "RootModule is neither psm1 nor ps1 '$($moduleInfo.RootModule)'"
            return
        }

        # `Get-Module -ListAvailable` reports a full path when the module has no manifest root module
        $scriptPath = if ([System.IO.Path]::IsPathRooted($moduleInfo.RootModule)) {
            $moduleInfo.RootModule
        } else {
            Join-Path $moduleInfo.ModuleBase $moduleInfo.RootModule
        }
    }
    else {
        $scriptPath = $moduleInfo.Path;
    }

    $version = if ($owningModule.Version) { $owningModule.Version } else { [version]'0.0.0' }
    $Resources = [System.Collections.Generic.List[DscResourceInfo]]::new()
    $FoundResources = FindAndParseResourceDefinitions -filePath $scriptPath -moduleName $owningModule.Name -moduleVersion $version
    if ($FoundResources) {
        if (-not $manifestsByClassFile.ContainsKey($scriptPath)) {
            $manifestsByClassFile[$scriptPath] = [System.Collections.Generic.HashSet[string]]::new()
        }
        foreach ($manifest in $traversedManifests) {
            [void]$manifestsByClassFile[$scriptPath].Add($manifest)
        }
        foreach ($res in $FoundResources) {
            $Resources.Add($res)
        }
    }

    if ($moduleInfo.NestedModules) {
        $nestedResources = [System.Collections.Generic.List[DscResourceInfo]]::new()
        foreach ($nestedModule in $moduleInfo.NestedModules) {
            $resolvedModule = Resolve-NestedModule -parentModule $moduleInfo -nestedModule $nestedModule
            $nestedParameters = @{
                moduleInfo           = $resolvedModule
                owningModule         = $owningModule
                manifestsByClassFile = $manifestsByClassFile
                traversedManifests   = $traversedManifests
            }
            $resourcesOfNestedModules = LoadPowerShellClassResourcesFromModule @nestedParameters
            if ($resourcesOfNestedModules) {
                foreach ($res in $resourcesOfNestedModules) {
                    $nestedResources.Add($res)
                }
            }
        }

        if (-not [object]::ReferenceEquals($moduleInfo, $owningModule)) {
            $Resources.AddRange($nestedResources)
            return $Resources
        }

        # Only the owning module knows which resources it exports and what users have to import
        $manifestPath = Get-ModuleManifestPath -module $owningModule
        $exports = if ($manifestPath) { Get-DscResourceExport -manifestPath $manifestPath }
        foreach ($res in $nestedResources) {
            $resourceName = $res.Name
            if ($null -ne $exports -and -not ($exports | Where-Object { $resourceName -like $_ })) {
                Write-Debug -Debug -Message "Module '$($owningModule.Name)' does not export '$($res.Name)' from '$($res.Module)'"
                continue
            }

            # A nested file can depend on what the manifest loads first, such as `ScriptsToProcess`.
            # `Module` keeps the class file.
            $res.Path = if ($manifestPath) { $manifestPath } else { $owningModule.Path }
            $Resources.Add($res)
        }
    }

    return $Resources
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
        # if the module is already imported and has DSC resources, we can skip refreshing the cache and return the resources directly
        if ($Module -and $Module.Count -eq 1) {
            $importedModule = Get-Module -Name $Module -ErrorAction Ignore
            if ($null -ne $importedModule -and $importedModule.ExportedDscResources.Count -gt 0) {
                [dscResourceCacheEntry[]]$dscResourceCacheEntries = [System.Collections.Generic.List[Object]]::new()
                $DscResources = [System.Collections.Generic.List[DscResourceInfo]]::new()
                [System.Collections.Generic.List[DscResourceInfo]]$r = LoadPowerShellClassResourcesFromModule -moduleInfo $importedModule
                if ($r) {
                    $DscResources.AddRange($r)
                }
                foreach ($dscResource in $DscResources) {
                    $moduleName = $dscResource.ModuleName
                    $dscResourceCacheEntries += [dscResourceCacheEntry]@{
                        Type            = "$moduleName/$($dscResource.Name)"
                        DscResourceInfo = $dscResource
                        LastWriteTimes  = [pscustomobject]@{} # we aren't caching file timestamps in this fast path
                    }
                }
                return $dscResourceCacheEntries
            }
        }

        $refreshCache = $false

        $cacheFilePath = if ($IsWindows) {
            # PS 6+ on Windows
            Join-Path -Path $env:LocalAppData -ChildPath "dsc\PSAdapterCache.json"
        }
        else {
            # PS 6+ on Linux/Mac
            Join-Path -Path $env:HOME -ChildPath ".dsc\PSAdapterCache.json"
        }

        if (Test-Path $cacheFilePath) {
            Write-Verbose -Verbose -Message "Reading from Get-DscResource cache file $cacheFilePath"

            $cache = Get-Content -Raw -Path $cacheFilePath | ConvertFrom-Json

            if ($cache.CacheSchemaVersion -ne $script:CurrentCacheSchemaVersion) {
                $refreshCache = $true
                $msg = "Incompatible version of cache in file '{0}' (expected '{1}')" -f @(
                    $cache.CacheSchemaVersion
                    $script:CurrentCacheSchemaVersion
                )
                Write-Verbose -Verbose -Message $msg
            }
            else {
                $dscResourceCacheEntries = $cache.ResourceCache

                if ($dscResourceCacheEntries.Count -eq 0) {
                    # if there is nothing in the cache file - refresh cache
                    $refreshCache = $true

                    Write-Debug -Debug -Message "Filtered DscResourceCache cache is empty"
                }
                else {
                    Write-Debug -Debug -Message "Checking cache for stale entries"

                    foreach ($cacheEntry in $dscResourceCacheEntries) {

                        $cacheEntry.LastWriteTimes.PSObject.Properties | ForEach-Object {

                            if (Test-Path $_.Name) {
                                $file_LastWriteTime = (Get-Item $_.Name).LastWriteTime
                                # Truncate DateTime to seconds
                                $file_LastWriteTime = $file_LastWriteTime.AddTicks( - ($file_LastWriteTime.Ticks % [TimeSpan]::TicksPerSecond));

                                $cache_LastWriteTime = [DateTime]$_.Value
                                # Truncate DateTime to seconds
                                $cache_LastWriteTime = $cache_LastWriteTime.AddTicks( - ($cache_LastWriteTime.Ticks % [TimeSpan]::TicksPerSecond));

                                if (-not ($file_LastWriteTime.Equals($cache_LastWriteTime))) {
                                    Write-Debug -Debug -Message "Detected stale cache entry '$($_.Name)'"
                                    [Diagnostics.CodeAnalysis.SuppressMessageAttribute(
                                        'PSUseDeclaredVarsMoreThanAssignments',
                                        '',
                                        Justification = 'False positive'
                                    )]
                                    $refreshCache = $true
                                    break
                                }
                            }
                            else {
                                Write-Debug -Debug -Message "Detected non-existent cache entry '$($_.Name)'"
                                $refreshCache = $true
                                break
                            }
                        }

                        if ($refreshCache) { break }
                    }

                    if (-not $refreshCache) {
                        Write-Debug -Debug -Message "Checking cache for stale PSModulePath"

                        $m = $env:PSModulePath.Split([IO.Path]::PathSeparator, [System.StringSplitOptions]::RemoveEmptyEntries) | ForEach-Object { Get-ChildItem -Directory -LiteralPath $_ -Depth 1 -ErrorAction Ignore }

                        $hs_cache = [System.Collections.Generic.HashSet[string]]($cache.PSModulePaths)
                        $hs_live = [System.Collections.Generic.HashSet[string]]($m.FullName)
                        $hs_cache.SymmetricExceptWith($hs_live)
                        $diff = $hs_cache

                        Write-Debug -Debug -Message "PSModulePath diff '$diff'"
                        if ($diff.Count -gt 0) {
                            $refreshCache = $true
                        }
                    }
                }
            }
        }
        else {
            Write-Verbose -Verbose -Message "Cache file not found '$cacheFilePath'"
            $refreshCache = $true
        }

        if ($refreshCache) {
            Write-Verbose -Verbose -Message "Constructing Get-DscResource cache"

            # create a list object to store cache of Get-DscResource
            [dscResourceCacheEntry[]]$dscResourceCacheEntries = [System.Collections.Generic.List[Object]]::new()

            $DscResources = [System.Collections.Generic.List[DscResourceInfo]]::new()
            $manifestsByClassFile = @{}
            $dscResourceModulePsd1s = Get-DscModuleManifestList
            if ($null -ne $dscResourceModulePsd1s) {
                $modules = Get-Module -ListAvailable -Name ($dscResourceModulePsd1s) -ErrorAction Ignore
                $modulePaths = @{}
                foreach ($mod in $modules) {
                    if (-not ($modulePaths.ContainsKey($mod.Name))) {
                        # from several modules with the same name select the one with the highest version
                        $selectedMod = $modules | Where-Object Name -EQ $mod.Name
                        if ($selectedMod.Count -gt 1) {
                            Write-Debug -Debug -Message "Found $($selectedMod.Count) modules with name '$($mod.Name)'"
                            $selectedMod = $selectedMod | Sort-Object -Property Version -Descending | Select-Object -First 1
                        }
                        $modulePaths.Add($mod.Name, $selectedMod.Path)

                        [System.Collections.Generic.List[DscResourceInfo]]$r = LoadPowerShellClassResourcesFromModule -moduleInfo $selectedMod -manifestsByClassFile $manifestsByClassFile
                        if ($r) {
                            $DscResources.AddRange($r)
                        }
                    }
                }
            }

            foreach ($dscResource in $DscResources) {
                $moduleName = $dscResource.ModuleName

                # fill in resource files (and their last-write-times) that will be used for up-do-date checks
                $lastWriteTimes = @{}
                Get-ChildItem -Recurse -File -LiteralPath $dscResource.ParentPath -Include "*.ps1", "*.psd1", "*.psm1", "*.mof" -ErrorAction Ignore | ForEach-Object {
                    $lastWriteTimes.Add($_.FullName, $_.LastWriteTime)
                }
                # the version and the nested modules come from manifests, which can be outside the folder of the class file
                foreach ($manifestPath in $manifestsByClassFile[$dscResource.Module]) {
                    $lastWriteTimes[$manifestPath] = (Get-Item -LiteralPath $manifestPath).LastWriteTime
                }

                $dscResourceCacheEntries += [dscResourceCacheEntry]@{
                    Type            = "$moduleName/$($dscResource.Name)"
                    DscResourceInfo = $dscResource
                    LastWriteTimes  = $lastWriteTimes
                }
            }

            [dscResourceCache]$cache = [dscResourceCache]::new()
            $cache.ResourceCache = $dscResourceCacheEntries
            $m = $env:PSModulePath.Split([IO.Path]::PathSeparator, [System.StringSplitOptions]::RemoveEmptyEntries) | ForEach-Object { Get-ChildItem -Directory -LiteralPath $_ -Depth 1 -ErrorAction Ignore }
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

            # workaround: script based resources do not validate Get parameter consistency, so we need to remove any parameters the author chose not to include in Get-TargetResource
            switch ([dscResourceType]$cachedDscResourceInfo.ImplementationDetail) {

                'ClassBased' {
                    try {
                        # load powershell class from external module
                        $resource = GetTypeInstanceFromModule -modulename $cachedDscResourceInfo.ModuleName -classname $cachedDscResourceInfo.Name
                        $dscResourceInstance = $resource::New()

                        $ValidProperties = $cachedDscResourceInfo.Properties.Name

                        Write-Debug -Debug -Message "Valid properties: $($ValidProperties | ConvertTo-Json)"

                        if ($DesiredState.properties) {
                            # set each property of $dscResourceInstance to the value of the property in the $desiredState INPUT object
                            $DesiredState.properties.psobject.properties | ForEach-Object -Process {
                                # handle input objects by converting them to a hash table
                                $validateProperty = $cachedDscResourceInfo.Properties | Where-Object -Property Name -EQ $_.Name
                                if ($_.Value -is [System.Management.Automation.PSCustomObject]) {
                                    if ($validateProperty -and $validateProperty.PropertyType -in @('PSCredential', 'System.Management.Automation.PSCredential')) {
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

                                            $dscResourceInstance.$($_.Name) =
                                                [System.Management.Automation.PSCredential]::new($username, $password)
                                        }
                                        elseif ($hasTextCred) {
                                            Write-Debug -Debug -Message "Credential object '$($_.Name)' - Text"

                                            $username = $_.Value.Username
                                            $password = $_.Value.Password |
                                                ConvertTo-SecureString -AsPlainText -Force

                                            $dscResourceInstance.$($_.Name) =
                                                [System.Management.Automation.PSCredential]::new($username, $password)
                                        }
                                    }
                                    else {
                                        $dscResourceInstance.$($_.Name) = $_.Value.psobject.properties | ForEach-Object -Begin {
                                            [Diagnostics.CodeAnalysis.SuppressMessageAttribute(
                                                'PSUseDeclaredVarsMoreThanAssignments',
                                                '',
                                                Justification = 'False positive'
                                            )]
                                            $propertyHash = @{}
                                        } -Process {
                                            $propertyHash[$_.Name] = $_.Value
                                        } -End { $propertyHash }
                                    }
                                }
                                else {
                                    if ($validateProperty -and $validateProperty.PropertyType -in @('SecureString', 'System.Security.SecureString') -and -not [string]::IsNullOrEmpty($_.Value)) {
                                        $dscResourceInstance.$($_.Name) = ConvertTo-SecureString -AsPlainText $_.Value -Force
                                    } else {
                                        $dscResourceInstance.$($_.Name) = $_.Value
                                    }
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

                                    }
                                    else {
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
                                $t = $dscResourceInstance.GetType()
                                $hasFilter = $null -ne $DesiredState.properties -and
                                ($DesiredState.properties.PSObject.Properties | Measure-Object).Count -gt 0

                                $method = GetExportMethod -ResourceType $t -HasFilterProperties $hasFilter -ResourceTypeName $DesiredState.Type

                                $resultArray = @()
                                if ($hasFilter) {
                                    $raw_obj_array = $method.Invoke($null, @($dscResourceInstance))
                                } else {
                                    $raw_obj_array = $method.Invoke($null, $null)
                                }

                                foreach ($raw_obj in $raw_obj_array) {
                                    $Result_obj = @{}
                                    $ValidProperties | ForEach-Object {
                                        if ($raw_obj.$_ -is [System.Enum]) {
                                            $Result_obj[$_] = $raw_obj.$_.ToString()
                                        }
                                        else {
                                            $Result_obj[$_] = $raw_obj.$_
                                        }
                                    }
                                    $resultArray += $Result_obj
                                }
                                $addToActualState = $resultArray
                            }
                        }
                    }
                    catch {

                        Write-Error ('Exception: ' + $_.Exception.Message)
                        exit 1
                    }
                }
                Default {
                    Write-Error ('Resource ImplementationDetail not supported: ' + $cachedDscResourceInfo.ImplementationDetail)
                    exit 1
                }
            }

            return $addToActualState
        }
        else {
            $dsJSON = $DesiredState | ConvertTo-Json -Depth 10
            Write-Error ('Can not find type "' + $DesiredState.type + '" for resource "' + $dsJSON + '". Please ensure that Get-DscResource returns this resource type.')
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

function GetClassBasedCapabilities ($functionMemberAst) {
    $capabilities = [System.Collections.Generic.List[string[]]]::new()
    # These are the methods that we can potentially expect in a class-based DSC resource.
    $availableMethods = @('get', 'set', 'setHandlesExist', 'whatIf', 'test', 'delete', 'export')
    $methods = $functionMemberAst | Where-Object { $_ -is [System.Management.Automation.Language.FunctionMemberAst] -and $_.Name -in $availableMethods }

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

    return ($capabilities | Select-Object -Unique)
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

# format expected for configuration output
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
}

# dsc resource type (settable clone)
class DscResourceInfo {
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
    [System.Collections.Generic.List[DscResourcePropertyInfo]] $Properties
    [string[]] $Capabilities
}

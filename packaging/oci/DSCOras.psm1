# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$script:RegistryName = 'orasdscartifacts'
$script:RegistryServer = "$script:RegistryName.azurecr.io"
$script:ArtifactType = 'application/vnd.microsoft.dsc.resource.v1+zip'
$script:ResourceManifestNamePattern = '^[a-zA-Z0-9][a-zA-Z0-9_.-]*\.dsc\.(resource|adaptedResource)\.json$'
$script:ImplementationManifestPattern = '\.dsc\.(resource|adaptedResource|configResource|manifests|action|extension)\.(json|ya?ml)$'
$script:MaximumArchiveEntryCount = 4096
$script:MaximumArchiveEntryExpandedSize = 256MB
$script:MaximumArchiveExpandedSize = 1GB
$script:MaximumResourceManifestLayerSize = 1MB
$script:MaximumArchiveLayerSize = 256MB

if (-not ('DSCOras.ArchiveChecksum' -as [type])) {
    Add-Type -TypeDefinition @'
namespace DSCOras
{
    public static class ArchiveChecksum
    {
        private static readonly uint[] Table = CreateTable();

        private static uint[] CreateTable()
        {
            var table = new uint[256];
            for (uint index = 0; index < table.Length; index++)
            {
                uint value = index;
                for (int bit = 0; bit < 8; bit++)
                    value = (value >> 1) ^ ((value & 1) == 0 ? 0 : 0xEDB88320U);
                table[index] = value;
            }
            return table;
        }

        public static uint Append(uint checksum, byte[] buffer, int count)
        {
            uint value = ~checksum;
            for (int index = 0; index < count; index++)
                value = Table[(value ^ buffer[index]) & 0xff] ^ (value >> 8);
            return ~value;
        }
    }
}
'@
}

function Open-DscArtifactArchive {
    param([string]$Path)

    $archive = [System.IO.Compression.ZipFile]::OpenRead($Path)
    try {
        if ($archive.Entries.Count -gt $script:MaximumArchiveEntryCount) {
            throw "Implementation ZIP exceeds the entry count limit of $script:MaximumArchiveEntryCount."
        }
        [long]$declaredSize = 0
        foreach ($entry in $archive.Entries) {
            if ($entry.FullName -match $script:ImplementationManifestPattern) {
                throw "Implementation ZIP contains a DSC manifest: '$($entry.FullName)'."
            }
            if ($entry.Length -gt $script:MaximumArchiveEntryExpandedSize) {
                throw "Implementation ZIP entry '$($entry.FullName)' exceeds the expanded size limit of $script:MaximumArchiveEntryExpandedSize bytes."
            }
            if ($entry.Length -gt ($script:MaximumArchiveExpandedSize - $declaredSize)) {
                throw "Implementation ZIP exceeds the total expanded size limit of $script:MaximumArchiveExpandedSize bytes."
            }
            $declaredSize += $entry.Length
        }
        $buffer = [byte[]]::new(81920)
        [long]$totalSize = 0
        foreach ($entry in $archive.Entries) {
            $stream = $entry.Open()
            try {
                [long]$entrySize = 0
                [uint32]$checksum = 0
                while ($true) {
                    $remainingSize = [Math]::Min(
                        $script:MaximumArchiveEntryExpandedSize - $entrySize,
                        $script:MaximumArchiveExpandedSize - $totalSize
                    )
                    $remainingSize = [Math]::Min($remainingSize, $entry.Length - $entrySize)
                    $readSize = [int][Math]::Min($buffer.Length, $remainingSize + 1)
                    $read = $stream.Read($buffer, 0, $readSize)
                    if ($read -eq 0) {
                        break
                    }
                    $entrySize += $read
                    $totalSize += $read
                    if ($entrySize -gt $script:MaximumArchiveEntryExpandedSize -or
                        $totalSize -gt $script:MaximumArchiveExpandedSize) {
                        throw "Implementation ZIP exceeds an expanded size limit while reading '$($entry.FullName)'."
                    }
                    if ($entrySize -gt $entry.Length) {
                        throw "Implementation ZIP entry '$($entry.FullName)' expanded size does not match its declared length."
                    }
                    $checksum = [DSCOras.ArchiveChecksum]::Append($checksum, $buffer, $read)
                }
                if ($entrySize -ne $entry.Length) {
                    throw "Implementation ZIP entry '$($entry.FullName)' expanded size does not match its declared length."
                }
                # Older runtimes can truncate entry reads without validating their CRC.
                if ($checksum -ne $entry.Crc32) {
                    throw "Implementation ZIP entry '$($entry.FullName)' failed CRC32 verification."
                }
            } finally {
                $stream.Dispose()
            }
        }
        return $archive
    } catch {
        $archive.Dispose()
        throw
    }
}

function Test-DscArtifactResourceManifest {
    param(
        [hashtable]$Resource,
        [string]$ResourceType,
        [string]$Version,
        [string]$ManifestName
    )

    if ($Resource.type -ne $ResourceType -or $Resource.version -cne $Version) {
        throw 'Resource manifest does not match the requested resource type and version.'
    }
    $slug = $ResourceType.Split('/')[1].ToLowerInvariant()
    $expectedName = $Resource.requireAdapter ? "$slug.dsc.adaptedResource.json" : "$slug.dsc.resource.json"
    if ($ManifestName -cne $expectedName) {
        throw "Resource manifest filename '$ManifestName' does not match its resource type and requireAdapter status; expected '$expectedName'."
    }
}

function Invoke-OrasCommand {
    param(
        [string[]]$Arguments,
        [string]$InputText,
        [string]$OutputPath,
        [long]$MaximumOutputSize
    )

    if ($PSBoundParameters.ContainsKey('OutputPath')) {
        if ($MaximumOutputSize -le 0) {
            throw 'A positive output size limit is required for a layer transfer.'
        }
        $command = Get-Command oras -CommandType Application -ErrorAction Stop | Select-Object -First 1
        $start = [System.Diagnostics.ProcessStartInfo]::new()
        $start.FileName = $command.Source
        $start.UseShellExecute = $false
        $start.RedirectStandardOutput = $true
        $nativeArguments = @($Arguments)
        $outputIndex = [Array]::IndexOf($nativeArguments, '--output')
        if ($outputIndex -ge 0) {
            $nativeArguments[$outputIndex + 1] = '-'
        }
        foreach ($argument in $nativeArguments) {
            $start.ArgumentList.Add($argument)
        }
        $process = [System.Diagnostics.Process]::new()
        $process.StartInfo = $start
        $output = $null
        $started = $false
        try {
            $output = [System.IO.File]::Open($OutputPath, [System.IO.FileMode]::CreateNew)
            $started = $process.Start()
            if (-not $started) {
                throw 'Unable to start oras for layer transfer.'
            }
            $buffer = [byte[]]::new(81920)
            [long]$written = 0
            while ($true) {
                $readSize = [int][Math]::Min($buffer.Length, $MaximumOutputSize - $written + 1)
                $read = $process.StandardOutput.BaseStream.Read($buffer, 0, $readSize)
                if ($read -eq 0) {
                    break
                }
                if ($read -gt ($MaximumOutputSize - $written)) {
                    throw "OCI layer transfer exceeds the size limit of $MaximumOutputSize bytes."
                }
                $output.Write($buffer, 0, $read)
                $written += $read
            }
            $process.WaitForExit()
            if ($process.ExitCode -ne 0) {
                throw "oras $($Arguments[0]) failed with exit code $($process.ExitCode)."
            }
        } finally {
            try {
                if ($started -and -not $process.HasExited) {
                    Stop-Process -Id $process.Id -ErrorAction Stop
                    $process.WaitForExit()
                }
            } finally {
                if ($output) {
                    $output.Dispose()
                }
                $process.Dispose()
            }
        }
        return
    }
    if ($PSBoundParameters.ContainsKey('InputText')) {
        $InputText | & oras @Arguments
    } else {
        & oras @Arguments
    }
    if ($LASTEXITCODE -ne 0) {
        throw "oras $($Arguments[0]) failed with exit code $LASTEXITCODE."
    }
}

function Connect-DscRegistry {
    $null = Get-Command oras -ErrorAction Stop
    $null = Get-Command az -ErrorAction Stop
    $accessToken = $null
    try {
        $accessToken = (& az acr login --name $script:RegistryName --expose-token `
            --query accessToken --output tsv --only-show-errors | Out-String).Trim()
        if ($LASTEXITCODE -ne 0) {
            throw "az acr login failed with exit code $LASTEXITCODE. Sign in with az login before using DSCOras."
        }
        if ([string]::IsNullOrWhiteSpace($accessToken)) {
            throw 'az acr login returned an empty access token.'
        }
        Invoke-OrasCommand -Arguments @(
            'login', $script:RegistryServer,
            '--username', '00000000-0000-0000-0000-000000000000',
            '--password-stdin'
        ) -InputText $accessToken | Out-Host
    } finally {
        $accessToken = $null
    }
}

function Get-DscHostPlatform {
    $hostOS = $IsWindows ? 'windows' : ($IsMacOS ? 'darwin' : 'linux')
    $hostArchitecture = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString()
    $architecture = switch ($hostArchitecture) {
        'X64' { 'amd64' }
        'Arm64' { 'arm64' }
        default { throw "Unsupported host architecture: $hostArchitecture" }
    }
    "$hostOS-$architecture"
}

function Get-DscResourceCachePath {
    if ($IsWindows) {
        if ([string]::IsNullOrWhiteSpace($env:LOCALAPPDATA)) {
            throw 'LOCALAPPDATA is not set; cannot locate the DSC resource cache.'
        }
        $root = Join-Path $env:LOCALAPPDATA 'dsc'
    } else {
        $root = Join-Path $HOME '.dsc'
    }
    Join-Path $root 'resourceCache'
}

function Get-DscArtifactLayerSize {
    param([hashtable]$Layer)

    if (($Layer.size -isnot [int] -and $Layer.size -isnot [long]) -or
        $Layer.digest -cnotmatch '^sha256:[0-9a-f]{64}$' -or $Layer.size -le 0) {
        throw 'Invalid OCI layer digest or size.'
    }
    $maximumSize = switch ($Layer.mediaType) {
        'application/json' { $script:MaximumResourceManifestLayerSize }
        'application/zip' { $script:MaximumArchiveLayerSize }
        default { throw "Unsupported OCI layer media type: '$($Layer.mediaType)'." }
    }
    if ($Layer.size -gt $maximumSize) {
        throw "OCI layer exceeds the size limit of $maximumSize bytes."
    }
    [long]$Layer.size
}

function Save-DscArtifactLayer {
    param(
        [string]$Repository,
        [hashtable]$Layer,
        [string]$Path
    )

    $size = Get-DscArtifactLayerSize -Layer $Layer
    $null = Invoke-OrasCommand -Arguments @(
        'blob', 'fetch', "$Repository@$($Layer.digest)", '--output', $Path
    ) -OutputPath $Path -MaximumOutputSize $size
    $digest = 'sha256:' + (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($digest -cne $Layer.digest -or (Get-Item -LiteralPath $Path).Length -ne $Layer.size) {
        throw "Downloaded layer failed digest or size verification: '$Path'."
    }
}

function Enter-DscResourceCacheLock {
    param([string]$Path)

    $identity = [System.IO.Path]::GetFullPath($Path)
    $identity = $identity.ToUpperInvariant()
    $hash = [System.Security.Cryptography.SHA256]::HashData([System.Text.Encoding]::UTF8.GetBytes($identity))
    $prefix = 'Global\dsc-resource-cache-'
    $mutex = [System.Threading.Mutex]::new($false, $prefix + [Convert]::ToHexString($hash))
    try {
        try {
            if (-not $mutex.WaitOne([TimeSpan]::FromSeconds(30))) {
                throw "Timed out waiting for the resource cache lock: '$Path'."
            }
        } catch [System.Threading.AbandonedMutexException] {
            Write-Warning "Recovering an abandoned resource cache lock: '$Path'."
        }
        $mutex
    } catch {
        $mutex.Dispose()
        throw
    }
}

function Get-DscResourceCapability {
    [OutputType([string])]
    param([System.Collections.IDictionary]$Resource)

    if ($Resource.requireAdapter) {
        return $Resource.capabilities | Sort-Object -Unique
    }

    $capabilities = [System.Collections.Generic.List[string]]::new()
    foreach ($operation in @('get', 'set', 'test', 'delete', 'export', 'resolve')) {
        if ($null -ne $Resource[$operation]) {
            $capabilities.Add($operation)
        }
    }
    foreach ($operation in @('set', 'delete')) {
        $method = $Resource[$operation]
        if ($null -eq $method) {
            continue
        }
        $whatIfArgs = @($method.args | Where-Object {
            $_ -is [System.Collections.IDictionary] -and $_.Contains('whatIfArg')
        })
        if ($method.supportsWhatIf -eq $true -or $whatIfArgs.Count -gt 0) {
            $capabilities.Add("${operation}WhatIf")
        }
    }
    if ($Resource.set.handlesExist -eq $true) {
        $capabilities.Add('setHandlesExist')
    }
    if ($null -ne $Resource.whatIf) {
        $capabilities.Add('setWhatIf')
    }
    return $capabilities | Sort-Object -Unique
}

function Publish-Artifact {
    <#
    .SYNOPSIS
    Publishes resource manifests and shared implementation ZIPs as OCI artifacts.

    .DESCRIPTION
    Combines All and OS-specific ResourcePackageFiles definitions. Each resource gets
    resourceName-version tags, platform-specific child artifacts, and an OCI index.
    ZIPs contain only zipContents; each manifest input must describe one resource.
    Alternatively, publishes a prepared resource-packages directory without build metadata
    or rebuilding. Each package subfolder contains one ZIP and its individual manifests.
    YAML manifests require the ConvertFrom-Yaml command.
    ORAS and Azure CLI must be installed. Sign in with az login before publishing;
    the module obtains an ACR access token and authenticates ORAS through stdin.

    .PARAMETER PackageName
    Resource package name from data.build.json.

    .PARAMETER Platforms
    OCI platforms to publish, using artifacts built for the corresponding Rust targets.
    When omitted, uses the host platform and bin/release artifacts.

    .PARAMETER Path
    Prepared resource-packages directories, or package subdirectories containing their ZIPs
    and resource manifests. Paired positionally with Platform. Does not rebuild packages
    or read data.build.json.

    .PARAMETER Platform
    OCI platform for each corresponding Path. Path and Platform must have equal counts.
    Required because ZIPs do not identify their target platform.

    .EXAMPLE
    Publish-Artifact -PackageName Microsoft.Windows.Registry

    .EXAMPLE
    Publish-Artifact -PackageName Microsoft.OpenSSH.SSHD `
        -Platforms windows-amd64, windows-arm64

    .EXAMPLE
    Publish-Artifact -Path .\bin\release\resource-packages -Platform windows-arm64

    .EXAMPLE
    Publish-Artifact -Path .\windows-packages, .\linux-packages `
        -Platform windows-arm64, linux-amd64

    .OUTPUTS
    None.
    #>
    [CmdletBinding(DefaultParameterSetName = 'Build')]
    param (
        [Parameter(Mandatory, ParameterSetName = 'Build')]
        [ValidateNotNullOrEmpty()]
        [string]$PackageName,
        [Parameter(ParameterSetName = 'Build')]
        [ValidateSet(
            'linux-amd64', 'linux-arm64', 'darwin-amd64', 'darwin-arm64',
            'windows-amd64', 'windows-arm64'
        )]
        [string[]]$Platforms,
        [Parameter(Mandatory, ParameterSetName = 'Path')]
        [ValidateNotNullOrEmpty()]
        [string[]]$Path,
        [Parameter(Mandatory, ParameterSetName = 'Path')]
        [ValidateSet(
            'linux-amd64', 'linux-arm64', 'darwin-amd64', 'darwin-arm64',
            'windows-amd64', 'windows-arm64'
        )]
        [string[]]$Platform
    )

    $packageInputs = [System.Collections.Generic.List[hashtable]]::new()
    if ($PSCmdlet.ParameterSetName -eq 'Path') {
        if ($Path.Count -ne $Platform.Count) {
            throw 'Path and Platform must have equal counts, paired positionally.'
        }
        for ($inputIndex = 0; $inputIndex -lt $Path.Count; $inputIndex++) {
            $inputPath = $Path[$inputIndex]
            $root = Get-Item -LiteralPath $inputPath -ErrorAction Stop
            if (-not $root.PSIsContainer) {
                throw "Expected a resource package directory: '$inputPath'."
            }
            $directories = if (@(Get-ChildItem -LiteralPath $root.FullName -File -Filter '*.zip').Count -gt 0) {
                @($root)
            } else {
                @(Get-ChildItem -LiteralPath $root.FullName -Directory | Sort-Object Name)
            }
            if ($directories.Count -eq 0) {
                throw "No resource packages found in '$inputPath'."
            }
            foreach ($directory in $directories) {
                $zips = @(Get-ChildItem -LiteralPath $directory.FullName -File -Filter '*.zip')
                if ($zips.Count -ne 1) {
                    throw "Expected exactly one resource ZIP in '$($directory.FullName)'."
                }
                $packageInputs.Add(@{
                    PackageName = $zips[0].BaseName
                    Platform = $Platform[$inputIndex]
                    Directory = $directory.FullName
                    ZipPath = $zips[0].FullName
                })
            }
        }
    } else {
        Import-Module (Join-Path $PSScriptRoot '..' '..' 'helpers.build.psm1')
        $useCurrent = -not $PSBoundParameters.ContainsKey('Platforms')
        if ($useCurrent) {
            $Platforms = @(Get-DscHostPlatform)
        }
        if ($Platforms.Count -eq 0) {
            throw 'At least one platform must be specified.'
        }
        $buildData = Import-DscBuildData
        foreach ($section in @('All', 'Linux', 'macOS', 'Windows')) {
            $definition = $buildData.ResourcePackageFiles.$section[$PackageName]
            $buildData.ResourcePackageFiles.$section = @{}
            if ($null -ne $definition) {
                $buildData.ResourcePackageFiles.$section[$PackageName] = $definition
            }
        }

        $targets = @{
            'linux-amd64' = 'x86_64-unknown-linux-gnu'
            'linux-arm64' = 'aarch64-unknown-linux-gnu'
            'darwin-amd64' = 'x86_64-apple-darwin'
            'darwin-arm64' = 'aarch64-apple-darwin'
            'windows-amd64' = 'x86_64-pc-windows-msvc'
            'windows-arm64' = 'aarch64-pc-windows-msvc'
        }
        $platformOS = @{ linux = 'Linux'; darwin = 'macOS'; windows = 'Windows' }
        $targetPlatforms = @($Platforms | ForEach-Object { $_.ToLowerInvariant() } | Select-Object -Unique)
        foreach ($targetPlatform in $targetPlatforms) {
            $OS = $platformOS[$targetPlatform.Split('-')[0]]
            $definitions = @(
                $buildData.ResourcePackageFiles.All[$PackageName]
                $buildData.ResourcePackageFiles.$OS[$PackageName]
            ) | Where-Object { $null -ne $_ }
            if (@($definitions).Count -eq 0) {
                throw "Package not found: $PackageName for OS $OS"
            }
            if (@($definitions.manifests).Count -eq 0) {
                throw "No manifests defined for package '$PackageName' for OS '$OS'."
            }
        }
        foreach ($targetPlatform in $targetPlatforms) {
            $target = $useCurrent ? 'current' : $targets[$targetPlatform]
            $artifactDirectory = Get-ArtifactDirectoryPath -Architecture $target -Release
            Build-DscResourcePackage -BuildData $buildData -ArtifactDirectory $artifactDirectory -Architecture $target
            $directory = Join-Path $artifactDirectory.Bin 'resource-packages' $PackageName
            $packageInputs.Add(@{
                PackageName = $PackageName
                Platform = $targetPlatform
                Directory = $directory
                ZipPath = Join-Path $directory "$PackageName.zip"
            })
        }
    }

    $artifactType = $script:ArtifactType
    $created = [DateTime]::UtcNow.ToString('o')
    $prepared = [System.Collections.Generic.List[hashtable]]::new()
    $publications = [System.Collections.Generic.Dictionary[string,hashtable]]::new([System.StringComparer]::Ordinal)
    $packagePlatforms = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::OrdinalIgnoreCase)
    $resourcePlatforms = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
    # Prepare every platform before publishing so missing artifacts cannot produce a partial index.
    foreach ($inputPackage in $packageInputs) {
        $PackageName = $inputPackage.PackageName
        if ($PackageName -cnotmatch '^[a-zA-Z0-9][a-zA-Z0-9_.-]*$') {
            throw "Invalid resource package name: '$PackageName'."
        }
        $repository = "$script:RegistryServer/dsc/resource/" + $PackageName.ToLowerInvariant()
        $platform = $inputPackage.Platform.ToLowerInvariant()
        if (-not $packagePlatforms.Add("$repository/$platform")) {
            throw "Duplicate resource package '$PackageName' for platform '$platform'."
        }
        if ((Get-Item -LiteralPath $inputPackage.ZipPath).Length -gt $script:MaximumArchiveLayerSize) {
            throw "Compressed ZIP exceeds the layer size limit of $script:MaximumArchiveLayerSize bytes."
        }
        $archive = Open-DscArtifactArchive -Path $inputPackage.ZipPath
        $archive.Dispose()
        $manifests = @(Get-ChildItem -LiteralPath $inputPackage.Directory -File -ErrorAction Stop |
            Where-Object { $_.Name -match '\.dsc\.(adaptedResource|resource|manifests)\.(json|ya?ml)$' } |
            Sort-Object Name)
        if ($manifests.Count -eq 0) {
            throw "No resource manifests found in '$($inputPackage.Directory)'."
        }
        $platformResources = [System.Collections.Generic.Dictionary[string,hashtable]]::new([System.StringComparer]::Ordinal)
        foreach ($manifest in $manifests) {
            $source = $manifest
            $content = Get-Content -LiteralPath $source.FullName -Raw -ErrorAction Stop
            if ($source.Extension -in @('.yaml', '.yml')) {
                $null = Get-Command ConvertFrom-Yaml -ErrorAction Stop
                $document = $content | ConvertFrom-Yaml
            } else {
                $document = $content | ConvertFrom-Json -AsHashtable -Depth 100
            }
            if (-not $document.type -or $document.resources -or $document.adaptedResources -or
                $document.actions -or $document.extensions) {
                throw "Expected an individual resource manifest in '$($source.FullName)', not a bundle."
            }
            foreach ($resource in @($document)) {
                $resourceJson = ($resource | ConvertTo-Json -Depth 100) + [Environment]::NewLine
                if ([System.Text.Encoding]::UTF8.GetByteCount($resourceJson) -gt $script:MaximumResourceManifestLayerSize) {
                    throw "Resource manifest exceeds the layer size limit of $script:MaximumResourceManifestLayerSize bytes."
                }
                if ($resource.type -notmatch '^[^/]+/[^/]+$' -or [string]::IsNullOrWhiteSpace($resource.version)) {
                    throw "Missing or invalid resource type/version in '$($source.FullName)'."
                }
                $semanticVersion = $null
                if (-not [System.Management.Automation.SemanticVersion]::TryParse([string]$resource.version, [ref]$semanticVersion) -or
                    $semanticVersion.ToString() -cne $resource.version) {
                    throw "Invalid semantic version '$($resource.version)' in '$($source.FullName)'."
                }
                $slug = $resource.type.Split('/')[1].ToLowerInvariant()
                $manifestName = $resource.requireAdapter ? "$slug.dsc.adaptedResource.json" : "$slug.dsc.resource.json"
                if ($manifestName -cnotmatch $script:ResourceManifestNamePattern) {
                    throw "Resource '$($resource.type)' produces an invalid resource manifest filename: '$manifestName'."
                }
                $tag = "$slug-$($resource.version)"
                if ($tag -notmatch '^[a-z0-9_][a-zA-Z0-9_.-]{0,127}$') {
                    throw "Resource '$($resource.type)' produces an invalid OCI tag: $tag"
                }
                $childTag = "${tag}_$platform"
                if ($childTag -notmatch '^[a-z0-9_][a-zA-Z0-9_.-]{0,127}$') {
                    throw "Invalid platform-specific OCI tag: $childTag"
                }
                if ($platformResources.ContainsKey($tag)) {
                    throw "Duplicate resource tag '$tag' for platform '$platform'."
                }
                if (-not $resourcePlatforms.Add("$($resource.type.ToLowerInvariant())/$($resource.version)/$platform")) {
                    throw "Duplicate resource '$($resource.type)' version '$($resource.version)' for platform '$platform'."
                }
                $publicationKey = "$repository`:$tag"
                if ($publications.ContainsKey($publicationKey) -and $publications[$publicationKey].ResourceType -ne $resource.type) {
                    throw "Different resource types produce the same OCI tag '$tag'."
                }
                $kind = 'resource'
                if (-not $resource.requireAdapter) {
                    if ($resource.kind) {
                        $kind = $resource.kind.ToLowerInvariant()
                    } elseif ($null -ne $resource.adapter) {
                        $kind = 'adapter'
                    }
                }
                $annotations = @{
                    'org.opencontainers.image.created' = $created
                    'org.opencontainers.image.description' = [string]$resource.description
                    'com.microsoft.dsc.kind' = $kind
                    'com.microsoft.dsc.resource.id' = $resource.type
                    'com.microsoft.dsc.version' = $resource.version
                    'com.microsoft.dsc.capabilities' = ConvertTo-Json -InputObject @(Get-DscResourceCapability -Resource $resource) -Compress
                    'com.microsoft.dsc.require-adapter' = [string]$resource.requireAdapter
                }
                if ($resource.author) {
                    $annotations['com.microsoft.dsc.publisher'] = $resource.author
                }
                if (-not $publications.ContainsKey($publicationKey)) {
                    $publications[$publicationKey] = @{
                        ResourceType = $resource.type
                        Tag = $tag
                        Repository = $repository
                        PackageName = $PackageName
                        Directory = $inputPackage.Directory
                        Annotations = $annotations
                        Children = [System.Collections.Generic.List[hashtable]]::new()
                        Platforms = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
                    }
                }
                $null = $publications[$publicationKey].Platforms.Add($platform)
                $platformResources[$tag] = @{
                    Tag = $tag
                    ChildTag = $childTag
                    Platform = $platform
                    Resource = $resource
                    ManifestName = $manifestName
                    Annotations = $annotations
                    PublicationKey = $publicationKey
                    PackageName = $PackageName
                    Repository = $repository
                    Directory = $inputPackage.Directory
                    ZipPath = $inputPackage.ZipPath
                }
            }
        }
        foreach ($entry in $platformResources.Values) {
            $prepared.Add($entry)
        }
    }

    Connect-DscRegistry

    $catalog = Invoke-OrasCommand -Arguments @(
        'repo', 'ls', $script:RegistryServer, '--format', 'json'
    ) | ConvertFrom-Json -AsHashtable -Depth 100
    if (-not $catalog.ContainsKey('repositories')) {
        throw 'ORAS returned an invalid repository catalog.'
    }
    $repositoryTags = @{}
    $existingIndexes = [System.Collections.Generic.Dictionary[string,hashtable]]::new([System.StringComparer]::Ordinal)
    foreach ($publication in $publications.Values) {
        foreach ($repositoryName in ($catalog.repositories | Sort-Object -Unique)) {
            if (-not $repositoryName.StartsWith('dsc/resource/', [System.StringComparison]::Ordinal)) {
                continue
            }
            $repository = "$script:RegistryServer/$repositoryName"
            if (-not $repositoryTags.ContainsKey($repository)) {
                $listing = Invoke-OrasCommand -Arguments @(
                    'repo', 'tags', $repository, '--format', 'json'
                ) | ConvertFrom-Json -AsHashtable -Depth 100
                if (-not $listing.ContainsKey('tags')) {
                    throw "ORAS returned an invalid tag listing for '$repository'."
                }
                $tags = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
                foreach ($tag in $listing.tags) {
                    $null = $tags.Add($tag)
                }
                $repositoryTags[$repository] = $tags
            }
            if (-not $repositoryTags[$repository].Contains($publication.Tag)) {
                continue
            }
            $reference = "${repository}:$($publication.Tag)"
            if (-not $existingIndexes.ContainsKey($reference)) {
                $existingIndexes[$reference] = Invoke-OrasCommand -Arguments @('manifest', 'fetch', $reference) |
                    ConvertFrom-Json -AsHashtable -Depth 100
            }
            $existing = $existingIndexes[$reference]
            $sameIdentity = $existing.mediaType -eq 'application/vnd.oci.image.index.v1+json' -and
                $existing.artifactType -eq $script:ArtifactType -and
                $existing.annotations.'com.microsoft.dsc.resource.id' -eq $publication.ResourceType -and
                $existing.annotations.'com.microsoft.dsc.version' -ceq $publication.Annotations.'com.microsoft.dsc.version'
            if ($repository -eq $publication.Repository) {
                if (-not $sameIdentity) {
                    throw "Existing registry tag '$reference' has a different resource identity or is not a DSC resource index."
                }
            } elseif ($sameIdentity) {
                if (-not $existing.manifests) {
                    throw "Missing platform descriptors in '$reference'."
                }
                foreach ($descriptor in $existing.manifests) {
                    if (-not $descriptor.platform.os -or -not $descriptor.platform.architecture) {
                        throw "Invalid platform descriptor in '$reference'."
                    }
                    $existingPlatform = "$($descriptor.platform.os)-$($descriptor.platform.architecture)".ToLowerInvariant()
                    if ($publication.Platforms.Contains($existingPlatform)) {
                        throw "Resource '$($publication.ResourceType)' version '$($publication.Annotations.'com.microsoft.dsc.version')' for platform '$existingPlatform' is already published in '$repository'."
                    }
                }
            }
        }
    }

    $stagingDirectory = Join-Path ([System.IO.Path]::GetTempPath()) ([guid]::NewGuid().ToString())
    $null = New-Item -ItemType Directory -Path $stagingDirectory
    try {
        foreach ($entry in $prepared) {
            $PackageName = $entry.PackageName
            $repository = $entry.Repository
            $childTag = $entry.ChildTag
            $directory = Join-Path $stagingDirectory $PackageName ([guid]::NewGuid().ToString())
            $null = New-Item -ItemType Directory -Path $directory -Force
            $entry.Resource | ConvertTo-Json -Depth 100 |
                Set-Content -LiteralPath (Join-Path $directory $entry.ManifestName) -Encoding utf8NoBOM
            Copy-Item -LiteralPath $entry.ZipPath -Destination $directory
            $fileAnnotations = @{
                'com.microsoft.dsc.resource.id' = $entry.Resource.type
                'com.microsoft.dsc.resource.version' = $entry.Resource.version
            }
            $annotations = @{ '$manifest' = $entry.Annotations }
            $annotations[$entry.ManifestName] = $fileAnnotations
            $annotations["$PackageName.zip"] = $fileAnnotations
            $annotations | ConvertTo-Json -Depth 10 |
                Set-Content -LiteralPath (Join-Path $directory 'annotations.json') -Encoding utf8NoBOM

            Push-Location $directory
            try {
                Invoke-OrasCommand -Arguments @(
                    'push', "${repository}:$childTag",
                    '--artifact-type', $artifactType,
                    '--annotation-file', 'annotations.json',
                    '--export-manifest', (Join-Path $directory "$childTag.oci.json"),
                    "$($entry.ManifestName):application/json",
                    "$PackageName.zip`:application/zip"
                ) | Out-Host
                $descriptor = Invoke-OrasCommand -Arguments @(
                    'manifest', 'fetch', '--descriptor', "${repository}:$childTag"
                ) | ConvertFrom-Json
                if (-not $descriptor.mediaType -or -not $descriptor.digest -or $descriptor.size -le 0) {
                    throw "Invalid OCI descriptor returned for '$childTag'."
                }
            } finally {
                Pop-Location
            }
            $targetOS, $architecture = $entry.Platform.Split('-')
            $publications[$entry.PublicationKey].Children.Add(@{
                mediaType = $descriptor.mediaType
                digest = $descriptor.digest
                size = $descriptor.size
                platform = @{ os = $targetOS; architecture = $architecture }
                annotations = $entry.Annotations
            })
        }
        foreach ($publicationKey in ($publications.Keys | Sort-Object)) {
            $publication = $publications[$publicationKey]
            $index = @{
                schemaVersion = 2
                mediaType = 'application/vnd.oci.image.index.v1+json'
                artifactType = $artifactType
                manifests = @($publication.Children.ToArray())
                annotations = $publication.Annotations
            }
            $indexPath = Join-Path $stagingDirectory "$($publication.PackageName)_$($publication.Tag).index.json"
            $index | ConvertTo-Json -Depth 20 | Set-Content -LiteralPath $indexPath -Encoding utf8NoBOM
            Invoke-OrasCommand -Arguments @('manifest', 'push', "$($publication.Repository):$($publication.Tag)", $indexPath) | Out-Host
        }
    } finally {
        Remove-Item -LiteralPath $stagingDirectory -Recurse -Force
    }
}

function Find-Artifact {
    <#
    .SYNOPSIS
    Finds available OCI artifacts for a DSC resource type.

    .DESCRIPTION
    Searches resource-package repositories and matches resource IDs in OCI indexes,
    including resources that share a package. Returns one metadata object per available
    version and platform, including resource-list table fields from index and platform
    descriptor annotations, without downloading resource manifests or implementation ZIPs.

    .PARAMETER ResourceType
    Full DSC resource type, such as Microsoft.Windows/RegistryList.

    .PARAMETER Version
    Optional exact resource version. Omit to return all available versions.

    .PARAMETER Platform
    Optional OCI platform, such as windows-arm64. Omit to return all available platforms.

    .EXAMPLE
    Find-Artifact -ResourceType Microsoft.Windows/RegistryList

    .EXAMPLE
    Find-Artifact -ResourceType Microsoft.Windows/Registry -Version 1.0.0 -Platform windows-arm64

    .OUTPUTS
    DSCOras.Artifact metadata objects containing resource type, version, platform,
    kind, capabilities, required adapter, description, digest-pinned reference,
    index reference, descriptor details, and annotations.
    #>
    [CmdletBinding()]
    [OutputType('DSCOras.Artifact')]
    param(
        [Parameter(Mandatory)]
        [ValidatePattern('^[^/]+/[^/]+$')]
        [string]$ResourceType,
        [ValidateNotNullOrEmpty()]
        [string]$Version,
        [ValidateSet(
            'linux-amd64', 'linux-arm64', 'darwin-amd64', 'darwin-arm64',
            'windows-amd64', 'windows-arm64'
        )]
        [string]$Platform
    )

    $catalog = Invoke-OrasCommand -Arguments @(
        'repo', 'ls', $script:RegistryServer, '--format', 'json'
    ) | ConvertFrom-Json -AsHashtable -Depth 100
    if (-not $catalog.ContainsKey('repositories')) {
        throw 'ORAS returned an invalid repository catalog.'
    }
    $tagPrefix = $ResourceType.Split('/')[1].ToLowerInvariant() + '-'
    foreach ($name in ($catalog.repositories | Sort-Object -Unique)) {
        if (-not $name.StartsWith('dsc/resource/', [System.StringComparison]::Ordinal)) {
            continue
        }
        $repository = "$script:RegistryServer/$name"
        $listing = Invoke-OrasCommand -Arguments @(
            'repo', 'tags', $repository, '--format', 'json'
        ) | ConvertFrom-Json -AsHashtable -Depth 100
        if (-not $listing.ContainsKey('tags')) {
            throw "ORAS returned an invalid tag listing for '$repository'."
        }
        $tags = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
        foreach ($tag in $listing.tags) {
            $null = $tags.Add($tag)
        }
        foreach ($tag in ($tags | Sort-Object -CaseSensitive)) {
            if (-not $tag.StartsWith($tagPrefix, [System.StringComparison]::Ordinal) -or
                ($Version -and $tag -cne "$tagPrefix$Version")) {
                continue
            }
            $indexReference = "${repository}:$tag"
            $index = Invoke-OrasCommand -Arguments @(
                'manifest', 'fetch', $indexReference
            ) | ConvertFrom-Json -AsHashtable -Depth 100
            if ($index.mediaType -ne 'application/vnd.oci.image.index.v1+json' -or
                $index.artifactType -ne $script:ArtifactType -or
                $index.annotations.'com.microsoft.dsc.resource.id' -ne $ResourceType) {
                continue
            }
            $resourceVersion = $index.annotations.'com.microsoft.dsc.version'
            if ([string]::IsNullOrWhiteSpace($resourceVersion) -or -not $index.manifests) {
                throw "Missing resource version or platform descriptors in '$indexReference'."
            }
            if ($Version -and $resourceVersion -cne $Version) {
                continue
            }
            foreach ($descriptor in $index.manifests) {
                if (-not $descriptor.platform.os -or -not $descriptor.platform.architecture -or
                    -not $descriptor.digest -or -not $descriptor.mediaType -or $descriptor.size -le 0) {
                    throw "Invalid platform descriptor in '$indexReference'."
                }
                $availablePlatform = "$($descriptor.platform.os)-$($descriptor.platform.architecture)"
                if ($Platform -and $availablePlatform -ne $Platform) {
                    continue
                }
                $annotations = @{}
                foreach ($source in @($index.annotations, $descriptor.annotations)) {
                    if ($null -ne $source) {
                        foreach ($key in $source.Keys) {
                            $annotations[$key] = $source[$key]
                        }
                    }
                }
                if ($annotations.'com.microsoft.dsc.resource.id' -ne $ResourceType -or
                    $annotations.'com.microsoft.dsc.version' -cne $resourceVersion) {
                    throw "Platform annotations do not match resource identity in '$indexReference'."
                }
                $capabilities = $null
                if ($annotations.ContainsKey('com.microsoft.dsc.capabilities')) {
                    $capabilities = ConvertFrom-Json -InputObject $annotations.'com.microsoft.dsc.capabilities' -NoEnumerate -ErrorAction Stop
                    if ($capabilities -isnot [array] -or
                        @($capabilities | Where-Object { $_ -isnot [string] }).Count -gt 0) {
                        throw "Invalid capabilities annotation in '$indexReference'."
                    }
                }
                [pscustomobject]@{
                    PSTypeName = 'DSCOras.Artifact'
                    ResourceType = $index.annotations.'com.microsoft.dsc.resource.id'
                    Version = $resourceVersion
                    Kind = $annotations.'com.microsoft.dsc.kind'
                    Capabilities = $capabilities
                    RequireAdapter = $annotations.'com.microsoft.dsc.require-adapter'
                    Description = $annotations.'org.opencontainers.image.description'
                    Platform = $availablePlatform
                    Reference = "$repository@$($descriptor.digest)"
                    IndexReference = $indexReference
                    Digest = $descriptor.digest
                    MediaType = $descriptor.mediaType
                    Size = $descriptor.size
                    Annotations = $annotations
                }
            }
        }
    }
}

function Get-Artifact {
    <#
    .SYNOPSIS
    Downloads and expands a DSC resource into the user's resource cache.

    .DESCRIPTION
    Resolves a resource with Find-Artifact and downloads its digest-pinned implementation
    ZIP and resource manifest. Defaults to the latest stable semantic version for the host
    platform. Extracts into resourceCache/<ZIP name without extension>/<version> under
    LOCALAPPDATA/dsc on Windows or ~/.dsc elsewhere. Multiple versions coexist. Matching
    cached packages are reused; a different ZIP or platform replaces only that version's
    contents. Manifests for resources sharing the same package are preserved when the ZIP,
    version, and platform match.

    .PARAMETER ResourceType
    Full DSC resource type, such as Microsoft.Windows/RegistryList.

    .PARAMETER Version
    Optional exact resource version, including prereleases. Defaults to the latest stable version.

    .PARAMETER Platform
    Optional OCI platform, such as windows-arm64. Defaults to the current host platform.

    .EXAMPLE
    Get-Artifact -ResourceType Microsoft.Windows/RegistryList

    .EXAMPLE
    Get-Artifact -ResourceType Microsoft.Windows/Registry -Version 1.0.0 -Platform windows-arm64

    .OUTPUTS
    DSCOras.CachedArtifact with ResourceType, Version, Platform, Reference, Path, and ManifestPath.

    .NOTES
    Uses existing ORAS registry credentials. ZIPs and manifests are verified before installation.
    #>
    [CmdletBinding(SupportsShouldProcess)]
    [OutputType('DSCOras.CachedArtifact')]
    param(
        [Parameter(Mandatory)]
        [ValidatePattern('^[^/]+/[^/]+$')]
        [string]$ResourceType,
        [ValidateNotNullOrEmpty()]
        [string]$Version,
        [ValidateSet(
            'linux-amd64', 'linux-arm64', 'darwin-amd64', 'darwin-arm64',
            'windows-amd64', 'windows-arm64'
        )]
        [string]$Platform = (Get-DscHostPlatform)
    )

    $findParameters = @{ ResourceType = $ResourceType; Platform = $Platform }
    if ($PSBoundParameters.ContainsKey('Version')) {
        $findParameters.Version = $Version
    }
    $artifacts = @(Find-Artifact @findParameters)
    if (-not $PSBoundParameters.ContainsKey('Version')) {
        $stable = @(
            foreach ($entry in $artifacts) {
                $semanticVersion = [System.Management.Automation.SemanticVersion]::Parse($entry.Version)
                if (-not $semanticVersion.PreReleaseLabel) {
                    @{ Artifact = $entry; SemanticVersion = $semanticVersion }
                }
            }
        )
        if ($stable.Count -gt 0) {
            $latest = $stable | Sort-Object -Property SemanticVersion -Descending | Select-Object -First 1
            $artifacts = @($artifacts | Where-Object { $_.Version -ceq $latest.Artifact.Version })
        } else {
            $artifacts = @()
        }
    }
    if ($artifacts.Count -eq 0) {
        throw "No matching resource artifact for '$ResourceType', version '$Version', platform '$Platform'."
    }
    if ($artifacts.Count -ne 1) {
        throw "Multiple matching resource artifacts for '$ResourceType', platform '$Platform'."
    }
    $artifact = $artifacts[0]
    $null = [System.Management.Automation.SemanticVersion]::Parse($artifact.Version)
    $manifest = Invoke-OrasCommand -Arguments @('manifest', 'fetch', $artifact.Reference) |
        ConvertFrom-Json -AsHashtable -Depth 100
    if ($manifest.mediaType -ne 'application/vnd.oci.image.manifest.v1+json' -or
        $manifest.artifactType -ne $script:ArtifactType -or
        $manifest.annotations.'com.microsoft.dsc.resource.id' -ne $ResourceType -or
        $manifest.annotations.'com.microsoft.dsc.version' -cne $artifact.Version) {
        throw "Invalid resource artifact manifest: '$($artifact.Reference)'."
    }
    $zipLayers = @($manifest.layers | Where-Object mediaType -EQ 'application/zip')
    $resourceLayers = @($manifest.layers | Where-Object mediaType -EQ 'application/json')
    if ($zipLayers.Count -ne 1 -or $resourceLayers.Count -ne 1) {
        throw 'Resource artifact must contain exactly one ZIP and one resource manifest.'
    }
    $zipLayer = $zipLayers[0]
    $resourceLayer = $resourceLayers[0]
    $null = Get-DscArtifactLayerSize -Layer $zipLayer
    $null = Get-DscArtifactLayerSize -Layer $resourceLayer
    $zipName = $zipLayer.annotations.'org.opencontainers.image.title'
    $manifestName = $resourceLayer.annotations.'org.opencontainers.image.title'
    $manifestNamePattern = $script:ResourceManifestNamePattern
    if ($zipName -cnotmatch '^[a-zA-Z0-9][a-zA-Z0-9_.-]*\.zip$' -or
        $manifestName -cnotmatch $manifestNamePattern) {
        throw 'Invalid ZIP or resource manifest filename in OCI layer annotations.'
    }
    $resourceSlug = $ResourceType.Split('/')[1].ToLowerInvariant()
    if ($manifestName -cne "$resourceSlug.dsc.resource.json" -and
        $manifestName -cne "$resourceSlug.dsc.adaptedResource.json") {
        throw "Resource manifest filename '$manifestName' does not match requested resource '$ResourceType'."
    }
    $repository = $artifact.Reference.Split('@')[0]
    $repositoryPrefix = "$script:RegistryServer/dsc/resource/"
    if (-not $repository.StartsWith($repositoryPrefix, [System.StringComparison]::Ordinal) -or
        $repository.Substring($repositoryPrefix.Length).Contains('/')) {
        throw "Invalid resource package repository: '$repository'."
    }
    $repositoryPackageName = $repository.Substring($repositoryPrefix.Length)
    if (-not [System.StringComparer]::OrdinalIgnoreCase.Equals(
        [System.IO.Path]::GetFileNameWithoutExtension($zipName), $repositoryPackageName
    )) {
        throw "ZIP package name '$zipName' does not match its repository package '$repositoryPackageName'."
    }
    $cacheRoot = Get-DscResourceCachePath
    $packageDirectory = Join-Path $cacheRoot ([System.IO.Path]::GetFileNameWithoutExtension($zipName))
    $destination = Join-Path $packageDirectory $artifact.Version
    $manifestPath = Join-Path $destination $manifestName
    $result = [pscustomobject]@{
        PSTypeName = 'DSCOras.CachedArtifact'
        ResourceType = $ResourceType
        Version = $artifact.Version
        Platform = $artifact.Platform
        Reference = $artifact.Reference
        Path = $destination
        ManifestPath = $manifestPath
    }
    if (-not $PSCmdlet.ShouldProcess($destination, "Download and expand '$ResourceType' version '$($artifact.Version)'")) {
        return
    }
    $cacheLock = Enter-DscResourceCacheLock -Path $destination
    try {
        if ((Test-Path -LiteralPath $packageDirectory) -and
            ((Get-Item -LiteralPath $packageDirectory -Force).Attributes -band [System.IO.FileAttributes]::ReparsePoint)) {
            throw "Cache package directory must not be a link: '$packageDirectory'."
        }
        $cacheMetadataPath = Join-Path $destination '.dsc-cache.json'
        $cacheMetadata = $null
        if (Test-Path -LiteralPath $destination) {
            $existing = Get-Item -LiteralPath $destination -Force
            if (-not $existing.PSIsContainer -or
                ($existing.Attributes -band [System.IO.FileAttributes]::ReparsePoint)) {
                throw "Cache destination must be a directory, not a link: '$destination'."
            }
            if (Test-Path -LiteralPath $cacheMetadataPath -PathType Leaf) {
                $cacheMetadata = Get-Content -LiteralPath $cacheMetadataPath -Raw | ConvertFrom-Json -AsHashtable
            }
        }
        if ($cacheMetadata -and $cacheMetadata.Version -cne $artifact.Version -and
            [System.StringComparer]::OrdinalIgnoreCase.Equals($cacheMetadata.Version, $artifact.Version)) {
            throw "Cached version '$($cacheMetadata.Version)' conflicts with requested exact version '$($artifact.Version)' at '$destination'."
        }
        if (Test-Path -LiteralPath $destination -PathType Container) {
            $versionNames = @(Get-ChildItem -LiteralPath $packageDirectory -Directory -Force).Name
            if ($versionNames -cnotcontains $artifact.Version) {
                $conflictingVersion = $versionNames | Where-Object {
                    [System.StringComparer]::OrdinalIgnoreCase.Equals($_, $artifact.Version)
                }
                throw "Cached version '$conflictingVersion' conflicts with requested exact version '$($artifact.Version)' at '$destination'."
            }
        }
        $matchingZip = $cacheMetadata -and $cacheMetadata.ZipDigest -ceq $zipLayer.digest -and
            $cacheMetadata.Version -ceq $artifact.Version -and $cacheMetadata.Platform -eq $artifact.Platform
        $reuseZip = $matchingZip -and $cacheMetadata.Files.Count -gt 0
        $restoreUnixModes = -not $IsWindows -and $artifact.Platform -match '^(linux|darwin)-'
        if ($reuseZip -and $restoreUnixModes -and $cacheMetadata.UnixFileModes -isnot [System.Collections.IDictionary]) {
            $reuseZip = $false
        }
        if ($reuseZip) {
            foreach ($file in $cacheMetadata.Files) {
                if ($file -match $script:ImplementationManifestPattern) {
                    throw "Implementation ZIP contains a DSC manifest: '$file'."
                }
                $filePath = Join-Path $destination $file
                if (-not (Test-Path -LiteralPath $filePath -PathType Leaf) -or
                    ($restoreUnixModes -and $cacheMetadata.UnixFileModes.ContainsKey($file) -and
                        ([int][System.IO.File]::GetUnixFileMode($filePath) -band 0x1ff) -ne $cacheMetadata.UnixFileModes[$file])) {
                    $reuseZip = $false
                    break
                }
            }
        }
        if ($reuseZip -and $cacheMetadata.ManifestDigests[$manifestName] -ceq $resourceLayer.digest -and
            (Test-Path -LiteralPath $manifestPath -PathType Leaf)) {
            $cachedDigest = 'sha256:' + (Get-FileHash -LiteralPath $manifestPath -Algorithm SHA256).Hash.ToLowerInvariant()
            if ($cachedDigest -ceq $resourceLayer.digest) {
                $cachedResource = Get-Content -LiteralPath $manifestPath -Raw | ConvertFrom-Json -AsHashtable -Depth 100
                Test-DscArtifactResourceManifest -Resource $cachedResource -ResourceType $ResourceType `
                    -Version $artifact.Version -ManifestName $manifestName
                return $result
            }
        }
        $null = New-Item -ItemType Directory -Path $cacheRoot -Force
        $stagingDirectory = Join-Path $cacheRoot ('.' + [guid]::NewGuid().ToString())
        $null = New-Item -ItemType Directory -Path $stagingDirectory
        $backupDirectory = Join-Path $stagingDirectory 'previous'
        $installed = $false
        try {
            $repository = $artifact.Reference.Split('@')[0]
            $downloadedManifest = Join-Path $stagingDirectory $manifestName
            Save-DscArtifactLayer -Repository $repository -Layer $resourceLayer -Path $downloadedManifest
            $resource = Get-Content -LiteralPath $downloadedManifest -Raw | ConvertFrom-Json -AsHashtable -Depth 100
            Test-DscArtifactResourceManifest -Resource $resource -ResourceType $ResourceType `
                -Version $artifact.Version -ManifestName $manifestName
            if ($reuseZip) {
                $preparedDirectory = Join-Path $stagingDirectory 'expanded'
                Copy-Item -LiteralPath $destination -Destination $preparedDirectory -Recurse -Force
            } else {
                $zipPath = Join-Path $stagingDirectory $zipName
                Save-DscArtifactLayer -Repository $repository -Layer $zipLayer -Path $zipPath
                $preparedDirectory = Join-Path $stagingDirectory 'expanded'
                $unixFileModes = @{}
                $archive = Open-DscArtifactArchive -Path $zipPath
                try {
                    [System.IO.Compression.ZipFileExtensions]::ExtractToDirectory($archive, $preparedDirectory)
                    if ($restoreUnixModes) {
                        foreach ($entry in $archive.Entries) {
                            $attributes = ($entry.ExternalAttributes -shr 16) -band 0xffff
                            if (-not $entry.FullName.EndsWith('/') -and ($attributes -band 0xf000) -eq 0x8000) {
                                $filePath = Join-Path $preparedDirectory $entry.FullName
                                $file = [System.IO.Path]::GetRelativePath($preparedDirectory, $filePath)
                                $unixFileModes[$file] = $attributes -band 0x1ff
                            }
                        }
                    }
                } finally {
                    $archive.Dispose()
                }
                $previousMetadata = $cacheMetadata
                $cacheMetadata = @{
                    ZipDigest = $zipLayer.digest
                    Version = $artifact.Version
                    Platform = $artifact.Platform
                    ManifestDigests = @{}
                    UnixFileModes = $unixFileModes
                    Files = @(
                        Get-ChildItem -LiteralPath $preparedDirectory -File -Recurse -Force | ForEach-Object {
                            [System.IO.Path]::GetRelativePath($preparedDirectory, $_.FullName)
                        }
                    )
                }
                if ($matchingZip) {
                    foreach ($siblingName in $previousMetadata.ManifestDigests.Keys) {
                        if ($siblingName -ceq $manifestName) {
                            continue
                        }
                        $siblingDigest = $previousMetadata.ManifestDigests[$siblingName]
                        if ($siblingName -cnotmatch $manifestNamePattern -or
                            $siblingDigest -cnotmatch '^sha256:[0-9a-f]{64}$') {
                            throw "Invalid cached resource manifest metadata: '$siblingName'."
                        }
                        $siblingPath = Join-Path $destination $siblingName
                        if (-not (Test-Path -LiteralPath $siblingPath -PathType Leaf) -or
                            ('sha256:' + (Get-FileHash -LiteralPath $siblingPath -Algorithm SHA256).Hash.ToLowerInvariant()) -cne $siblingDigest) {
                            Write-Warning "Discarding missing or corrupted cached resource manifest: '$siblingName'."
                            continue
                        }
                        Copy-Item -LiteralPath $siblingPath -Destination (Join-Path $preparedDirectory $siblingName)
                        $cacheMetadata.ManifestDigests[$siblingName] = $siblingDigest
                    }
                }
            }
            if ($restoreUnixModes) {
                foreach ($file in $cacheMetadata.Files) {
                    if ($cacheMetadata.UnixFileModes.ContainsKey($file)) {
                        [System.IO.File]::SetUnixFileMode(
                            (Join-Path $preparedDirectory $file), [System.IO.UnixFileMode]$cacheMetadata.UnixFileModes[$file]
                        )
                    }
                }
            }
            Copy-Item -LiteralPath $downloadedManifest -Destination (Join-Path $preparedDirectory $manifestName) -Force
            $cacheMetadata.ManifestDigests[$manifestName] = $resourceLayer.digest
            $cacheMetadata | ConvertTo-Json -Depth 10 |
                Set-Content -LiteralPath (Join-Path $preparedDirectory '.dsc-cache.json') -Encoding utf8NoBOM
            $null = New-Item -ItemType Directory -Path $packageDirectory -Force
            if (Test-Path -LiteralPath $destination) {
                [System.IO.Directory]::Move($destination, $backupDirectory)
            }
            try {
                [System.IO.Directory]::Move($preparedDirectory, $destination)
            } catch {
                if (Test-Path -LiteralPath $backupDirectory) {
                    [System.IO.Directory]::Move($backupDirectory, $destination)
                }
                throw
            }
            $installed = $true
            $result
        } finally {
            if (-not $installed -and (Test-Path -LiteralPath $backupDirectory)) {
                Write-Warning "Previous cache preserved for recovery at '$backupDirectory'."
            } else {
                Remove-Item -LiteralPath $stagingDirectory -Recurse -Force
            }
        }
    } finally {
        try {
            $cacheLock.ReleaseMutex()
        } finally {
            $cacheLock.Dispose()
        }
    }
}

Export-ModuleMember -Function Publish-Artifact, Find-Artifact, Get-Artifact

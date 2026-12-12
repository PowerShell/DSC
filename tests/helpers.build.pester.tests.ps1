# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

Describe 'Test-ProjectWithPester' {
    BeforeAll {
        Import-Module (Join-Path $PSScriptRoot '..' 'helpers.build.psm1') -Force
        $buildData = Import-DscBuildData -RefreshProjects
        $dscProject = $buildData.Projects | Where-Object -Property Name -EQ 'dsc'
        $fileContentProject = $buildData.Projects | Where-Object -Property Name -EQ 'file_dsc'
    }

    BeforeEach {
        $originalPSModulePath = $env:PSModulePath
        Mock Invoke-DscPester -ModuleName helpers.build
    }

    AfterEach {
        $env:PSModulePath = $originalPSModulePath
    }

    It 'Runs tests only from the selected project paths' {
        Test-ProjectWithPester -Project @($dscProject, $fileContentProject)

        Should -Invoke Invoke-DscPester -ModuleName helpers.build -Exactly 1 -ParameterFilter {
            $Path.Count -eq 2 -and
            $Path -contains 'dsc' -and
            $Path -contains 'resources/file_dsc'
        }
    }

    Describe 'build.ps1 project selection' {
        It 'Fails when no projects match the requested names' {
            $pwsh = (Get-Process -Id $PID).Path
            $output = & $pwsh -NoProfile -File (Join-Path $PSScriptRoot '..' 'build.ps1') `
                -SkipBuild -Test -ExcludeRustTests -ExcludePesterTests -Project 'does-not-exist' 2>&1

            $LASTEXITCODE | Should -Not -Be 0
            $output -join "`n" | Should -Match 'No projects matched the specified project names: does-not-exist'
        }
    }

    It 'Intersects selected projects with Pester test groups' {
        Test-ProjectWithPester -Project @($dscProject, $fileContentProject) -Group 'resources'

        Should -Invoke Invoke-DscPester -ModuleName helpers.build -Exactly 1 -ParameterFilter {
            $Path.Count -eq 1 -and $Path -contains 'resources/file_dsc'
        }
    }

    It 'Uses the narrower test group when the root project is selected' {
        $rootProject = $buildData.Projects | Where-Object -Property Name -EQ 'root'

        Test-ProjectWithPester -Project $rootProject -Group 'resources'

        Should -Invoke Invoke-DscPester -ModuleName helpers.build -Exactly 1 -ParameterFilter {
            $Path.Count -eq 1 -and $Path -contains 'resources'
        }
    }

    It 'Fails when selected projects do not belong to a Pester test group' {
        {
            Test-ProjectWithPester -Project $dscProject -Group 'resources'
        } | Should -Throw 'None of the selected projects are in the specified Pester test groups.'

        Should -Invoke Invoke-DscPester -ModuleName helpers.build -Exactly 0
    }
}

Describe 'Invoke-DscPester run-level failures' {
    BeforeAll {
        Import-Module (Join-Path $PSScriptRoot '..' 'helpers.build.psm1') -Force
    }

    It 'Allows a selected path with no Pester test files' {
        $fixture = Join-Path $TestDrive 'rust-only'
        $null = New-Item -ItemType Directory -Path $fixture
        Set-Content -LiteralPath (Join-Path $fixture 'lib.rs') -Value 'pub fn example() {}'

        { Invoke-DscPester -Path $fixture -Output None *> $null } | Should -Not -Throw
    }

    It 'Still rejects discovery failures when no tests are discovered' {
        $fixture = Join-Path $TestDrive 'failed-discovery'
        $null = New-Item -ItemType Directory -Path $fixture
        Set-Content -LiteralPath (Join-Path $fixture 'failing.tests.ps1') -Value "BeforeDiscovery { throw 'Discovery failed' }"

        { Invoke-DscPester -Path $fixture -Output None *> $null } |
            Should -Throw '*Pester failed with exit code*'
    }

    It 'Fails when tests pass but <FailureStage> fails' -ForEach @(
        @{ FailureStage = 'discovery' }
        @{ FailureStage = 'AfterAll' }
    ) {
        $fixture = Join-Path $TestDrive $FailureStage
        $null = New-Item -ItemType Directory -Path $fixture
        Set-Content -LiteralPath (Join-Path $fixture 'passing.tests.ps1') -Value @'
Describe 'Passing tests' {
    It 'Passes' { $true | Should -BeTrue }
}
'@
        $failure = if ($FailureStage -eq 'discovery') {
            "BeforeDiscovery { throw 'Discovery failed' }"
        } else {
            @'
Describe 'Failing teardown' {
    It 'Passes' { $true | Should -BeTrue }
    AfterAll { throw 'Teardown failed' }
}
'@
        }
        Set-Content -LiteralPath (Join-Path $fixture 'failing.tests.ps1') -Value $failure

        { Invoke-DscPester -Path $fixture -Output None *> $null } |
            Should -Throw '*Pester failed with exit code*'
    }
}

Describe 'Build-DscResourcePackage' {
    BeforeAll {
        Import-Module (Join-Path $PSScriptRoot '..' 'helpers.build.psm1') -Force

        function Get-ZipEntryName {
            param([string]$Path)

            $archive = [System.IO.Compression.ZipFile]::OpenRead($Path)
            try {
                $archive.Entries.FullName -replace '\\', '/'
            } finally {
                $archive.Dispose()
            }
        }
    }

    BeforeEach {
        $buildData = Import-DscBuildData
        $fixturePlatform = if ($TargetArchitecture -match 'windows') {
            'Windows'
        } elseif ($TargetArchitecture -match 'linux') {
            'Linux'
        } elseif ($TargetArchitecture -match 'apple') {
            'macOS'
        } else {
            $IsWindows ? 'Windows' : ($IsMacOS ? 'macOS' : 'Linux')
        }
        $bin = Join-Path $TestDrive ([guid]::NewGuid().ToString())
        $null = New-Item -Path $bin -ItemType Directory
        foreach ($section in @('All', $fixturePlatform)) {
            foreach ($package in $buildData.ResourcePackageFiles.$section.Values) {
                foreach ($file in $package.zipContents) {
                    if ($fixturePlatform -eq 'Windows' -and -not [System.IO.Path]::HasExtension($file)) {
                        $file = "$file.exe"
                    } elseif ($fixturePlatform -ne 'Windows' -and [System.IO.Path]::GetExtension($file) -eq '.exe') {
                        $file = $file.Substring(0, $file.Length - 4)
                    }
                    $path = Join-Path $bin $file
                    $null = New-Item -Path (Split-Path -Parent $path) -ItemType Directory -Force
                    Set-Content -LiteralPath $path -Value $file
                }
                foreach ($file in $package.manifests) {
                    $path = Join-Path $bin $file
                    $null = New-Item -Path (Split-Path -Parent $path) -ItemType Directory -Force
                    Set-Content -LiteralPath $path -Value '{"type":"Microsoft.Test/Resource","version":"1.0.0"}'
                }
            }
        }
        $artifactDirectory = @{ Bin = $bin }
        $outputDirectory = Join-Path $bin 'resource-packages'
    }

    It 'Preserves package definitions when serializing refreshed build data' {
        $refreshed = Import-DscBuildData -RefreshProjects
        $roundTrip = $refreshed.ToJson() | ConvertFrom-Json -AsHashtable

        foreach ($section in @('All', 'Linux', 'macOS', 'Windows')) {
            $expected = $buildData.ResourcePackageFiles.$section
            $actual = $roundTrip.ResourcePackageFiles.$section
            $actual.Count | Should -Be $expected.Count
            foreach ($name in $expected.Keys) {
                $actual[$name].zipContents | Should -Be $expected[$name].zipContents
                $actual[$name].manifests | Should -Be $expected[$name].manifests
            }
        }
    }

    It 'Distributes every compiled executable used by a distributed manifest for <Platform>' -ForEach @(
        @{ Platform = 'Linux' }
        @{ Platform = 'macOS' }
        @{ Platform = 'Windows' }
    ) {
        $refreshed = Import-DscBuildData -RefreshProjects
        $projects = @($refreshed.Projects | Where-Object { -not $_.TestOnly })
        $binaries = @($projects.Binaries | Where-Object { $_ })
        $distributed = $refreshed.PackageFiles.$Platform
        $checked = 0

        $missing = foreach ($project in $projects) {
            foreach ($file in @($project.CopyFiles.All) + @($project.CopyFiles.$Platform)) {
                if ($file -notlike '*.json' -or $distributed -notcontains $file) {
                    continue
                }
                $manifest = Get-Content -LiteralPath (Join-Path $PSScriptRoot '..' $project.RelativePath $file) -Raw
                # Executables that DSC doesn't build, like pwsh, aren't distributed.
                $executables = [regex]::Matches($manifest, '"executable"\s*:\s*"([^"]+)"') |
                    ForEach-Object { $_.Groups[1].Value } |
                    Where-Object { $binaries -contains $_ } |
                    Sort-Object -Unique
                foreach ($executable in $executables) {
                    $checked++
                    # Only Windows resolves executable names without matching their case.
                    $found = if ($Platform -eq 'Windows') {
                        $distributed -contains "$executable.exe"
                    } else {
                        $distributed -ccontains $executable
                    }
                    if (-not $found) {
                        "$file -> $executable"
                    }
                }
            }
        }

        $checked | Should -BeGreaterThan 0
        $missing | Should -BeNullOrEmpty
    }

    It 'Preserves distribution manifests, scripts, and support files' {
        foreach ($platform in @('Linux', 'macOS', 'Windows')) {
            foreach ($file in @(
                'process.dsc.manifests.json',
                'file_dsc.dsc.manifests.json',
                'sshd_config.dsc.resource.json',
                'RunCommandOnSet.dsc.resource.json',
                'psscript.ps1',
                'psscript.dsc.resource.json'
            )) {
                $buildData.PackageFiles.$platform | Should -Contain $file
            }
        }
        foreach ($file in @(
            'registry.dsc.manifests.json',
            'optionalfeature.dsc.resource.json',
            'featureondemand.dsc.resource.json',
            'windows_feature.dsc.resource.json',
            'sshd-windows.dsc.resource.json',
            'winpsscript.dsc.resource.json',
            'reboot_pending.resource.ps1',
            'wmi.resource.ps1',
            'wmiAdapter.psd1',
            'wmiAdapter.psm1',
            'windowspowershell.dsc.resource.json',
            'WindowsPowerShell_adapter.dsc.resource.json'
        )) {
            $buildData.PackageFiles.Windows | Should -Contain $file
        }
        $buildData.PackageFiles.Linux | Should -Contain 'apt.dsc.resource.sh'
        $buildData.PackageFiles.Linux | Should -Contain 'apt.dsc.resource.json'
        $buildData.PackageFiles.Executable | Should -Contain 'apt.dsc.resource.sh'
    }

    It 'Packages All and only the target platform for <TargetArchitecture>' -ForEach @(
        @{ TargetArchitecture = 'x86_64-unknown-linux-gnu'; Count = 6; Apt = $true }
        @{ TargetArchitecture = 'aarch64-apple-darwin'; Count = 5; Apt = $false }
        @{ TargetArchitecture = 'aarch64-pc-windows-msvc'; Count = 17; Apt = $false }
    ) {
        Build-DscResourcePackage -BuildData $buildData -ArtifactDirectory $artifactDirectory -Architecture $TargetArchitecture

        @(Get-ChildItem -Path $outputDirectory -Filter '*.zip' -Recurse) | Should -HaveCount $Count
        $entries = @(Get-ZipEntryName (Join-Path $outputDirectory 'Microsoft.System.Process' 'Microsoft.System.Process.zip'))
        $entries | Should -HaveCount 1
        $entries | Should -Contain ($fixturePlatform -eq 'Windows' ? 'process.exe' : 'process')
        Test-Path (Join-Path $outputDirectory 'DSC.PackageManagement.Apt' 'DSC.PackageManagement.Apt.zip') | Should -Be $Apt
        Test-Path (Join-Path $outputDirectory 'Microsoft.Windows.DISM' 'Microsoft.Windows.DISM.zip') |
            Should -Be ($TargetArchitecture -match 'windows')
        Join-Path $outputDirectory 'Microsoft.Adapter.WindowsPowerShell' | Should -Not -Exist
    }

    It 'Merges zipContents, deduplicates shared files, and excludes existing manifests' -ForEach @(
        @{ TargetArchitecture = 'x86_64-pc-windows-msvc' }
    ) {
        $buildData.ResourcePackageFiles.All['Microsoft.OpenSSH.SSHD'].zipContents += 'nested\extra.ps1'
        $null = New-Item -Path (Join-Path $bin 'nested') -ItemType Directory
        Set-Content -LiteralPath (Join-Path $bin 'nested\extra.ps1') -Value 'extra'
        Set-Content -LiteralPath (Join-Path $bin 'sshd-windows.dsc.resource.json') -Value '{}'

        Build-DscResourcePackage -BuildData $buildData -ArtifactDirectory $artifactDirectory -Architecture x86_64-pc-windows-msvc

        $sshd = @(Get-ZipEntryName (Join-Path $outputDirectory 'Microsoft.OpenSSH.SSHD' 'Microsoft.OpenSSH.SSHD.zip'))
        $sshd | Should -HaveCount 2
        $sshd | Should -Contain 'sshdconfig.exe'
        $sshd | Should -Contain 'nested/extra.ps1'
        $dism = @(Get-ZipEntryName (Join-Path $outputDirectory 'Microsoft.Windows.DISM' 'Microsoft.Windows.DISM.zip'))
        $dism | Should -HaveCount 1
        $dism | Should -Contain 'dism_dsc.exe'
        $wmi = @(Get-ZipEntryName (Join-Path $outputDirectory 'Microsoft.Windows.WMI' 'Microsoft.Windows.WMI.zip'))
        $wmi | Should -HaveCount 3
        $wmi | Should -Contain 'wmi.resource.ps1'
        $wmi | Should -Contain 'wmiAdapter.psd1'
        $wmi | Should -Contain 'wmiAdapter.psm1'
    }

    It 'Stores executable modes in Unix ZIP entries' -ForEach @(
        @{ TargetArchitecture = 'x86_64-unknown-linux-gnu' }
    ) {
        if (-not $IsWindows) {
            [System.IO.File]::SetUnixFileMode((Join-Path $bin 'process'), [System.IO.UnixFileMode]0x1e9)
            [System.IO.File]::SetUnixFileMode((Join-Path $bin 'apt.dsc.resource.sh'), [System.IO.UnixFileMode]0x1e8)
        }

        Build-DscResourcePackage -BuildData $buildData -ArtifactDirectory $artifactDirectory -Architecture $TargetArchitecture

        foreach ($selection in @(
            @{ Package = 'Microsoft.System.Process'; File = 'process'; Mode = ($IsWindows ? 0x1ed : 0x1e9) }
            @{ Package = 'DSC.PackageManagement.Apt'; File = 'apt.dsc.resource.sh'; Mode = ($IsWindows ? 0x1ed : 0x1e8) }
        )) {
            $zip = Join-Path $outputDirectory $selection.Package ($selection.Package + '.zip')
            $archive = [System.IO.Compression.ZipFile]::OpenRead($zip)
            try {
                $attributes = ($archive.GetEntry($selection.File).ExternalAttributes -shr 16) -band 0xffff
                ($attributes -band 0xf000) | Should -Be 0x8000
                ($attributes -band 0x1ff) | Should -Be $selection.Mode
            } finally {
                $archive.Dispose()
            }
        }
    }

    It 'Packages the refreshed stable manifest basename after an incremental version change' -ForEach @(
        @{ TargetArchitecture = 'x86_64-pc-windows-msvc' }
    ) {
        $manifestName = 'Microsoft.System.Process.dsc.resource.json'
        $buildData.ResourcePackageFiles.All = @{
            'Microsoft.System.Process' = @{
                zipContents = @('process')
                manifests = @(Join-Path 'resource-manifests' $manifestName)
            }
        }
        $buildData.ResourcePackageFiles.Windows = @{}
        $bundlePath = Join-Path $bin 'process.dsc.manifests.json'
        $exportDirectory = Join-Path $bin 'resource-manifests'
        Remove-Item -LiteralPath (Join-Path $exportDirectory $manifestName)
        foreach ($resourceVersion in @('1.0.0', '2.0.0')) {
            @{ resources = @(@{ type = 'Microsoft.System/Process'; version = $resourceVersion }) } |
                ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $bundlePath

            Export-DscResourceManifest -Path $bundlePath -Destination $exportDirectory
            (Get-Content -LiteralPath (Join-Path $exportDirectory $manifestName) -Raw | ConvertFrom-Json).version |
                Should -Be $resourceVersion
            Build-DscResourcePackage -BuildData $buildData -ArtifactDirectory $artifactDirectory -Architecture $TargetArchitecture

            $packaged = Get-Content -LiteralPath (Join-Path $outputDirectory 'Microsoft.System.Process' $manifestName) -Raw |
                ConvertFrom-Json
            $packaged.version | Should -Be $resourceVersion
        }
        @(Get-ChildItem -LiteralPath $exportDirectory -File -Filter 'Microsoft.System.Process*.dsc.resource.json') |
            Should -HaveCount 1
    }

    It 'Uses the current platform and artifact directory when no target is specified' {
        Mock Get-ArtifactDirectoryPath -ModuleName helpers.build { @{ Bin = $bin } }

        Build-DscResourcePackage -BuildData $buildData

        Get-ZipEntryName (Join-Path $outputDirectory 'Microsoft.System.Process' 'Microsoft.System.Process.zip') |
            Should -Contain ($fixturePlatform -eq 'Windows' ? 'process.exe' : 'process')
        Should -Invoke Get-ArtifactDirectoryPath -ModuleName helpers.build -Exactly 1 -ParameterFilter {
            $Architecture -eq 'current' -and -not $Release
        }
    }

    It 'Copies standalone manifests and decomposes bundles beside the implementation ZIP' -ForEach @(
        @{ TargetArchitecture = 'x86_64-unknown-linux-gnu' }
    ) {
        $buildData.ResourcePackageFiles.All = @{
            'Microsoft.System.Process' = @{
                zipContents = @('process')
                manifests = @('bundle.dsc.manifests.json', 'nested\standalone.dsc.adaptedResource.yaml')
            }
        }
        $buildData.ResourcePackageFiles.Linux = @{}
        $bundle = @{
            resources = @(
                @{
                    '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json'
                    type = 'Microsoft.System/Process'; version = '1.0.0'; author = 'Existing author'
                    get = @{ executable = 'process' }
                }
                @{ type = 'Microsoft.System/Obsolete'; version = '1.0.0' }
            )
            adaptedResources = @(
                @{
                    '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/resource/adapted/manifest.json'
                    type = 'Microsoft.System/Adapted'; version = '2.0.0'; requireAdapter = 'Microsoft.System/Adapter'
                }
            )
            actions = @(@{ type = 'Microsoft.System/Action'; version = '1.0.0' })
            extensions = @(@{ type = 'Microsoft.System/Extension'; version = '1.0.0' })
        }
        $bundle | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath (Join-Path $bin 'bundle.dsc.manifests.json')
        $null = New-Item -ItemType Directory -Path (Join-Path $bin 'nested')
        $yaml = "type: Microsoft.System/Standalone`nversion: 1.0.0`nrequireAdapter: Microsoft.System/Adapter"
        $yamlPath = Join-Path $bin 'nested\standalone.dsc.adaptedResource.yaml'
        Set-Content -LiteralPath $yamlPath -Value $yaml

        Build-DscResourcePackage -BuildData $buildData -ArtifactDirectory $artifactDirectory -Architecture $TargetArchitecture

        $packageDirectory = Join-Path $outputDirectory 'Microsoft.System.Process'
        @(Get-ChildItem -LiteralPath $packageDirectory -File) | Should -HaveCount 5
        $processManifest = Join-Path $packageDirectory 'Microsoft.System.Process.dsc.resource.json'
        $resource = Get-Content -LiteralPath $processManifest -Raw | ConvertFrom-Json
        $resource.author | Should -Be 'Existing author'
        $resource.get.executable | Should -Be 'process'
        $resource.'$schema' | Should -Be 'https://aka.ms/dsc/schemas/v3/resource/manifest.json'
        $adapted = Get-Content -LiteralPath (Join-Path $packageDirectory 'Microsoft.System.Adapted.dsc.adaptedResource.json') -Raw |
            ConvertFrom-Json
        $adapted.requireAdapter | Should -Be 'Microsoft.System/Adapter'
        $adapted.'$schema' | Should -Be 'https://aka.ms/dsc/schemas/v3/resource/adapted/manifest.json'
        (Get-FileHash -LiteralPath (Join-Path $packageDirectory 'standalone.dsc.adaptedResource.yaml')).Hash |
            Should -Be (Get-FileHash -LiteralPath $yamlPath).Hash
        Get-ZipEntryName (Join-Path $packageDirectory 'Microsoft.System.Process.zip') | Should -Be 'process'
        Join-Path $packageDirectory 'bundle.dsc.manifests.json' | Should -Not -Exist
        Join-Path $bin 'bundle.dsc.manifests.json' | Should -Exist

        $bundle.resources = @($bundle.resources[0])
        $bundle | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath (Join-Path $bin 'bundle.dsc.manifests.json')
        Build-DscResourcePackage -BuildData $buildData -ArtifactDirectory $artifactDirectory -Architecture $TargetArchitecture

        Join-Path $packageDirectory 'Microsoft.System.Obsolete.dsc.resource.json' | Should -Not -Exist
        $processManifest | Should -Exist
    }

    It 'Fails on missing manifests without replacing an existing package' -ForEach @(
        @{ TargetArchitecture = 'x86_64-unknown-linux-gnu' }
    ) {
        Build-DscResourcePackage -BuildData $buildData -ArtifactDirectory $artifactDirectory -Architecture $TargetArchitecture
        $zipPath = Join-Path $outputDirectory 'Microsoft.System.Process' 'Microsoft.System.Process.zip'
        $originalHash = (Get-FileHash -LiteralPath $zipPath).Hash
        Set-Content -LiteralPath (Join-Path $bin 'process') -Value 'changed binary'
        $buildData.ResourcePackageFiles.All['Microsoft.System.Process'].manifests += 'missing.dsc.resource.json'

        { Build-DscResourcePackage -BuildData $buildData -ArtifactDirectory $artifactDirectory -Architecture $TargetArchitecture } |
            Should -Throw '*missing.dsc.resource.json*'

        (Get-FileHash -LiteralPath $zipPath).Hash | Should -Be $originalHash
    }

    It 'Preserves the complete previous package after <PackageFailure>' -ForEach @(
        @{ TargetArchitecture = 'x86_64-unknown-linux-gnu'; PackageFailure = 'manifest copy failure'; FailCopy = $true }
        @{ TargetArchitecture = 'x86_64-unknown-linux-gnu'; PackageFailure = 'directory replacement failure'; FailCopy = $false }
    ) {
        $processPackage = $buildData.ResourcePackageFiles.All['Microsoft.System.Process']
        $buildData.ResourcePackageFiles.All = @{ 'Microsoft.System.Process' = $processPackage }
        $buildData.ResourcePackageFiles.Linux = @{}
        Build-DscResourcePackage -BuildData $buildData -ArtifactDirectory $artifactDirectory -Architecture $TargetArchitecture
        $existingPackageDirectory = Join-Path $outputDirectory 'Microsoft.System.Process'
        $originalFiles = @(Get-ChildItem -LiteralPath $existingPackageDirectory -File)
        $originalHashes = @($originalFiles | Get-FileHash | Select-Object -ExpandProperty Hash)
        Set-Content -LiteralPath (Join-Path $bin 'process') -Value 'new implementation'
        if ($FailCopy) {
            Mock Copy-Item -ModuleName helpers.build {
                $sourcePath = $LiteralPath ? $LiteralPath : $Path
                Microsoft.PowerShell.Management\Copy-Item -LiteralPath $sourcePath -Destination $Destination -ErrorAction Stop
            }
            Mock Copy-Item -ModuleName helpers.build { throw 'manifest copy failure' } -ParameterFilter {
                $Destination -and (Split-Path -Leaf $Destination) -eq 'package'
            }
        } else {
            Mock Move-Item -ModuleName helpers.build {
                Microsoft.PowerShell.Management\Move-Item -LiteralPath $LiteralPath -Destination $Destination -ErrorAction Stop
            }
            Mock Move-Item -ModuleName helpers.build { throw 'directory replacement failure' } -ParameterFilter {
                (Split-Path -Leaf $LiteralPath) -eq 'package' -and $Destination -eq $existingPackageDirectory
            }
        }

        { Build-DscResourcePackage -BuildData $buildData -ArtifactDirectory $artifactDirectory -Architecture $TargetArchitecture } |
            Should -Throw "*$PackageFailure*"

        @(Get-ChildItem -LiteralPath $existingPackageDirectory -File).Name | Should -Be $originalFiles.Name
        @($originalFiles | Get-FileHash | Select-Object -ExpandProperty Hash) | Should -Be $originalHashes
        @(Get-ChildItem -LiteralPath $outputDirectory -Force) | Should -HaveCount 1
    }

    It 'Retains and reports the previous package if directory rollback also fails' -ForEach @(
        @{ TargetArchitecture = 'x86_64-unknown-linux-gnu' }
    ) {
        $processPackage = $buildData.ResourcePackageFiles.All['Microsoft.System.Process']
        $buildData.ResourcePackageFiles.All = @{ 'Microsoft.System.Process' = $processPackage }
        $buildData.ResourcePackageFiles.Linux = @{}
        Build-DscResourcePackage -BuildData $buildData -ArtifactDirectory $artifactDirectory -Architecture $TargetArchitecture
        $existingPackageDirectory = Join-Path $outputDirectory 'Microsoft.System.Process'
        $zipName = 'Microsoft.System.Process.zip'
        $originalHash = (Get-FileHash -LiteralPath (Join-Path $existingPackageDirectory $zipName)).Hash
        Mock Move-Item -ModuleName helpers.build {
            Microsoft.PowerShell.Management\Move-Item -LiteralPath $LiteralPath -Destination $Destination -ErrorAction Stop
        }
        Mock Move-Item -ModuleName helpers.build { throw 'replacement or recovery failure' } -ParameterFilter {
            $Destination -eq $existingPackageDirectory
        }

        { Build-DscResourcePackage -BuildData $buildData -ArtifactDirectory $artifactDirectory -Architecture $TargetArchitecture } |
            Should -Throw '*Recovery failed*Previous package retained at*'

        $recoveryDirectory = @(Get-ChildItem -LiteralPath $outputDirectory -Directory -Force)
        $recoveryDirectory | Should -HaveCount 1
        (Get-FileHash -LiteralPath (Join-Path $recoveryDirectory[0].FullName 'previous' $zipName)).Hash | Should -Be $originalHash
    }

    It 'Fails rather than producing a partial package when a file is missing' -ForEach @(
        @{ TargetArchitecture = 'x86_64-unknown-linux-gnu' }
    ) {
        Remove-Item -LiteralPath (Join-Path $bin 'process')

        {
            Build-DscResourcePackage -BuildData $buildData -ArtifactDirectory $artifactDirectory -Architecture x86_64-unknown-linux-gnu
        } | Should -Throw '*process*'
        Join-Path $outputDirectory 'Microsoft.System.Process' 'Microsoft.System.Process.zip' | Should -Not -Exist
    }

    It 'Rejects manifest filename collisions when flattening source directories' -ForEach @(
        @{ TargetArchitecture = 'x86_64-unknown-linux-gnu' }
    ) {
        $source = $buildData.ResourcePackageFiles.All['Microsoft.System.Process'].manifests[0]
        $duplicateName = Split-Path -Leaf $source
        $null = New-Item -ItemType Directory -Path (Join-Path $bin 'duplicate')
        $duplicate = Join-Path 'duplicate' $duplicateName
        Copy-Item -LiteralPath (Join-Path $bin $source) -Destination (Join-Path $bin $duplicate)
        $buildData.ResourcePackageFiles.All['Microsoft.System.Process'].manifests += $duplicate

        { Build-DscResourcePackage -BuildData $buildData -ArtifactDirectory $artifactDirectory -Architecture $TargetArchitecture } |
            Should -Throw '*Duplicate resource manifest*'

        Join-Path $outputDirectory 'Microsoft.System.Process' 'Microsoft.System.Process.zip' | Should -Not -Exist
    }

    It 'Creates release packages through the build switch without invoking compilation' -ForEach @(
        @{ TargetArchitecture = 'x86_64-unknown-linux-gnu' }
    ) {
        $fixtureRoot = Join-Path $TestDrive ([guid]::NewGuid().ToString())
        $null = New-Item -Path $fixtureRoot -ItemType Directory
        foreach ($file in @('build.ps1', 'helpers.build.psm1', 'data.build.json')) {
            Copy-Item -LiteralPath (Join-Path $PSScriptRoot '..' $file) -Destination $fixtureRoot
        }
        $architecture = 'x86_64-unknown-linux-gnu'
        $target = Join-Path $fixtureRoot 'bin' $architecture 'release'
        $null = New-Item -Path (Split-Path -Parent $target) -ItemType Directory -Force
        Copy-Item -LiteralPath $bin -Destination $target -Recurse
        $pwsh = (Get-Process -Id $PID).Path

        Push-Location $fixtureRoot
        try {
            $output = & $pwsh -NoProfile -File (Join-Path $fixtureRoot 'build.ps1') `
                -CreateResourcePackages -Architecture $architecture -Release 2>&1
            $exitCode = $LASTEXITCODE
        } finally {
            Pop-Location
        }

        $exitCode | Should -Be 0 -Because ($output -join "`n")
        $packages = Join-Path $target 'resource-packages'
        @(Get-ChildItem -Path $packages -Filter '*.zip' -Recurse) | Should -HaveCount 6
        Get-ZipEntryName (Join-Path $packages 'Microsoft.System.Process' 'Microsoft.System.Process.zip') | Should -Contain 'process'
        Join-Path $packages 'Microsoft.System.Process' 'Microsoft.System.Process.dsc.resource.json' | Should -Exist
        $output -join "`n" | Should -Not -Match 'Compiling Rust|Configuring Rust environment'
    }

    It 'Excludes test-only project files from package definitions' {
        $testProjects = (Import-DscBuildData -RefreshProjects).Projects | Where-Object TestOnly
        $packageFiles = foreach ($section in @('All', 'Linux', 'macOS', 'Windows')) {
            foreach ($package in $buildData.ResourcePackageFiles.$section.Values) {
                $package.zipContents
                $package.manifests
            }
        }
        foreach ($project in $testProjects) {
            foreach ($binary in $project.Binaries) {
                $packageFiles | Should -Not -Contain $binary
                $packageFiles | Should -Not -Contain "$binary.exe"
            }
            foreach ($section in @('All', 'Linux', 'macOS', 'Windows')) {
                foreach ($file in $project.CopyFiles.$section) {
                    $packageFiles | Should -Not -Contain $file
                }
            }
        }
    }
}

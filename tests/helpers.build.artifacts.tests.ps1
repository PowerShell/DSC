# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

BeforeDiscovery {
    Import-Module (Join-Path $PSScriptRoot '..' 'helpers.build.psm1') -Force
}

Describe 'Individual OCI manifest inputs' {
    BeforeAll {
        $repositoryRoot = Join-Path $PSScriptRoot '..'
        Import-Module (Join-Path $repositoryRoot 'helpers.build.psm1') -Force
        $buildData = Import-DscBuildData -RefreshProjects
        $artifactRoot = Join-Path $TestDrive 'individual-manifests'
        foreach ($project in ($buildData.Projects | Where-Object { -not $_.TestOnly })) {
            foreach ($section in @('All', 'Linux', 'macOS', 'Windows')) {
                foreach ($file in $project.CopyFiles.$section) {
                    if ($file -like '*.dsc.manifests.json') {
                        Export-DscResourceManifest -Path (Join-Path $repositoryRoot $project.RelativePath $file) `
                            -Destination (Join-Path $artifactRoot 'resource-manifests')
                    }
                }
            }
        }
    }

    It 'Uses disjoint generated resource identities for <TargetOS>' -ForEach @(
        @{ TargetOS = 'Linux' }, @{ TargetOS = 'macOS' }, @{ TargetOS = 'Windows' }
    ) {
        $owners = @{}
        foreach ($section in @('All', $TargetOS)) {
            foreach ($package in $buildData.ResourcePackageFiles.$section.GetEnumerator()) {
                foreach ($file in $package.Value.manifests) {
                    $file | Should -Not -BeLike '*.dsc.manifests.json'
                    if ($file -notlike 'resource-manifests/*') {
                        continue
                    }
                    $resource = Get-Content -LiteralPath (Join-Path $artifactRoot $file) -Raw | ConvertFrom-Json
                    if ($owners.ContainsKey($resource.type)) {
                        $owners[$resource.type] | Should -Be $package.Key
                    }
                    $owners[$resource.type] = $package.Key
                }
            }
        }
        $owners.Keys | Should -Contain 'Microsoft.Filesystem.File/Content'
        if ($TargetOS -eq 'Windows') {
            $owners.Keys | Should -Contain 'Microsoft.Windows.Filesystem/AccessControlList'
        } else {
            $owners.Keys | Should -Not -Contain 'Microsoft.Windows.Filesystem/AccessControlList'
        }
    }
}

Describe 'OCI registry manifest staging' {
    InModuleScope helpers.build {
        It 'Preserves the OCI resource when staging Windows registry artifacts afterward' {
            $buildData = Import-DscBuildData -RefreshProjects
            $ociProject = $buildData.Projects | Where-Object Name -EQ 'oci_registry'
            $registryProject = $buildData.Projects | Where-Object Name -EQ 'registry'
            $ociProject.Binaries = @()
            $registryProject.Binaries = @()
            $outputDirectory = Join-Path $TestDrive 'registry-staging'
            Mock Get-ArtifactDirectoryPath { @{ Bin = $outputDirectory } }
            Mock Test-ShouldSkipProject { $false }
            Mock Test-ShouldSkipFileForArchitecture { $OperatingSystem -ne 'Windows' }

            Copy-BuildArtifact -Project @($ociProject, $registryProject)

            $manifestName = $ociProject.CopyFiles.All | Where-Object { $_ -like '*.dsc.resource.json' }
            $manifestPath = Join-Path $outputDirectory $manifestName
            $manifestPath | Should -Exist
            (Get-Content -LiteralPath $manifestPath -Raw | ConvertFrom-Json).type |
                Should -BeExactly 'Microsoft.Registry.OpenContainerInitiative/Registry'
        }
    }
}

Describe 'Copy-BuildArtifact manifest migration' {
    InModuleScope helpers.build {
        BeforeEach {
            $caseDirectory = Join-Path $TestDrive ([guid]::NewGuid().ToString())
            $sourceDirectory = New-Item -Path (Join-Path $caseDirectory 'source') -ItemType Directory -Force
            $outputDirectory = New-Item -Path (Join-Path $caseDirectory 'output') -ItemType Directory -Force
            $project = [DscProjectDefinition]@{
                Name = 'manifest-migration'
                RelativePath = '.'
                CopyFiles = [DscProjectCopyFiles]@{
                    All = @('service.dsc.manifests.json')
                }
            }
            Mock Get-ArtifactDirectoryPath {
                @{ Bin = $outputDirectory.FullName }
            }
            Mock Test-ShouldSkipProject { $false }
            Mock Test-ShouldSkipFileForArchitecture { $false }
            Mock Resolve-Path { Join-Path $sourceDirectory 'service.dsc.manifests.json' }
            Set-Content -LiteralPath (Join-Path $sourceDirectory 'service.dsc.manifests.json') -Value '{"resources":[]}'
            Set-Content -LiteralPath (Join-Path $outputDirectory 'service.dsc.resource.json') -Value 'obsolete'
            Set-Content -LiteralPath (Join-Path $outputDirectory 'unrelated.dsc.resource.json') -Value 'unrelated'
        }

        It 'Removes the obsolete standalone manifest after copying its <Platform> replacement' -ForEach @(
            @{ Platform = 'All' }
            @{ Platform = 'Windows' }
        ) {
            $project.CopyFiles = [DscProjectCopyFiles]@{}
            $project.CopyFiles.$Platform = @('service.dsc.manifests.json')

            Copy-BuildArtifact -Project $project

            Join-Path $outputDirectory 'service.dsc.manifests.json' | Should -FileContentMatch '"resources"'
            Join-Path $outputDirectory 'service.dsc.resource.json' | Should -Not -Exist
            Join-Path $outputDirectory 'unrelated.dsc.resource.json' | Should -Exist
        }

        It 'Preserves a standalone manifest that still exists in the source project' {
            Set-Content -LiteralPath (Join-Path $sourceDirectory 'service.dsc.resource.json') -Value 'still used'

            Copy-BuildArtifact -Project $project

            Join-Path $outputDirectory 'service.dsc.resource.json' | Should -Exist
        }

        It 'Generates separate publishing manifests while preserving the distribution bundle and ignoring actions' {
            $bundle = @{
                resources = @(
                    @{
                        '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json'
                        type = 'Microsoft.Test/Service'
                        version = '1.0.0'
                        author = 'Existing author'
                        get = @{ executable = 'service' }
                    },
                    @{ type = 'Microsoft.Test.Adapter/Service'; version = '0.1.0' }
                )
                adaptedResources = @(
                    @{
                        '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/resource/adapted/manifest.json'
                        type = 'Microsoft.Test/Adapted'
                        version = '1.0.0'
                        requireAdapter = 'Microsoft.Test.Adapter/Service'
                        content = @{ value = 'adapted' }
                    }
                )
                actions = @(@{ type = 'Microsoft.Test.Action/RestartService'; version = '1.0.0' })
            }
            $bundle | ConvertTo-Json -Depth 10 |
                Set-Content -LiteralPath (Join-Path $sourceDirectory 'service.dsc.manifests.json')

            Copy-BuildArtifact -Project $project

            $manifests = Join-Path $outputDirectory 'resource-manifests'
            @(Get-ChildItem -LiteralPath $manifests -File) | Should -HaveCount 3
            $resource = Get-Content -LiteralPath (Join-Path $manifests 'Microsoft.Test.Service.dsc.resource.json') -Raw |
                ConvertFrom-Json
            $resource.author | Should -Be 'Existing author'
            $resource.get.executable | Should -Be 'service'
            $resource.'$schema' | Should -Be 'https://aka.ms/dsc/schemas/v3/resource/manifest.json'
            Join-Path $manifests 'Microsoft.Test.Adapter.Service.dsc.resource.json' | Should -Exist
            $adaptedPath = Join-Path $manifests 'Microsoft.Test.Adapted.dsc.adaptedResource.json'
            $adaptedPath | Should -Exist
            $adapted = Get-Content -LiteralPath $adaptedPath -Raw | ConvertFrom-Json
            $adapted.requireAdapter | Should -Be 'Microsoft.Test.Adapter/Service'
            $adapted.'$schema' | Should -Be 'https://aka.ms/dsc/schemas/v3/resource/adapted/manifest.json'
            Join-Path $manifests 'Microsoft.Test.Adapted.dsc.resource.json' | Should -Not -Exist
            Join-Path $outputDirectory 'service.dsc.manifests.json' | Should -FileContentMatch 'RestartService'
        }

        It 'Copies bundles and exports Unicode resource types during ordinary builds' {
            $type = 'Équipe/Ressource'
            @{ resources = @(@{ type = $type; version = '1.0.0' }) } | ConvertTo-Json -Depth 10 |
                Set-Content -LiteralPath (Join-Path $sourceDirectory 'service.dsc.manifests.json')

            Copy-BuildArtifact -Project $project

            Join-Path $outputDirectory 'service.dsc.manifests.json' | Should -Exist
            $manifest = Join-Path $outputDirectory 'resource-manifests' ($type.Replace('/', '.') + '.dsc.resource.json')
            (Get-Content -LiteralPath $manifest -Raw | ConvertFrom-Json).type | Should -BeExactly $type
        }

        It 'Preserves the old output if copying the replacement fails' {
            Mock Copy-Item { throw 'Copy failed' }

            { Copy-BuildArtifact -Project $project } | Should -Throw '*Copy failed*'

            Join-Path $outputDirectory 'service.dsc.resource.json' | Should -Exist
        }

        It 'Does not copy or remove manifests for an excluded platform' {
            $project.CopyFiles = [DscProjectCopyFiles]@{
                Windows = @('service.dsc.manifests.json')
            }
            Mock Test-ShouldSkipFileForArchitecture { $OperatingSystem -eq 'Windows' }

            Copy-BuildArtifact -Project $project

            Join-Path $outputDirectory 'service.dsc.resource.json' | Should -Exist
            Join-Path $outputDirectory 'service.dsc.manifests.json' | Should -Not -Exist
        }
    }
}

Describe 'Generated manifest filename collisions' {
    BeforeAll {
        Import-Module (Join-Path $PSScriptRoot '..' 'helpers.build.psm1') -Force
    }

    It 'Preserves multiple versions and distinct valid resource types' {
        $bundlePath = Join-Path $TestDrive 'collisions.dsc.manifests.json'
        $destination = Join-Path $TestDrive 'collision-exports'
        @{ resources = @(@{ type = 'A.B/C'; version = '1.0.0' }) } |
            ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $bundlePath
        Export-DscResourceManifest -Path $bundlePath -Destination $destination
        @{
            resources = @(
                @{ type = 'A.B/C'; version = '1.0.0' }
                @{ type = 'A/B_C'; version = '1.0.0' }
                @{ type = 'A.B/C'; version = '2.0.0' }
            )
            adaptedResources = @(
                @{ type = 'Test/Adapted'; version = '1.0.0'; requireAdapter = 'Test/Adapter' }
                @{ type = 'Test/Adapted'; version = '2.0.0'; requireAdapter = 'Test/Adapter' }
            )
        } | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $bundlePath

        Export-DscResourceManifest -Path $bundlePath -Destination $destination
        Export-DscResourceManifest -Path $bundlePath -Destination $destination

        $files = @(Get-ChildItem -LiteralPath $destination -File)
        $files | Should -HaveCount 5
        $identities = @($files | ForEach-Object {
            $resource = Get-Content -LiteralPath $_.FullName -Raw | ConvertFrom-Json
            "$($resource.type)@$($resource.version)"
        })
        $identities | Should -Contain 'A.B/C@1.0.0'
        $identities | Should -Contain 'A/B_C@1.0.0'
        $identities | Should -Contain 'A.B/C@2.0.0'
        @($files | Where-Object Name -Like '*.dsc.adaptedResource.json') | Should -HaveCount 2
    }

    It 'Keeps resource types exported by earlier bundles' {
        $destination = Join-Path $TestDrive 'separate-exports'
        foreach ($type in @('A.B/C', 'A/B_C')) {
            $bundlePath = Join-Path $TestDrive ($type.Replace('/', '-') + '.json')
            @{ resources = @(@{ type = $type; version = '1.0.0' }) } |
                ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $bundlePath
            Export-DscResourceManifest -Path $bundlePath -Destination $destination
        }

        $files = @(Get-ChildItem -LiteralPath $destination -File)
        $files | Should -HaveCount 2
        $types = @($files | ForEach-Object { (Get-Content -LiteralPath $_.FullName -Raw | ConvertFrom-Json).type })
        $types | Should -Contain 'A.B/C'
        $types | Should -Contain 'A/B_C'
    }

    It 'Exports all versions from the real dsctest bundle used by normal builds' {
        $bundlePath = Join-Path $PSScriptRoot '..' 'tools' 'dsctest' 'dsctest.dsc.manifests.json'
        $bundle = Get-Content -LiteralPath $bundlePath -Raw | ConvertFrom-Json
        $destination = Join-Path $TestDrive 'dsctest-exports'

        Export-DscResourceManifest -Path $bundlePath -Destination $destination

        $files = @(Get-ChildItem -LiteralPath $destination -File)
        $expected = @($bundle.resources) + @($bundle.adaptedResources)
        $files | Should -HaveCount $expected.Count
        $actual = @($files | ForEach-Object {
            $resource = Get-Content -LiteralPath $_.FullName -Raw | ConvertFrom-Json
            "$($resource.type)@$($resource.version)"
        } | Sort-Object)
        $actual | Should -Be @($expected | ForEach-Object { "$($_.type)@$($_.version)" } | Sort-Object)
    }

    It 'Rejects types outside the DSC grammar before exporting files' -ForEach @(
        @{ InvalidType = 'A/B.C' }
        @{ InvalidType = 'A..B/C' }
        @{ InvalidType = 'A/B-C' }
    ) {
        $bundlePath = Join-Path $TestDrive 'invalid-type.json'
        $destination = Join-Path $TestDrive 'invalid-type-exports'
        @{ resources = @(@{ type = $InvalidType; version = '1.0.0' }) } | ConvertTo-Json -Depth 10 |
            Set-Content -LiteralPath $bundlePath

        { Export-DscResourceManifest -Path $bundlePath -Destination $destination } |
            Should -Throw '*Invalid resource type*'

        $destination | Should -Not -Exist
    }

    It 'Rejects repeated identities before writing any generated manifests' {
        $bundlePath = Join-Path $TestDrive 'duplicates.json'
        $destination = Join-Path $TestDrive 'duplicate-exports'
        @{
            resources = @(
                @{ type = 'Test/Duplicate'; version = '1.0.0' }
                @{ type = 'Test/Duplicate'; version = '1.0.0' }
            )
        } | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $bundlePath

        { Export-DscResourceManifest -Path $bundlePath -Destination $destination } |
            Should -Throw '*Duplicate resource identity*'

        $destination | Should -Not -Exist
    }
}

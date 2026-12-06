# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

Describe 'DSC artifact archive limits' {
    BeforeAll {
        function Set-ZipDeclaredLengths {
            param([string]$Path, [uint32[]]$Lengths)

            $bytes = [System.IO.File]::ReadAllBytes($Path)
            $offset = [BitConverter]::ToUInt32($bytes, $bytes.Length - 6)
            foreach ($length in $Lengths) {
                [BitConverter]::ToUInt32($bytes, $offset) | Should -Be 0x02014b50
                [BitConverter]::GetBytes($length).CopyTo($bytes, $offset + 24)
                $offset += 46 + [BitConverter]::ToUInt16($bytes, $offset + 28) +
                    [BitConverter]::ToUInt16($bytes, $offset + 30) +
                    [BitConverter]::ToUInt16($bytes, $offset + 32)
            }
            [System.IO.File]::WriteAllBytes($Path, $bytes)
        }
    }

    BeforeEach {
        Import-Module (Join-Path $PSScriptRoot '..' 'packaging' 'oci' 'DSCOras.psm1') -Force
        $zipPath = Join-Path $TestDrive ([guid]::NewGuid().ToString() + '.zip')
        $archive = [System.IO.Compression.ZipFile]::Open($zipPath, [System.IO.Compression.ZipArchiveMode]::Create)
        try {
            foreach ($file in @(@{ Name = 'a.bin'; Size = 4 }, @{ Name = 'b.bin'; Size = 6 })) {
                $stream = $archive.CreateEntry($file.Name).Open()
                try {
                    $stream.Write([byte[]]::new($file.Size), 0, $file.Size)
                } finally {
                    $stream.Dispose()
                }
            }
        } finally {
            $archive.Dispose()
        }
    }

    AfterEach {
        Remove-Module DSCOras -Force
    }

    It 'Accepts archives exactly at all expansion limits' {
        & (Get-Module DSCOras) {
            $script:MaximumArchiveEntryCount = 2
            $script:MaximumArchiveEntryExpandedSize = 6
            $script:MaximumArchiveExpandedSize = 10
        }
        $archive = & (Get-Module DSCOras) { param($path) Open-DscArtifactArchive -Path $path } $zipPath
        try {
            $archive.Entries.Count | Should -Be 2
        } finally {
            $archive.Dispose()
        }
    }

    It 'Rejects a falsely declared entry length of <DeclaredLength> while streaming' -ForEach @(
        @{ DeclaredLength = 1 }
        @{ DeclaredLength = 9 }
    ) {
        Set-ZipDeclaredLengths -Path $zipPath -Lengths $DeclaredLength, 6

        { & (Get-Module DSCOras) { param($path) Open-DscArtifactArchive -Path $path } $zipPath } |
            Should -Throw

        [System.IO.File]::Delete($zipPath)
        $zipPath | Should -Not -Exist
    }

    It 'Checks every declared entry size before reading any compressed data' {
        Set-ZipDeclaredLengths -Path $zipPath -Lengths 4, (256MB + 1)
        $bytes = [System.IO.File]::ReadAllBytes($zipPath)
        [BitConverter]::ToUInt16($bytes, 8) | Should -Be 8
        $offset = 30 + [BitConverter]::ToUInt16($bytes, 26) + [BitConverter]::ToUInt16($bytes, 28)
        $bytes[$offset] = 7
        [System.IO.File]::WriteAllBytes($zipPath, $bytes)

        { & (Get-Module DSCOras) { param($path) Open-DscArtifactArchive -Path $path } $zipPath } |
            Should -Throw '*b.bin*expanded size limit*268435456*'
    }

    It 'Rejects an entry checksum mismatch even when declared sizes are unchanged' {
        $bytes = [System.IO.File]::ReadAllBytes($zipPath)
        $offset = [BitConverter]::ToUInt32($bytes, $bytes.Length - 6)
        $bytes[$offset + 16] = $bytes[$offset + 16] -bxor 1
        [System.IO.File]::WriteAllBytes($zipPath, $bytes)

        { & (Get-Module DSCOras) { param($path) Open-DscArtifactArchive -Path $path } $zipPath } |
            Should -Throw '*CRC32*'
    }

    It 'Accepts binary checksums across read boundaries and empty entries' {
        $archive = [System.IO.Compression.ZipFile]::Open($zipPath, [System.IO.Compression.ZipArchiveMode]::Update)
        try {
            $null = $archive.CreateEntry('empty.bin')
            $stream = $archive.CreateEntry('binary.bin').Open()
            try {
                $bytes = [byte[]]::new(163841)
                $pattern = [byte[]](0..255)
                for ($offset = 0; $offset -lt $bytes.Length; $offset += $pattern.Length) {
                    [Array]::Copy($pattern, 0, $bytes, $offset, [Math]::Min($pattern.Length, $bytes.Length - $offset))
                }
                $stream.Write($bytes, 0, $bytes.Length)
            } finally {
                $stream.Dispose()
            }
        } finally {
            $archive.Dispose()
        }
        $archive = & (Get-Module DSCOras) { param($path) Open-DscArtifactArchive -Path $path } $zipPath
        try {
            $archive.Entries.Count | Should -Be 4
        } finally {
            $archive.Dispose()
        }
    }
}

Describe 'Bounded OCI layer transfers' {
    BeforeEach {
        Import-Module (Join-Path $PSScriptRoot '..' 'packaging' 'oci' 'DSCOras.psm1') -Force
        Mock Get-Command -ModuleName DSCOras {
            [pscustomobject]@{ Source = (Get-Process -Id $PID).Path }
        } -ParameterFilter { $Name -eq 'oras' }
        $fixture = Join-Path $TestDrive ([guid]::NewGuid().ToString() + '.ps1')
        Set-Content -LiteralPath $fixture -Value @'
param([int]$ByteCount = 8, [int]$ExitCode = 0, [string]$PidPath, [switch]$Wait)
[System.IO.File]::WriteAllText($PidPath, [string]$PID)
$bytes = [byte[]]@(0, 128, 255, 10, 13, 37, 254, 0)
$output = [Console]::OpenStandardOutput()
for ($offset = 0; $offset -lt $ByteCount; $offset += $bytes.Length) {
    $output.Write($bytes, 0, [Math]::Min($bytes.Length, $ByteCount - $offset))
}
$output.Flush()
if ($Wait) { Start-Sleep -Seconds 30 }
exit $ExitCode
'@
        $outputPath = Join-Path $TestDrive ([guid]::NewGuid().ToString() + '.bin')
        $pidPath = Join-Path $TestDrive ([guid]::NewGuid().ToString() + '.pid')
        $arguments = @('-NoProfile', '-NonInteractive', '-File', $fixture, '-PidPath', $pidPath)
    }

    AfterEach {
        Remove-Module DSCOras -Force
    }

    It 'Preserves binary bytes at the exact transfer limit' {
        & (Get-Module DSCOras) {
            param($argsToRun, $path)
            Invoke-OrasCommand -Arguments $argsToRun -OutputPath $path -MaximumOutputSize 8
        } $arguments $outputPath

        [Convert]::ToHexString([System.IO.File]::ReadAllBytes($outputPath)) | Should -Be '0080FF0A0D25FE00'
    }

    It 'Stops an oversized producer before writing past the limit' {
        $arguments += @('-ByteCount', '32', '-Wait')

        {
            & (Get-Module DSCOras) {
                param($argsToRun, $path)
                Invoke-OrasCommand -Arguments $argsToRun -OutputPath $path -MaximumOutputSize 8
            } $arguments $outputPath
        } | Should -Throw '*transfer exceeds the size limit*'

        (Get-Item -LiteralPath $outputPath).Length | Should -BeLessOrEqual 8
        $childId = [int](Get-Content -LiteralPath $pidPath -Raw)
        Get-Process -Id $childId -ErrorAction SilentlyContinue | Should -BeNullOrEmpty
    }

    It 'Surfaces native transfer failures' {
        $arguments += @('-ByteCount', '0', '-ExitCode', '5')

        {
            & (Get-Module DSCOras) {
                param($argsToRun, $path)
                Invoke-OrasCommand -Arguments $argsToRun -OutputPath $path -MaximumOutputSize 8
            } $arguments $outputPath
        } | Should -Throw '*failed with exit code 5*'
    }
}

Describe 'Publish-Artifact' {
    BeforeEach {
        $fixtureRoot = Join-Path $TestDrive ([guid]::NewGuid().ToString())
        $modulePath = Join-Path $fixtureRoot 'packaging' 'oci' 'DSCOras.psm1'
        $null = New-Item -ItemType Directory -Path (Split-Path -Parent $modulePath) -Force
        Copy-Item -LiteralPath (Join-Path $PSScriptRoot '..' 'packaging' 'oci' 'DSCOras.psm1') -Destination $modulePath
        Copy-Item -LiteralPath (Join-Path $PSScriptRoot '..' 'helpers.build.psm1') -Destination $fixtureRoot
        Import-Module $modulePath -Force
        & (Get-Module DSCOras) {
            function script:oras {
                [CmdletBinding(PositionalBinding = $false)]
                param(
                    [Parameter(ValueFromRemainingArguments)][string[]]$Arguments,
                    [Parameter(ValueFromPipeline)][string]$InputToken
                )
                throw 'ORAS must be mocked in publishing tests.'
            }

            function script:az {
                param([Parameter(ValueFromRemainingArguments)][string[]]$Arguments)
                throw 'Azure CLI must be mocked in publishing tests.'
            }

            function script:ConvertFrom-Yaml {
                param([Parameter(ValueFromPipeline)][string]$Yaml)
                throw 'YAML conversion must be mocked in publishing tests.'
            }
        }
        $data = @{
            PackageFiles = @{ Windows = @(); Linux = @(); macOS = @(); Executable = @() }
            Projects = @()
            ResourcePackageFiles = @{
                All = @{
                    'Microsoft.Test.Bundle' = @{
                        zipContents = @('shared.exe')
                        manifests = @('one.dsc.resource.json', 'two.dsc.resource.json')
                    }
                }
                Windows = @{
                    'Microsoft.Test.Bundle' = @{
                        zipContents = @('shared.exe', 'nested\support.ps1')
                        manifests = @('one.dsc.resource.json', 'two.dsc.resource.json', 'windows.dsc.resource.json')
                    }
                }
                Linux = @{}
                macOS = @{}
            }
        }
        $data | ConvertTo-Json -Depth 20 |
            Set-Content -LiteralPath (Join-Path $fixtureRoot 'data.build.json')
        $bundle = @{
            resources = @(
                @{ type = 'Microsoft.Test/One'; version = '1.0.0'; author = 'Microsoft Corporation' }
                @{ type = 'Microsoft.Test/Two'; version = '2.0.0'; author = 'Other Author'; kind = 'adapter' }
            )
            actions = @(@{ type = 'Microsoft.Test/NotAResource'; version = '1.0.0' })
        }
        $bins = foreach ($target in @('current', 'x86_64-pc-windows-msvc', 'aarch64-pc-windows-msvc')) {
            $bin = if ($target -eq 'current') {
                Join-Path $fixtureRoot 'bin' 'release'
            } else {
                Join-Path $fixtureRoot 'bin' $target 'release'
            }
            $null = New-Item -ItemType Directory -Path (Join-Path $bin 'nested') -Force
            $null = New-Item -ItemType Directory -Path (Join-Path $bin 'resource-packages')
            Set-Content -LiteralPath (Join-Path $bin 'shared.exe') -Value 'binary'
            Set-Content -LiteralPath (Join-Path $bin 'nested\support.ps1') -Value 'support'
            Set-Content -LiteralPath (Join-Path $bin 'resource-packages' 'untouched.zip') -Value 'keep'
            $bundle | ConvertTo-Json -Depth 10 |
                Set-Content -LiteralPath (Join-Path $bin 'bundle.dsc.manifests.json')
            $bundle.resources[0] | ConvertTo-Json -Depth 10 |
                Set-Content -LiteralPath (Join-Path $bin 'one.dsc.resource.json')
            $bundle.resources[1] | ConvertTo-Json -Depth 10 |
                Set-Content -LiteralPath (Join-Path $bin 'two.dsc.resource.json')
            Copy-Item -LiteralPath (Join-Path $bin 'shared.exe') -Destination (Join-Path $bin 'shared')
            @{ type = 'Microsoft.Test/Three'; version = '3.0.0'; author = 'Microsoft Corporation' } |
                ConvertTo-Json | Set-Content -LiteralPath (Join-Path $bin 'windows.dsc.resource.json')
            $bin
        }
        Import-Module (Join-Path $fixtureRoot 'helpers.build.psm1') -Force
        $pushes = [System.Collections.Generic.List[hashtable]]::new()
        $indexes = [System.Collections.Generic.List[hashtable]]::new()
        $failedDirectories = [System.Collections.Generic.List[string]]::new()
        $logins = [System.Collections.Generic.List[hashtable]]::new()
        $existingRegistryIndexes = [System.Collections.Generic.Dictionary[string,object]]::new([System.StringComparer]::Ordinal)
        Mock az -ModuleName DSCOras {
            $global:LASTEXITCODE = 0
            'test-access-token'
        }
        Mock oras -ModuleName DSCOras {
            $global:LASTEXITCODE = 0
            if ($Arguments[0] -eq 'login') {
                $logins.Add(@{ Arguments = $Arguments; Token = $InputToken })
            } elseif ($Arguments[0] -eq 'repo' -and $Arguments[1] -eq 'ls') {
                @{ repositories = @($existingRegistryIndexes.Keys | ForEach-Object {
                    $_.Split(':')[0].Substring('orasdscartifacts.azurecr.io/'.Length)
                } | Sort-Object -Unique) } | ConvertTo-Json
            } elseif ($Arguments[0] -eq 'repo' -and $Arguments[1] -eq 'tags') {
                @{ tags = @($existingRegistryIndexes.Keys | Where-Object {
                    $_.StartsWith($Arguments[2] + ':', [System.StringComparison]::Ordinal)
                } | ForEach-Object { $_.Split(':')[-1] }) } | ConvertTo-Json
            } elseif ($Arguments[0] -eq 'push') {
                $exportPath = $Arguments[[Array]::IndexOf($Arguments, '--export-manifest') + 1]
                [System.IO.File]::WriteAllText($exportPath, '{}')
                $archive = [System.IO.Compression.ZipFile]::OpenRead(
                    (Join-Path (Get-Location).Path ($Arguments[-1].Split(':')[0]))
                )
                try {
                    $entries = @($archive.Entries.FullName -replace '\\', '/')
                } finally {
                    $archive.Dispose()
                }
                $pushes.Add(@{
                    Reference = $Arguments[1]
                    Resource = Get-Content -LiteralPath ($Arguments[-2].Split(':')[0]) -Raw | ConvertFrom-Json
                    Entries = $entries
                    Annotations = Get-Content -LiteralPath 'annotations.json' -Raw | ConvertFrom-Json -AsHashtable
                    Directory = (Get-Location).Path
                    ExportPath = $exportPath
                })
            } elseif ($Arguments[1] -eq 'fetch') {
                if ($Arguments[2] -eq '--descriptor') {
                    '{"mediaType":"application/vnd.oci.image.manifest.v1+json","digest":"sha256:abc","size":123}'
                } else {
                    $existingRegistryIndexes[$Arguments[2]] | ConvertTo-Json -Depth 20
                }
            } elseif ($Arguments[1] -eq 'push') {
                $indexes.Add(@{
                    Reference = $Arguments[2]
                    Path = $Arguments[3]
                    Index = Get-Content -LiteralPath $Arguments[3] -Raw | ConvertFrom-Json
                })
                $existingRegistryIndexes[$Arguments[2]] = $indexes[-1].Index
            }
        }
    }

    AfterEach {
        Remove-Module DSCOras -Force
        Remove-Module helpers.build -Force
    }

    It 'Authenticates ORAS once using an ACR access token on stdin' {
        Publish-Artifact -PackageName Microsoft.Test.Bundle -Platforms windows-amd64, windows-arm64 6>$null

        Should -Invoke az -ModuleName DSCOras -Exactly 1 -ParameterFilter {
            ($Arguments -join ' ') -eq 'acr login --name orasdscartifacts --expose-token --query accessToken --output tsv --only-show-errors'
        }
        $logins | Should -HaveCount 1
        $logins[0].Arguments | Should -Be @(
            'login', 'orasdscartifacts.azurecr.io',
            '--username', '00000000-0000-0000-0000-000000000000',
            '--password-stdin'
        )
        $logins[0].Token | Should -Be 'test-access-token'
        $logins[0].Arguments | Should -Not -Contain 'test-access-token'
    }

    It 'Stops before publishing when Azure CLI cannot obtain a token' {
        Mock az -ModuleName DSCOras { $global:LASTEXITCODE = 7 }

        { Publish-Artifact -PackageName Microsoft.Test.Bundle -Platforms windows-arm64 6>$null } |
            Should -Throw '*az acr login failed with exit code 7*'

        Should -Invoke oras -ModuleName DSCOras -Exactly 0
    }

    It 'Rejects an empty ACR access token' {
        Mock az -ModuleName DSCOras {
            $global:LASTEXITCODE = 0
            ' '
        }

        { Publish-Artifact -PackageName Microsoft.Test.Bundle -Platforms windows-arm64 6>$null } |
            Should -Throw '*empty access token*'

        Should -Invoke oras -ModuleName DSCOras -Exactly 0
    }

    It 'Stops before publishing when ORAS authentication fails' {
        Mock oras -ModuleName DSCOras { $global:LASTEXITCODE = 8 } -ParameterFilter { $Arguments[0] -eq 'login' }

        { Publish-Artifact -PackageName Microsoft.Test.Bundle -Platforms windows-arm64 6>$null } |
            Should -Throw '*oras login failed with exit code 8*'

        $pushes | Should -HaveCount 0
        $indexes | Should -HaveCount 0
    }

    It 'Publishes individual resources and multi-platform indexes with a shared implementation ZIP' {
        Publish-Artifact -PackageName Microsoft.Test.Bundle -Platforms windows-amd64, windows-arm64 6>$null

        $pushes | Should -HaveCount 6
        $indexes | Should -HaveCount 3
        foreach ($push in $pushes) {
            $push.Entries | Should -HaveCount 2
            $push.Entries | Should -Contain 'shared.exe'
            $push.Entries | Should -Contain 'nested/support.ps1'
            $push.Resource.type | Should -BeIn @('Microsoft.Test/One', 'Microsoft.Test/Two', 'Microsoft.Test/Three')
            $push.Annotations.'$manifest'.'com.microsoft.dsc.resource.id' | Should -Be $push.Resource.type
            $push.Directory | Should -Not -Exist
        }
        $adapter = $pushes | Where-Object { $_.Resource.type -eq 'Microsoft.Test/Two' } | Select-Object -First 1
        $adapter.Annotations.'$manifest'.'com.microsoft.dsc.kind' | Should -Be 'adapter'
        $adapter.Annotations.'$manifest'.'com.microsoft.dsc.publisher' | Should -Be 'Other Author'
        foreach ($publication in $indexes) {
            $publication.Index.manifests | Should -HaveCount 2
            $publication.Index.manifests.platform.os | Should -Be @('windows', 'windows')
            $publication.Index.manifests.platform.architecture | Should -Be @('amd64', 'arm64')
        }
        foreach ($bin in $bins) {
            Get-Content -LiteralPath (Join-Path $bin 'resource-packages' 'untouched.zip') | Should -Be 'keep'
        }
    }

    It 'Finds All-only packages without requiring an OS-specific definition' {
        $data.ResourcePackageFiles.Windows = @{}
        $data | ConvertTo-Json -Depth 20 |
            Set-Content -LiteralPath (Join-Path $fixtureRoot 'data.build.json')

        Publish-Artifact -PackageName Microsoft.Test.Bundle -Platforms windows-arm64 6>$null

        $pushes | Should -HaveCount 2
        $indexes | Should -HaveCount 2
        foreach ($push in $pushes) {
            $push.Entries | Should -Be @('shared.exe')
        }
    }

    It 'Publishes case-distinct prereleases as separate indexes across multiple platforms' {
        $data.ResourcePackageFiles.All['Microsoft.Test.Bundle'].manifests = @('upper.dsc.resource.json', 'lower.dsc.resource.json')
        $data.ResourcePackageFiles.Windows['Microsoft.Test.Bundle'].manifests = @()
        $data | ConvertTo-Json -Depth 20 | Set-Content -LiteralPath (Join-Path $fixtureRoot 'data.build.json')
        foreach ($bin in @($bins[1], $bins[2])) {
            @{ type = 'Microsoft.Test/One'; version = '1.0.0-RC' } | ConvertTo-Json |
                Set-Content -LiteralPath (Join-Path $bin 'upper.dsc.resource.json')
            @{ type = 'Microsoft.Test/One'; version = '1.0.0-rc' } | ConvertTo-Json |
                Set-Content -LiteralPath (Join-Path $bin 'lower.dsc.resource.json')
        }

        Publish-Artifact -PackageName Microsoft.Test.Bundle -Platforms windows-amd64, windows-arm64 6>$null

        $indexes | Should -HaveCount 2
        $pushes | Should -HaveCount 4
        foreach ($version in @('1.0.0-RC', '1.0.0-rc')) {
            $publication = @($indexes | Where-Object { $_.Index.annotations.'com.microsoft.dsc.version' -ceq $version })
            $publication | Should -HaveCount 1
            $publication[0].Index.manifests | Should -HaveCount 2
            foreach ($descriptor in $publication[0].Index.manifests) {
                $descriptor.annotations.'com.microsoft.dsc.version' | Should -BeExactly $version
            }
        }
    }

    It 'Rejects an existing index owned by another full resource type before any upload' {
        $existingRegistryIndexes['orasdscartifacts.azurecr.io/dsc/resource/microsoft.test.bundle:one-1.0.0'] = @{
            mediaType = 'application/vnd.oci.image.index.v1+json'
            artifactType = 'application/vnd.microsoft.dsc.resource.v1+zip'
            annotations = @{
                'com.microsoft.dsc.resource.id' = 'Microsoft.Other/One'
                'com.microsoft.dsc.version' = '1.0.0'
            }
        }

        { Publish-Artifact -PackageName Microsoft.Test.Bundle -Platforms windows-arm64 6>$null } |
            Should -Throw '*Existing registry tag*different resource identity*'

        $pushes | Should -HaveCount 0
        $indexes | Should -HaveCount 0
    }

    It 'Allows updating registry indexes for the same full resource identity' {
        Publish-Artifact -PackageName Microsoft.Test.Bundle -Platforms windows-arm64 6>$null
        Publish-Artifact -PackageName Microsoft.Test.Bundle -Platforms windows-arm64 6>$null

        $indexes | Should -HaveCount 6
        Should -Invoke oras -ModuleName DSCOras -Exactly 1 -ParameterFilter {
            $Arguments[0] -eq 'manifest' -and $Arguments[1] -eq 'fetch' -and
            $Arguments[2] -eq 'orasdscartifacts.azurecr.io/dsc/resource/microsoft.test.bundle:one-1.0.0'
        }
    }

    It 'Rejects an existing non-DSC tag before any upload' {
        $existingRegistryIndexes['orasdscartifacts.azurecr.io/dsc/resource/microsoft.test.bundle:one-1.0.0'] = @{
            mediaType = 'application/vnd.oci.image.manifest.v1+json'
            annotations = @{
                'com.microsoft.dsc.resource.id' = 'Microsoft.Test/One'
                'com.microsoft.dsc.version' = '1.0.0'
            }
        }

        { Publish-Artifact -PackageName Microsoft.Test.Bundle -Platforms windows-arm64 6>$null } |
            Should -Throw '*Existing registry tag*not a DSC resource index*'

        $pushes | Should -HaveCount 0
        $indexes | Should -HaveCount 0
    }

    It 'Surfaces registry identity-check failures without uploading' {
        Mock oras -ModuleName DSCOras { $global:LASTEXITCODE = 7 } -ParameterFilter {
            $Arguments[0] -eq 'repo' -and $Arguments[1] -eq 'ls'
        }

        { Publish-Artifact -PackageName Microsoft.Test.Bundle -Platforms windows-arm64 6>$null } |
            Should -Throw '*oras repo failed with exit code 7*'

        $pushes | Should -HaveCount 0
        $indexes | Should -HaveCount 0
    }

    It 'Does not treat a failed existing-index fetch as an absent tag' {
        $existingRegistryIndexes['orasdscartifacts.azurecr.io/dsc/resource/microsoft.test.bundle:one-1.0.0'] = @{}
        Mock oras -ModuleName DSCOras { $global:LASTEXITCODE = 7 } -ParameterFilter {
            $Arguments[0] -eq 'manifest' -and $Arguments[1] -eq 'fetch' -and
            $Arguments[2] -eq 'orasdscartifacts.azurecr.io/dsc/resource/microsoft.test.bundle:one-1.0.0'
        }

        { Publish-Artifact -PackageName Microsoft.Test.Bundle -Platforms windows-arm64 6>$null } |
            Should -Throw '*oras manifest failed with exit code 7*'

        $pushes | Should -HaveCount 0
        $indexes | Should -HaveCount 0
    }

    It 'Keeps a platform-named prerelease index distinct from a stable platform child' {
        $data.ResourcePackageFiles.All['Microsoft.Test.Bundle'].manifests += 'prerelease.dsc.resource.json'
        $data | ConvertTo-Json -Depth 20 | Set-Content -LiteralPath (Join-Path $fixtureRoot 'data.build.json')
        @{ type = 'Microsoft.Test/One'; version = '1.0.0-windows-amd64' } | ConvertTo-Json |
            Set-Content -LiteralPath (Join-Path $bins[1] 'prerelease.dsc.resource.json')

        Publish-Artifact -PackageName Microsoft.Test.Bundle -Platforms windows-amd64 6>$null

        $repository = 'orasdscartifacts.azurecr.io/dsc/resource/microsoft.test.bundle'
        $indexes.Reference | Should -Contain "$repository`:one-1.0.0-windows-amd64"
        $pushes.Reference | Should -Contain "$repository`:one-1.0.0_windows-amd64"
        foreach ($push in $pushes) {
            $push.Reference | Should -Not -BeIn $indexes.Reference
        }
        $published = @{}
        foreach ($publication in $indexes) {
            $published[$publication.Reference] = $publication.Index
        }
        Mock Invoke-OrasCommand -ModuleName DSCOras {
            if ($Arguments[0] -eq 'repo' -and $Arguments[1] -eq 'ls') {
                @{ repositories = @('dsc/resource/microsoft.test.bundle') } | ConvertTo-Json
            } elseif ($Arguments[0] -eq 'repo' -and $Arguments[1] -eq 'tags') {
                @{ tags = @($published.Keys | ForEach-Object { $_.Split(':')[-1] }) } | ConvertTo-Json
            } elseif ($Arguments[0] -eq 'manifest' -and $Arguments[1] -eq 'fetch') {
                $published[$Arguments[2]] | ConvertTo-Json -Depth 20
            } else {
                throw "Unexpected ORAS invocation: $Arguments"
            }
        }

        $found = @(Find-Artifact -ResourceType Microsoft.Test/One)
        $found | Should -HaveCount 2
        $found.Version | Should -Contain '1.0.0'
        $found.Version | Should -Contain '1.0.0-windows-amd64'
    }

    It 'Derives table capabilities from <CapabilitySource>' -ForEach @(
        @{
            CapabilitySource = 'flags and delete arguments'
            SetMethod = @{ handlesExist = $true; supportsWhatIf = $true }
            DeleteMethod = @{ args = @(@{ whatIfArg = '--what-if' }) }
            StandaloneWhatIf = $null
            ExpectedCapabilities = @('delete', 'deleteWhatIf', 'export', 'get', 'resolve', 'set', 'setHandlesExist', 'setWhatIf', 'test')
        }
        @{
            CapabilitySource = 'set arguments and delete flags'
            SetMethod = @{ handlesExist = $true; args = @(@{ whatIfArg = '--what-if' }) }
            DeleteMethod = @{ supportsWhatIf = $true }
            StandaloneWhatIf = $null
            ExpectedCapabilities = @('delete', 'deleteWhatIf', 'export', 'get', 'resolve', 'set', 'setHandlesExist', 'setWhatIf', 'test')
        }
        @{
            CapabilitySource = 'a standalone what-if operation, not ordinary arguments or false flags'
            SetMethod = @{ handlesExist = $false; supportsWhatIf = $false; args = @('--what-if') }
            DeleteMethod = @{ supportsWhatIf = $false; args = @('--what-if') }
            StandaloneWhatIf = @{ executable = 'shared.exe' }
            ExpectedCapabilities = @('delete', 'export', 'get', 'resolve', 'set', 'setWhatIf', 'test')
        }
    ) {
        $resource = @{
            type = 'Microsoft.Test/One'; version = '1.0.0'
            description = "Resource description with `"quotes`"`nand a second line."
            get = @{ executable = 'shared.exe' }
            set = $SetMethod
            test = @{ executable = 'shared.exe' }
            delete = $DeleteMethod
            export = @{ executable = 'shared.exe' }
            resolve = @{ executable = 'shared.exe' }
            whatIf = $StandaloneWhatIf
        }
        $resource | ConvertTo-Json -Depth 10 |
            Set-Content -LiteralPath (Join-Path $bins[2] 'one.dsc.resource.json')

        Publish-Artifact -PackageName Microsoft.Test.Bundle -Platforms windows-arm64 6>$null

        $push = $pushes | Where-Object { $_.Resource.type -eq $resource.type }
        $publication = $indexes | Where-Object { $_.Index.annotations.'com.microsoft.dsc.resource.id' -eq $resource.type }
        foreach ($annotations in @(
            $push.Annotations.'$manifest'
            $publication.Index.annotations
            $publication.Index.manifests[0].annotations
        )) {
            $annotations.'com.microsoft.dsc.capabilities' | Should -BeOfType [string]
            @($annotations.'com.microsoft.dsc.capabilities' | ConvertFrom-Json) | Should -Be $ExpectedCapabilities
            $annotations.'org.opencontainers.image.description' | Should -BeExactly $resource.description
            $annotations.'com.microsoft.dsc.require-adapter' | Should -BeExactly ''
        }
    }

    It 'Preserves platform-specific metadata and infers adapter kind without advertising synthetic export' {
        $resource = @{
            type = 'Microsoft.Test/Two'; version = '2.0.0'
            adapter = @{ list = @{ executable = 'shared.exe' } }
            get = @{ executable = 'shared.exe' }
            description = 'An adapter on amd64'
        }
        $resource | ConvertTo-Json -Depth 10 |
            Set-Content -LiteralPath (Join-Path $bins[1] 'two.dsc.resource.json')
        $resource.description = ''
        $resource.get = $null
        $resource | ConvertTo-Json -Depth 10 |
            Set-Content -LiteralPath (Join-Path $bins[2] 'two.dsc.resource.json')

        Publish-Artifact -PackageName Microsoft.Test.Bundle -Platforms windows-amd64, windows-arm64 6>$null

        $publication = $indexes | Where-Object { $_.Index.annotations.'com.microsoft.dsc.resource.id' -eq $resource.type }
        $amd64, $arm64 = $publication.Index.manifests.annotations
        $amd64.'com.microsoft.dsc.kind' | Should -Be 'adapter'
        $amd64.'com.microsoft.dsc.capabilities' | Should -BeExactly '["get"]'
        $amd64.'org.opencontainers.image.description' | Should -Be 'An adapter on amd64'
        $arm64.'com.microsoft.dsc.capabilities' | Should -BeExactly '[]'
        $arm64.'org.opencontainers.image.description' | Should -BeExactly ''
    }

    It 'Labels current artifacts with the actual host platform' {
        Publish-Artifact -PackageName Microsoft.Test.Bundle 6>$null

        $hostOS = $IsWindows ? 'windows' : ($IsMacOS ? 'darwin' : 'linux')
        $hostArchitecture = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString()
        $architecture = $hostArchitecture -eq 'Arm64' ? 'arm64' : 'amd64'
        $indexes.Count | Should -Be ($IsWindows ? 3 : 2)
        foreach ($publication in $indexes) {
            $publication.Index.manifests | Should -HaveCount 1
            $publication.Index.manifests[0].platform.os | Should -Be $hostOS
            $publication.Index.manifests[0].platform.architecture | Should -Be $architecture
        }
    }

    It 'Builds a cross-OS index using each platforms own package definitions' {
        $linuxBin = Join-Path $fixtureRoot 'bin' 'x86_64-unknown-linux-gnu' 'release'
        $null = New-Item -ItemType Directory -Path (Split-Path -Parent $linuxBin) -Force
        Copy-Item -LiteralPath $bins[2] -Destination $linuxBin -Recurse
        Set-Content -LiteralPath (Join-Path $linuxBin 'linux-only.ps1') -Value 'Linux support'
        @{ type = 'Microsoft.Test/Four'; version = '4.0.0' } | ConvertTo-Json |
            Set-Content -LiteralPath (Join-Path $linuxBin 'linux.dsc.resource.json')
        $data.ResourcePackageFiles.Linux['Microsoft.Test.Bundle'] = @{
            zipContents = @('linux-only.ps1')
            manifests = @('linux.dsc.resource.json')
        }
        $data | ConvertTo-Json -Depth 20 | Set-Content -LiteralPath (Join-Path $fixtureRoot 'data.build.json')

        Publish-Artifact -PackageName Microsoft.Test.Bundle -Platforms windows-arm64, linux-amd64 6>$null

        $indexes | Should -HaveCount 4
        $pushes | Should -HaveCount 6
        foreach ($publication in $indexes) {
            $type = $publication.Index.annotations.'com.microsoft.dsc.resource.id'
            $platforms = @($publication.Index.manifests | ForEach-Object {
                "$($_.platform.os)-$($_.platform.architecture)"
            })
            switch ($type) {
                'Microsoft.Test/Three' { $platforms | Should -Be @('windows-arm64') }
                'Microsoft.Test/Four' { $platforms | Should -Be @('linux-amd64') }
                default {
                    $platforms | Should -HaveCount 2
                    $platforms | Should -Contain 'windows-arm64'
                    $platforms | Should -Contain 'linux-amd64'
                }
            }
        }
        foreach ($push in $pushes) {
            if ($push.Reference -match '_linux-amd64$') {
                $push.Entries | Should -Contain 'linux-only.ps1'
                $push.Entries | Should -Not -Contain 'nested/support.ps1'
            } else {
                $push.Entries | Should -Contain 'nested/support.ps1'
                $push.Entries | Should -Not -Contain 'linux-only.ps1'
            }
        }
    }

    It 'Validates package availability for every requested OS before preparing or publishing' {
        $data.ResourcePackageFiles.All.Remove('Microsoft.Test.Bundle')
        $data | ConvertTo-Json -Depth 20 | Set-Content -LiteralPath (Join-Path $fixtureRoot 'data.build.json')

        { Publish-Artifact -PackageName Microsoft.Test.Bundle -Platforms windows-arm64, linux-amd64 6>$null } |
            Should -Throw '*Package not found*OS Linux*'

        Join-Path $bins[2] 'resource-packages' 'Microsoft.Test.Bundle' | Should -Not -Exist
        Should -Invoke oras -ModuleName DSCOras -Exactly 0
    }

    It 'Decomposes bundle inputs before publishing' {
        $data.ResourcePackageFiles.All['Microsoft.Test.Bundle'].manifests = @('bundle.dsc.manifests.json')
        $data.ResourcePackageFiles.Windows['Microsoft.Test.Bundle'].manifests = @('windows.dsc.resource.json')
        $data | ConvertTo-Json -Depth 20 |
            Set-Content -LiteralPath (Join-Path $fixtureRoot 'data.build.json')

        Publish-Artifact -PackageName Microsoft.Test.Bundle -Platforms windows-arm64 6>$null

        $pushes | Should -HaveCount 3
        $pushes.Resource.type | Should -Not -Contain 'Microsoft.Test/NotAResource'
        $directory = Join-Path $bins[2] 'resource-packages' 'Microsoft.Test.Bundle'
        Join-Path $directory 'Microsoft.Test.One.dsc.resource.json' | Should -Exist
        Join-Path $directory 'Microsoft.Test.Two.dsc.resource.json' | Should -Exist
        Join-Path $directory 'bundle.dsc.manifests.json' | Should -Not -Exist
    }

    It 'Rejects an invalid semantic version during preflight' -ForEach @(
        @{ InvalidVersion = 'banana' },
        @{ InvalidVersion = '1.0' }
    ) {
        $bundle.resources[0].version = $InvalidVersion
        $bundle.resources[0] | ConvertTo-Json -Depth 10 |
            Set-Content -LiteralPath (Join-Path $bins[2] 'one.dsc.resource.json')

        { Publish-Artifact -PackageName Microsoft.Test.Bundle -Platforms windows-amd64, windows-arm64 6>$null } |
            Should -Throw '*Invalid semantic version*'

        Should -Invoke az -ModuleName DSCOras -Exactly 0
        Should -Invoke oras -ModuleName DSCOras -Exactly 0
    }

    It 'Publishes native Unix binaries from .exe package definitions' -ForEach @(
        @{ UnixOS = 'Linux'; UnixPlatform = 'linux-amd64'; UnixTarget = 'x86_64-unknown-linux-gnu' },
        @{ UnixOS = 'macOS'; UnixPlatform = 'darwin-arm64'; UnixTarget = 'aarch64-apple-darwin' }
    ) {
        $bin = Join-Path $fixtureRoot 'bin' $UnixTarget 'release'
        $null = New-Item -ItemType Directory -Path $bin -Force
        Copy-Item -LiteralPath (Join-Path $bins[0] 'shared') -Destination $bin
        Copy-Item -LiteralPath (Join-Path $bins[0] 'one.dsc.resource.json'),(Join-Path $bins[0] 'two.dsc.resource.json') -Destination $bin

        Publish-Artifact -PackageName Microsoft.Test.Bundle -Platforms $UnixPlatform 6>$null

        $pushes | Should -HaveCount 2
        foreach ($push in $pushes) {
            $push.Entries | Should -Be @('shared')
        }
    }

    It 'Converts an adapted YAML manifest into a separate JSON layer' {
        $data.ResourcePackageFiles.Windows['Microsoft.Test.Bundle'].manifests += 'adapted.dsc.adaptedResource.yaml'
        $data | ConvertTo-Json -Depth 20 |
            Set-Content -LiteralPath (Join-Path $fixtureRoot 'data.build.json')
        Set-Content -LiteralPath (Join-Path $bins[2] 'adapted.dsc.adaptedResource.yaml') -Value 'type: Microsoft.Test/Adapted'
        Mock ConvertFrom-Yaml -ModuleName DSCOras {
            @{
                type = 'Microsoft.Test/Adapted'; version = '1.0.0'; requireAdapter = 'Microsoft.Test/Two'
                capabilities = @('get', 'set', 'export')
                description = 'An adapted resource'
            }
        }

        Publish-Artifact -PackageName Microsoft.Test.Bundle -Platforms windows-arm64 6>$null

        $pushes | Should -HaveCount 4
        $adapted = $pushes | Where-Object { $_.Resource.type -eq 'Microsoft.Test/Adapted' }
        $adapted.Resource.requireAdapter | Should -Be 'Microsoft.Test/Two'
        $adapted.Annotations.Keys | Should -Contain 'adapted.dsc.adaptedResource.json'
        $adapted.Annotations.Keys | Should -Not -Contain 'adapted.dsc.resource.json'
        $publication = $indexes | Where-Object { $_.Index.annotations.'com.microsoft.dsc.resource.id' -eq 'Microsoft.Test/Adapted' }
        foreach ($annotations in @($adapted.Annotations.'$manifest', $publication.Index.annotations)) {
            $annotations.'com.microsoft.dsc.kind' | Should -Be 'resource'
            @($annotations.'com.microsoft.dsc.capabilities' | ConvertFrom-Json) | Should -Be @('export', 'get', 'set')
            $annotations.'com.microsoft.dsc.require-adapter' | Should -Be 'Microsoft.Test/Two'
            $annotations.'org.opencontainers.image.description' | Should -Be 'An adapted resource'
        }
        Should -Invoke ConvertFrom-Yaml -ModuleName DSCOras -Exactly 1
    }

    It 'Fails before publishing when another platform has missing artifacts' {
        Remove-Item -LiteralPath (Join-Path $bins[2] 'shared.exe')

        { Publish-Artifact -PackageName Microsoft.Test.Bundle -Platforms windows-amd64, windows-arm64 6>$null } |
            Should -Throw '*shared.exe*'

        Should -Invoke oras -ModuleName DSCOras -Exactly 0
    }

    It 'Stops on ORAS failure, restores the working directory, and removes staging files' {
        $originalDirectory = (Get-Location).Path
        Mock oras -ModuleName DSCOras {
            $failedDirectories.Add((Get-Location).Path)
            $global:LASTEXITCODE = 9
        } -ParameterFilter { $Arguments[0] -eq 'push' }

        { Publish-Artifact -PackageName Microsoft.Test.Bundle -Platforms windows-arm64 6>$null } |
            Should -Throw '*exit code 9*'

        (Get-Location).Path | Should -Be $originalDirectory
        $failedDirectories[0] | Should -Not -Exist
        $indexes | Should -HaveCount 0
    }

    Context 'Prepared package directories' {
        BeforeEach {
            Build-DscResourcePackage -BuildData $data -ArtifactDirectory @{ Bin = $bins[2] } `
                -Architecture aarch64-pc-windows-msvc 6>$null
            $preparedRoot = Join-Path $TestDrive ([guid]::NewGuid().ToString())
            $null = New-Item -ItemType Directory -Path $preparedRoot
            Copy-Item -LiteralPath (Join-Path $bins[2] 'resource-packages' 'Microsoft.Test.Bundle') `
                -Destination $preparedRoot -Recurse
            $preparedPackage = Join-Path $preparedRoot 'Microsoft.Test.Bundle'
            Remove-Item -LiteralPath (Join-Path $fixtureRoot 'data.build.json'), (Join-Path $fixtureRoot 'helpers.build.psm1')
            Mock Import-DscBuildData -ModuleName DSCOras { throw 'Prepared packages must not require build metadata.' }
            Mock Get-ArtifactDirectoryPath -ModuleName DSCOras { throw 'Prepared packages must not resolve build paths.' }
        }

        It 'Publishes multiple paired prepared paths into one cross-OS index' {
            $linuxPackage = Join-Path $TestDrive 'linux-package'
            Copy-Item -LiteralPath $preparedPackage -Destination $linuxPackage -Recurse

            Publish-Artifact -Path $preparedPackage, $linuxPackage -Platform windows-arm64, linux-amd64 6>$null

            $indexes | Should -HaveCount 3
            $pushes | Should -HaveCount 6
            foreach ($publication in $indexes) {
                $publication.Index.manifests | Should -HaveCount 2
                $publication.Index.manifests.platform.os | Should -Contain 'windows'
                $publication.Index.manifests.platform.os | Should -Contain 'linux'
            }
        }

        It 'Rejects mismatched prepared path/platform counts before authentication' {
            { Publish-Artifact -Path $preparedPackage, $preparedRoot -Platform windows-arm64 } |
                Should -Throw '*Path and Platform must have equal counts*'

            Should -Invoke az -ModuleName DSCOras -Exactly 0
            Should -Invoke oras -ModuleName DSCOras -Exactly 0
        }

        It 'Normalizes mixed-case platform input before constructing tags and descriptors' {
            Publish-Artifact -Path $preparedPackage -Platform Windows-ARM64 6>$null

            foreach ($push in $pushes) {
                $push.Reference | Should -MatchExactly '_windows-arm64$'
            }
            foreach ($publication in $indexes) {
                $publication.Index.manifests[0].platform.os | Should -BeExactly 'windows'
                $publication.Index.manifests[0].platform.architecture | Should -BeExactly 'arm64'
            }
        }

        It 'Keeps all generated OCI documents outside read-only prepared inputs' {
            $originalFiles = @(Get-ChildItem -LiteralPath $preparedPackage -File)
            $originalHashes = @($originalFiles | Get-FileHash | Select-Object -ExpandProperty Hash)
            Mock Set-Content -ModuleName DSCOras {
                [System.IO.File]::WriteAllText([string]$LiteralPath, ([string[]]$Value -join [Environment]::NewLine))
            }
            Mock Set-Content -ModuleName DSCOras { throw 'Prepared inputs are read-only.' } -ParameterFilter {
                $LiteralPath -and $LiteralPath.StartsWith($preparedRoot, [System.StringComparison]::OrdinalIgnoreCase)
            }

            Publish-Artifact -Path $preparedPackage -Platform windows-arm64 6>$null

            $pushes | Should -HaveCount 3
            $indexes | Should -HaveCount 3
            foreach ($output in @($pushes.ExportPath) + @($indexes.Path)) {
                $output.StartsWith($preparedRoot, [System.StringComparison]::OrdinalIgnoreCase) | Should -BeFalse
                $output | Should -Not -Exist
            }
            @(Get-ChildItem -LiteralPath $preparedPackage -File).Name | Should -Be $originalFiles.Name
            @($originalFiles | Get-FileHash | Select-Object -ExpandProperty Hash) | Should -Be $originalHashes
        }

        It 'Rejects an implementation archive with <ArchiveProblem> before authentication' -ForEach @(
            @{ ArchiveProblem = 'invalid ZIP bytes'; ArchiveEntry = $null; CorruptArchive = $true; CorruptEntry = $false }
            @{ ArchiveProblem = 'unreadable entry data'; ArchiveEntry = $null; CorruptArchive = $false; CorruptEntry = $true }
            @{ ArchiveProblem = 'nested resource manifest'; ArchiveEntry = 'nested/extra.dsc.resource.json'; CorruptArchive = $false; CorruptEntry = $false }
            @{ ArchiveProblem = 'adapted manifest'; ArchiveEntry = 'extra.dsc.adaptedResource.yaml'; CorruptArchive = $false; CorruptEntry = $false }
            @{ ArchiveProblem = 'manifest bundle'; ArchiveEntry = 'extra.dsc.manifests.json'; CorruptArchive = $false; CorruptEntry = $false }
            @{ ArchiveProblem = 'action manifest'; ArchiveEntry = 'extra.dsc.action.yml'; CorruptArchive = $false; CorruptEntry = $false }
            @{ ArchiveProblem = 'nested discovery extension'; ArchiveEntry = 'nested/EXTRA.DSC.EXTENSION.JSON'; CorruptArchive = $false; CorruptEntry = $false }
        ) {
            $zip = Join-Path $preparedPackage 'Microsoft.Test.Bundle.zip'
            if ($CorruptArchive) {
                Set-Content -LiteralPath $zip -Value 'not an archive'
            } elseif ($CorruptEntry) {
                $bytes = [System.IO.File]::ReadAllBytes($zip)
                [BitConverter]::ToUInt16($bytes, 8) | Should -Be 8
                $offset = 30 + [BitConverter]::ToUInt16($bytes, 26) + [BitConverter]::ToUInt16($bytes, 28)
                $bytes[$offset] = 7
                [System.IO.File]::WriteAllBytes($zip, $bytes)
            } else {
                $archive = [System.IO.Compression.ZipFile]::Open($zip, [System.IO.Compression.ZipArchiveMode]::Update)
                try {
                    $null = $archive.CreateEntry($ArchiveEntry)
                } finally {
                    $archive.Dispose()
                }
            }

            { Publish-Artifact -Path $preparedPackage -Platform windows-arm64 6>$null } | Should -Throw

            Should -Invoke az -ModuleName DSCOras -Exactly 0
            Should -Invoke oras -ModuleName DSCOras -Exactly 0
        }

        It 'Rejects archives exceeding <ArchiveLimit> before authentication' -ForEach @(
            @{ ArchiveLimit = 'MaximumArchiveEntryCount' }
            @{ ArchiveLimit = 'MaximumArchiveEntryExpandedSize' }
            @{ ArchiveLimit = 'MaximumArchiveExpandedSize' }
        ) {
            & (Get-Module DSCOras) {
                param($limit)
                Set-Variable -Scope Script -Name $limit -Value 1
            } $ArchiveLimit

            { Publish-Artifact -Path $preparedPackage -Platform windows-arm64 6>$null } |
                Should -Throw '*Implementation ZIP*limit*'

            Should -Invoke az -ModuleName DSCOras -Exactly 0
            Should -Invoke oras -ModuleName DSCOras -Exactly 0
        }

        It 'Rejects oversized <LayerLimit> publication layers before authentication' -ForEach @(
            @{ LayerLimit = 'MaximumArchiveLayerSize' }
            @{ LayerLimit = 'MaximumResourceManifestLayerSize' }
        ) {
            & (Get-Module DSCOras) {
                param($limit)
                Set-Variable -Scope Script -Name $limit -Value 1
            } $LayerLimit

            { Publish-Artifact -Path $preparedPackage -Platform windows-arm64 6>$null } |
                Should -Throw '*layer size limit*'

            Should -Invoke az -ModuleName DSCOras -Exactly 0
            Should -Invoke oras -ModuleName DSCOras -Exactly 0
        }

        It 'Rejects a generated manifest filename that acquisition cannot accept before authentication' {
            @{ type = 'Contoso/_Item'; version = '1.0.0' } | ConvertTo-Json |
                Set-Content -LiteralPath (Join-Path $preparedPackage 'one.dsc.resource.json')

            { Publish-Artifact -Path $preparedPackage -Platform windows-arm64 6>$null } |
                Should -Throw '*invalid resource manifest filename*'

            Should -Invoke az -ModuleName DSCOras -Exactly 0
            Should -Invoke oras -ModuleName DSCOras -Exactly 0
        }

        It 'Rejects an already published resource/version/platform in another package' {
            $existingRegistryIndexes['orasdscartifacts.azurecr.io/dsc/resource/other.package:one-1.0.0'] = @{
                mediaType = 'application/vnd.oci.image.index.v1+json'
                artifactType = 'application/vnd.microsoft.dsc.resource.v1+zip'
                annotations = @{
                    'com.microsoft.dsc.resource.id' = 'Microsoft.Test/One'
                    'com.microsoft.dsc.version' = '1.0.0'
                }
                manifests = @(@{ platform = @{ os = 'windows'; architecture = 'arm64' } })
            }

            { Publish-Artifact -Path $preparedPackage -Platform windows-arm64 6>$null } |
                Should -Throw '*already published in*other.package*'

            $pushes | Should -HaveCount 0
            $indexes | Should -HaveCount 0
        }

        It 'Allows a resource version in another package when its platforms do not overlap' {
            $existingRegistryIndexes['orasdscartifacts.azurecr.io/dsc/resource/other.package:one-1.0.0'] = @{
                mediaType = 'application/vnd.oci.image.index.v1+json'
                artifactType = 'application/vnd.microsoft.dsc.resource.v1+zip'
                annotations = @{
                    'com.microsoft.dsc.resource.id' = 'Microsoft.Test/One'
                    'com.microsoft.dsc.version' = '1.0.0'
                }
                manifests = @(@{ platform = @{ os = 'windows'; architecture = 'amd64' } })
            }

            Publish-Artifact -Path $preparedPackage -Platform windows-arm64 6>$null

            $indexes | Should -HaveCount 3
        }

        It 'Publishes every package with its own ZIP and keeps identical resource slugs in separate repositories' {
            $secondPackage = Join-Path $preparedRoot 'Microsoft.Test.Second'
            $null = New-Item -ItemType Directory -Path $secondPackage
            Copy-Item -LiteralPath (Join-Path $preparedPackage 'Microsoft.Test.Bundle.zip') `
                -Destination (Join-Path $secondPackage 'Microsoft.Test.Second.zip')
            @{ type = 'Microsoft.Second/One'; version = '1.0.0'; get = @{ executable = 'shared.exe' } } |
                ConvertTo-Json -Depth 10 | Set-Content -LiteralPath (Join-Path $secondPackage 'one.dsc.resource.json')

            Publish-Artifact -Path $preparedRoot -Platform windows-arm64 6>$null

            $pushes | Should -HaveCount 4
            $indexes | Should -HaveCount 4
            $indexes.Reference | Should -Contain 'orasdscartifacts.azurecr.io/dsc/resource/microsoft.test.bundle:one-1.0.0'
            $indexes.Reference | Should -Contain 'orasdscartifacts.azurecr.io/dsc/resource/microsoft.test.second:one-1.0.0'
            foreach ($push in $pushes) {
                $zipName = $push.Reference -like '*/microsoft.test.second:*' ? 'Microsoft.Test.Second.zip' : 'Microsoft.Test.Bundle.zip'
                $push.Annotations.Keys | Should -Contain $zipName
                $push.Entries | Should -Not -Contain 'one.dsc.resource.json'
            }
            $logins | Should -HaveCount 1
            Should -Invoke Import-DscBuildData -ModuleName DSCOras -Exactly 0
            Should -Invoke Get-ArtifactDirectoryPath -ModuleName DSCOras -Exactly 0
        }

        It 'Publishes a single package folder and ignores exported OCI documents on subsequent runs' {
            Set-Content -LiteralPath (Join-Path $preparedPackage 'old.index.json') -Value '{}'
            Set-Content -LiteralPath (Join-Path $preparedPackage 'old.oci.json') -Value '{}'

            Publish-Artifact -Path $preparedPackage -Platform linux-arm64 6>$null
            Publish-Artifact -Path $preparedPackage -Platform linux-arm64 6>$null

            $pushes | Should -HaveCount 6
            $indexes | Should -HaveCount 6
            foreach ($publication in $indexes) {
                $publication.Index.manifests[0].platform.os | Should -Be 'linux'
                $publication.Index.manifests[0].platform.architecture | Should -Be 'arm64'
            }
        }

        It 'Rejects a package with <InvalidPackage> before authentication or upload' -ForEach @(
            @{ InvalidPackage = 'multiple ZIPs'; InvalidKind = 'MultipleZips'; ExpectedError = '*exactly one resource ZIP*' }
            @{ InvalidPackage = 'no ZIP'; InvalidKind = 'NoZip'; ExpectedError = '*exactly one resource ZIP*' }
            @{ InvalidPackage = 'no manifests'; InvalidKind = 'NoManifest'; ExpectedError = '*No resource manifests*' }
            @{ InvalidPackage = 'an unsplit bundle'; InvalidKind = 'Bundle'; ExpectedError = '*individual resource manifest*' }
            @{ InvalidPackage = 'invalid version'; InvalidKind = 'Version'; ExpectedError = '*Invalid semantic version*' }
        ) {
            switch ($InvalidKind) {
                MultipleZips {
                    Copy-Item -LiteralPath (Join-Path $preparedPackage 'Microsoft.Test.Bundle.zip') `
                        -Destination (Join-Path $preparedPackage 'other.zip')
                }
                NoZip { Remove-Item -LiteralPath (Join-Path $preparedPackage 'Microsoft.Test.Bundle.zip') }
                NoManifest { Get-ChildItem -LiteralPath $preparedPackage -Filter '*.json' | Remove-Item }
                Bundle {
                    Copy-Item -LiteralPath (Join-Path $bins[2] 'bundle.dsc.manifests.json') -Destination $preparedPackage
                }
                Version {
                    @{ type = 'Microsoft.Test/One'; version = 'invalid' } | ConvertTo-Json |
                        Set-Content -LiteralPath (Join-Path $preparedPackage 'one.dsc.resource.json')
                }
            }

            { Publish-Artifact -Path $preparedRoot -Platform windows-arm64 6>$null } | Should -Throw $ExpectedError

            Should -Invoke az -ModuleName DSCOras -Exactly 0
            Should -Invoke oras -ModuleName DSCOras -Exactly 0
        }

        It 'Validates all packages before authenticating even if an earlier package is valid' {
            $invalidDirectory = Join-Path $preparedRoot 'zz-invalid'
            $null = New-Item -ItemType Directory -Path $invalidDirectory
            Copy-Item -LiteralPath (Join-Path $preparedPackage 'Microsoft.Test.Bundle.zip') `
                -Destination (Join-Path $invalidDirectory 'Microsoft.Test.Invalid.zip')

            { Publish-Artifact -Path $preparedRoot -Platform windows-arm64 6>$null } |
                Should -Throw '*No resource manifests*'

            Should -Invoke az -ModuleName DSCOras -Exactly 0
            Should -Invoke oras -ModuleName DSCOras -Exactly 0
        }

        It 'Rejects an empty package root explicitly' {
            $emptyDirectory = Join-Path $TestDrive ([guid]::NewGuid().ToString())
            $null = New-Item -ItemType Directory -Path $emptyDirectory

            { Publish-Artifact -Path $emptyDirectory -Platform windows-arm64 } |
                Should -Throw '*No resource packages found*'
        }

        It 'Rejects duplicate package repositories before uploading' {
            Copy-Item -LiteralPath $preparedPackage -Destination (Join-Path $preparedRoot 'duplicate') -Recurse

            { Publish-Artifact -Path $preparedRoot -Platform windows-arm64 6>$null } |
                Should -Throw '*Duplicate resource package*'

            Should -Invoke oras -ModuleName DSCOras -Exactly 0
        }

        It 'Rejects resource identities advertised by multiple packages before uploading' {
            $secondPackage = Join-Path $preparedRoot 'Microsoft.Test.Second'
            $null = New-Item -ItemType Directory -Path $secondPackage
            Copy-Item -LiteralPath (Join-Path $preparedPackage 'Microsoft.Test.Bundle.zip') `
                -Destination (Join-Path $secondPackage 'Microsoft.Test.Second.zip')
            Copy-Item -LiteralPath (Join-Path $preparedPackage 'one.dsc.resource.json') -Destination $secondPackage

            { Publish-Artifact -Path $preparedRoot -Platform windows-arm64 6>$null } |
                Should -Throw "*Duplicate resource 'Microsoft.Test/One'*"

            Should -Invoke oras -ModuleName DSCOras -Exactly 0
        }
    }
}

Describe 'Find-Artifact' {
    BeforeEach {
        Import-Module (Join-Path $PSScriptRoot '..' 'packaging' 'oci' 'DSCOras.psm1') -Force
        Mock Connect-DscRegistry -ModuleName DSCOras
        $registry = 'orasdscartifacts.azurecr.io'
        $repository = "$registry/dsc/resource/microsoft.windows.registry"
        $otherRepository = "$registry/dsc/resource/unrelated"
        $documents = [System.Collections.Generic.Dictionary[string,hashtable]]::new([System.StringComparer]::Ordinal)
        $extraTags = [System.Collections.Generic.List[string]]::new()
        foreach ($version in @('1.0.0', '2.0.0-beta.1')) {
            $platforms = if ($version -eq '1.0.0') { @('windows-amd64', 'windows-arm64') } else { @('linux-arm64') }
            $descriptors = foreach ($platform in $platforms) {
                $os, $architecture = $platform.Split('-')
                @{
                    mediaType = 'application/vnd.oci.image.manifest.v1+json'
                    digest = "sha256:$version-$platform"
                    size = 123
                    platform = @{ os = $os; architecture = $architecture }
                }
            }
            $documents["$repository`:registrylist-$version"] = @{
                schemaVersion = 2
                mediaType = 'application/vnd.oci.image.index.v1+json'
                artifactType = 'application/vnd.microsoft.dsc.resource.v1+zip'
                annotations = @{
                    'com.microsoft.dsc.resource.id' = 'Microsoft.Windows/RegistryList'
                    'com.microsoft.dsc.version' = $version
                    'com.microsoft.dsc.publisher' = 'Microsoft Corporation'
                    'com.microsoft.dsc.kind' = 'resource'
                    'com.microsoft.dsc.capabilities' = '["get","export"]'
                    'com.microsoft.dsc.require-adapter' = ''
                    'org.opencontainers.image.description' = 'Lists registry keys'
                }
                manifests = @($descriptors)
            }
        }
        $documents["$otherRepository`:registrylist-1.0.0"] = @{
            mediaType = 'application/vnd.oci.image.index.v1+json'
            artifactType = 'application/vnd.microsoft.dsc.resource.v1+zip'
            annotations = @{
                'com.microsoft.dsc.resource.id' = 'Microsoft.Other/RegistryList'
                'com.microsoft.dsc.version' = '1.0.0'
            }
            manifests = @()
        }
        Mock Invoke-OrasCommand -ModuleName DSCOras {
            if ($Arguments[0] -eq 'repo' -and $Arguments[1] -eq 'ls') {
                @{
                    repositories = @(
                        'dsc/resource/microsoft.windows.registry',
                        'dsc/resource/unrelated',
                        'dsc/resource/microsoft.windows.registry',
                        'not-a-resource'
                    )
                } | ConvertTo-Json
            } elseif ($Arguments[0] -eq 'repo' -and $Arguments[1] -eq 'tags') {
                if ($Arguments[2] -eq $repository) {
                    @{
                        tags = @(
                            'registrylist-1.0.0',
                            'registrylist-1.0.0_windows-arm64',
                            'registrylist-2.0.0-beta.1',
                            'registrylist-1.0.0',
                            'registry-1.0.0'
                        ) + $extraTags.ToArray()
                    } | ConvertTo-Json
                } else {
                    @{ tags = @('registrylist-1.0.0') } | ConvertTo-Json
                }
            } elseif ($Arguments[0] -eq 'manifest' -and $Arguments[1] -eq 'fetch') {
                if ($documents.ContainsKey($Arguments[2])) {
                    $documents[$Arguments[2]] | ConvertTo-Json -Depth 20
                } else {
                    @{ mediaType = 'application/vnd.oci.image.manifest.v1+json' } | ConvertTo-Json
                }
            } else {
                throw "Unexpected ORAS invocation: $Arguments"
            }
        }
    }

    AfterEach {
        Remove-Module DSCOras -Force
    }

    It 'Exports only the public publishing and discovery commands' {
        @(Get-Command -Module DSCOras).Name | Should -Be @('Find-Artifact', 'Get-Artifact', 'Publish-Artifact')
        Should -Invoke Connect-DscRegistry -ModuleName DSCOras -Exactly 0
    }

    It 'Finds all versions and platforms in a shared package, excluding other resource types and child tags' {
        $results = @(Find-Artifact -ResourceType Microsoft.Windows/RegistryList)

        $results | Should -HaveCount 3
        $results.Version | Should -Be @('1.0.0', '1.0.0', '2.0.0-beta.1')
        $results.Platform | Should -Be @('windows-amd64', 'windows-arm64', 'linux-arm64')
        foreach ($result in $results) {
            $result.ResourceType | Should -Be 'Microsoft.Windows/RegistryList'
            $result.Reference | Should -Be "$repository@$($result.Digest)"
            $result.MediaType | Should -Be 'application/vnd.oci.image.manifest.v1+json'
            $result.Size | Should -Be 123
            $result.PSObject.TypeNames[0] | Should -Be 'DSCOras.Artifact'
            $result.Kind | Should -Be 'resource'
            $result.Capabilities | Should -Be @('get', 'export')
            $result.RequireAdapter | Should -BeExactly ''
            $result.Description | Should -Be 'Lists registry keys'
        }
        Should -Invoke Connect-DscRegistry -ModuleName DSCOras -Exactly 0
        Should -Invoke Invoke-OrasCommand -ModuleName DSCOras -Exactly 0 -ParameterFilter {
            $Arguments[0] -in @('pull', 'push', 'blob')
        }
    }

    It 'Filters an exact version and platform without selecting similarly named resource types' {
        $results = @(Find-Artifact -ResourceType Microsoft.Windows/RegistryList -Version 1.0.0 -Platform windows-arm64)

        $results | Should -HaveCount 1
        $results[0].Version | Should -Be '1.0.0'
        $results[0].Platform | Should -Be 'windows-arm64'
        $results[0].IndexReference | Should -Be "$repository`:registrylist-1.0.0"
    }

    It 'Uses platform annotations to override index defaults without fetching child manifests' {
        $documents["$repository`:registrylist-1.0.0"].manifests[1].annotations = @{
            'com.microsoft.dsc.capabilities' = '[]'
            'com.microsoft.dsc.require-adapter' = 'Microsoft.Test/Adapter'
            'org.opencontainers.image.description' = ''
        }

        $results = @(Find-Artifact -ResourceType Microsoft.Windows/RegistryList -Version 1.0.0)

        $results[0].Capabilities | Should -Be @('get', 'export')
        $results[0].Description | Should -Be 'Lists registry keys'
        ($results[1].Capabilities -is [array]) | Should -BeTrue
        $results[1].Capabilities | Should -HaveCount 0
        $results[1].RequireAdapter | Should -Be 'Microsoft.Test/Adapter'
        $results[1].Description | Should -BeExactly ''
        $results[1].Annotations.'com.microsoft.dsc.capabilities' | Should -BeExactly '[]'
        Should -Invoke Invoke-OrasCommand -ModuleName DSCOras -Exactly 0 -ParameterFilter {
            $Arguments[0] -in @('pull', 'blob') -or
            ($Arguments[0] -eq 'manifest' -and $Arguments[2] -like '*@sha256:*')
        }
    }

    It 'Keeps legacy indexes discoverable without inventing missing table metadata' {
        $annotations = $documents["$repository`:registrylist-1.0.0"].annotations
        foreach ($key in @('com.microsoft.dsc.capabilities', 'com.microsoft.dsc.require-adapter', 'org.opencontainers.image.description')) {
            $annotations.Remove($key)
        }

        $result = Find-Artifact -ResourceType Microsoft.Windows/RegistryList -Version 1.0.0 -Platform windows-arm64

        $result.Capabilities | Should -BeNullOrEmpty
        $result.Description | Should -BeNullOrEmpty
        $result.RequireAdapter | Should -BeNullOrEmpty
    }

    It 'Rejects malformed capability metadata <MalformedCapabilities>' -ForEach @(
        @{ MalformedCapabilities = '"get"' }
        @{ MalformedCapabilities = '[true]' }
    ) {
        $documents["$repository`:registrylist-1.0.0"].annotations.'com.microsoft.dsc.capabilities' = $MalformedCapabilities

        { Find-Artifact -ResourceType Microsoft.Windows/RegistryList -Version 1.0.0 } |
            Should -Throw '*Invalid capabilities annotation*'
    }

    It 'Rejects platform annotations that contradict the index resource identity' {
        $documents["$repository`:registrylist-1.0.0"].manifests[0].annotations = @{
            'com.microsoft.dsc.resource.id' = 'Microsoft.Other/RegistryList'
        }

        { Find-Artifact -ResourceType Microsoft.Windows/RegistryList -Version 1.0.0 } |
            Should -Throw '*Platform annotations do not match resource identity*'
    }

    It 'Filters a platform across all versions' {
        $results = @(Find-Artifact -ResourceType Microsoft.Windows/RegistryList -Platform linux-arm64)

        $results | Should -HaveCount 1
        $results[0].Version | Should -Be '2.0.0-beta.1'
    }

    It 'Returns all platforms when only an exact version is specified' {
        $results = @(Find-Artifact -ResourceType Microsoft.Windows/RegistryList -Version 1.0.0)

        $results | Should -HaveCount 2
        $results.Platform | Should -Be @('windows-amd64', 'windows-arm64')
    }

    It 'Returns no objects when the requested version is unavailable' {
        @(Find-Artifact -ResourceType Microsoft.Windows/RegistryList -Version 9.0.0) | Should -HaveCount 0
    }

    It 'Discovers both case-distinct prereleases and applies exact version filters' {
        foreach ($version in @('1.0.0-RC', '1.0.0-rc')) {
            $tag = "registrylist-$version"
            $extraTags.Add($tag)
            $extraTags.Add($tag)
            $documents["$repository`:$tag"] = @{
                mediaType = 'application/vnd.oci.image.index.v1+json'
                artifactType = 'application/vnd.microsoft.dsc.resource.v1+zip'
                annotations = @{
                    'com.microsoft.dsc.resource.id' = 'Microsoft.Windows/RegistryList'
                    'com.microsoft.dsc.version' = $version
                }
                manifests = @($documents["$repository`:registrylist-1.0.0"].manifests[0])
            }
        }

        $all = @(Find-Artifact -ResourceType Microsoft.Windows/RegistryList)
        $all | Should -HaveCount 5
        foreach ($version in @('1.0.0-RC', '1.0.0-rc')) {
            $result = @(Find-Artifact -ResourceType Microsoft.Windows/RegistryList -Version $version)
            $result | Should -HaveCount 1
            $result[0].Version | Should -BeExactly $version
        }
    }

    It 'Rejects invalid resource types before accessing the registry' {
        { Find-Artifact -ResourceType RegistryList } | Should -Throw
        Should -Invoke Connect-DscRegistry -ModuleName DSCOras -Exactly 0
    }

    It 'Surfaces registry failures instead of reporting no matches' {
        Mock Invoke-OrasCommand -ModuleName DSCOras { throw 'Registry unavailable' }

        { Find-Artifact -ResourceType Microsoft.Windows/RegistryList } | Should -Throw '*Registry unavailable*'
    }

    It 'Rejects invalid descriptors in a matching resource index' {
        $documents["$repository`:registrylist-1.0.0"].manifests[0].digest = $null

        { Find-Artifact -ResourceType Microsoft.Windows/RegistryList -Version 1.0.0 } |
            Should -Throw '*Invalid platform descriptor*'
    }
}

Describe 'Get-Artifact' {
    BeforeEach {
        Import-Module (Join-Path $PSScriptRoot '..' 'packaging' 'oci' 'DSCOras.psm1') -Force
        $fixtureRoot = Join-Path $TestDrive ([guid]::NewGuid().ToString())
        $sourceDirectory = Join-Path $fixtureRoot 'source'
        $null = New-Item -ItemType Directory -Path (Join-Path $sourceDirectory 'nested') -Force
        Set-Content -LiteralPath (Join-Path $sourceDirectory 'registry.exe') -Value 'implementation'
        Set-Content -LiteralPath (Join-Path $sourceDirectory 'nested' 'support.ps1') -Value 'support'
        $zipPath = Join-Path $fixtureRoot 'Microsoft.Windows.Registry.zip'
        [System.IO.Compression.ZipFile]::CreateFromDirectory($sourceDirectory, $zipPath)
        $zipDigest = 'sha256:' + (Get-FileHash -LiteralPath $zipPath).Hash.ToLowerInvariant()
        $cacheRoot = Join-Path $fixtureRoot 'resourceCache'
        $repository = 'orasdscartifacts.azurecr.io/dsc/resource/microsoft.windows.registry'
        $documents = @{}
        $blobs = @{ $zipDigest = $zipPath }
        $artifacts = @(
            foreach ($selection in @(
                @('Microsoft.Windows/RegistryList', '2.9.0', 'windows-amd64'),
                @('Microsoft.Windows/RegistryList', '2.10.0', 'windows-amd64'),
                @('Microsoft.Windows/RegistryList', '3.0.0-beta.1', 'windows-amd64'),
                @('Microsoft.Windows/RegistryList', '2.10.0', 'windows-arm64'),
                @('Microsoft.Windows/RegistryList', '2.10.0', 'linux-arm64'),
                @('Microsoft.Windows/Registry', '2.10.0', 'windows-amd64'),
                @('Microsoft.Test/Adapted', '2.10.0', 'windows-amd64')
            )) {
                $type, $resourceVersion, $resourcePlatform = $selection
                $slug = $type.Split('/')[1].ToLowerInvariant()
                $reference = "$repository@sha256:$slug-$resourceVersion-$resourcePlatform"
                $resourcePath = Join-Path $fixtureRoot "$slug-$resourceVersion-$resourcePlatform.json"
                $resourceDocument = @{ type = $type; version = $resourceVersion }
                $manifestName = "$slug.dsc.resource.json"
                if ($type -eq 'Microsoft.Test/Adapted') {
                    $manifestName = "$slug.dsc.adaptedResource.json"
                    $resourceDocument.'$schema' = 'https://aka.ms/dsc/schemas/v3/resource/adapted/manifest.json'
                    $resourceDocument.kind = 'resource'
                    $resourceDocument.capabilities = @('get')
                    $resourceDocument.requireAdapter = 'Microsoft.Test/Adapter'
                    $resourceDocument.content = @{ value = 'adapted' }
                    $resourceDocument.schema = @{ embedded = @{ type = 'object' } }
                }
                $resourceDocument | ConvertTo-Json -Depth 10 |
                    Set-Content -LiteralPath $resourcePath -Encoding utf8NoBOM
                $resourceDigest = 'sha256:' + (Get-FileHash -LiteralPath $resourcePath).Hash.ToLowerInvariant()
                $blobs[$resourceDigest] = $resourcePath
                $documents[$reference] = @{
                    mediaType = 'application/vnd.oci.image.manifest.v1+json'
                    artifactType = 'application/vnd.microsoft.dsc.resource.v1+zip'
                    annotations = @{
                        'com.microsoft.dsc.resource.id' = $type
                        'com.microsoft.dsc.version' = $resourceVersion
                    }
                    layers = @(
                        @{
                            mediaType = 'application/zip'
                            digest = $zipDigest
                            size = (Get-Item -LiteralPath $zipPath).Length
                            annotations = @{ 'org.opencontainers.image.title' = 'Microsoft.Windows.Registry.zip' }
                        },
                        @{
                            mediaType = 'application/json'
                            digest = $resourceDigest
                            size = (Get-Item -LiteralPath $resourcePath).Length
                            annotations = @{ 'org.opencontainers.image.title' = $manifestName }
                        }
                    )
                }
                [pscustomobject]@{
                    ResourceType = $type
                    Version = $resourceVersion
                    Platform = $resourcePlatform
                    Reference = $reference
                }
            }
        )
        Mock Get-DscHostPlatform -ModuleName DSCOras { 'windows-amd64' }
        Mock Get-DscResourceCachePath -ModuleName DSCOras { $cacheRoot }
        Mock Find-Artifact -ModuleName DSCOras {
            $artifacts | Where-Object {
                $_.ResourceType -eq $ResourceType -and $_.Platform -eq $Platform -and
                    (-not $Version -or $_.Version -ceq $Version)
            }
        }
        Mock Invoke-OrasCommand -ModuleName DSCOras {
            if ($Arguments[0] -eq 'manifest' -and $Arguments[1] -eq 'fetch') {
                $documents[$Arguments[2]] | ConvertTo-Json -Depth 20
            } elseif ($Arguments[0] -eq 'blob' -and $Arguments[1] -eq 'fetch' -and $Arguments[3] -eq '--output') {
                $digest = $Arguments[2].Split('@')[1]
                Copy-Item -LiteralPath $blobs[$digest] -Destination $Arguments[4]
            } else {
                throw "Unexpected ORAS invocation: $Arguments"
            }
        }
    }

    AfterEach {
        Remove-Module DSCOras -Force
    }

    It 'Downloads the latest stable version for the host and places the manifest beside the expanded ZIP contents' {
        $result = Get-Artifact -ResourceType Microsoft.Windows/RegistryList

        $result.Version | Should -Be '2.10.0'
        $result.Platform | Should -Be 'windows-amd64'
        $result.Path | Should -Be (Join-Path $cacheRoot 'Microsoft.Windows.Registry' '2.10.0')
        $result.ManifestPath | Should -Be (Join-Path $result.Path 'registrylist.dsc.resource.json')
        $result.PSObject.TypeNames[0] | Should -Be 'DSCOras.CachedArtifact'
        Join-Path $result.Path 'registry.exe' | Should -Exist
        Join-Path $result.Path 'nested' 'support.ps1' | Should -Exist
        $resource = Get-Content -LiteralPath $result.ManifestPath -Raw | ConvertFrom-Json
        $resource.type | Should -Be 'Microsoft.Windows/RegistryList'
        $resource.version | Should -Be '2.10.0'
        @(Get-ChildItem -LiteralPath $cacheRoot -Force) | Should -HaveCount 1
        Should -Invoke Invoke-OrasCommand -ModuleName DSCOras -Exactly 1 -ParameterFilter {
            $Arguments[0] -eq 'manifest' -and $Arguments[2] -eq "$repository@sha256:registrylist-2.10.0-windows-amd64"
        }
    }

    It 'Honors an explicit version and platform, including an explicitly selected prerelease' -ForEach @(
        @{ RequestedVersion = '2.10.0'; RequestedPlatform = 'linux-arm64' },
        @{ RequestedVersion = '3.0.0-beta.1'; RequestedPlatform = 'windows-amd64' }
    ) {
        $result = Get-Artifact -ResourceType Microsoft.Windows/RegistryList -Version $RequestedVersion -Platform $RequestedPlatform

        $result.Version | Should -Be $RequestedVersion
        $result.Platform | Should -Be $RequestedPlatform
        $result.ManifestPath | Should -Exist
    }

    It 'Installs adapted JSON manifests with the filename required by the DSC adapted-resource loader' {
        $result = Get-Artifact -ResourceType Microsoft.Test/Adapted

        $result.ManifestPath | Should -Be (Join-Path $result.Path 'adapted.dsc.adaptedResource.json')
        Join-Path $result.Path 'adapted.dsc.resource.json' | Should -Not -Exist
        $dsc = (Get-Command dsc -CommandType Application -ErrorAction Stop | Select-Object -First 1).Source
        $oldRestrictedPath = $env:DSC_RESTRICTED_PATH
        try {
            $env:DSC_RESTRICTED_PATH = $result.Path
            $resources = @(& $dsc resource list 'Microsoft.Test/Adapted' 2>(Join-Path $fixtureRoot 'discovery.log') |
                ConvertFrom-Json -Depth 20)
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath (Join-Path $fixtureRoot 'discovery.log') -Raw)
            $resources | Should -HaveCount 1
            $resources[0].requireAdapter | Should -Be 'Microsoft.Test/Adapter'
        } finally {
            $env:DSC_RESTRICTED_PATH = $oldRestrictedPath
        }
    }

    It 'Runs acquired Unix executables and restores their modes during cache repair' -Skip:$IsWindows {
        Import-Module (Join-Path $PSScriptRoot '..' 'helpers.build.psm1') -Force
        Set-Content -LiteralPath (Join-Path $sourceDirectory 'process') -Value "#!/bin/sh`nprintf 'acquired-process\n'" -NoNewline
        Set-Content -LiteralPath (Join-Path $sourceDirectory 'apt.dsc.resource.sh') -Value "#!/bin/sh`nprintf 'acquired-apt\n'" -NoNewline
        [System.IO.File]::SetUnixFileMode((Join-Path $sourceDirectory 'process'), [System.IO.UnixFileMode]0x1e9)
        [System.IO.File]::SetUnixFileMode((Join-Path $sourceDirectory 'apt.dsc.resource.sh'), [System.IO.UnixFileMode]0x1e8)
        [System.IO.File]::SetUnixFileMode((Join-Path $sourceDirectory 'nested' 'support.ps1'), [System.IO.UnixFileMode]0x1a0)
        $packageData = @{
            PackageFiles = @{ Executable = @('apt.dsc.resource.sh') }
            ResourcePackageFiles = @{
                All = @{
                    'Microsoft.Windows.Registry' = @{
                        zipContents = @('process', 'apt.dsc.resource.sh', 'nested/support.ps1')
                        manifests = @()
                    }
                }
                Linux = @{}; macOS = @{}; Windows = @{}
            }
        }
        Build-DscResourcePackage -BuildData $packageData -ArtifactDirectory @{ Bin = $sourceDirectory } `
            -Architecture x86_64-unknown-linux-gnu 6>$null
        $nativeZip = Join-Path $sourceDirectory 'resource-packages' 'Microsoft.Windows.Registry' 'Microsoft.Windows.Registry.zip'
        $nativeDigest = 'sha256:' + (Get-FileHash -LiteralPath $nativeZip).Hash.ToLowerInvariant()
        $blobs[$nativeDigest] = $nativeZip
        $layer = $documents["$repository@sha256:registrylist-2.10.0-linux-arm64"].layers[0]
        $layer.digest = $nativeDigest
        $layer.size = (Get-Item -LiteralPath $nativeZip).Length

        $result = Get-Artifact -ResourceType Microsoft.Windows/RegistryList -Version 2.10.0 -Platform linux-arm64

        $processPath = Join-Path $result.Path 'process'
        $aptPath = Join-Path $result.Path 'apt.dsc.resource.sh'
        & $processPath | Should -Be 'acquired-process'
        $LASTEXITCODE | Should -Be 0
        & $aptPath | Should -Be 'acquired-apt'
        $LASTEXITCODE | Should -Be 0
        ([int][System.IO.File]::GetUnixFileMode($processPath) -band 0x1ff) | Should -Be 0x1e9
        ([int][System.IO.File]::GetUnixFileMode($aptPath) -band 0x1ff) | Should -Be 0x1e8
        ([int][System.IO.File]::GetUnixFileMode((Join-Path $result.Path 'nested' 'support.ps1')) -band 0x1ff) | Should -Be 0x1a0
        $null = Get-Artifact -ResourceType Microsoft.Windows/RegistryList -Version 2.10.0 -Platform linux-arm64
        [System.IO.File]::SetUnixFileMode($processPath, [System.IO.UnixFileMode]0x1a0)

        $repaired = Get-Artifact -ResourceType Microsoft.Windows/RegistryList -Version 2.10.0 -Platform linux-arm64

        & (Join-Path $repaired.Path 'process') | Should -Be 'acquired-process'
        $LASTEXITCODE | Should -Be 0
        Should -Invoke Invoke-OrasCommand -ModuleName DSCOras -Exactly 2 -ParameterFilter {
            $Arguments[0] -eq 'blob' -and $Arguments[2] -eq "$repository@$nativeDigest"
        }
    }

    It 'Reuses a matching cache without downloading the ZIP or manifest again' {
        $first = Get-Artifact -ResourceType Microsoft.Windows/RegistryList
        $second = Get-Artifact -ResourceType Microsoft.Windows/RegistryList

        $second.Path | Should -Be $first.Path
        Should -Invoke Invoke-OrasCommand -ModuleName DSCOras -Exactly 2 -ParameterFilter {
            $Arguments[0] -eq 'blob'
        }
    }

    It 'Preserves manifests for resources sharing the same package and downloads the shared ZIP only once' {
        $registryList = Get-Artifact -ResourceType Microsoft.Windows/RegistryList
        $registry = Get-Artifact -ResourceType Microsoft.Windows/Registry

        $registry.Path | Should -Be $registryList.Path
        $registry.ManifestPath | Should -Exist
        $registryList.ManifestPath | Should -Exist
        Should -Invoke Invoke-OrasCommand -ModuleName DSCOras -Exactly 1 -ParameterFilter {
            $Arguments[0] -eq 'blob' -and $Arguments[2] -eq "$repository@$zipDigest"
        }
    }

    It 'Preserves the live cache if staging a reused-cache metadata update fails' {
        $existing = Get-Artifact -ResourceType Microsoft.Windows/RegistryList
        $metadataPath = Join-Path $existing.Path '.dsc-cache.json'
        $metadataBefore = Get-Content -LiteralPath $metadataPath -Raw
        $manifestBefore = Get-Content -LiteralPath $existing.ManifestPath -Raw
        Mock Set-Content -ModuleName DSCOras { throw 'Metadata write failed' } -ParameterFilter {
            $LiteralPath -like '*expanded*.dsc-cache.json'
        }

        { Get-Artifact -ResourceType Microsoft.Windows/Registry } | Should -Throw '*Metadata write failed*'

        Get-Content -LiteralPath $metadataPath -Raw | Should -BeExactly $metadataBefore
        Get-Content -LiteralPath $existing.ManifestPath -Raw | Should -BeExactly $manifestBefore
        Join-Path $existing.Path 'registry.dsc.resource.json' | Should -Not -Exist
        @(Get-ChildItem -LiteralPath $cacheRoot -Force) | Should -HaveCount 1
    }

    It 'Serializes cross-process acquisitions and preserves both shared-resource manifests' {
        $signals = Join-Path $fixtureRoot 'signals'
        $null = New-Item -ItemType Directory -Path $signals
        $modulePath = Join-Path $PSScriptRoot '..' 'packaging' 'oci' 'DSCOras.psm1'
        $worker = {
            param($ModulePath, $CacheRoot, $Artifact, $Documents, $Blobs, $Signals, $HoldDownload)
            Import-Module $ModulePath -Force
            & (Get-Module DSCOras) {
                param($Root, $Selection, $Documents, $Blobs, $Signals, $HoldDownload)
                $script:fixture = @{
                    Root = $Root; Artifact = $Selection; Documents = $Documents
                    Blobs = $Blobs; Signals = $Signals; HoldDownload = $HoldDownload
                }
                $script:originalEnter = (Get-Command Enter-DscResourceCacheLock).ScriptBlock
                function script:Find-Artifact { $script:fixture.Artifact }
                function script:Get-DscResourceCachePath { $script:fixture.Root }
                function script:Enter-DscResourceCacheLock {
                    param($Path)
                    $slug = $script:fixture.Artifact.ResourceType.Split('/')[1]
                    [System.IO.File]::WriteAllText((Join-Path $script:fixture.Signals "$slug-enter"), 'ready')
                    & $script:originalEnter -Path $Path
                }
                function script:Invoke-OrasCommand {
                    param($Arguments)
                    $state = $script:fixture
                    if ($Arguments[0] -eq 'manifest') {
                        return $state.Documents[$Arguments[2]] | ConvertTo-Json -Depth 20
                    }
                    if ($state.HoldDownload) {
                        [System.IO.File]::WriteAllText((Join-Path $state.Signals 'held'), 'ready')
                        $deadline = [DateTime]::UtcNow.AddSeconds(15)
                        while (-not [System.IO.File]::Exists((Join-Path $state.Signals 'release'))) {
                            if ([DateTime]::UtcNow -gt $deadline) { throw 'Timed out synchronizing cache writers.' }
                            Start-Sleep -Milliseconds 50
                        }
                        $state.HoldDownload = $false
                    }
                    $digest = $Arguments[2].Split('@')[1]
                    $slug = $state.Artifact.ResourceType.Split('/')[1]
                    [System.IO.File]::AppendAllText((Join-Path $state.Signals "$slug-downloads"), "$digest`n")
                    Copy-Item -LiteralPath $state.Blobs[$digest] -Destination $Arguments[4]
                }
                Get-Artifact -ResourceType $Selection.ResourceType -Version $Selection.Version -Platform $Selection.Platform
            } $CacheRoot $Artifact $Documents $Blobs $Signals $HoldDownload
        }
        $waitForSignal = {
            param($Path, $Job)
            $deadline = [DateTime]::UtcNow.AddSeconds(15)
            while (-not (Test-Path -LiteralPath $Path)) {
                if ([DateTime]::UtcNow -gt $deadline -or $Job.State -in @('Failed', 'Completed')) {
                    Receive-Job -Job $Job -ErrorAction Stop
                    throw "Worker did not signal '$Path'."
                }
                Start-Sleep -Milliseconds 50
            }
        }
        $jobs = @()
        try {
            foreach ($type in @('Microsoft.Windows/RegistryList', 'Microsoft.Windows/Registry')) {
                $selection = $artifacts | Where-Object {
                    $_.ResourceType -eq $type -and $_.Version -eq '2.10.0' -and $_.Platform -eq 'windows-amd64'
                } | Select-Object -First 1
                $jobs += Start-Job -ScriptBlock $worker -ArgumentList @(
                    $modulePath, $cacheRoot, $selection, $documents, $blobs, $signals, ($jobs.Count -eq 0)
                )
                if ($jobs.Count -eq 1) {
                    & $waitForSignal (Join-Path $signals 'held') $jobs[0]
                }
            }
            & $waitForSignal (Join-Path $signals 'Registry-enter') $jobs[1]
            Join-Path $signals 'Registry-downloads' | Should -Not -Exist
            Set-Content -LiteralPath (Join-Path $signals 'release') -Value 'continue'
            $null = $jobs | Wait-Job -Timeout 20
            foreach ($job in $jobs) {
                $job.State | Should -Be 'Completed'
                Receive-Job -Job $job -ErrorAction Stop | Out-Null
            }
            $destination = Join-Path $cacheRoot 'Microsoft.Windows.Registry' '2.10.0'
            Join-Path $destination 'registry.dsc.resource.json' | Should -Exist
            Join-Path $destination 'registrylist.dsc.resource.json' | Should -Exist
            $metadata = Get-Content -LiteralPath (Join-Path $destination '.dsc-cache.json') -Raw | ConvertFrom-Json -AsHashtable
            $metadata.ManifestDigests.Keys | Should -HaveCount 2
            @(Get-Content -LiteralPath (Join-Path $signals 'Registry-downloads'),(Join-Path $signals 'RegistryList-downloads') |
                Where-Object { $_ -eq $zipDigest }) | Should -HaveCount 1
        } finally {
            foreach ($job in $jobs) {
                if ($job.State -eq 'Running') { Stop-Job -Job $job }
                Remove-Job -Job $job -Force
            }
        }
    }

    It 'Repairs missing implementation files while retaining only hash-validated sibling manifests (corrupt: <CorruptSibling>)' -ForEach @(
        @{ CorruptSibling = $false }, @{ CorruptSibling = $true }
    ) {
        $cached = Get-Artifact -ResourceType Microsoft.Windows/RegistryList
        $sibling = Get-Artifact -ResourceType Microsoft.Windows/Registry
        $siblingDigest = 'sha256:' + (Get-FileHash -LiteralPath $sibling.ManifestPath).Hash.ToLowerInvariant()
        if ($CorruptSibling) {
            Set-Content -LiteralPath $sibling.ManifestPath -Value 'corrupt'
        }
        $supportPath = Join-Path $cached.Path 'nested' 'support.ps1'
        Remove-Item -LiteralPath $supportPath

        Get-Artifact -ResourceType Microsoft.Windows/RegistryList | Out-Null

        $supportPath | Should -Exist
        $cached.ManifestPath | Should -Exist
        $metadata = Get-Content -LiteralPath (Join-Path $cached.Path '.dsc-cache.json') -Raw | ConvertFrom-Json -AsHashtable
        if ($CorruptSibling) {
            $sibling.ManifestPath | Should -Not -Exist
            $metadata.ManifestDigests.Keys | Should -Not -Contain 'registry.dsc.resource.json'
        } else {
            $sibling.ManifestPath | Should -Exist
            $metadata.ManifestDigests['registry.dsc.resource.json'] | Should -Be $siblingDigest
            $reused = Get-Artifact -ResourceType Microsoft.Windows/Registry
            $reused.ManifestPath | Should -Be $sibling.ManifestPath
            Should -Invoke Invoke-OrasCommand -ModuleName DSCOras -Exactly 1 -ParameterFilter {
                $Arguments[0] -eq 'blob' -and $Arguments[2] -like '*@sha256:*' -and
                    $Arguments[2] -ne "$repository@$zipDigest" -and
                    $Arguments[4] -like '*registry.dsc.resource.json'
            }
        }
        Should -Invoke Invoke-OrasCommand -ModuleName DSCOras -Exactly 2 -ParameterFilter {
            $Arguments[0] -eq 'blob' -and $Arguments[2] -eq "$repository@$zipDigest"
        }
    }

    It 'Downloads a corrupted cached manifest again without downloading the ZIP' {
        $cached = Get-Artifact -ResourceType Microsoft.Windows/RegistryList
        Set-Content -LiteralPath $cached.ManifestPath -Value 'corrupt'

        $result = Get-Artifact -ResourceType Microsoft.Windows/RegistryList

        (Get-Content -LiteralPath $result.ManifestPath -Raw | ConvertFrom-Json).type |
            Should -Be 'Microsoft.Windows/RegistryList'
        Should -Invoke Invoke-OrasCommand -ModuleName DSCOras -Exactly 1 -ParameterFilter {
            $Arguments[0] -eq 'blob' -and $Arguments[2] -eq "$repository@$zipDigest"
        }
    }

    It 'Caches multiple versions independently and reuses either version without downloading again' {
        $latest = Get-Artifact -ResourceType Microsoft.Windows/RegistryList
        $older = Get-Artifact -ResourceType Microsoft.Windows/RegistryList -Version 2.9.0

        $older.Path | Should -Be (Join-Path $cacheRoot 'Microsoft.Windows.Registry' '2.9.0')
        $latest.ManifestPath | Should -Exist
        $older.ManifestPath | Should -Exist
        (Get-Content -LiteralPath $latest.ManifestPath -Raw | ConvertFrom-Json).version | Should -Be '2.10.0'
        (Get-Content -LiteralPath $older.ManifestPath -Raw | ConvertFrom-Json).version | Should -Be '2.9.0'
        @(Get-ChildItem -LiteralPath (Split-Path -Parent $older.Path) -Directory) | Should -HaveCount 2
        (Get-Artifact -ResourceType Microsoft.Windows/RegistryList).Path | Should -Be $latest.Path
        (Get-Artifact -ResourceType Microsoft.Windows/RegistryList -Version 2.9.0).Path | Should -Be $older.Path
        Should -Invoke Invoke-OrasCommand -ModuleName DSCOras -Exactly 4 -ParameterFilter {
            $Arguments[0] -eq 'blob'
        }
    }

    It 'Replaces only the selected version when its platform changes' {
        $older = Get-Artifact -ResourceType Microsoft.Windows/RegistryList -Version 2.9.0
        $old = Get-Artifact -ResourceType Microsoft.Windows/RegistryList
        $sibling = Get-Artifact -ResourceType Microsoft.Windows/Registry
        $old.Version | Should -Be '2.10.0'
        $stalePath = Join-Path $old.Path 'stale.exe'
        Set-Content -LiteralPath $stalePath -Value 'stale'

        $new = Get-Artifact -ResourceType Microsoft.Windows/RegistryList -Version 2.10.0 -Platform windows-arm64

        $stalePath | Should -Not -Exist
        $sibling.ManifestPath | Should -Not -Exist
        $new.ManifestPath | Should -Exist
        (Get-Content -LiteralPath $new.ManifestPath -Raw | ConvertFrom-Json).version | Should -Be '2.10.0'
        $older.ManifestPath | Should -Exist
        (Get-Content -LiteralPath $older.ManifestPath -Raw | ConvertFrom-Json).version | Should -Be '2.9.0'
        @(Get-ChildItem -LiteralPath $cacheRoot -Force) | Should -HaveCount 1
    }

    It 'Does not retain sibling manifests when the implementation ZIP changes' {
        $cached = Get-Artifact -ResourceType Microsoft.Windows/RegistryList
        $sibling = Get-Artifact -ResourceType Microsoft.Windows/Registry
        Set-Content -LiteralPath (Join-Path $sourceDirectory 'registry.exe') -Value 'updated implementation'
        $newZipPath = Join-Path $fixtureRoot 'updated.zip'
        [System.IO.Compression.ZipFile]::CreateFromDirectory($sourceDirectory, $newZipPath)
        $newZipDigest = 'sha256:' + (Get-FileHash -LiteralPath $newZipPath).Hash.ToLowerInvariant()
        $blobs[$newZipDigest] = $newZipPath
        $reference = "$repository@sha256:registrylist-2.10.0-windows-amd64"
        $documents[$reference].layers[0].digest = $newZipDigest
        $documents[$reference].layers[0].size = (Get-Item -LiteralPath $newZipPath).Length

        Get-Artifact -ResourceType Microsoft.Windows/RegistryList | Out-Null

        $cached.ManifestPath | Should -Exist
        $sibling.ManifestPath | Should -Not -Exist
        Get-Content -LiteralPath (Join-Path $cached.Path 'registry.exe') -Raw | Should -Match 'updated implementation'
        $metadata = Get-Content -LiteralPath (Join-Path $cached.Path '.dsc-cache.json') -Raw | ConvertFrom-Json -AsHashtable
        $metadata.ManifestDigests.Keys | Should -Not -Contain 'registry.dsc.resource.json'
        $metadata.ZipDigest | Should -Be $newZipDigest
    }

    It 'Leaves the existing cache intact and cleans up staging when a download fails' {
        $old = Get-Artifact -ResourceType Microsoft.Windows/RegistryList
        Mock Invoke-OrasCommand -ModuleName DSCOras { throw 'Download failed' } -ParameterFilter {
            $Arguments[0] -eq 'blob'
        }

        { Get-Artifact -ResourceType Microsoft.Windows/RegistryList -Version 2.9.0 } | Should -Throw '*Download failed*'

        (Get-Content -LiteralPath $old.ManifestPath -Raw | ConvertFrom-Json).version | Should -Be '2.10.0'
        @(Get-ChildItem -LiteralPath $cacheRoot -Force) | Should -HaveCount 1
    }

    It 'Fails explicitly when no stable version or requested platform is available' {
        { Get-Artifact -ResourceType Microsoft.Windows/RegistryList -Platform darwin-amd64 } |
            Should -Throw '*No matching resource artifact*'
        $artifacts = @($artifacts | Where-Object Version -eq '3.0.0-beta.1')
        { Get-Artifact -ResourceType Microsoft.Windows/RegistryList } |
            Should -Throw '*No matching resource artifact*'
        $cacheRoot | Should -Not -Exist
    }

    It 'Rejects ambiguous matches rather than downloading an arbitrary package' {
        $artifacts += $artifacts | Where-Object { $_.Version -eq '2.10.0' -and $_.Platform -eq 'windows-amd64' }

        { Get-Artifact -ResourceType Microsoft.Windows/RegistryList } | Should -Throw '*Multiple matching resource artifacts*'
        $cacheRoot | Should -Not -Exist
    }

    It 'Rejects a sibling resources filename before accessing or replacing its shared cache' {
        $original = Get-Artifact -ResourceType Microsoft.Windows/Registry -Version 2.10.0
        $originalHash = (Get-FileHash -LiteralPath $original.ManifestPath).Hash
        $document = $documents["$repository@sha256:registrylist-2.10.0-windows-amd64"]
        $document.layers[1].annotations.'org.opencontainers.image.title' = 'registry.dsc.resource.json'

        { Get-Artifact -ResourceType Microsoft.Windows/RegistryList } |
            Should -Throw '*manifest filename*does not match requested resource*'

        (Get-FileHash -LiteralPath $original.ManifestPath).Hash | Should -Be $originalHash
        Should -Invoke Get-DscResourceCachePath -ModuleName DSCOras -Exactly 1
        Should -Invoke Invoke-OrasCommand -ModuleName DSCOras -Exactly 2 -ParameterFilter { $Arguments[0] -eq 'blob' }
    }

    It 'Rejects an incompatible suffix for a downloaded <ManifestResource> manifest' -ForEach @(
        @{ ManifestResource = 'Microsoft.Windows/RegistryList'; ManifestSlug = 'registrylist'; WrongSuffix = 'adaptedResource' }
        @{ ManifestResource = 'Microsoft.Test/Adapted'; ManifestSlug = 'adapted'; WrongSuffix = 'resource' }
    ) {
        $document = $documents["$repository@sha256:$ManifestSlug-2.10.0-windows-amd64"]
        $document.layers[1].annotations.'org.opencontainers.image.title' = "$ManifestSlug.dsc.$WrongSuffix.json"

        { Get-Artifact -ResourceType $ManifestResource -Version 2.10.0 } |
            Should -Throw '*manifest filename*requireAdapter status*'

        @(Get-ChildItem -LiteralPath $cacheRoot -File -Recurse -Force) | Should -HaveCount 0
    }

    It 'Rejects an incompatible suffix before returning a cached <ManifestResource> manifest' -ForEach @(
        @{ ManifestResource = 'Microsoft.Windows/RegistryList'; ManifestSlug = 'registrylist'; WrongSuffix = 'adaptedResource' }
        @{ ManifestResource = 'Microsoft.Test/Adapted'; ManifestSlug = 'adapted'; WrongSuffix = 'resource' }
    ) {
        $original = Get-Artifact -ResourceType $ManifestResource -Version 2.10.0
        $wrongName = "$ManifestSlug.dsc.$WrongSuffix.json"
        $wrongPath = Join-Path $original.Path $wrongName
        Move-Item -LiteralPath $original.ManifestPath -Destination $wrongPath
        $document = $documents["$repository@sha256:$ManifestSlug-2.10.0-windows-amd64"]
        $document.layers[1].annotations.'org.opencontainers.image.title' = $wrongName
        $metadataPath = Join-Path $original.Path '.dsc-cache.json'
        $metadata = Get-Content -LiteralPath $metadataPath -Raw | ConvertFrom-Json -AsHashtable
        $metadata.ManifestDigests = @{ $wrongName = $document.layers[1].digest }
        $metadata | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $metadataPath
        $originalHash = (Get-FileHash -LiteralPath $metadataPath).Hash

        { Get-Artifact -ResourceType $ManifestResource -Version 2.10.0 } |
            Should -Throw '*manifest filename*requireAdapter status*'

        (Get-FileHash -LiteralPath $metadataPath).Hash | Should -Be $originalHash
        $wrongPath | Should -Exist
        Should -Invoke Invoke-OrasCommand -ModuleName DSCOras -Exactly 2 -ParameterFilter { $Arguments[0] -eq 'blob' }
    }

    It 'Rejects filenames that could escape the cache' {
        $documents["$repository@sha256:registrylist-2.10.0-windows-amd64"].layers[0].annotations[
            'org.opencontainers.image.title'
        ] = '../escape.zip'

        { Get-Artifact -ResourceType Microsoft.Windows/RegistryList } | Should -Throw '*Invalid ZIP or resource manifest filename*'
        $cacheRoot | Should -Not -Exist
    }

    It 'Rejects ZIPs named for another repository before touching the cache' {
        $entry = $artifacts | Where-Object {
            $_.ResourceType -eq 'Microsoft.Windows/RegistryList' -and
            $_.Version -eq '2.10.0' -and $_.Platform -eq 'windows-amd64'
        } | Select-Object -First 1
        $otherReference = $entry.Reference.Replace('/microsoft.windows.registry@', '/unrelated.package@')
        $documents[$otherReference] = $documents[$entry.Reference]
        $entry.Reference = $otherReference
        $sentinel = Join-Path $cacheRoot 'Microsoft.Windows.Registry' '2.10.0' 'registry.exe'
        $null = New-Item -ItemType Directory -Path (Split-Path -Parent $sentinel) -Force
        Set-Content -LiteralPath $sentinel -Value 'original implementation'

        { Get-Artifact -ResourceType Microsoft.Windows/RegistryList } |
            Should -Throw '*ZIP package name*does not match its repository*'

        Get-Content -LiteralPath $sentinel | Should -Be 'original implementation'
        Should -Invoke Get-DscResourceCachePath -ModuleName DSCOras -Exactly 0
        Should -Invoke Invoke-OrasCommand -ModuleName DSCOras -Exactly 0 -ParameterFilter { $Arguments[0] -eq 'blob' }
    }

    It 'Rejects a resource version that is unsafe as a cache directory name' {
        $entry = $artifacts | Where-Object { $_.Version -eq '2.10.0' -and $_.Platform -eq 'windows-amd64' } |
            Select-Object -First 1
        $entry.Version = '../../outside'

        { Get-Artifact -ResourceType Microsoft.Windows/RegistryList -Version '../../outside' } | Should -Throw
        $cacheRoot | Should -Not -Exist
    }

    It 'Rejects an oversized <LayerKind> descriptor before downloading or accessing the cache' -ForEach @(
        @{ LayerKind = 'ZIP'; LayerIndex = 0; ExcessSize = 256MB + 1 }
        @{ LayerKind = 'resource manifest'; LayerIndex = 1; ExcessSize = 1MB + 1 }
    ) {
        $documents["$repository@sha256:registrylist-2.10.0-windows-amd64"].layers[$LayerIndex].size = $ExcessSize

        { Get-Artifact -ResourceType Microsoft.Windows/RegistryList } |
            Should -Throw '*OCI layer exceeds the size limit*'

        Should -Invoke Invoke-OrasCommand -ModuleName DSCOras -Exactly 0 -ParameterFilter { $Arguments[0] -eq 'blob' }
        Should -Invoke Get-DscResourceCachePath -ModuleName DSCOras -Exactly 0
        $cacheRoot | Should -Not -Exist
    }

    It 'Bounds transfers by the declared size even when it is below the layer limit' {
        Get-Artifact -ResourceType Microsoft.Windows/RegistryList

        Should -Invoke Invoke-OrasCommand -ModuleName DSCOras -Exactly 1 -ParameterFilter {
            $Arguments[0] -eq 'blob' -and $Arguments[2] -eq "$repository@$zipDigest" -and
            $OutputPath -eq $Arguments[4] -and $MaximumOutputSize -eq (Get-Item -LiteralPath $zipPath).Length
        }
    }

    It 'Preserves an existing cache when a bounded transfer fails' {
        $original = Get-Artifact -ResourceType Microsoft.Windows/RegistryList
        $metadataPath = Join-Path $original.Path '.dsc-cache.json'
        $originalHash = (Get-FileHash -LiteralPath $metadataPath).Hash
        Mock Invoke-OrasCommand -ModuleName DSCOras { throw 'OCI layer transfer exceeds the size limit.' } -ParameterFilter {
            $Arguments[0] -eq 'blob'
        }

        { Get-Artifact -ResourceType Microsoft.Windows/Registry } | Should -Throw '*transfer exceeds the size limit*'

        (Get-FileHash -LiteralPath $metadataPath).Hash | Should -Be $originalHash
        $original.ManifestPath | Should -Exist
        @(Get-ChildItem -LiteralPath $cacheRoot -Force) | Should -HaveCount 1
    }

    It 'Rejects corrupted downloads before creating a package directory' {
        Mock Invoke-OrasCommand -ModuleName DSCOras {
            Set-Content -LiteralPath $Arguments[4] -Value 'corrupt'
        } -ParameterFilter { $Arguments[0] -eq 'blob' }

        { Get-Artifact -ResourceType Microsoft.Windows/RegistryList } | Should -Throw '*verification*'
        @(Get-ChildItem -LiteralPath $cacheRoot -Force) | Should -HaveCount 0
    }

    It 'Rejects ZIP entries that would escape the extraction directory' {
        $archive = [System.IO.Compression.ZipFile]::Open($zipPath, [System.IO.Compression.ZipArchiveMode]::Update)
        try {
            $null = $archive.CreateEntry('../escaped.exe')
        } finally {
            $archive.Dispose()
        }
        $newDigest = 'sha256:' + (Get-FileHash -LiteralPath $zipPath).Hash.ToLowerInvariant()
        $blobs[$newDigest] = $zipPath
        $layer = $documents["$repository@sha256:registrylist-2.10.0-windows-amd64"].layers[0]
        $layer.digest = $newDigest
        $layer.size = (Get-Item -LiteralPath $zipPath).Length

        { Get-Artifact -ResourceType Microsoft.Windows/RegistryList } | Should -Throw '*outside*'
        @(Get-ChildItem -LiteralPath $cacheRoot -Force) | Should -HaveCount 0
    }

    It 'Does not create or download cache files with WhatIf' {
        Get-Artifact -ResourceType Microsoft.Windows/RegistryList -WhatIf

        $cacheRoot | Should -Not -Exist
        Should -Invoke Invoke-OrasCommand -ModuleName DSCOras -Exactly 0 -ParameterFilter {
            $Arguments[0] -eq 'blob'
        }
    }

    It 'Rejects an implementation ZIP containing <UnexpectedManifest> without replacing the cache' -ForEach @(
        @{ UnexpectedManifest = 'extra.dsc.resource.json' }
        @{ UnexpectedManifest = 'nested/extra.dsc.adaptedResource.yaml' }
        @{ UnexpectedManifest = 'nested/extra.dsc.manifests.json' }
        @{ UnexpectedManifest = 'extra.dsc.manifests.yml' }
        @{ UnexpectedManifest = 'nested/extra.dsc.configResource.yaml' }
        @{ UnexpectedManifest = 'nested/EXTRA.DSC.RESOURCE.YML' }
        @{ UnexpectedManifest = 'nested/EXTRA.DSC.EXTENSION.JSON' }
        @{ UnexpectedManifest = 'extra.dsc.action.yaml' }
    ) {
        $original = Get-Artifact -ResourceType Microsoft.Windows/RegistryList
        $metadataPath = Join-Path $original.Path '.dsc-cache.json'
        $originalHash = (Get-FileHash -LiteralPath $metadataPath).Hash
        $archive = [System.IO.Compression.ZipFile]::Open($zipPath, [System.IO.Compression.ZipArchiveMode]::Update)
        try {
            $null = $archive.CreateEntry($UnexpectedManifest)
        } finally {
            $archive.Dispose()
        }
        $newDigest = 'sha256:' + (Get-FileHash -LiteralPath $zipPath).Hash.ToLowerInvariant()
        $blobs[$newDigest] = $zipPath
        $layer = $documents["$repository@sha256:registrylist-2.10.0-windows-amd64"].layers[0]
        $layer.digest = $newDigest
        $layer.size = (Get-Item -LiteralPath $zipPath).Length

        { Get-Artifact -ResourceType Microsoft.Windows/RegistryList } |
            Should -Throw '*Implementation ZIP contains a DSC manifest*'

        (Get-FileHash -LiteralPath $metadataPath).Hash | Should -Be $originalHash
        $original.ManifestPath | Should -Exist
        Join-Path $original.Path $UnexpectedManifest | Should -Not -Exist
        @(Get-ChildItem -LiteralPath $cacheRoot -Force) | Should -HaveCount 1
    }

    It 'Rejects archives exceeding <ArchiveLimit> without replacing the cache' -ForEach @(
        @{ ArchiveLimit = 'MaximumArchiveEntryCount' }
        @{ ArchiveLimit = 'MaximumArchiveEntryExpandedSize' }
        @{ ArchiveLimit = 'MaximumArchiveExpandedSize' }
    ) {
        $original = Get-Artifact -ResourceType Microsoft.Windows/RegistryList
        $metadataPath = Join-Path $original.Path '.dsc-cache.json'
        $originalHash = (Get-FileHash -LiteralPath $metadataPath).Hash
        $archive = [System.IO.Compression.ZipFile]::Open($zipPath, [System.IO.Compression.ZipArchiveMode]::Update)
        try {
            $null = $archive.CreateEntry('extra.txt')
        } finally {
            $archive.Dispose()
        }
        $newDigest = 'sha256:' + (Get-FileHash -LiteralPath $zipPath).Hash.ToLowerInvariant()
        $blobs[$newDigest] = $zipPath
        $layer = $documents["$repository@sha256:registrylist-2.10.0-windows-amd64"].layers[0]
        $layer.digest = $newDigest
        $layer.size = (Get-Item -LiteralPath $zipPath).Length
        & (Get-Module DSCOras) {
            param($limit)
            Set-Variable -Scope Script -Name $limit -Value 1
        } $ArchiveLimit

        { Get-Artifact -ResourceType Microsoft.Windows/RegistryList } |
            Should -Throw '*Implementation ZIP*limit*'

        (Get-FileHash -LiteralPath $metadataPath).Hash | Should -Be $originalHash
        $original.ManifestPath | Should -Exist
        Join-Path $original.Path 'extra.txt' | Should -Not -Exist
        @(Get-ChildItem -LiteralPath $cacheRoot -Force) | Should -HaveCount 1
    }

    It 'Rejects cached implementation metadata that includes <CachedManifest>' -ForEach @(
        @{ CachedManifest = 'extra.dsc.resource.json' }
        @{ CachedManifest = 'extra.dsc.extension.yaml' }
        @{ CachedManifest = 'extra.dsc.action.json' }
    ) {
        $original = Get-Artifact -ResourceType Microsoft.Windows/RegistryList
        $metadataPath = Join-Path $original.Path '.dsc-cache.json'
        $metadata = Get-Content -LiteralPath $metadataPath -Raw | ConvertFrom-Json -AsHashtable
        $metadata.Files += $CachedManifest
        $metadata | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $metadataPath
        Set-Content -LiteralPath (Join-Path $original.Path $CachedManifest) -Value '{}'

        { Get-Artifact -ResourceType Microsoft.Windows/RegistryList } |
            Should -Throw '*Implementation ZIP contains a DSC manifest*'
    }

    It 'Rejects case-colliding exact cache versions with <CacheIdentity> without replacing the installation' -ForEach @(
        @{ CacheIdentity = 'recorded metadata'; RemoveMetadata = $false }
        @{ CacheIdentity = 'missing metadata'; RemoveMetadata = $true }
    ) {
        $artifact = $artifacts | Where-Object {
            $_.ResourceType -eq 'Microsoft.Windows/RegistryList' -and
            $_.Version -eq '2.10.0' -and $_.Platform -eq 'windows-amd64'
        } | Select-Object -First 1
        $document = $documents[$artifact.Reference]
        $resourceLayer = $document.layers[1]
        $blobPath = $blobs[$resourceLayer.digest]
        foreach ($caseVersion in @('1.0.0-RC', '1.0.0-rc')) {
            $artifact.Version = $caseVersion
            $document.annotations.'com.microsoft.dsc.version' = $caseVersion
            @{ type = $artifact.ResourceType; version = $caseVersion } | ConvertTo-Json |
                Set-Content -LiteralPath $blobPath
            $resourceLayer.digest = 'sha256:' + (Get-FileHash -LiteralPath $blobPath).Hash.ToLowerInvariant()
            $resourceLayer.size = (Get-Item -LiteralPath $blobPath).Length
            $blobs[$resourceLayer.digest] = $blobPath
            if ($caseVersion -ceq '1.0.0-RC') {
                $original = Get-Artifact -ResourceType Microsoft.Windows/RegistryList -Version $caseVersion
                $metadataPath = Join-Path $original.Path '.dsc-cache.json'
                $originalHash = (Get-FileHash -LiteralPath $metadataPath).Hash
            }
        }
        Mock Join-Path -ModuleName DSCOras {
            Microsoft.PowerShell.Management\Join-Path -Path $Path -ChildPath $ChildPath
        }
        Mock Join-Path -ModuleName DSCOras { $original.Path } -ParameterFilter {
            $ChildPath -ceq '1.0.0-rc'
        }
        if ($RemoveMetadata) {
            if ($IsWindows) {
                [System.IO.File]::SetAttributes($metadataPath, [System.IO.FileAttributes]::Hidden)
            }
            Remove-Item -LiteralPath $metadataPath -Force -ErrorAction Stop
            $metadataPath | Should -Not -Exist
        }

        { Get-Artifact -ResourceType Microsoft.Windows/RegistryList -Version '1.0.0-rc' } |
            Should -Throw '*Cached version*conflicts with requested exact version*'

        if ($RemoveMetadata) {
            $metadataPath | Should -Not -Exist
        } else {
            (Get-FileHash -LiteralPath $metadataPath).Hash | Should -Be $originalHash
        }
        $original.ManifestPath | Should -Exist
        (Get-Content -LiteralPath $original.ManifestPath -Raw | ConvertFrom-Json).version | Should -BeExactly '1.0.0-RC'
        Should -Invoke Invoke-OrasCommand -ModuleName DSCOras -Exactly 2 -ParameterFilter { $Arguments[0] -eq 'blob' }
    }
}

Describe 'DSC resource cache locking' {
    BeforeEach {
        Import-Module (Join-Path $PSScriptRoot '..' 'packaging' 'oci' 'DSCOras.psm1') -Force
    }

    AfterEach {
        Remove-Module DSCOras -Force
    }

    It 'Uses a global lock and correct case folding on <LockHost>' -ForEach @(
        @{ LockHost = 'Windows'; HostWindows = $true; HostMacOS = $false }
        @{ LockHost = 'macOS'; HostWindows = $false; HostMacOS = $true }
        @{ LockHost = 'Linux'; HostWindows = $false; HostMacOS = $false }
    ) {
        $path = Join-Path $TestDrive 'mixedCasePackage' '1.0.0'
        $identity = [System.IO.Path]::GetFullPath($path).ToUpperInvariant()
        $name = 'Global\dsc-resource-cache-' + [Convert]::ToHexString(
            [System.Security.Cryptography.SHA256]::HashData([System.Text.Encoding]::UTF8.GetBytes($identity))
        )
        $lock = & (Get-Module DSCOras) {
            param($CachePath, $WindowsHost, $MacOSHost)
            Set-Variable -Name IsWindows -Value $WindowsHost -Scope Script
            Set-Variable -Name IsMacOS -Value $MacOSHost -Scope Script
            Enter-DscResourceCacheLock -Path $CachePath
        } $path $HostWindows $HostMacOS
        $opened = $null
        try {
            [System.Threading.Mutex]::TryOpenExisting($name, [ref]$opened) | Should -BeTrue
        } finally {
            if ($opened) { $opened.Dispose() }
            $lock.ReleaseMutex()
            $lock.Dispose()
        }
    }

    It 'Shares the cache lock with a process in a separate Unix shell session' -Skip:($IsWindows -or $IsMacOS) {
        $path = Join-Path $TestDrive 'cross-session' '1.0.0'
        $name = 'Global\dsc-resource-cache-' + [Convert]::ToHexString(
            [System.Security.Cryptography.SHA256]::HashData(
                [System.Text.Encoding]::UTF8.GetBytes([System.IO.Path]::GetFullPath($path).ToUpperInvariant())
            )
        )
        $lock = & (Get-Module DSCOras) { param($CachePath) Enter-DscResourceCacheLock -Path $CachePath } $path
        $command = @"
`$mutex = [System.Threading.Mutex]::OpenExisting('$name')
try {
    if (`$mutex.WaitOne(0)) { `$mutex.ReleaseMutex(); exit 42 }
    exit 0
} finally { `$mutex.Dispose() }
"@
        $start = [System.Diagnostics.ProcessStartInfo]::new()
        $start.FileName = (Get-Command setsid -CommandType Application -ErrorAction Stop | Select-Object -First 1).Source
        $start.UseShellExecute = $false
        $start.RedirectStandardError = $true
        $start.ArgumentList.Add((Get-Process -Id $PID).Path)
        foreach ($argument in @('-NoProfile', '-NonInteractive', '-EncodedCommand',
            [Convert]::ToBase64String([System.Text.Encoding]::Unicode.GetBytes($command)))) {
            $start.ArgumentList.Add($argument)
        }
        $process = $null
        try {
            $process = [System.Diagnostics.Process]::Start($start)
            $process.WaitForExit(15000) | Should -BeTrue
            $process.ExitCode | Should -Be 0 -Because $process.StandardError.ReadToEnd()
        } finally {
            if ($process) {
                if (-not $process.HasExited) { Stop-Process -Id $process.Id -Force }
                $process.Dispose()
            }
            $lock.ReleaseMutex()
            $lock.Dispose()
        }
    }
}

Describe 'DSC resource cache location' {
    BeforeEach {
        Import-Module (Join-Path $PSScriptRoot '..' 'packaging' 'oci' 'DSCOras.psm1') -Force
        $savedLocalAppData = $env:LOCALAPPDATA
        $env:LOCALAPPDATA = Join-Path $TestDrive 'AppData' 'Local'
    }

    AfterEach {
        $env:LOCALAPPDATA = $savedLocalAppData
        Remove-Module DSCOras -Force
    }

    It 'Uses AppData Local dsc resourceCache on Windows' {
        $actual = & (Get-Module DSCOras) {
            Set-Variable -Name IsWindows -Value $true -Scope Script
            Get-DscResourceCachePath
        }

        $actual | Should -Be (Join-Path $env:LOCALAPPDATA 'dsc' 'resourceCache')
    }

    It 'Uses the home dot-dsc resourceCache folder on non-Windows systems' {
        $actual = & (Get-Module DSCOras) {
            param($HomeDirectory)
            Set-Variable -Name IsWindows -Value $false -Scope Script
            Set-Variable -Name HOME -Value $HomeDirectory -Scope Script
            Get-DscResourceCachePath
        } $TestDrive

        $actual | Should -Be (Join-Path $TestDrive '.dsc' 'resourceCache')
    }
}

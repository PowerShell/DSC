# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

Describe 'Tests for PS adapted manifests' {
    It 'Adapted resource is found' {
        $out = dsc resource list 'PSAdapted*' | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $out.count | Should -Be 1
        $out.type | Should -BeExactly 'PSAdaptedTestClassResource/PSAdaptedTestClass'
        $out.kind | Should -BeExactly 'resource'
        $out.path | Should -Match 'PSAdaptedTestClassResource\.psd1$'
        $out.requireAdapter | Should -BeExactly 'Microsoft.Adapter/PowerShell'
        $out.schema | Should -Not -BeNullOrEmpty
    }

    It 'Get operation works for adapted resource' {
        $out = dsc resource get -r 'PSAdaptedTestClassResource/PSAdaptedTestClass' -i '{"name":"hello"}' | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $out.actualState.Name | Should -BeExactly 'hello' -Because ($out | ConvertTo-Json)
        $out.actualState.Value | Should -Be 42
    }

    It 'Test output fits the authored adapted schema including the compliance flag' {
        $out = dsc resource test -r 'PSAdaptedTestClassResource/PSAdaptedTestClass' -i '{"name":"hello","value":42}' 2> (Join-Path $TestDrive 'test-error.log')
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw (Join-Path $TestDrive 'test-error.log'))
        ($out | ConvertFrom-Json).actualState._inDesiredState | Should -BeOfType ([bool])
    }

    It 'Rejects input that does not match the adapted resource embedded schema' -ForEach @(
        @{ Json = '{"name":42}' }
        @{ Json = '{"name":"hello","value":"invalid"}' }
        @{ Json = '{"name":"hello","unknown":true}' }
    ) {
        $null = dsc resource get -r 'PSAdaptedTestClassResource/PSAdaptedTestClass' -i $Json 2> (Join-Path $TestDrive 'schema-error.log')
        $LASTEXITCODE | Should -Not -Be 0
        Get-Content -Raw (Join-Path $TestDrive 'schema-error.log') | Should -Match 'schema|properties'
    }

    It 'Get operation works if adapted resource is in a path with spaces' {
        $resourcePath = Join-Path -Path $TestDrive -ChildPath 'Path with spaces'
        New-Item -Path $resourcePath -ItemType Directory | Out-Null
        Copy-Item -Path (Join-Path -Path $PSScriptRoot -ChildPath 'PSAdaptedTestClassResource*') -Destination $resourcePath
        $oldPath = $env:PATH
        try {
            $env:PATH = $resourcePath + [System.IO.Path]::PathSeparator + $env:PATH
            $out = dsc resource get -r 'PSAdaptedTestClassResource/PSAdaptedTestClass' -i '{"name":"hello"}' | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0
            $out.actualState.Name | Should -BeExactly 'hello'
        } finally {
            $env:PATH = $oldPath
        }
    }

    Context 'Module file names that differ from the module name' {
        BeforeAll {
            function New-ClassResourceText {
                param([string]$Name)

                @"
[DscResource()]
class $Name {
    [DscProperty(Key)]
    [string] `$Name

    [DscProperty()]
    [string] `$Value

    [$Name] Get() {
        return [$Name]@{ Name = `$this.Name; Value = 'Current' }
    }

    [bool] Test() {
        return `$this.Value -eq 'Current'
    }

    [void] Set() {
    }
}
"@
            }
        }

        It 'Get and test work with <Layout>' -ForEach @(
            @{
                Layout = 'a root module file'
                ModuleName = 'RenamedRoot'
                Load = "RootModule = 'Classes.psm1'"
                Files = [ordered]@{ 'Classes.psm1' = 'RootResource' }
            }
            @{
                Layout = 'a nested module file'
                ModuleName = 'RenamedNested'
                Load = "NestedModules = @('Classes.psm1')"
                Files = [ordered]@{ 'Classes.psm1' = 'NestedResource' }
            }
            @{
                Layout = 'a root module and several nested module files'
                ModuleName = 'RenamedMixed'
                Load = "RootModule = 'RenamedMixed.psm1'; NestedModules = @('Part00.psm1', 'parts/Part01.psm1')"
                Files = [ordered]@{
                    'RenamedMixed.psm1' = 'MainResource'
                    'Part00.psm1' = 'PartResource'
                    'parts/Part01.psm1' = 'SubfolderResource'
                }
            }
        ) {
            $modulePath = Join-Path $TestDrive $ModuleName
            New-Item -Path (Join-Path $modulePath 'parts') -ItemType Directory -Force | Out-Null
            foreach ($file in $Files.GetEnumerator()) {
                New-ClassResourceText -Name $file.Value | Set-Content -Path (Join-Path $modulePath $file.Key)
                @{
                    '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/resource/adapted/manifest.json'
                    type = "$ModuleName/$($file.Value)"
                    kind = 'resource'
                    version = '1.2.3'
                    capabilities = @('get', 'set', 'test')
                    requireAdapter = 'Microsoft.Adapter/PowerShell'
                    path = "$ModuleName.psd1"
                    schema = @{
                        '$schema' = 'https://json-schema.org/draft/2020-12/schema'
                        type = 'object'
                        required = @('name')
                        properties = @{ name = @{ type = 'string' }; value = @{ type = 'string' } }
                    }
                } | ConvertTo-Json -Depth 10 | Set-Content -Path (Join-Path $modulePath "$($file.Value).dsc.adaptedResource.json")
            }
            @"
@{
    $Load
    ModuleVersion = '1.2.3'
    GUID = '$((New-Guid).Guid)'
    DscResourcesToExport = @('$($Files.Values -join "', '")')
    FunctionsToExport = @()
    CmdletsToExport = @()
    AliasesToExport = @()
}
"@ | Set-Content -Path (Join-Path $modulePath "$ModuleName.psd1")

            $errorLog = Join-Path $TestDrive 'module-name-error.log'
            $oldPath = $env:PATH
            $oldRestrictedPath = $env:DSC_RESTRICTED_PATH
            try {
                # a restricted path replaces PATH during discovery and would hide the generated manifests
                $env:DSC_RESTRICTED_PATH = $null
                $env:PATH = $modulePath + [System.IO.Path]::PathSeparator + $env:PATH
                foreach ($resource in $Files.Values) {
                    $out = dsc resource get -r "$ModuleName/$resource" -i '{"name":"a"}' 2> $errorLog | ConvertFrom-Json
                    $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $errorLog)
                    $out.actualState.name | Should -BeExactly 'a'
                    $out.actualState.value | Should -BeExactly 'Current'

                    $out = dsc resource test -r "$ModuleName/$resource" -i '{"name":"a","value":"Current"}' 2> $errorLog | ConvertFrom-Json
                    $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $errorLog)
                    $out.inDesiredState | Should -BeTrue
                }
            } finally {
                $env:PATH = $oldPath
                $env:DSC_RESTRICTED_PATH = $oldRestrictedPath
            }
        }
    }
}

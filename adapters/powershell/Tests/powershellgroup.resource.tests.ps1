# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

Describe 'PowerShell adapter resource tests' {

    BeforeAll {
        $OldPSModulePath = $env:PSModulePath
        $env:PSModulePath += [System.IO.Path]::PathSeparator + $PSScriptRoot

        if ($IsLinux -or $IsMacOS) {
            $cacheFilePath = Join-Path $env:HOME ".dsc" "PSAdapterCache.json"
        }
        else {
            $cacheFilePath = Join-Path $env:LocalAppData "dsc" "PSAdapterCache.json"
        }
    }

    AfterAll {
        $env:PSModulePath = $OldPSModulePath
    }

    BeforeEach {
        Remove-Item -Force -ErrorAction Ignore -Path $cacheFilePath
    }

    It 'Discovery includes class-based resources' {

        $r = dsc resource list '*' -a Microsoft.DSC/PowerShell
        $LASTEXITCODE | Should -Be 0
        $resources = $r | ConvertFrom-Json
        ($resources | Where-Object { $_.Type -eq 'TestClassResource/TestClassResource' }).Count | Should -Be 1
        $capabilities = ($resources | Where-Object -Property type -EQ 'TestClassResource/TestClassResource').capabilities
        $capabilities | Should -Contain 'setWhatIf'
        $capabilities | Should -Not -Contain 'whatIf'
        $capabilities | Should -BeIn @('get', 'set', 'test', 'export', 'setWhatIf')
        ($resources | Where-Object -Property type -EQ 'TestClassResource/NoExport').capabilities | Should -BeIn @('get', 'set', 'test')
        ($resources | Where-Object -Property type -EQ 'TestClassResource/NoExport').capabilities | Should -Not -Contain 'setWhatIf'
        $resourceSchema = ($resources | Where-Object -Property type -EQ 'TestClassResource/TestClassResource').schema
        $resourceSchema.type | Should -BeExactly 'object'
        $resourceSchema.properties.baseProperty.type | Should -BeExactly 'string'
        $resourceSchema.properties.PSObject.Properties.Name | Should -Not -Contain 'NonDscProperty'
    }

    It 'Get works on class-based resource' {

        $r = "{'name':'TestClassResource1'}" | dsc resource get -r 'TestClassResource/TestClassResource' -f -
        $LASTEXITCODE | Should -Be 0
        $res = $r | ConvertFrom-Json
        $res.actualState.Prop1 | Should -BeExactly 'ValueForProp1'

        # verify that only properties with DscProperty attribute are returned
        $propertiesNames = $res.actualState | Get-Member -MemberType NoteProperty | % Name
        $propertiesNames | Should -Not -Contain 'NonDscProperty'
        $propertiesNames | Should -Not -Contain 'HiddenNonDscProperty'
    }

    It 'Get uses enum names on class-based resource' {

        $r = "{'name':'TestClassResource1'}" | dsc resource get -r 'TestClassResource/TestClassResource' -f -
        $LASTEXITCODE | Should -Be 0
        $res = $r | ConvertFrom-Json
        $res.actualState.EnumProp | Should -BeExactly 'Expected'
    }

    It 'Get should return the correct properties on class-based resource' {
        $r = "{'name':'TestClassResource1'}" | dsc resource get -r 'TestClassResource/TestClassResource' -f -
        $LASTEXITCODE | Should -Be 0
        $res = $r | ConvertFrom-Json -AsHashtable
        $res.actualState.Keys -ccontains 'name' | Should -BeTrue
        $res.actualState.Keys -ccontains 'prop1' | Should -BeTrue
        $res.actualState.Keys -ccontains 'enumProp' | Should -BeTrue
        $res.actualState.Keys -ccontains 'ensure' | Should -BeTrue
        $res.actualState.ContainsKey('hashTableProp') | Should -BeFalse
        $res.actualState.ContainsKey('credential') | Should -BeFalse
        $res.actualState.ContainsKey('baseProperty') | Should -BeFalse
        $res.actualState.ContainsKey('hiddenDscProperty') | Should -BeFalse
        $res.actualState.ContainsKey('NonDscProperty') | Should -Be $False
        $res.actualState.ContainsKey('HiddenNonDscProperty') | Should -Be $False
    }

    It 'Test works on class-based resource' {

        $r = "{'name':'TestClassResource1','prop1':'ValueForProp1'}" | dsc resource test -r 'TestClassResource/TestClassResource' -f -
        $LASTEXITCODE | Should -Be 0
        $res = $r | ConvertFrom-Json
        $res.InDesiredState | Should -Be $True -Because $r
    }

    It 'Set works on class-based resource' {

        $r = "{'name':'TestClassResource1','prop1':'ValueForProp1'}" | dsc resource set -r 'TestClassResource/TestClassResource' -f -
        $LASTEXITCODE | Should -Be 0
        $res = $r | ConvertFrom-Json
        $res.afterState.Prop1 | Should -BeExactly 'ValueForProp1'
        $res.changedProperties | Should -BeNullOrEmpty
    }

    # pending test
    It 'Export works on PS class-based resource' -Skip {

        $r = dsc resource export -r TestClassResource/TestClassResource
        $LASTEXITCODE | Should -Be 0
        $res = $r | ConvertFrom-Json
        $res.resources[0].properties.result.count | Should -Be 5
        $res.resources[0].properties.result[0].Name | Should -Be "Object1"
        $res.resources[0].properties.result[0].Prop1 | Should -Be "Property of object1"

        # verify that only properties with DscProperty attribute are returned
        $res.resources[0].properties.result | % {
            $propertiesNames = $_ | Get-Member -MemberType NoteProperty | % Name
            $propertiesNames | Should -Not -Contain 'NonDscProperty'
            $propertiesNames | Should -Not -Contain 'HiddenNonDscProperty'
        }
    }

    # pending test
    It 'Get --all works on PS class-based resource' -Skip {

        $r = dsc resource get --all -r TestClassResource/TestClassResource 2>$null
        $LASTEXITCODE | Should -Be 0
        $res = $r | ConvertFrom-Json
        $res.actualState.result.count | Should -Be 5
        $res.actualState.result | % { $_.Name | Should -Not -BeNullOrEmpty }
    }

    It 'Verify that ClearCache works in PSAdapter' {
        # generate the cache
        $null = dsc resource list '*' -a Microsoft.DSC/PowerShell
        # call the ClearCache operation
        $scriptPath = Join-Path $PSScriptRoot '..' 'psDscAdapter' 'powershell.resource.ps1'
        $null = & $scriptPath -Operation ClearCache 2>$null
        # verify that PSAdapter does not find the cache
        dsc -l debug resource list '*' -a Microsoft.DSC/PowerShell 2> $TestDrive/tracing.txt
        $LASTEXITCODE | Should -Be 0
        "$TestDrive/tracing.txt" | Should -FileContentMatchExactly 'Cache file not found'
    }

    It 'Verify that a new PS Cache version results in cache rebuid' {
        # generate the cache
        $null = dsc resource list '*' -a Microsoft.DSC/PowerShell
        # update the version in the cache file
        $cacheFilePath = if ($IsWindows) {
            # PS 6+ on Windows
            Join-Path $env:LocalAppData "dsc\PSAdapterCache.json"
        }
        else {
            # either WinPS or PS 6+ on Linux/Mac
            if ($PSVersionTable.PSVersion.Major -le 5) {
                Join-Path $env:LocalAppData "dsc\WindowsPSAdapterCache.json"
            }
            else {
                Join-Path $env:HOME ".dsc" "PSAdapterCache.json"
            }
        }
        $cache = Get-Content -Raw $cacheFilePath | ConvertFrom-Json
        $cache.CacheSchemaVersion = 6
        $entry = $cache.ResourceCache | Where-Object { $_.DscResourceInfo.ResourceType -eq 'TestClassResource' }
        $entry.DscResourceInfo.Capabilities = @('get', 'set', 'test', 'export', 'whatIf')
        $jsonCache = $cache | ConvertTo-Json -Depth 90
        New-Item -Force -Path $cacheFilePath -Value $jsonCache -Type File | Out-Null

        # verify that a new PS Cache version results in cache rebuid
        $resources = dsc -l debug resource list '*' -a Microsoft.DSC/PowerShell 2> $TestDrive/tracing.txt | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        "$TestDrive/tracing.txt" | Should -FileContentMatchExactly 'Incompatible version of cache in file'
        ($resources | Where-Object -Property type -EQ 'TestClassResource/TestClassResource').capabilities | Should -Contain 'setWhatIf'
    }

    It 'Verify that removing a module results in cache rebuid' {

        Copy-Item -Recurse -Force -Path "$PSScriptRoot/TestClassResource" -Destination $TestDrive
        Copy-Item -Recurse -Force -Path "$PSScriptRoot/TestClassResource" -Destination "$PSScriptRoot/Backup/TestClassResource"
        Remove-Item -Recurse -Force -Path "$PSScriptRoot/TestClassResource"

        $oldPath = $env:PSModulePath
        try {
            $env:PSModulePath += [System.IO.Path]::PathSeparator + $TestDrive

            # generate the cache
            $null = dsc resource list '*' -a Microsoft.DSC/PowerShell
            # remove the module files
            Remove-Item -Recurse -Force -Path "$TestDrive/TestClassResource"
            # verify that cache rebuid happened
            $null = dsc -l trace resource list '*' -a Microsoft.DSC/PowerShell 2> $TestDrive/tracing.txt

            $LASTEXITCODE | Should -Be 0
            "$TestDrive/tracing.txt" | Should -FileContentMatchExactly 'Detected non-existent cache entry'
            "$TestDrive/tracing.txt" | Should -FileContentMatchExactly 'Constructing Get-DscResource cache'
        }
        finally {
            $env:PSModulePath = $oldPath
            Copy-Item -Recurse -Force -Path "$PSScriptRoot/Backup/TestClassResource" -Destination "$PSScriptRoot"
            Remove-Item -Recurse -Force -Path "$PSScriptRoot/Backup"
        }
    }

    It 'Verify inheritance works in class-based resources' {

        $r = dsc resource list '*' -a Microsoft.DSC/PowerShell
        $LASTEXITCODE | Should -Be 0
        $resources = $r | ConvertFrom-Json
        $t = $resources | ? { $_.Type -eq 'TestClassResource/TestClassResource' }
        $t.properties | Should -Contain "BaseProperty"
    }

    It 'Verify highest module version is loaded' {

        $srcPath = Join-Path $PSScriptRoot 'TestClassResource'
        $pathRoot1 = Join-Path $TestDrive 'A'
        $pathRoot2 = Join-Path $TestDrive 'B'
        $path1 = Join-Path $pathRoot1 'TestClassResource' '1.0.0'
        $path2 = Join-Path $pathRoot1 'TestClassResource' '1.1.0'
        $path3 = Join-Path $pathRoot2 'TestClassResource' '2.0.0'
        $path4 = Join-Path $pathRoot2 'TestClassResource' '2.0.1'

        New-Item -ItemType Directory -Force -Path $path1 | Out-Null
        New-Item -ItemType Directory -Force -Path $path2 | Out-Null
        New-Item -ItemType Directory -Force -Path $path3 | Out-Null
        New-Item -ItemType Directory -Force -Path $path4 | Out-Null

        $files = Get-ChildItem -Recurse -File -Path $srcPath
        $files | Copy-Item -Destination $path1
        $files | Copy-Item -Destination $path2
        $files | Copy-Item -Destination $path3
        $files | Copy-Item -Destination $path4

        $filePath = Join-Path $path1 'TestClassResource.psd1'
        (Get-Content -Raw $filePath).Replace("ModuleVersion = `'0.0.1`'", "ModuleVersion = `'1.0.0`'") | Set-Content $filePath
        $filePath = Join-Path $path2 'TestClassResource.psd1'
        (Get-Content -Raw $filePath).Replace("ModuleVersion = `'0.0.1`'", "ModuleVersion = `'1.1.0`'") | Set-Content $filePath
        $filePath = Join-Path $path3 'TestClassResource.psd1'
        (Get-Content -Raw $filePath).Replace("ModuleVersion = `'0.0.1`'", "ModuleVersion = `'2.0.0`'") | Set-Content $filePath
        $filePath = Join-Path $path4 'TestClassResource.psd1'
        (Get-Content -Raw $filePath).Replace("ModuleVersion = `'0.0.1`'", "ModuleVersion = `'2.0.1`'") | Set-Content $filePath


        $oldPath = $env:PSModulePath
        try {
            $env:PSModulePath += [System.IO.Path]::PathSeparator + $pathRoot1
            $env:PSModulePath += [System.IO.Path]::PathSeparator + $pathRoot2

            $r = dsc resource list '*' -a Microsoft.DSC/PowerShell
            $LASTEXITCODE | Should -Be 0
            $resources = $r | ConvertFrom-Json
            $r = @($resources | ? { $_.Type -eq 'TestClassResource/TestClassResource' })
            $r.Count | Should -Be 1
            $r[0].Version | Should -Be '2.0.1'
        }
        finally {
            $env:PSModulePath = $oldPath
        }
    }

    It 'Verify invoke Get on adapted resource' {
        $oldPath = $env:PATH
        try {
            $adapterPath = Join-Path $PSScriptRoot 'TestAdapter'
            $env:PATH += [System.IO.Path]::PathSeparator + $adapterPath

            $r = '{"TestCaseId": 1}' | dsc -l trace resource get -r 'Test/TestCase' -f - 2> $TestDrive/tracing.txt
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Path $TestDrive/tracing.txt | Out-String)
            $resources = $r | ConvertFrom-Json
            $resources.actualState.TestCaseid | Should -Be 1
        }
        finally {
            $env:PATH = $oldPath
        }
    }

    It 'Verify invoke Set on adapted resource' {
        $oldPath = $env:PATH
        try {
            $adapterPath = Join-Path $PSScriptRoot 'TestAdapter'
            $env:PATH += [System.IO.Path]::PathSeparator + $adapterPath

            $r = '{"TestCaseId": 1}' | dsc resource set -r 'Test/TestCase' -f - 2> $TestDrive/tracing.txt
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Path $TestDrive/tracing.txt | Out-String)
            $resources = $r | ConvertFrom-Json
            $resources.beforeState.TestCaseid | Should -Be 1
            $resources.afterState.TestCaseId | Should -Be 1
        }
        finally {
            $env:PATH = $oldPath
        }
    }

    It 'Verify invoke Test on adapted resource' {
        $oldPath = $env:PATH
        try {
            $adapterPath = Join-Path $PSScriptRoot 'TestAdapter'
            $env:PATH += [System.IO.Path]::PathSeparator + $adapterPath

            $r = '{"TestCaseId": 1}' | dsc resource test -r 'Test/TestCase' -f -
            $LASTEXITCODE | Should -Be 0
            $resources = $r | ConvertFrom-Json
            $resources.actualState.TestCaseId | Should -Be 1
        }
        finally {
            $env:PATH = $oldPath
        }
    }

    It 'Verify invoke Export on adapted resource' {
        $oldPath = $env:PATH
        try {
            $adapterPath = Join-Path $PSScriptRoot 'TestAdapter'
            $env:PATH += [System.IO.Path]::PathSeparator + $adapterPath

            $r = dsc -l trace resource export -r 'Test/TestCase' 2> $TestDrive/tracing.txt
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Path $TestDrive/tracing.txt | Out-String)
            $resources = $r | ConvertFrom-Json
            $resources.resources.count | Should -Be 2
            $resources.resources[0].type | Should -BeExactly 'Test/TestCase'
            $resources.resources[0].name | Should -BeExactly 'TestCase-0'
            $resources.resources[0].properties.TestCaseId | Should -Be 1
            $resources.resources[1].type | Should -BeExactly 'Test/TestCase'
            $resources.resources[1].name | Should -BeExactly 'TestCase-1'
            $resources.resources[1].properties.TestCaseId | Should -Be 2
        }
        finally {
            $env:PATH = $oldPath
        }
    }

    It 'Rejects invalid input without exposing the full adapter validator diagnostics' {
        $oldPath = $env:PATH
        try {
            $adapterPath = Join-Path $PSScriptRoot 'TestAdapter'
            $env:PATH += [System.IO.Path]::PathSeparator + $adapterPath

            $r = '{"TestCaseId": 99, "Input": "private-full-adapter-canary"}' |
                dsc --trace-level trace resource get -r 'Test/TestCase' -f - 2>&1
            $LASTEXITCODE | Should -Not -Be 0
            $errorOutput = $r | Out-String
            $errorOutput | Should -Match 'Resource data does not match the schema; sensitive values have been redacted'
            $errorOutput | Should -Not -Match 'TestCaseId 99 is not allowed for testing purposes|private-full-adapter-canary'
        }
        finally {
            $env:PATH = $oldPath
        }
    }

    # pending test
    It 'Dsc can process large resource output' -Skip {
        try {
            $env:TestClassResourceResultCount = 5000 # with sync resource invocations this was not possible

            $r = dsc -l trace resource export -r TestClassResource/TestClassResource 2> $TestDrive/tracing.txt
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Path $TestDrive/tracing.txt | Out-String)
            $res = $r | ConvertFrom-Json
            $res.resources[0].properties.result.count | Should -Be 5000
        }
        finally {
            $env:TestClassResourceResultCount = $null
        }
    }

    It 'Verify that there are no cache rebuilds for several sequential executions' {

        # remove cache file
        $cacheFilePath = if ($IsWindows) {
            # PS 6+ on Windows
            Join-Path $env:LocalAppData "dsc\PSAdapterCache.json"
        }
        else {
            # either WinPS or PS 6+ on Linux/Mac
            if ($PSVersionTable.PSVersion.Major -le 5) {
                Join-Path $env:LocalAppData "dsc\WindowsPSAdapterCache.json"
            }
            else {
                Join-Path $env:HOME ".dsc" "PSAdapterCache.json"
            }
        }
        Remove-Item -Force -Path $cacheFilePath -ErrorAction Ignore

        # first execution should build the cache
        dsc -l trace resource list -a Microsoft.DSC/PowerShell 2> $TestDrive/tracing.txt
        "$TestDrive/tracing.txt" | Should -FileContentMatchExactly 'Constructing Get-DscResource cache'

        # next executions following shortly after should Not rebuild the cache
        1..3 | ForEach-Object {
            dsc -l trace resource list -a Microsoft.DSC/PowerShell 2> $TestDrive/tracing.txt
            "$TestDrive/tracing.txt" | Should -Not -FileContentMatchExactly 'Constructing Get-DscResource cache' -Because (Get-Content -Raw -Path "$TestDrive/tracing.txt")
        }
    }

    It 'Can process a key-value pair object' {
        $r = '{"hashTableProp":{"Name":"DSCv3"},"name":"TestClassResource1"}' | dsc resource get -r 'TestClassResource/TestClassResource' -f -
        $LASTEXITCODE | Should -Be 0
        $res = $r | ConvertFrom-Json
        $res.actualState.HashTableProp.Name | Should -Be 'DSCv3'
    }

    It 'Specifying version works' {
        $out = dsc resource get -r TestClassResource/TestClassResource --version '=0.0.1' -i '{"name":"test"}' | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $out.actualState.Ensure | Should -BeExactly 'Present'
    }

    It 'Specifying a non-existent version returns an error' {
        $null = dsc resource get -r TestClassResource/TestClassResource --version '=0.0.2' 2> $TestDrive/error.log
        $LASTEXITCODE | Should -Be 7
        (Get-Content -Raw -Path $TestDrive/error.log) | Should -BeLike '*Resource not found: TestClassResource/TestClassResource =0.0.2*' -Because (Get-Content -Raw -Path $TestDrive/error.log)
    }

    It 'Can process SecureString property' {
        $r = '{"name":"TestClassResource1","secureStringProp":"MySecretValue"}' | dsc resource get -r 'TestClassResource/TestClassResource' -f -
        $LASTEXITCODE | Should -Be 0
        $res = $r | ConvertFrom-Json
        $res.actualState.SecureStringProp | Should -Not -BeNullOrEmpty
    }

    Context 'Tracing works' {
        It 'Error messages come from Write-Error' {
            $null = dsc -l error resource set -r TestClassResource/StreamResource -i '{"name":"TestClassResource1"}' 2> $TestDrive/error.log
            $logContent = Get-Content -Path $TestDrive/error.log -Raw
            $LASTEXITCODE | Should -Be 0 -Because $logContent
            $logContent | Should -Match 'ERROR .*? This is an Error message' -Because $logContent
        }

        It 'Warning messages come from Write-Warning' {
            $null = "{'name':'TestClassResource1','prop1':'ValueForProp1'}" | dsc -l warn resource get -r 'TestClassResource/StreamResource' -f - 2> $TestDrive/warning.log
            $logContent = Get-Content -Path $TestDrive/warning.log -Raw
            $LASTEXITCODE | Should -Be 0 -Because $logContent
            $logContent | Should -Match 'WARN .*? This is a Warning message' -Because $logContent
        }

        It 'Info messages come from Write-Host' {
            $null = "{'name':'TestClassResource1'}" | dsc -l info resource test -r 'TestClassResource/StreamResource' -f - 2> $TestDrive/verbose.log
            $logContent = Get-Content -Path $TestDrive/verbose.log -Raw
            $LASTEXITCODE | Should -Be 0 -Because $logContent
            $logContent | Should -Match 'INFO .*? This is a Host message' -Because $logContent
        }

        It 'Debug messages come from Write-Verbose' {
            $null = "{'name':'TestClassResource1'}" | dsc -l debug resource set -r 'TestClassResource/StreamResource' -f - 2> $TestDrive/debug.log
            $logContent = Get-Content -Path $TestDrive/debug.log -Raw
            $LASTEXITCODE | Should -Be 0 -Because $logContent
            $logContent | Should -Match 'DEBUG .*? This is a Verbose message' -Because $logContent
        }

        It 'Trace messages come from Write-Debug' {
            $null = dsc -l trace resource set -r TestClassResource/StreamResource -i '{"name":"TestClassResource1"}' 2> $TestDrive/trace.log
            $logContent = Get-Content -Path $TestDrive/trace.log -Raw
            $LASTEXITCODE | Should -Be 0 -Because $logContent
            $logContent | Should -Match 'TRACE .*? This is a Debug message' -Because $logContent
        }

        It 'Trace messages come from Write-Information' {
            $null = dsc -l trace resource test -r TestClassResource/StreamResource -i '{"name":"TestClassResource1"}' 2> $TestDrive/trace_info.log
            $logContent = Get-Content -Path $TestDrive/trace_info.log -Raw
            $LASTEXITCODE | Should -Be 0 -Because $logContent
            $logContent | Should -Match 'INFO .*? This is an Information message' -Because $logContent
        }
    }

    It 'Class resource discovery works' {
        $moduleManifest = @'
@{
    ModuleVersion = '1.0.0'
    GUID = '796aed88-af35-4f32-92d6-80079ccc04bf'
    Author = 'Sample'
    NestedModules = @("SampleResource.psm1")
    FunctionsToExport = @()
    CmdletsToExport = @()
    VariablesToExport = '*'
    DscResourcesToExport = @("SampleResource")
}
'@
        $moduleScript = @'
[DscResource()]
class SampleResource {
    [DscProperty(Key)]
    [string]$Key

    [bool] Test() {
        return $false
    }

    [SampleResource] Get() {
        return $this
    }

    [void] Set() {

    }
}
'@

        New-Item -Path $TestDrive -Name 'SampleResource' -ItemType Directory -Force | Out-Null
        Set-Content -Path (Join-Path $TestDrive 'SampleResource\SampleResource.psm1') -Value $moduleScript -Force
        Set-Content -Path (Join-Path $TestDrive 'SampleResource\SampleResource.psd1') -Value $moduleManifest -Force

        $OldPSModulePath = $env:PSModulePath
        try {
            $env:PSModulePath = "$TestDrive" + [System.IO.Path]::PathSeparator + "$env:PSModulePath"
            $out = dsc resource list -a Microsoft.Adapter/PowerShell 'SampleResource/SampleResource' 2>$TestDrive/error.log | ConvertFrom-Json -Depth 10
            $errorlog = Get-Content -Path $TestDrive/error.log -Raw
            $LASTEXITCODE | Should -Be 0 -Because $errorlog
            $out.Count | Should -Be 1 -Because $errorlog
            $out.type | Should -BeExactly 'SampleResource/SampleResource'
            $out.requireAdapter | Should -BeExactly 'Microsoft.Adapter/PowerShell'
        }
        finally {
            $env:PSModulePath = $OldPSModulePath
        }
    }

    It 'Discovery and invocation use the module name and version when the class files have other names' {
        $modulePath = Join-Path $TestDrive 'RenamedDiscovery'
        New-Item -Path (Join-Path $modulePath 'parts') -ItemType Directory -Force | Out-Null
        $classFiles = [ordered]@{
            'Classes.psm1' = 'RootResource'
            'Part00.psm1' = 'SiblingResource'
            'Part01.psm1' = 'NoExtensionResource'
            'Inner.psm1' = 'InnerManifestResource'
            'parts/Part02.psm1' = 'SubfolderResource'
            'parts/SubInner.psm1' = 'SubfolderManifestResource'
        }
        foreach ($file in $classFiles.GetEnumerator()) {
            @"
[DscResource()]
class $($file.Value) {
    [DscProperty(Key)]
    [string] `$Name

    [$($file.Value)] Get() { return `$this }
    [bool] Test() { return `$true }
    [void] Set() { }
}
"@ | Set-Content -Path (Join-Path $modulePath $file.Key)
        }
        @'
@{
    RootModule = 'Classes.psm1'
    NestedModules = @('Part00.psm1', 'Part01', 'Inner.psd1', 'parts/Part02.psm1', 'parts/SubInner.psd1')
    ModuleVersion = '1.2.3'
    GUID = '0f0a1f0e-3f0c-4a53-9b0c-5f2f6a4d7c11'
    DscResourcesToExport = @('RootResource', 'SiblingResource', 'NoExtensionResource', 'InnerManifestResource', 'SubfolderResource', 'SubfolderManifestResource')
    FunctionsToExport = @()
    CmdletsToExport = @()
    AliasesToExport = @()
}
'@ | Set-Content -Path (Join-Path $modulePath 'RenamedDiscovery.psd1')
        "@{ RootModule = 'Inner.psm1'; ModuleVersion = '9.9.9'; DscResourcesToExport = @('InnerManifestResource') }" |
            Set-Content -Path (Join-Path $modulePath 'Inner.psd1')
        "@{ RootModule = 'SubInner.psm1'; ModuleVersion = '9.9.9'; DscResourcesToExport = @('SubfolderManifestResource') }" |
            Set-Content -Path (Join-Path $modulePath 'parts/SubInner.psd1')

        $oldModulePath = $env:PSModulePath
        try {
            $env:PSModulePath = "$TestDrive" + [System.IO.Path]::PathSeparator + $env:PSModulePath
            $out = dsc resource list -a Microsoft.Adapter/PowerShell 'RenamedDiscovery/*' 2> $TestDrive/error.log | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Path $TestDrive/error.log -Raw)
            $out.type | Sort-Object | Should -BeExactly ($classFiles.Values | ForEach-Object { "RenamedDiscovery/$_" } | Sort-Object)
            $out.version | Sort-Object -Unique | Should -BeExactly '1.2.3'
            $out.directory | Sort-Object -Unique | Should -BeExactly @($modulePath, (Join-Path $modulePath 'parts'))

            # resources in nested modules are imported through the manifest of the module
            $nested = $out | Where-Object type -NE 'RenamedDiscovery/RootResource'
            $nested.path | Sort-Object -Unique | Should -BeExactly (Join-Path $modulePath 'RenamedDiscovery.psd1')

            # no adapted manifests here, so these calls use the paths that discovery returned
            foreach ($type in $out.type) {
                $result = dsc resource get -r $type -i '{"name":"a"}' 2> $TestDrive/error.log | ConvertFrom-Json
                $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Path $TestDrive/error.log -Raw)
                $result.actualState.name | Should -BeExactly 'a' -Because $type

                $result = dsc resource test -r $type -i '{"name":"a"}' 2> $TestDrive/error.log | ConvertFrom-Json
                $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Path $TestDrive/error.log -Raw)
                $result.inDesiredState | Should -BeTrue -Because $type
            }
        }
        finally {
            $env:PSModulePath = $oldModulePath
        }
    }

    Context 'Nested module files' {
        BeforeAll {
            function New-NestedClassModule {
                param([string]$Name, [string]$NestedModule)

                $modulePath = Join-Path $TestDrive $Name
                $classFile = Join-Path $modulePath $NestedModule
                New-Item -Path (Split-Path $classFile) -ItemType Directory -Force | Out-Null
                @'
[DscResource()]
class PartResource {
    [DscProperty(Key)]
    [string] $Name

    [PartResource] Get() { return $this }
    [bool] Test() { return $true }
    [void] Set() { }
}
'@ | Set-Content -Path $classFile
                $manifestPath = Join-Path $modulePath "$Name.psd1"
                @"
@{
    NestedModules = @('$NestedModule')
    ModuleVersion = '1.2.3'
    GUID = '$((New-Guid).Guid)'
    DscResourcesToExport = @('PartResource')
    FunctionsToExport = @()
    CmdletsToExport = @()
    AliasesToExport = @()
}
"@ | Set-Content -Path $manifestPath
                return $manifestPath
            }
        }

        It 'Changing only the module version refreshes the cache for class files in a subfolder' {
            $manifestPath = New-NestedClassModule -Name 'NestedCache' -NestedModule 'parts/Part.psm1'
            $oldModulePath = $env:PSModulePath
            try {
                $env:PSModulePath = "$TestDrive" + [System.IO.Path]::PathSeparator + $env:PSModulePath
                $out = dsc resource list -a Microsoft.Adapter/PowerShell 'NestedCache/*' 2> $TestDrive/error.log | ConvertFrom-Json
                $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Path $TestDrive/error.log -Raw)
                $out.version | Should -BeExactly '1.2.3'

                (Get-Content -Path $manifestPath -Raw).Replace('1.2.3', '1.2.4') | Set-Content -Path $manifestPath
                # the cache compares whole seconds, so make sure that the time differs
                (Get-Item -Path $manifestPath).LastWriteTime = (Get-Date).AddMinutes(1)

                $out = dsc resource list -a Microsoft.Adapter/PowerShell 'NestedCache/*' 2> $TestDrive/error.log | ConvertFrom-Json
                $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Path $TestDrive/error.log -Raw)
                $out.version | Should -BeExactly '1.2.4'
            }
            finally {
                $env:PSModulePath = $oldModulePath
            }
        }

        It 'Finds nested module files when the current location is a file system root' {
            $manifestPath = New-NestedClassModule -Name 'NestedRoot' -NestedModule 'Part.psm1'
            $adapterPath = Join-Path $PSScriptRoot '..' 'psDscAdapter' 'psDscAdapter.psm1'
            $adapter = Import-Module -Name $adapterPath -Force -PassThru
            Push-Location -Path ([System.IO.Path]::GetPathRoot($manifestPath))
            try {
                $module = Get-Module -ListAvailable -Name $manifestPath
                $resources = & $adapter { param($moduleInfo) LoadPowerShellClassResourcesFromModule -moduleInfo $moduleInfo } $module 5> $null
                $resources.Name | Should -BeExactly 'PartResource'
                $resources.ModuleName | Should -BeExactly 'NestedRoot'
                $resources.Version | Should -BeExactly '1.2.3'
            }
            finally {
                Pop-Location
                Remove-Module -ModuleInfo $adapter -Force
            }
        }

        It 'Lists only the resources in a nested module file that the module exports' {
            $manifestPath = New-NestedClassModule -Name 'NestedExports' -NestedModule 'Part.psm1'
            $classFile = Join-Path (Split-Path $manifestPath) 'Part.psm1'
            $classText = Get-Content -Path $classFile -Raw
            @('PublicOne', 'PublicTwo', 'PrivateResource') | ForEach-Object { $classText.Replace('PartResource', $_) } |
                Set-Content -Path $classFile
            (Get-Content -Path $manifestPath -Raw).Replace("@('PartResource')", "@('Public*')") | Set-Content -Path $manifestPath

            $adapterPath = Join-Path $PSScriptRoot '..' 'psDscAdapter' 'psDscAdapter.psm1'
            $adapter = Import-Module -Name $adapterPath -Force -PassThru
            try {
                $module = Get-Module -ListAvailable -Name $manifestPath
                $resources = & $adapter { param($moduleInfo) LoadPowerShellClassResourcesFromModule -moduleInfo $moduleInfo } $module 5> $null
                $resources.Name | Sort-Object | Should -BeExactly @('PublicOne', 'PublicTwo')
                $resources.Path | Sort-Object -Unique | Should -BeExactly $manifestPath
                $resources.Module | Sort-Object -Unique | Should -BeExactly $classFile
            }
            finally {
                Remove-Module -ModuleInfo $adapter -Force
            }
        }

        It 'Invokes a resource in a nested module file that needs the scripts of the manifest' {
            $manifestPath = New-NestedClassModule -Name 'NestedInit' -NestedModule 'Part.psm1'
            $modulePath = Split-Path $manifestPath
            # the class file cannot be imported without the function that the manifest loads first
            'function Get-NestedInitValue { "FromInit" }' | Set-Content -Path (Join-Path $modulePath 'Init.ps1')
            $classFile = Join-Path $modulePath 'Part.psm1'
            $classText = (Get-Content -Path $classFile -Raw).Replace('Get() { return $this }', 'Get() { $this.Name = $script:initValue; return $this }')
            @($classText, '$script:initValue = Get-NestedInitValue') | Set-Content -Path $classFile
            (Get-Content -Path $manifestPath -Raw).Replace('NestedModules =', "ScriptsToProcess = @('Init.ps1')`n    NestedModules =") |
                Set-Content -Path $manifestPath

            $oldModulePath = $env:PSModulePath
            try {
                $env:PSModulePath = "$TestDrive" + [System.IO.Path]::PathSeparator + $env:PSModulePath
                $out = dsc resource list -a Microsoft.Adapter/PowerShell 'NestedInit/*' 2> $TestDrive/error.log | ConvertFrom-Json
                $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Path $TestDrive/error.log -Raw)
                $out.path | Should -BeExactly $manifestPath

                $result = dsc resource get -r 'NestedInit/PartResource' -i '{"name":"a"}' 2> $TestDrive/error.log | ConvertFrom-Json
                $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Path $TestDrive/error.log -Raw)
                $result.actualState.name | Should -BeExactly 'FromInit'
            }
            finally {
                $env:PSModulePath = $oldModulePath
            }
        }

        It 'Changing a nested manifest refreshes the cache for class files in a subfolder' {
            $manifestPath = New-NestedClassModule -Name 'NestedManifestCache' -NestedModule 'Inner.psd1'
            $modulePath = Split-Path $manifestPath
            $innerManifestPath = Join-Path $modulePath 'Inner.psd1'
            # the helper wrote the class to the path of the nested module, which becomes a manifest here
            $classText = Get-Content -Path $innerManifestPath -Raw
            New-Item -Path (Join-Path $modulePath 'parts') -ItemType Directory | Out-Null
            $classText | Set-Content -Path (Join-Path $modulePath 'parts/First.psm1')
            $classText.Replace('PartResource', 'OtherResource') | Set-Content -Path (Join-Path $modulePath 'parts/Second.psm1')
            "@{ RootModule = 'parts/First.psm1'; ModuleVersion = '9.9.9'; DscResourcesToExport = @('*') }" |
                Set-Content -Path $innerManifestPath
            (Get-Content -Path $manifestPath -Raw).Replace("@('PartResource')", "@('PartResource', 'OtherResource')") |
                Set-Content -Path $manifestPath

            $oldModulePath = $env:PSModulePath
            try {
                $env:PSModulePath = "$TestDrive" + [System.IO.Path]::PathSeparator + $env:PSModulePath
                $out = dsc resource list -a Microsoft.Adapter/PowerShell 'NestedManifestCache/*' 2> $TestDrive/error.log | ConvertFrom-Json
                $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Path $TestDrive/error.log -Raw)
                $out.type | Should -BeExactly 'NestedManifestCache/PartResource'

                # only the nested manifest changes, the class files and the module manifest stay as they are
                (Get-Content -Path $innerManifestPath -Raw).Replace('First.psm1', 'Second.psm1') | Set-Content -Path $innerManifestPath
                # the cache compares whole seconds, so make sure that the time differs
                (Get-Item -Path $innerManifestPath).LastWriteTime = (Get-Date).AddMinutes(1)

                $out = dsc resource list -a Microsoft.Adapter/PowerShell 'NestedManifestCache/*' 2> $TestDrive/error.log | ConvertFrom-Json
                $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Path $TestDrive/error.log -Raw)
                $out.type | Should -BeExactly 'NestedManifestCache/OtherResource'
            }
            finally {
                $env:PSModulePath = $oldModulePath
            }
        }
    }
}

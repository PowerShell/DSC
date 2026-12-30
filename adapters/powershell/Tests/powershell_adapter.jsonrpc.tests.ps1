# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

BeforeDiscovery {
    $launchers = @(@{ ManifestName = 'PowerShell_adapter'; IsWindowsPowerShell = $false })
    if ($IsWindows) {
        $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
        $principal = [Security.Principal.WindowsPrincipal]::new($identity)
        if ($principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
            $launchers += @{ ManifestName = 'WindowsPowerShell_adapter'; IsWindowsPowerShell = $true }
        }
    }
}

Describe '<ManifestName> JSON-RPC' -ForEach $launchers {
    BeforeAll {
        $adapterRoot = Split-Path $PSScriptRoot
        $manifest = Get-Content -Raw (Join-Path $adapterRoot "$ManifestName.dsc.resource.json") | ConvertFrom-Json
        $moduleManifest = Join-Path $PSScriptRoot 'TestClassResource/0.0.1/TestClassResource.psd1'
        $resourceType = 'TestClassResource/TestClassResource'
        $name = 'TestClassResource1'
        $properties = @{ name = $name; prop1 = 'ValueForProp1' }
        $testEnvironment = @{
            PSModulePath = $PSScriptRoot + [IO.Path]::PathSeparator + $env:PSModulePath
            TestClassResourceResultCount = '1'
        }
        $testEnvironment[$(if ($IsWindows) { 'LOCALAPPDATA' } else { 'HOME' })] = $TestDrive

        function Invoke-AdapterRequest {
            param($Process, [int]$Id, [string]$Method, $RequestParams)

            $request = @{ jsonrpc = '2.0'; id = $Id; method = $Method; params = $RequestParams }
            $Process.StandardInput.WriteLine((ConvertTo-Json -InputObject $request -Compress -Depth 10))
            $responseTask = $Process.StandardOutput.ReadLineAsync()
            $responseTask.Wait(30000) | Should -BeTrue -Because "the adapter should answer $Method"
            $response = $responseTask.Result | ConvertFrom-Json
            $response.jsonrpc | Should -BeExactly '2.0'
            $response.id | Should -Be $Id
            return $response
        }
    }

    It 'Serves all four operations over one session and survives request and resource errors' {
        $startInfo = [Diagnostics.ProcessStartInfo]::new()
        $startInfo.FileName = (Get-Command $manifest.jsonrpc.executable -CommandType Application | Select-Object -First 1).Source
        $startInfo.WorkingDirectory = $adapterRoot
        $startInfo.UseShellExecute = $false
        $startInfo.RedirectStandardInput = $true
        $startInfo.RedirectStandardOutput = $true
        $startInfo.RedirectStandardError = $true
        $startInfo.StandardInputEncoding = [Text.UTF8Encoding]::new($false)
        foreach ($argument in $manifest.jsonrpc.args) {
            $startInfo.ArgumentList.Add($argument)
        }
        foreach ($key in $testEnvironment.Keys) {
            $startInfo.Environment[$key] = $testEnvironment[$key]
        }
        $null = $startInfo.Environment.Remove('DSC_ADAPTER_RPC_TEST_ISOLATION')
        $process = [Diagnostics.Process]::Start($startInfo)
        $diagnostics = $process.StandardError.ReadToEndAsync()
        try {
            (Invoke-AdapterRequest $process 1 initialize @{ protocolVersions = @(1) }).result.protocolVersion | Should -Be 1
            $invokeParams = @{
                operation = 'delete'
                executionType = 'actual'
                resourceType = $resourceType.ToUpperInvariant()
                properties = $properties
                context = @{ targetResource = @{ type = $resourceType; path = $moduleManifest } }
            }
            (Invoke-AdapterRequest $process 2 dsc_invoke $invokeParams).error.code | Should -Be -32602
            $invokeParams.operation = 'get'
            $invokeParams.properties = @{ invalidProperty = 'invalid' }
            (Invoke-AdapterRequest $process 3 dsc_invoke $invokeParams).error.code | Should -Be -32000
            $invokeParams.properties = $properties
            (Invoke-AdapterRequest $process 4 dsc_invoke $invokeParams).result.prop1 | Should -BeExactly 'ValueForProp1'
            $invokeParams.properties = @{ name = 'RpcCheckStdin' }
            (Invoke-AdapterRequest $process 40 dsc_invoke $invokeParams).result.name | Should -BeExactly 'RpcCheckStdin'
            (Invoke-AdapterRequest $process 41 dsc_invoke $invokeParams).result.name | Should -BeExactly 'RpcCheckStdin'
            $invokeParams.properties = $properties
            $invokeParams.operation = 'test'
            (Invoke-AdapterRequest $process 5 dsc_invoke $invokeParams).result._inDesiredState | Should -BeTrue
            $invokeParams.operation = 'set'
            (Invoke-AdapterRequest $process 6 dsc_invoke $invokeParams).result.name | Should -BeExactly $name
            $invokeParams.operation = 'export'
            $invokeParams.Remove('properties')
            $export = (Invoke-AdapterRequest $process 7 dsc_invoke $invokeParams).result
            ,$export | Should -BeOfType ([array])
            $export | Should -HaveCount 1
            $export[0].name | Should -BeExactly 'Object1'
            $shutdown = Invoke-AdapterRequest $process 8 shutdown
            $shutdown.PSObject.Properties.Name | Should -Contain 'result'
            $shutdown.result | Should -BeNullOrEmpty
            $process.StandardInput.WriteLine('{"jsonrpc":"2.0","method":"exit"}')
            $process.WaitForExit(5000) | Should -BeTrue
            $process.ExitCode | Should -Be 0 -Because $diagnostics.Result
            $process.StandardOutput.ReadToEnd() | Should -BeNullOrEmpty
        } finally {
            if (-not $process.HasExited) {
                $process.Kill($true)
            }
            $process.Dispose()
        }
    }

    It 'Gets an adapted resource through DSC with reuse=<Reuse>' -ForEach @(
        @{ Reuse = 'true' }
        @{ Reuse = 'false' }
    ) {
        $resourcePath = Join-Path $TestDrive "resources-$Reuse"
        $null = New-Item -ItemType Directory -Path $resourcePath
        Copy-Item (Join-Path $adapterRoot 'psDscAdapter') -Destination $resourcePath -Recurse
        $testManifest = Get-Content -Raw (Join-Path $adapterRoot "$ManifestName.dsc.resource.json") | ConvertFrom-Json -AsHashtable
        $testManifest.version = '99.0.0'
        if ($Reuse -eq 'true') {
            foreach ($operation in @('get', 'set', 'test', 'export')) {
                foreach ($field in @('executable', 'args', 'input')) {
                    $testManifest[$operation].Remove($field)
                }
            }
        } else {
            $testManifest.jsonrpc.executable = 'no-jsonrpc-executable-for-this-test'
        }
        ConvertTo-Json -InputObject $testManifest -Depth 20 | Set-Content (Join-Path $resourcePath "$ManifestName.dsc.resource.json")

        $environment = $testEnvironment.Clone()
        $environment.DSC_RESOURCE_PATH = $resourcePath
        $environment.DSC_RESTRICTED_PATH = $null
        $environment.DSC_RESOURCE_REUSE = $Reuse
        $environment.DSC_RESOURCE_REUSE_FORBIDDEN = $null
        $savedEnvironment = @{}
        try {
            foreach ($key in $environment.Keys) {
                $savedEnvironment[$key] = [Environment]::GetEnvironmentVariable($key)
                if ($null -eq $environment[$key]) {
                    Remove-Item "Env:$key" -ErrorAction Ignore
                } else {
                    Set-Item "Env:$key" $environment[$key]
                }
            }
            $errorPath = Join-Path $TestDrive "dsc-$Reuse.log"
            $document = @{
                '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
                resources = @(@{
                    name = $name
                    type = $resourceType
                    directives = @{ requireAdapter = $manifest.type }
                    properties = $properties
                })
            } | ConvertTo-Json -Depth 10 -Compress
            $output = $document | dsc config get --file - 2> $errorPath
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $errorPath)
            ($output | ConvertFrom-Json).results[0].result.actualState.name | Should -BeExactly $name
        } finally {
            foreach ($key in $savedEnvironment.Keys) {
                if ($null -eq $savedEnvironment[$key]) {
                    Remove-Item "Env:$key" -ErrorAction Ignore
                } else {
                    Set-Item "Env:$key" $savedEnvironment[$key]
                }
            }
        }
    }
}

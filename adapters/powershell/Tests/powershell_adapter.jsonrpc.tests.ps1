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
            $response = Invoke-AdapterFrame $Process (ConvertTo-Json -InputObject $request -Compress -Depth 20)
            $response.id | Should -Be $Id
            return $response
        }

        function Invoke-AdapterFrame {
            param($Process, [string]$Frame)

            $Process.StandardInput.WriteLine($Frame)
            $responseTask = $Process.StandardOutput.ReadLineAsync()
            $responseTask.Wait(30000) | Should -BeTrue -Because 'the adapter should answer the request'
            $response = $responseTask.Result | ConvertFrom-Json
            $response.jsonrpc | Should -BeExactly '2.0'
            return $response
        }
        function Start-TestAdapter {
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
            $startInfo.Environment['DSC_ADAPTER_RPC_TEST_CHANGE'] = 'original'
            $startInfo.Environment['DSC_ADAPTER_RPC_TEST_REMOVE'] = 'original'
            $startInfo.Environment['DSC_ADAPTER_RPC_TEST_DIRECTORY'] = $adapterRoot
            $startInfo.Environment['DSC_TRACE_LEVEL'] = 'Warn'
            return [Diagnostics.Process]::Start($startInfo)
        }
    }

    It 'Rejects an exit notification sent before shutdown' {
        $process = Start-TestAdapter
        $diagnostics = $process.StandardError.ReadToEndAsync()
        try {
            (Invoke-AdapterRequest $process 1 initialize @{ protocolVersions = @(1) }).result.protocolVersion | Should -Be 1
            $process.StandardInput.WriteLine('{"jsonrpc":"2.0","method":"exit"}')
            $process.WaitForExit(5000) | Should -BeTrue
            $process.ExitCode | Should -Be 1
            $diagnostics.Result | Should -Match 'exit received before shutdown'
        } finally {
            if (-not $process.HasExited) {
                $process.Kill($true)
            }
            $process.Dispose()
        }
    }

    It 'Serves all four operations over one session and survives request and resource errors' {
        $process = Start-TestAdapter
        $diagnostics = $process.StandardError.ReadToEndAsync()
        $nativeChildId = $null
        try {
            foreach ($case in @(
                @{ Frame = '{'; Code = -32700 }
                @{ Frame = '{"jsonrpc":"2.0","id":"invalid","method":"initialize"}'; Code = -32600 }
            )) {
                $response = Invoke-AdapterFrame $process $case.Frame
                $response.error.code | Should -Be $case.Code
                $response.id | Should -BeNullOrEmpty
            }
            (Invoke-AdapterRequest $process 0 dsc_invoke).error.code | Should -Be -32600
            (Invoke-AdapterRequest $process 1 initialize @{ protocolVersions = @(1) }).result.protocolVersion | Should -Be 1
            (Invoke-AdapterRequest $process 10 unknown).error.code | Should -Be -32601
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
            $invokeParams.properties = @{ name = 'RpcFailAfterPartialOutput' }
            (Invoke-AdapterRequest $process 44 dsc_invoke $invokeParams).error.code | Should -Be -32000
            $invokeParams.properties = $properties
            (Invoke-AdapterRequest $process 4 dsc_invoke $invokeParams).result.prop1 | Should -BeExactly 'ValueForProp1'
            $invokeParams.properties = @{ name = 'RpcCheckStdin' }
            (Invoke-AdapterRequest $process 40 dsc_invoke $invokeParams).result.name | Should -BeExactly 'RpcCheckStdin'
            (Invoke-AdapterRequest $process 41 dsc_invoke $invokeParams).result.name | Should -BeExactly 'RpcCheckStdin'
            $nested = @{ value = 'leaf' }
            foreach ($level in 1..11) {
                $nested = @{ next = $nested }
            }
            $invokeParams.properties = @{ name = 'EchoBack'; hashTableProp = $nested }
            $actual = (Invoke-AdapterRequest $process 43 dsc_invoke $invokeParams).result.HashTableProp
            for ($level = 0; $level -lt 9; $level++) {
                $actual = $actual.next
            }
            $actual.next | Should -BeOfType ([string])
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
            $invokeParams.operation = 'get'
            $invokeParams.properties = @{ name = 'RpcCheckPipeInheritance' }
            $nativeChildId = [int](Invoke-AdapterRequest $process 42 dsc_invoke $invokeParams).result.prop1
            $nativeChildId | Should -BeGreaterThan 0
            $shutdown = Invoke-AdapterRequest $process 8 shutdown
            $shutdown.PSObject.Properties.Name | Should -Contain 'result'
            $shutdown.result | Should -BeNullOrEmpty
            (Invoke-AdapterRequest $process 9 dsc_invoke).error.code | Should -Be -32600
            $process.StandardInput.WriteLine('{"jsonrpc":"2.0","method":"exit"}')
            $process.WaitForExit(5000) | Should -BeTrue
            $outputEnd = $process.StandardOutput.ReadToEndAsync()
            $outputEnd.Wait(5000) | Should -BeTrue -Because 'native children must not inherit the protocol pipe'
            $outputEnd.Result | Should -BeNullOrEmpty
            Get-Process -Id $nativeChildId | Should -Not -BeNullOrEmpty
            $process.ExitCode | Should -Be 0
        } finally {
            if ($nativeChildId -gt 0) {
                Stop-Process -Id $nativeChildId -ErrorAction SilentlyContinue
            }
            if (-not $process.HasExited) {
                $process.Kill($true)
            }
            $process.Dispose()
        }
        $diagnostics.Wait(5000) | Should -BeTrue
        $diagnostics.Result | Should -Match 'Script failed with terminating error at line \d+ for statement'
        $traceRecords = $diagnostics.Result -split '\r?\n' | Where-Object { $_.StartsWith('{') } | ConvertFrom-Json
        ($traceRecords.error -join "`n") | Should -Match 'Adapter resource failed after partial output'
        $diagnostics.Result | Should -Match '(?m)^Partial adapter resource output\r?$'
        if (-not $IsWindowsPowerShell) {
            $diagnostics.Result | Should -Match 'serialization has exceeded the set depth of 10'
        }
    }

    It 'Invokes an adapted resource through DSC with reuse=<Reuse>' -ForEach @(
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
            $instanceType = $resourceType
            $instanceProperties = $properties
            if ($IsWindowsPowerShell) {
                $instanceType = 'PSDesiredStateConfiguration/Script'
                $statePath = Join-Path $TestDrive "script-$Reuse.state"
                $escapedPath = $statePath.Replace("'", "''")
                $instanceProperties = @{
                    getScript = "if (Test-Path -LiteralPath '$escapedPath') { @{ Result = 'updated' } } else { @{ Result = 'initial' } }"
                    setScript = "Set-Content -LiteralPath '$escapedPath' -Value 'updated'"
                    testScript = "Test-Path -LiteralPath '$escapedPath'"
                }
            }
            $document = @{
                '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
                resources = @(@{
                    name = $name
                    type = $instanceType
                    directives = @{ requireAdapter = $manifest.type }
                    properties = $instanceProperties
                })
            } | ConvertTo-Json -Depth 10 -Compress
            $output = $document | dsc config get --file - 2> $errorPath
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $errorPath)
            $actualState = ($output | ConvertFrom-Json).results[0].result.actualState
            if ($IsWindowsPowerShell) {
                $actualState.result | Should -BeExactly 'initial'
                $output = $document | dsc config set --file - 2> $errorPath
                $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $errorPath)
                ($output | ConvertFrom-Json).results[0].result.afterState.result | Should -BeExactly 'updated'
                $output = $document | dsc config test --file - 2> $errorPath
                $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $errorPath)
                ($output | ConvertFrom-Json).results[0].result.inDesiredState | Should -BeTrue
            } else {
                $actualState.name | Should -BeExactly $name
            }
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

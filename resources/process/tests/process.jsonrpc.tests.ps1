# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

Describe 'Process JSON-RPC operations' {
    BeforeAll {
        function Invoke-ProcessRpc {
            param([hashtable[]]$Operation)

            $requests = @(
                @{
                    jsonrpc = '2.0'
                    id = 0
                    method = 'initialize'
                    params = @{ protocolVersions = @(1) }
                }
                for ($index = 0; $index -lt $Operation.Count; $index++) {
                    $parameters = @{
                        resourceType = 'Microsoft.System/Process'
                        executionType = 'actual'
                    }
                    foreach ($key in $Operation[$index].Keys) {
                        $parameters[$key] = $Operation[$index][$key]
                    }
                    @{
                        jsonrpc = '2.0'
                        id = $index + 1
                        method = 'dsc_invoke'
                        params = $parameters
                    }
                }
                @{ jsonrpc = '2.0'; id = $Operation.Count + 1; method = 'shutdown' }
                @{ jsonrpc = '2.0'; method = 'exit' }
            )
            $serverInfo = [System.Diagnostics.ProcessStartInfo]::new((Get-Command process).Source)
            $serverInfo.UseShellExecute = $false
            $serverInfo.RedirectStandardInput = $true
            $serverInfo.RedirectStandardOutput = $true
            $serverInfo.RedirectStandardError = $true
            $serverInfo.ArgumentList.Add('jsonrpc')
            $server = [System.Diagnostics.Process]::Start($serverInfo)
            try {
                $stdout = $server.StandardOutput.ReadToEndAsync()
                $stderr = $server.StandardError.ReadToEndAsync()
                foreach ($request in $requests) {
                    $server.StandardInput.WriteLine(($request | ConvertTo-Json -Depth 20 -Compress))
                }
                $server.StandardInput.Close()
                if (-not $server.WaitForExit(30000) -or -not $stdout.Wait(5000) -or -not $stderr.Wait(5000)) {
                    throw 'The JSON-RPC server did not finish within 30 seconds.'
                }
                $server.ExitCode | Should -Be 0 -Because $stderr.Result
                $responses = $stdout.Result -split '\r?\n' | Where-Object { $_ } | ConvertFrom-Json -Depth 30
            } finally {
                if (-not $server.HasExited) { $server.Kill() }
                $server.Dispose()
            }
            $responses | Should -HaveCount ($Operation.Count + 2)
            for ($index = 0; $index -lt $responses.Count; $index++) {
                $responses[$index].jsonrpc | Should -BeExactly '2.0'
                $responses[$index].id | Should -Be $index
            }
            $responses[0].result.protocolVersion | Should -Be 1
            $responses[-1].PSObject.Properties.Name | Should -Contain 'result'
            $responses[-1].result | Should -BeNullOrEmpty
            $responses | Select-Object -Skip 1 -First $Operation.Count
        }
    }

    It 'gets and exports processes in one process' {
        $responses = @(Invoke-ProcessRpc -Operation @(
            @{ operation = 'get'; properties = @{ pid = $PID } }
            @{ operation = 'export'; properties = @{ pid = $PID } }
            @{ operation = 'export' }
        ))

        $responses | Where-Object error | Should -BeNullOrEmpty
        $responses[0].result.pid | Should -Be $PID
        $responses[0].result.name | Should -Not -BeNullOrEmpty
        @($responses[1].result) | Should -HaveCount 1
        $responses[1].result[0].pid | Should -Be $PID
        $responses[2].result.pid | Should -Contain $PID
    }

    It 'observes processes started and stopped during one session' {
        $serverInfo = [System.Diagnostics.ProcessStartInfo]::new((Get-Command process).Source)
        $serverInfo.UseShellExecute = $false
        $serverInfo.RedirectStandardInput = $true
        $serverInfo.RedirectStandardOutput = $true
        $serverInfo.RedirectStandardError = $true
        $serverInfo.ArgumentList.Add('jsonrpc')
        $server = [System.Diagnostics.Process]::Start($serverInfo)
        $child = $null
        try {
            $script:requestId = 0
            function Send-Request([string]$Method, [hashtable]$Params) {
                $request = @{ jsonrpc = '2.0'; id = ++$script:requestId; method = $Method }
                if ($Params) { $request.params = $Params }
                $server.StandardInput.WriteLine(($request | ConvertTo-Json -Depth 10 -Compress))
                $server.StandardInput.Flush()
                $read = $server.StandardOutput.ReadLineAsync()
                if (-not $read.Wait(30000)) {
                    throw "The JSON-RPC server didn't answer '$Method' within 30 seconds."
                }
                $response = $read.Result | ConvertFrom-Json -Depth 20
                $response.id | Should -Be $script:requestId
                $response
            }
            function Get-ChildState([int]$ProcessId) {
                Send-Request 'dsc_invoke' @{
                    operation = 'export'
                    executionType = 'actual'
                    resourceType = 'Microsoft.System/Process'
                    properties = @{ pid = $ProcessId }
                }
            }

            (Send-Request 'initialize' @{ protocolVersions = @(1) }).result.protocolVersion | Should -Be 1

            $childInfo = [System.Diagnostics.ProcessStartInfo]::new((Get-Command dsctest).Source)
            $childInfo.UseShellExecute = $false
            $childInfo.ArgumentList.Add('sleep')
            $childInfo.ArgumentList.Add('--input')
            $childInfo.ArgumentList.Add('{"seconds":120}')
            $child = [System.Diagnostics.Process]::Start($childInfo)
            $childPid = $child.Id

            $running = Get-ChildState $childPid
            $running.error | Should -BeNullOrEmpty
            @($running.result) | Should -HaveCount 1
            $running.result[0].pid | Should -Be $childPid

            $child.Kill()
            $child.WaitForExit()

            $stopped = Get-ChildState $childPid
            $stopped.error | Should -BeNullOrEmpty
            @($stopped.result) | Should -HaveCount 0

            $null = Send-Request 'shutdown'
            $server.StandardInput.WriteLine('{"jsonrpc":"2.0","method":"exit"}')
            $server.StandardInput.Close()
            $server.WaitForExit(10000) | Should -BeTrue
            $server.ExitCode | Should -Be 0 -Because $server.StandardError.ReadToEnd()
        } finally {
            if ($child -and -not $child.HasExited) { $child.Kill() }
            if (-not $server.HasExited) { $server.Kill() }
            if ($child) { $child.Dispose() }
            $server.Dispose()
        }
    }

    It 'returns operation errors without corrupting subsequent responses' {
        $responses = @(Invoke-ProcessRpc -Operation @(
            @{ operation = 'get'; properties = @{ name = 'dsc-no-such-process-cf04a8a2' } }
            @{ operation = 'get'; properties = @{ name = '*' } }
            @{ operation = 'set'; properties = @{ pid = $PID } }
            @{ operation = 'export'; properties = @{ name = 'dsc-no-such-process-cf04a8a2*' } }
            @{ operation = 'get'; properties = @{ pid = $PID } }
            @{ operation = 'export'; properties = @{ pid = $null } }
            @{ operation = 'get' }
        ))

        $responses[0].error.code | Should -Be -32000
        $responses[0].error.message | Should -Match 'No matching process'
        $responses[1].error.code | Should -Be -32602
        $responses[2].error.code | Should -Be -32602
        $responses[3].PSObject.Properties.Name | Should -Contain 'result'
        @($responses[3].result) | Should -HaveCount 0
        $responses[4].result.pid | Should -Be $PID
        $responses[5].error.code | Should -Be -32602
        $responses[5].error.message | Should -Match "'pid'"
        $responses[6].error.code | Should -Be -32602
        $responses[6].error.message | Should -BeExactly 'Specify a process pid or name.'
    }
}

Describe 'Process DSC transport integration with reuse <Reuse>' -ForEach @(
    @{ Reuse = 'true' }
    @{ Reuse = 'false' }
) {
    BeforeAll {
        $previousReuse = $env:DSC_RESOURCE_REUSE
        $previousResourcePath = $env:DSC_RESOURCE_PATH
        $previousRestrictedPath = $env:DSC_RESTRICTED_PATH
        $env:DSC_RESTRICTED_PATH = $null
        $previousReuseForbidden = $env:DSC_RESOURCE_REUSE_FORBIDDEN
        $env:DSC_RESOURCE_REUSE_FORBIDDEN = $null
        $env:DSC_RESOURCE_REUSE = $Reuse
        $resourceDirectory = Join-Path $TestDrive 'resources'
        New-Item -Path $resourceDirectory -ItemType Directory | Out-Null
        # A test-unique server executable keeps unrelated DSC servers out of the reuse assertions.
        $serverName = "process-rpc-$([guid]::NewGuid().ToString('N'))"
        $processSource = (Get-Command process).Source
        Copy-Item -LiteralPath $processSource -Destination (
            Join-Path $resourceDirectory ($serverName + [System.IO.Path]::GetExtension($processSource)))
        $manifestPath = Join-Path $PSScriptRoot '..\process.dsc.manifests.json'
        $manifests = @((Get-Content -LiteralPath $manifestPath -Raw | ConvertFrom-Json -AsHashtable).resources)
        foreach ($manifest in $manifests) {
            $manifest.jsonrpc.executable = $serverName
            # A unique version keeps DSC from selecting the manifest installed beside dsc.
            $manifest.version = '99.0.0'
            if ($Reuse -eq 'true') {
                # JSON-RPC-only manifests prove these tests can't use the executable fallbacks.
                foreach ($operation in 'get', 'export') {
                    $manifest[$operation].Remove('executable')
                    $manifest[$operation].Remove('args')
                }
            } else {
                # An unusable JSON-RPC launcher proves these tests use the executable fallbacks.
                $manifest.jsonrpc.args = @('dsc-jsonrpc-disabled')
            }
        }
        @{ resources = $manifests } | ConvertTo-Json -Depth 20 |
            Set-Content -LiteralPath (Join-Path $resourceDirectory 'process.dsc.manifests.json')
        $env:DSC_RESOURCE_PATH = $resourceDirectory
    }

    AfterAll {
        $env:DSC_RESOURCE_REUSE = $previousReuse
        $env:DSC_RESOURCE_PATH = $previousResourcePath
        $env:DSC_RESTRICTED_PATH = $previousRestrictedPath
        $env:DSC_RESOURCE_REUSE_FORBIDDEN = $previousReuseForbidden
    }

    It 'supports get, synthetic test, and filtered export' {
        $json = @{ pid = $PID } | ConvertTo-Json -Compress
        $get = dsc resource get -r Microsoft.System/Process -v '=99.0.0' -i $json 2>$TestDrive\error.log | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
        $get.actualState.pid | Should -Be $PID

        $test = dsc resource test -r Microsoft.System/Process -v '=99.0.0' -i $json 2>$TestDrive\error.log | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
        $test.inDesiredState | Should -BeTrue

        $export = dsc resource export -r Microsoft.System/Process -v '=99.0.0' -i $json 2>$TestDrive\error.log |
            ConvertFrom-Json -Depth 20
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
        $export.resources | Should -HaveCount 1
        $export.resources[0].properties.pid | Should -Be $PID
    }

    It 'supports multiple instances in a configuration' {
        $configuration = @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
            resources = @(
                @{ name = 'first'; type = 'Microsoft.System/Process'; requireVersion = '=99.0.0'; properties = @{ pid = $PID } }
                @{ name = 'second'; type = 'Microsoft.System/Process'; requireVersion = '=99.0.0'; properties = @{ pid = $PID } }
            )
        } | ConvertTo-Json -Depth 20 -Compress

        $result = dsc config get -i $configuration 2>$TestDrive\error.log | ConvertFrom-Json -Depth 30
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
        $result.hadErrors | Should -BeFalse
        $result.results | Should -HaveCount 2
        $result.results.result.actualState.pid | Should -Be @($PID, $PID)
    }

    It 'uses one JSON-RPC server per configuration only when reuse is enabled' {
        # The resource observes any `process jsonrpc` server that is answering the request.
        $configuration = @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
            resources = @(
                foreach ($name in 'first', 'second') {
                    @{ name = $name; type = 'Microsoft.System/Process'; requireVersion = '=99.0.0'; properties = @{ name = 'process*' } }
                }
            )
        } | ConvertTo-Json -Depth 20 -Compress

        $result = dsc config export -i $configuration 2>$TestDrive\error.log | ConvertFrom-Json -Depth 30
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
        $servers = @($result.resources.properties | Where-Object {
            $_.cmdline.Count -eq 2 -and $_.cmdline[1] -eq 'jsonrpc' -and
                [System.IO.Path]::GetFileNameWithoutExtension($_.cmdline[0]) -eq $serverName
        })
        if ($Reuse -eq 'true') {
            $servers | Should -HaveCount 2 -Because 'each instance should observe the server'
            $servers[0].pid | Should -Be $servers[1].pid -Because 'both instances should share one server'
        } else {
            $servers | Should -HaveCount 0 -Because 'the executable fallback should run without a server'
        }
    }

    It 'reports resource errors' {
        '{"name":"dsc-no-such-process-cf04a8a2"}' |
            dsc resource get -r Microsoft.System/Process -v '=99.0.0' -f - 2>$TestDrive\error.log
        $LASTEXITCODE | Should -Not -Be 0
        Get-Content -Raw $TestDrive\error.log | Should -Match 'No matching process'
    }
}

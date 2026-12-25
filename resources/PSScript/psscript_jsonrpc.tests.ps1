# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

BeforeDiscovery {
    $hosts = @(
        @{ Executable = 'pwsh'; ManifestName = 'psscript.dsc.resource.json'; ResourceName = 'PowerShellScript' }
        if ($IsWindows) {
            @{ Executable = 'powershell'; ManifestName = 'winpsscript.dsc.resource.json'; ResourceName = 'WindowsPowerShellScript' }
        }
    )
}

Describe 'PSScript JSON-RPC with <Executable>' -ForEach $hosts {
    It 'isolates runspaces and optionally isolates processes without ending the session on error' {
        $resourceType = "Microsoft.DSC.Transitional/$ResourceName"
        $operations = @(
            @{ operation = 'get'; properties = @{ getScript = '$global:dscRunspaceMarker = 42; $PID' } }
            @{
                operation = 'set'
                properties = @{ setScript = 'if (Get-Variable dscRunspaceMarker -Scope Global -ErrorAction Ignore) { throw "Runspace leaked" }; $PID'; requireProcessIsolation = $false }
            }
            @{
                operation = 'get'
                properties = @{
                    getScript = 'param($value) [Console]::WriteLine("not a protocol message"); @{ pid = $PID; value = $value }'
                    input = @{ text = 'quoted "text"'; enabled = $false }
                    requireProcessIsolation = $true
                }
            }
            @{ operation = 'get'; properties = @{ getScript = '$PID'; requireProcessIsolation = $true } }
            @{ operation = 'get'; properties = @{ getScript = '$PID'; requireProcessIsolation = 'true' } }
            @{ operation = 'get'; properties = @{ getScript = 'throw "Script failure"' } }
            @{ operation = 'delete'; properties = @{} }
            @{ operation = 'test'; properties = @{ testScript = '$false'; requireProcessIsolation = $true } }
            @{ operation = 'get'; properties = @{ getScript = '$PID' } }
        )
        $requests = @(
            @{ jsonrpc = '2.0'; id = 0; method = 'initialize'; params = @{ protocolVersions = @(1) } }
            for ($i = 0; $i -lt $operations.Count; $i++) {
                $parameters = $operations[$i] + @{ resourceType = $resourceType.ToLowerInvariant(); executionType = 'actual' }
                @{ jsonrpc = '2.0'; id = $i + 1; method = 'dsc_invoke'; params = $parameters }
            }
            @{ jsonrpc = '2.0'; id = $operations.Count + 1; method = 'shutdown' }
            @{ jsonrpc = '2.0'; method = 'exit' }
        )
        $scriptPath = Join-Path $PSScriptRoot 'psscript.ps1'
        $errorPath = Join-Path $TestDrive 'rpc.log'
        $responses = $requests | ForEach-Object { ConvertTo-Json -InputObject $_ -Depth 10 -Compress } |
            & $Executable -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $scriptPath jsonrpc 2>$errorPath |
            ConvertFrom-Json -ErrorAction Stop
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorPath -Raw)
        $responses | Should -HaveCount ($operations.Count + 2)
        for ($i = 0; $i -lt $responses.Count; $i++) {
            $responses[$i].jsonrpc | Should -BeExactly '2.0'
            $responses[$i].id | Should -Be $i
        }
        $responses[0].result.protocolVersion | Should -Be 1
        $responses[1].result.output | Should -BeGreaterThan 0
        $responses[2].result.output | Should -Be $responses[1].result.output
        $responses[3].result.output.pid | Should -BeGreaterThan 0
        $responses[3].result.output.pid | Should -Not -Be $responses[1].result.output
        $responses[3].result.output.value.text | Should -BeExactly 'quoted "text"'
        $responses[3].result.output.value.enabled | Should -BeFalse
        $responses[4].result.output | Should -BeGreaterThan 0
        $responses[4].result.output | Should -Not -BeIn @($responses[1].result.output, $responses[3].result.output.pid)
        $responses[5].error.code | Should -Be -32602
        $responses[6].error.code | Should -Be -32000
        $responses[6].error.message | Should -Match 'Script failure'
        $responses[7].error.code | Should -Be -32602
        $responses[8].result._inDesiredState | Should -BeFalse
        $responses[9].result.output | Should -Be $responses[1].result.output
        $responses[-1].PSObject.Properties.Name | Should -Contain 'result'
        $responses[-1].result | Should -BeNullOrEmpty
    }
}

Describe 'PSScript DSC transport for <ResourceName>' -ForEach $hosts {
    Context 'With resource reuse <Reuse>' -ForEach @(
        @{ Reuse = 'true' }
        @{ Reuse = 'false' }
    ) {
        BeforeAll {
            $previousReuse = $env:DSC_RESOURCE_REUSE
            $previousResourcePath = $env:DSC_RESOURCE_PATH
            $previousRestrictedPath = $env:DSC_RESTRICTED_PATH
            $env:DSC_RESTRICTED_PATH = $null
            $env:DSC_RESOURCE_REUSE = $Reuse
            $resourceDirectory = Join-Path $TestDrive $ResourceName
            $null = New-Item -Path $resourceDirectory -ItemType Directory -Force
            Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'psscript.ps1') -Destination $resourceDirectory
            $manifest = Get-Content -LiteralPath (Join-Path $PSScriptRoot $ManifestName) -Raw | ConvertFrom-Json -AsHashtable
            $manifest.version = '99.0.0'
            if ($Reuse -eq 'true') {
                foreach ($operation in 'get', 'set', 'test') {
                    foreach ($key in 'executable', 'args', 'input') {
                        $manifest[$operation].Remove($key)
                    }
                }
            }
            $manifest | ConvertTo-Json -Depth 20 | Set-Content -LiteralPath (Join-Path $resourceDirectory $ManifestName)
            $env:DSC_RESOURCE_PATH = $resourceDirectory
        }

        AfterAll {
            $env:DSC_RESOURCE_REUSE = $previousReuse
            $env:DSC_RESOURCE_PATH = $previousResourcePath
            $env:DSC_RESTRICTED_PATH = $previousRestrictedPath
        }

        It 'runs get and set in <Expected> processes' -ForEach @(
            @{ Properties = @{}; Expected = 'transport-selected' }
            @{ Properties = @{ requireProcessIsolation = $true }; Expected = 'different' }
        ) {
            $resourceType = "Microsoft.DSC.Transitional/$ResourceName"
            $properties = $Properties + @{ getScript = '$PID'; setScript = '$PID' }
            $payload = ConvertTo-Json -InputObject $properties -Compress
            $errorPath = Join-Path $TestDrive 'dsc.log'
            $result = $payload | dsc resource set -r $resourceType -v '=99.0.0' -f - 2>$errorPath | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorPath -Raw)
            $result.beforeState.output | Should -BeGreaterThan 0
            $result.afterState.output | Should -BeGreaterThan 0
            if ($Reuse -eq 'true' -and $Expected -eq 'transport-selected') {
                $result.afterState.output | Should -Be $result.beforeState.output
            } else {
                $result.afterState.output | Should -Not -Be $result.beforeState.output
            }
        }
    }
}

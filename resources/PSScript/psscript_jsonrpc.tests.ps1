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
            @{ operation = 'get'; properties = @{ getScript = 'if ('; requireProcessIsolation = $true } }
            @{ operation = 'test'; properties = @{ testScript = '"not a boolean"'; requireProcessIsolation = $true } }
            @{ operation = 'get'; properties = @{ getScript = '@{ "" = 1 }'; requireProcessIsolation = $true } }
            @{ operation = 'get'; properties = @{ getScript = '[string][char]0xD800' } }
            @{ operation = 'get'; properties = @{ getScript = '[string][char]0xD800'; requireProcessIsolation = $true } }
            @{ operation = 'get'; properties = @{ getScript = $null } }
        )
        $requests = @(
            @{ jsonrpc = '2.0'; id = 0; method = 'initialize'; params = @{ protocolVersions = @(1) } } | ConvertTo-Json -Compress
            'null'
            for ($i = 0; $i -lt $operations.Count; $i++) {
                $parameters = $operations[$i] + @{ resourceType = $resourceType.ToLowerInvariant(); executionType = 'actual' }
                @{ jsonrpc = '2.0'; id = $i + 1; method = 'dsc_invoke'; params = $parameters } | ConvertTo-Json -Depth 10 -Compress
            }
            if ($Executable -eq 'pwsh') {
                $deepInput = ('[' * 105) + '42' + (']' * 105)
                '{"jsonrpc":"2.0","id":' + ($operations.Count + 1) + ',"method":"dsc_invoke","params":{"resourceType":"Microsoft.DSC.Transitional/PowerShellScript","executionType":"actual","operation":"get","properties":{"getScript":"param($value) while ($value -is [array]) { $value = $value[0] }; $value","requireProcessIsolation":true,"input":' + $deepInput + '}}}'
            }
            @{ jsonrpc = '2.0'; id = ($operations.Count + 1 + [int]($Executable -eq 'pwsh')); method = 'shutdown' } | ConvertTo-Json -Compress
            @{ jsonrpc = '2.0'; method = 'exit' } | ConvertTo-Json -Compress
        )
        $scriptPath = Join-Path $PSScriptRoot 'psscript.ps1'
        $errorPath = Join-Path $TestDrive 'rpc.log'
        $responses = $requests |
            & $Executable -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $scriptPath jsonrpc 2>$errorPath |
            ConvertFrom-Json -AsHashtable -ErrorAction Stop
        $errorLog = Get-Content -LiteralPath $errorPath -Raw
        $LASTEXITCODE | Should -Be 0 -Because $errorLog
        $responses | Should -HaveCount ($requests.Count - 1)
        $responses[1].id | Should -BeNullOrEmpty
        $responses[1].error.code | Should -Be -32600
        $responses = @($responses | Where-Object { $null -ne $_.id })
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
        $responses[10].error.code | Should -Be -32602
        $errorLog | Should -Match 'Script has syntax errors'
        $responses[11].error.code | Should -Be -32000
        $errorLog | Should -Match 'Test operation did not return a single boolean value'
        $responses[12].result.output[''] | Should -Be 1
        $responses[13].result.output | Should -BeExactly ([string][char]0xFFFD)
        $responses[14].result.output | Should -BeExactly ([string][char]0xFFFD)
        $responses[15].error.code | Should -Be -32602
        $responses[15].error.message | Should -Match 'getScript property must be a nonempty string'
        if ($Executable -eq 'pwsh') {
            $responses[$operations.Count + 1].result.output | Should -Be 42
        }
        $responses[-1].Keys | Should -Contain 'result'
        $responses[-1].result | Should -BeNullOrEmpty
    }

    It 'rejects <Scenario> without executing the script or ending the session' -ForEach @(
        @{ Scenario = 'an unsupported resource type'; Overrides = @{ resourceType = 'Example/WrongResource' } }
        @{ Scenario = 'a what-if request'; Overrides = @{ executionType = 'whatIf'; operation = 'set' } }
    ) {
        $resourceType = "Microsoft.DSC.Transitional/$ResourceName"
        $markerPath = Join-Path $TestDrive 'unexpected-invocation'
        $scriptText = 'param($path) Set-Content -LiteralPath $path -Value invoked'
        $invalidParams = @{
            resourceType = $resourceType
            executionType = 'actual'
            operation = 'get'
            properties = @{ getScript = $scriptText; setScript = $scriptText; input = $markerPath }
        }
        foreach ($key in $Overrides.Keys) {
            $invalidParams[$key] = $Overrides[$key]
        }
        $requests = @(
            @{ jsonrpc = '2.0'; id = 0; method = 'initialize'; params = @{ protocolVersions = @(1) } }
            @{ jsonrpc = '2.0'; id = 1; method = 'dsc_invoke'; params = $invalidParams }
            @{
                jsonrpc = '2.0'; id = 2; method = 'dsc_invoke'
                params = @{ resourceType = $resourceType; executionType = 'actual'; operation = 'get'; properties = @{ getScript = '42' } }
            }
            @{ jsonrpc = '2.0'; id = 3; method = 'shutdown' }
            @{ jsonrpc = '2.0'; method = 'exit' }
        )
        $scriptPath = Join-Path $PSScriptRoot 'psscript.ps1'
        $errorPath = Join-Path $TestDrive 'rpc-rejection.log'
        $responses = $requests | ForEach-Object { ConvertTo-Json -InputObject $_ -Compress -Depth 10 } |
            & $Executable -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $scriptPath jsonrpc 2>$errorPath |
            ConvertFrom-Json -AsHashtable -ErrorAction Stop
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorPath -Raw)
        $responses | Should -HaveCount 4
        ($responses | Where-Object id -EQ 1).error.code | Should -Be -32602
        $markerPath | Should -Not -Exist
        ($responses | Where-Object id -EQ 2).result.output | Should -Be 42
        $shutdown = $responses | Where-Object id -EQ 3
        $shutdown.Keys | Should -Contain 'result'
        $shutdown.result | Should -BeNullOrEmpty
    }
}

Describe 'PSScript DSC transport for <ResourceName>' -ForEach $hosts {
    Context 'With resource reuse <Reuse>' -ForEach @(
        @{ Reuse = 'true' }
        @{ Reuse = 'false' }
    ) {
        BeforeAll {
            $previousReuse = $env:DSC_RESOURCE_REUSE
            $previousReuseForbidden = $env:DSC_RESOURCE_REUSE_FORBIDDEN
            $previousResourcePath = $env:DSC_RESOURCE_PATH
            $previousRestrictedPath = $env:DSC_RESTRICTED_PATH
            $env:DSC_RESTRICTED_PATH = $null
            $env:DSC_RESOURCE_REUSE = $Reuse
            $env:DSC_RESOURCE_REUSE_FORBIDDEN = $null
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
            } else {
                $manifest.jsonrpc.args = @('-File', './unused-jsonrpc-launcher.ps1')
            }
            $manifest | ConvertTo-Json -Depth 20 | Set-Content -LiteralPath (Join-Path $resourceDirectory $ManifestName)
            $env:DSC_RESOURCE_PATH = $resourceDirectory
        }

        AfterAll {
            $env:DSC_RESOURCE_REUSE = $previousReuse
            $env:DSC_RESOURCE_REUSE_FORBIDDEN = $previousReuseForbidden
            $env:DSC_RESOURCE_PATH = $previousResourcePath
            $env:DSC_RESTRICTED_PATH = $previousRestrictedPath
        }

        It 'returns empty state for <Operation> without input' -ForEach @(
            @{ Operation = 'get' }
            @{ Operation = 'export' }
        ) {
            $resourceType = "Microsoft.DSC.Transitional/$ResourceName"
            $errorPath = Join-Path $TestDrive 'dsc-no-input.log'
            $result = dsc resource $Operation -r $resourceType -v '=99.0.0' 2>$errorPath | ConvertFrom-Json -AsHashtable
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorPath -Raw)
            $state = if ($Operation -eq 'get') {
                $result.actualState
            } else {
                $result.resources | Should -HaveCount 1
                $result.resources[0].properties
            }
            $state | Should -BeOfType ([System.Collections.IDictionary])
            $state.Count | Should -Be 0
        }

        It 'passes complete oversized input to the executable fallback' -Skip:($Reuse -ne 'true') {
            $resourceType = "Microsoft.DSC.Transitional/$ResourceName"
            $hybridDirectory = Join-Path $TestDrive 'hybrid'
            $null = New-Item -Path $hybridDirectory -ItemType Directory
            Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'psscript.ps1') -Destination $hybridDirectory
            $hybridManifest = Get-Content -LiteralPath (Join-Path $PSScriptRoot $ManifestName) -Raw | ConvertFrom-Json -AsHashtable
            $hybridManifest.version = '99.0.1'
            $hybridManifest | ConvertTo-Json -Depth 20 |
                Set-Content -LiteralPath (Join-Path $hybridDirectory $ManifestName)
            $payload = @{
                getScript = 'param($value) $value -ceq (("x" * 16MB) + "!")'
                input = ('x' * 16MB) + '!'
            } | ConvertTo-Json -Compress
            $payloadPath = Join-Path $TestDrive 'large-input.json'
            Set-Content -LiteralPath $payloadPath -Value $payload -Encoding utf8NoBOM
            $errorPath = Join-Path $TestDrive 'dsc-large-input.log'
            try {
                $env:DSC_RESOURCE_PATH = $hybridDirectory
                $result = dsc resource get -r $resourceType -v '=99.0.1' -f $payloadPath 2>$errorPath | ConvertFrom-Json
                $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorPath -Raw)
            } finally {
                $env:DSC_RESOURCE_PATH = $resourceDirectory
            }
            $result.actualState.output | Should -BeTrue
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

        It 'reports <Diagnostic> with either transport' -ForEach @(
            @{ Operation = 'get'; ScriptText = 'if ('; Diagnostic = 'Script has syntax errors' }
            @{ Operation = 'test'; ScriptText = '"not a boolean"'; Diagnostic = 'Test operation did not return a single boolean value' }
        ) {
            $resourceType = "Microsoft.DSC.Transitional/$ResourceName"
            $errorPath = Join-Path $TestDrive 'dsc-error.log'
            $payload = @{ "${Operation}Script" = $ScriptText } | ConvertTo-Json -Compress
            $output = $payload | dsc resource $Operation -r $resourceType -v '=99.0.0' -f - 2>$errorPath
            $exitCode = $LASTEXITCODE
            $errorLog = Get-Content -LiteralPath $errorPath -Raw
            $exitCode | Should -Be 2 -Because $errorLog
            $output | Should -BeNullOrEmpty
            $errorLog | Should -Match $Diagnostic
        }
    }
}

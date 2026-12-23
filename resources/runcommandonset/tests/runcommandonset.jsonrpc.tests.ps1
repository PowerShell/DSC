# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

Describe 'RunCommandOnSet JSON-RPC operations' {
    BeforeAll {
        function Invoke-RunCommandOnSetRpc {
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
                        resourceType = 'Microsoft.DSC.Transitional/RunCommandOnSet'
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
            $errorLog = Join-Path $TestDrive 'error.log'
            $responses = $requests | ForEach-Object { $_ | ConvertTo-Json -Depth 20 -Compress } |
                runcommandonset jsonrpc 2>$errorLog | ConvertFrom-Json -Depth 30
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorLog -Raw)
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

    BeforeEach {
        $outputPath = Join-Path $TestDrive 'output.txt'
        $command = "'Hello' | Out-File -LiteralPath '$outputPath' -Append"
    }

    AfterEach {
        if (Test-Path -LiteralPath $outputPath) {
            Remove-Item -LiteralPath $outputPath
        }
    }

    It 'gets without running and sets by running the command in one process' {
        $properties = @{ executable = 'pwsh'; arguments = @('-NoProfile', '-Command', $command) }
        $responses = @(Invoke-RunCommandOnSetRpc -Operation @(
            @{ operation = 'get'; properties = $properties }
            @{ operation = 'set'; properties = $properties }
            @{ operation = 'set'; properties = $properties }
        ))

        $responses | Where-Object error | Should -BeNullOrEmpty
        $responses[0].result.executable | Should -BeExactly 'pwsh'
        $responses[0].result.arguments | Should -Be $properties.arguments
        $responses[1].result.executable | Should -BeExactly 'pwsh'
        $responses[1].result.PSObject.Properties.Name | Should -Not -Contain 'exitCode'
        Get-Content -LiteralPath $outputPath | Should -BeExactly @('Hello', 'Hello')
    }

    It 'returns the actual exit code from set' {
        $responses = @(Invoke-RunCommandOnSetRpc -Operation @(
            @{ operation = 'set'; properties = @{ executable = 'pwsh'; arguments = @('-NoProfile', '-Command', 'exit 7') } }
        ))

        $responses[0].result.exitCode | Should -Be 7
    }

    It 'returns operation errors without corrupting subsequent responses' {
        $responses = @(Invoke-RunCommandOnSetRpc -Operation @(
            @{ operation = 'set'; properties = @{ executable = 'dsc-runcommandonset-missing-executable' } }
            @{ operation = 'set'; executionType = 'whatIf'; properties = @{ executable = 'pwsh'; arguments = @('-NoProfile', '-Command', $command) } }
            @{ operation = 'test'; properties = @{ executable = 'pwsh' } }
            @{ operation = 'get'; properties = @{ arguments = @('a') } }
            @{ operation = 'get'; properties = @{ executable = 'pwsh' } }
        ))

        $responses[0].error.code | Should -Be -32000
        $responses[0].error.message | Should -BeLike '*dsc-runcommandonset-missing-executable*'
        foreach ($index in 1..3) {
            $responses[$index].error.code | Should -Be -32602
        }
        $responses[4].result.executable | Should -BeExactly 'pwsh'
        Test-Path -LiteralPath $outputPath | Should -BeFalse
    }
}

Describe 'RunCommandOnSet DSC transport integration with reuse <Reuse>' -ForEach @(
    @{ Reuse = 'true' }
    @{ Reuse = 'false' }
) {
    BeforeAll {
        $previousReuse = $env:DSC_RESOURCE_REUSE
        $previousResourcePath = $env:DSC_RESOURCE_PATH
        $previousRestrictedPath = $env:DSC_RESTRICTED_PATH
        $env:DSC_RESTRICTED_PATH = $null
        $env:DSC_RESOURCE_REUSE = $Reuse
        $resourceDirectory = Join-Path $TestDrive 'resources'
        New-Item -Path $resourceDirectory -ItemType Directory | Out-Null
        $manifestPath = Join-Path $PSScriptRoot '..' 'RunCommandOnSet.dsc.resource.json'
        $manifest = Get-Content -LiteralPath $manifestPath -Raw | ConvertFrom-Json -AsHashtable
        # A uniquely versioned copy prevents discovery from selecting the packaged manifest.
        $manifest.version = '99.0.0'
        # Bound each request so a command that blocks on the protocol stream fails instead of hanging.
        $manifest.jsonrpc.requestTimeoutMS = 30000
        if ($Reuse -eq 'false') {
            # A broken JSON-RPC entry point proves these tests use the executable fallbacks.
            $manifest.jsonrpc.args = @('--dsc-runcommandonset-invalid-jsonrpc-entry-point')
        }
        if ($Reuse -eq 'true') {
            # A JSON-RPC-only manifest proves these tests can't use the executable fallbacks.
            foreach ($operation in 'get', 'set') {
                foreach ($key in 'executable', 'args', 'input') {
                    $manifest[$operation].Remove($key)
                }
            }
        }
        $manifest | ConvertTo-Json -Depth 20 |
            Set-Content -LiteralPath (Join-Path $resourceDirectory 'RunCommandOnSet.dsc.resource.json')
        $env:DSC_RESOURCE_PATH = $resourceDirectory
    }

    BeforeEach {
        $outputPath = Join-Path $TestDrive 'output.txt'
        $command = "'Hello' | Out-File -LiteralPath '$outputPath' -Append"
        $properties = @{ executable = 'pwsh'; arguments = @('-NoProfile', '-Command', $command) }
        $json = $properties | ConvertTo-Json -Compress
        $errorLog = Join-Path $TestDrive 'error.log'
    }

    AfterEach {
        if (Test-Path -LiteralPath $outputPath) {
            Remove-Item -LiteralPath $outputPath
        }
    }

    AfterAll {
        $env:DSC_RESOURCE_REUSE = $previousReuse
        $env:DSC_RESOURCE_PATH = $previousResourcePath
        $env:DSC_RESTRICTED_PATH = $previousRestrictedPath
    }

    It 'supports standalone get and set' {
        $get = dsc resource get -r Microsoft.DSC.Transitional/RunCommandOnSet -v '=99.0.0' -i $json 2>$errorLog |
            ConvertFrom-Json -Depth 20
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorLog -Raw)
        $get.actualState.executable | Should -BeExactly 'pwsh'
        Test-Path -LiteralPath $outputPath | Should -BeFalse

        $set = dsc resource set -r Microsoft.DSC.Transitional/RunCommandOnSet -v '=99.0.0' -i $json 2>$errorLog |
            ConvertFrom-Json -Depth 20
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorLog -Raw)
        $set.afterState.executable | Should -BeExactly 'pwsh'
        $set.changedProperties | Should -BeNullOrEmpty
        Get-Content -LiteralPath $outputPath | Should -BeExactly 'Hello'
    }

    It 'reports a changed exit code from set' {
        $inputJson = @{ executable = 'pwsh'; arguments = @('-NoProfile', '-Command', 'exit 7') } | ConvertTo-Json -Compress
        $set = dsc resource set -r Microsoft.DSC.Transitional/RunCommandOnSet -v '=99.0.0' -i $inputJson 2>$errorLog |
            ConvertFrom-Json -Depth 20
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorLog -Raw)
        $set.afterState.exitCode | Should -Be 7
        $set.changedProperties | Should -Be @('exitCode')
    }

    It 'runs multiple configuration instances' {
        $configuration = @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
            resources = @(
                @{ name = 'first'; type = 'Microsoft.DSC.Transitional/RunCommandOnSet'; requireVersion = '=99.0.0'; properties = $properties }
                @{ name = 'second'; type = 'Microsoft.DSC.Transitional/RunCommandOnSet'; requireVersion = '=99.0.0'; properties = $properties }
            )
        } | ConvertTo-Json -Depth 20
        $set = dsc config set -i $configuration 2>$errorLog | ConvertFrom-Json -Depth 30
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorLog -Raw)
        $set.hadErrors | Should -BeFalse
        $set.results | Should -HaveCount 2
        Get-Content -LiteralPath $outputPath | Should -BeExactly @('Hello', 'Hello')
    }

    It 'does not pass the resource stdin to the command' {
        $inputJson = @{ executable = 'pwsh'; arguments = @('-NoProfile', '-Command', '$input | Measure-Object | ForEach-Object Count | Set-Content -LiteralPath ' + "'$outputPath'") } |
            ConvertTo-Json -Compress
        $null = dsc resource set -r Microsoft.DSC.Transitional/RunCommandOnSet -v '=99.0.0' -i $inputJson 2>$errorLog
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorLog -Raw)
        Get-Content -LiteralPath $outputPath | Should -BeExactly '0'
    }

    It 'rejects configuration what-if without running the command' {
        $configuration = @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
            resources = @(
                @{ name = 'preview'; type = 'Microsoft.DSC.Transitional/RunCommandOnSet'; requireVersion = '=99.0.0'; properties = $properties }
            )
        } | ConvertTo-Json -Depth 20
        $null = dsc config set --what-if -i $configuration 2>$errorLog
        $LASTEXITCODE | Should -Not -Be 0
        Get-Content -LiteralPath $errorLog -Raw | Should -BeLike '*cannot process what-if execution type*does not support what-if*'
        Test-Path -LiteralPath $outputPath | Should -BeFalse
    }

    It 'reports a missing executable as an error' {
        $null = dsc resource set -r Microsoft.DSC.Transitional/RunCommandOnSet -v '=99.0.0' -i '{"executable":"dsc-runcommandonset-missing-executable"}' 2>$errorLog
        $LASTEXITCODE | Should -Not -Be 0
        Get-Content -LiteralPath $errorLog -Raw | Should -BeLike '*dsc-runcommandonset-missing-executable*'
    }
}

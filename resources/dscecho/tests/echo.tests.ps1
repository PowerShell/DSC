# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

Describe 'Echo command and JSON-RPC transports' {
    It 'Runs all configuration operations with resource reuse set to <reuse>' -TestCases @(
        @{ reuse = $true }
        @{ reuse = $false }
    ) {
        param($reuse)

        $configuration = @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
            directives = @{ reuseResources = $reuse }
            resources = @(
                @{ name = 'first'; type = 'Microsoft.DSC.Debug/Echo'; properties = @{ output = 'first' } }
                @{ name = 'second'; type = 'Microsoft.DSC.Debug/Echo'; properties = @{ output = 'second' } }
            )
        } | ConvertTo-Json -Depth 6 -Compress

        $errorPath = Join-Path $TestDrive 'echo.log'
        foreach ($operation in 'get', 'test', 'set', 'export') {
            $output = $configuration | dsc -l trace config $operation -f - -o json 2>$errorPath
            $exitCode = $LASTEXITCODE
            $trace = Get-Content -Raw -Path $errorPath
            $exitCode | Should -Be 0 -Because $trace
            if ($reuse) {
                $trace | Should -Not -Match "Invoking command '[^']*dscecho(?:\.exe)?' with"
            } else {
                $trace | Should -Match "Invoking command '[^']*dscecho(?:\.exe)?' with"
            }

            $result = $output | ConvertFrom-Json
            if ($operation -eq 'export') {
                $result.resources | Should -HaveCount 2
                $result.resources.properties.output | Should -Be @('first', 'second')
            } else {
                $result.hadErrors | Should -BeFalse
                $result.results | Should -HaveCount 2
                if ($operation -eq 'set') {
                    $result.results.result.beforeState.output | Should -Be @('first', 'second')
                    $result.results.result.afterState.output | Should -Be @('first', 'second')
                } else {
                    $result.results.result.actualState.output | Should -Be @('first', 'second')
                    if ($operation -eq 'test') {
                        $result.results.result.inDesiredState | Should -Be @($true, $true)
                    }
                }
            }
        }
    }
}

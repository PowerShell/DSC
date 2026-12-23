# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

Describe 'Echo command and JSON-RPC transports with reuse <reuse>' -ForEach @(
    @{ reuse = $true }
    @{ reuse = $false }
) {
    BeforeAll {
        function Test-JsonRpcReuseAllowed {
            param([string[]]$Messages)

            $prefix = 'resolved settings from all loaded sources: '
            $resolved = @($Messages | Where-Object { $_.StartsWith($prefix) })
            $resolved | Should -HaveCount 1
            $settings = $resolved[0].Substring($prefix.Length) | ConvertFrom-Json
            $settings.resourceReuse.value | Should -BeOfType ([bool])
            $settings.resourceReuse.value
        }
    }

    BeforeEach {
        $previousResourceReuse = $env:DSC_RESOURCE_REUSE
        $previousResourceReuseForbidden = $env:DSC_RESOURCE_REUSE_FORBIDDEN
        $env:DSC_RESOURCE_REUSE = $null
    }

    AfterEach {
        $env:DSC_RESOURCE_REUSE = $previousResourceReuse
        $env:DSC_RESOURCE_REUSE_FORBIDDEN = $previousResourceReuseForbidden
    }

    It 'Runs the <operation> configuration operation' -ForEach @(
        @{ operation = 'get' }
        @{ operation = 'test' }
        @{ operation = 'set' }
        @{ operation = 'export' }
    ) {
        param($operation)

        if ($reuse -and $env:DSC_RESOURCE_REUSE_FORBIDDEN -eq '1') {
            Set-ItResult -Skipped -Because 'Resource reuse is prohibited by the parent DSC invocation.'
            return
        }

        $configuration = @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
            directives = @{ reuseResources = $reuse }
            resources = @(
                @{ name = 'first'; type = 'Microsoft.DSC.Debug/Echo'; properties = @{ output = 'first' } }
                @{ name = 'second'; type = 'Microsoft.DSC.Debug/Echo'; properties = @{ output = 'second' } }
            )
        } | ConvertTo-Json -Depth 6 -Compress

        $errorPath = Join-Path $TestDrive 'echo.log'
        $output = $configuration | dsc -l trace -t json config $operation -f - -o json 2>$errorPath
        $exitCode = $LASTEXITCODE
        $trace = Get-Content -Path $errorPath
        $exitCode | Should -Be 0 -Because ($trace -join "`n")

        $messages = ($trace | ConvertFrom-Json).fields.message
        if ($reuse -and -not (Test-JsonRpcReuseAllowed -Messages $messages)) {
            Set-ItResult -Skipped -Because 'Resource reuse is disabled by DSC settings.'
            return
        }

        if ($reuse) {
            ($messages -join "`n") | Should -Not -Match "Invoking command '[^']*dscecho(?:\.exe)?' with"
        } else {
            ($messages -join "`n") | Should -Match "Invoking command '[^']*dscecho(?:\.exe)?' with"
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

    It 'Invokes Echo set directly' {
        if ($reuse -and $env:DSC_RESOURCE_REUSE_FORBIDDEN -eq '1') {
            Set-ItResult -Skipped -Because 'Resource reuse is prohibited by the parent DSC invocation.'
            return
        }

        if ($reuse) {
            $env:DSC_RESOURCE_REUSE = 'true'
        } else {
            $env:DSC_RESOURCE_REUSE_FORBIDDEN = '1'
        }
        $errorPath = Join-Path $TestDrive 'echo-set.log'
        $output = '{"output":"direct-set"}' |
            dsc -l trace -t json resource set -r 'Microsoft.DSC.Debug/Echo' -f - 2>$errorPath
        $exitCode = $LASTEXITCODE
        $trace = Get-Content -Path $errorPath
        $exitCode | Should -Be 0 -Because ($trace -join "`n")

        $messages = ($trace | ConvertFrom-Json).fields.message
        if ($reuse -and -not (Test-JsonRpcReuseAllowed -Messages $messages)) {
            Set-ItResult -Skipped -Because 'Resource reuse is disabled by DSC settings.'
            return
        }

        if ($reuse) {
            ($messages -join "`n") | Should -Not -Match "Invoking command '[^']*dscecho(?:\.exe)?' with"
        } else {
            ($messages -join "`n") | Should -Match "Invoking command '[^']*dscecho(?:\.exe)?' with"
        }

        $result = $output | ConvertFrom-Json
        $result.afterState.output | Should -BeExactly 'direct-set'
    }
}

# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

BeforeDiscovery {
    $isAdmin = if ($IsWindows) {
        $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
        $principal = [Security.Principal.WindowsPrincipal]$identity
        $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
    }
    else {
        $false
    }
}

Describe 'Windows Update JSON-RPC operations' -Skip:(!$IsWindows) {
    BeforeAll {
        $resourceType = 'Microsoft.Windows/UpdateList'

        function Invoke-UpdateListRpc {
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
                        resourceType = $resourceType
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
            $responses = $requests | ForEach-Object { $_ | ConvertTo-Json -Depth 20 -Compress } |
                wu_dsc jsonrpc 2>$TestDrive\error.log | ConvertFrom-Json -Depth 30
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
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

    It 'exports and gets updates in one process' {
        $export = @(Invoke-UpdateListRpc -Operation @(
            @{ operation = 'export' }
        ))
        $export[0].PSObject.Properties.Name | Should -Not -Contain 'error'
        $export[0].result | Should -HaveCount 1
        $update = @($export[0].result[0].updates)[0]
        if ($null -eq $update) {
            Set-ItResult -Skipped -Because 'no updates are available'
            return
        }

        $responses = @(Invoke-UpdateListRpc -Operation @(
            @{ operation = 'export'; properties = @{ updates = @(@{ id = $update.id }) } }
            @{ operation = 'get'; properties = @{ updates = @(@{ id = $update.id }) } }
        ))

        $responses | Where-Object error | Should -BeNullOrEmpty
        $responses[0].result[0].updates | Should -HaveCount 1
        $responses[0].result[0].updates[0].id | Should -BeExactly $update.id
        $responses[1].result.updates[0].id | Should -BeExactly $update.id
        $responses[1].result.updates[0].title | Should -BeExactly $update.title
    }

    It 'returns operation errors without corrupting subsequent responses' {
        $responses = @(Invoke-UpdateListRpc -Operation @(
            @{ operation = 'get'; properties = @{ updates = @() } }
            @{ operation = 'get'; properties = @{ updates = @(@{ id = [guid]::NewGuid().ToString() }) } }
            @{ operation = 'test'; properties = @{ updates = @(@{ title = 'Update' }) } }
            @{ operation = 'export'; properties = @{ updates = @(@{ id = [guid]::NewGuid().ToString() }) } }
        ))

        $responses[0].error.code | Should -Be -32602
        $responses[1].error.code | Should -Be -32000
        $responses[2].error.code | Should -Be -32602
        foreach ($index in 0..2) {
            $responses[$index].error.message | Should -Not -BeNullOrEmpty
            $responses[$index].PSObject.Properties.Name | Should -Not -Contain 'result'
        }
        $responses[3].result | Should -HaveCount 1
        $responses[3].result[0].updates | Should -BeNullOrEmpty
    }

    It 'previews set for an installed update without whatIf messages' {
        $export = @(Invoke-UpdateListRpc -Operation @(
            @{ operation = 'export'; properties = @{ updates = @(@{ isInstalled = $true }) } }
        ))
        $update = @($export[0].result[0].updates)[0]
        if ($null -eq $update) {
            Set-ItResult -Skipped -Because 'no installed updates are available'
            return
        }

        $responses = @(Invoke-UpdateListRpc -Operation @(
            @{ operation = 'set'; executionType = 'whatIf'; properties = @{ updates = @(@{ id = $update.id }) } }
        ))

        $responses | Where-Object error | Should -BeNullOrEmpty
        $responses[0].result.updates[0].id | Should -BeExactly $update.id
        $responses[0].result.updates[0].isInstalled | Should -BeTrue
        $responses[0].result.updates[0]._metadata | Should -BeNullOrEmpty
    }

    It 'previews installing an uninstalled update without installing it' -Skip:(!$isAdmin) {
        $export = @(Invoke-UpdateListRpc -Operation @(
            @{ operation = 'export'; properties = @{ updates = @(@{ isInstalled = $false }) } }
        ))
        $update = @($export[0].result[0].updates)[0]
        if ($null -eq $update) {
            Set-ItResult -Skipped -Because 'no uninstalled updates are available'
            return
        }

        $properties = @{ updates = @(@{ id = $update.id }) }
        $responses = @(Invoke-UpdateListRpc -Operation @(
            @{ operation = 'set'; executionType = 'whatIf'; properties = $properties }
            @{ operation = 'get'; properties = $properties }
        ))

        $responses | Where-Object error | Should -BeNullOrEmpty
        $responses[0].result.updates[0].id | Should -BeExactly $update.id
        $responses[0].result.updates[0].isInstalled | Should -BeTrue
        $responses[0].result.updates[0]._metadata.whatIf | Should -Contain "Would install update '$($update.title)'"
        $responses[1].result.updates[0].isInstalled | Should -BeFalse
    }
}

Describe 'Windows Update DSC transport integration with reuse <Reuse>' -Skip:(!$IsWindows) -ForEach @(
    @{ Reuse = 'true' }
    @{ Reuse = 'false' }
) {
    BeforeAll {
        $resourceType = 'Microsoft.Windows/UpdateList'
        $previousReuse = $env:DSC_RESOURCE_REUSE
        $previousResourcePath = $env:DSC_RESOURCE_PATH
        $previousRestrictedPath = $env:DSC_RESTRICTED_PATH
        # DSC_RESTRICTED_PATH takes precedence over DSC_RESOURCE_PATH.
        $env:DSC_RESTRICTED_PATH = $null
        $env:DSC_RESOURCE_REUSE = $Reuse
        $resourceDirectory = Join-Path $TestDrive 'resources'
        New-Item -Path $resourceDirectory -ItemType Directory | Out-Null
        $manifestPath = Join-Path $PSScriptRoot '..\windowsupdate.dsc.resource.json'
        $manifest = Get-Content -LiteralPath $manifestPath -Raw | ConvertFrom-Json -AsHashtable
        # The installed manifest is always discovered, so pin a unique version to select this copy.
        $version = '99.0.0'
        $manifest.version = $version
        if ($Reuse -eq 'true') {
            # A JSON-RPC-only manifest proves these tests can't use the executable fallbacks.
            foreach ($operation in 'get', 'set', 'export') {
                $manifest[$operation].Remove('executable')
                $manifest[$operation].Remove('args')
                $manifest[$operation].Remove('input')
            }
        }
        $manifest | ConvertTo-Json -Depth 30 |
            Set-Content -LiteralPath (Join-Path $resourceDirectory 'windowsupdate.dsc.resource.json')
        $env:DSC_RESOURCE_PATH = $resourceDirectory

        $installed = '{"updates":[{"isInstalled":true}]}' |
            dsc resource export -r $resourceType -v "=$version" -f - 2>$TestDrive\error.log | ConvertFrom-Json -Depth 30
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
        $installedUpdate = @($installed.resources[0].properties.updates)[0]
    }

    AfterAll {
        $env:DSC_RESOURCE_REUSE = $previousReuse
        $env:DSC_RESOURCE_PATH = $previousResourcePath
        $env:DSC_RESTRICTED_PATH = $previousRestrictedPath
    }

    It 'supports export, get, and synthetic test' {
        $export = dsc resource export -r $resourceType -v "=$version" 2>$TestDrive\error.log | ConvertFrom-Json -Depth 30
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
        $export.resources | Should -HaveCount 1
        $update = @($export.resources[0].properties.updates)[0]
        if ($null -eq $update) {
            Set-ItResult -Skipped -Because 'no updates are available'
            return
        }

        $json = @{ updates = @(@{ id = $update.id }) } | ConvertTo-Json -Depth 10 -Compress
        $get = dsc resource get -r $resourceType -v "=$version" -i $json 2>$TestDrive\error.log | ConvertFrom-Json -Depth 30
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
        $get.actualState.updates[0].id | Should -BeExactly $update.id

        $test = dsc resource test -r $resourceType -v "=$version" -i $json 2>$TestDrive\error.log | ConvertFrom-Json -Depth 30
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
        $test.inDesiredState | Should -BeTrue
    }

    It 'supports configuration what-if for an installed update' -Skip:(!$isAdmin) {
        if ($null -eq $installedUpdate) {
            Set-ItResult -Skipped -Because 'no installed updates are available'
            return
        }

        $configuration = @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
            resources = @(
                @{
                    name = 'update'
                    type = $resourceType
                    requireVersion = "=$version"
                    properties = @{ updates = @(@{ id = $installedUpdate.id }) }
                }
            )
        } | ConvertTo-Json -Depth 20 -Compress

        $preview = dsc config set --what-if -i $configuration 2>$TestDrive\error.log | ConvertFrom-Json -Depth 30
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
        $preview.hadErrors | Should -BeFalse
        $preview.results[0].result.afterState.updates[0].id | Should -BeExactly $installedUpdate.id
        $preview.results[0].result.afterState.updates[0].isInstalled | Should -BeTrue
    }

    It 'supports resource set what-if for an installed update' -Skip:(!$isAdmin) {
        if ($null -eq $installedUpdate) {
            Set-ItResult -Skipped -Because 'no installed updates are available'
            return
        }

        $json = @{ updates = @(@{ id = $installedUpdate.id }) } | ConvertTo-Json -Depth 10 -Compress
        $preview = dsc resource set --what-if -r $resourceType -v "=$version" -i $json 2>$TestDrive\error.log |
            ConvertFrom-Json -Depth 30
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $TestDrive\error.log -Raw)
        $preview.afterState.updates[0].id | Should -BeExactly $installedUpdate.id
        $preview.afterState.updates[0].isInstalled | Should -BeTrue
    }
}

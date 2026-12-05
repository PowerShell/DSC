# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

Describe 'OCI RegistryList get' {
    BeforeDiscovery {
        function Test-IsolatedMachineSettings {
            $IsWindows
        }
        $canIsolateMachineSettings = Test-IsolatedMachineSettings
    }
    BeforeEach {
        $previousHome = $env:HOME
        $previousLocal = $env:LOCALAPPDATA
        $previousResourcePath = $env:DSC_RESOURCE_PATH
        $previousMachine = $env:ProgramData
        $env:HOME = $TestDrive
        $env:LOCALAPPDATA = $TestDrive
        $env:ProgramData = Join-Path $TestDrive ([guid]::NewGuid().ToString())
        $env:DSC_RESOURCE_PATH = Join-Path $TestDrive manifests
        New-Item -ItemType Directory -Path $env:DSC_RESOURCE_PATH -Force | Out-Null
        Copy-Item "$PSScriptRoot\..\registrylist.dsc.resource.json" $env:DSC_RESOURCE_PATH
    }
    AfterEach {
        $env:HOME = $previousHome
        $env:LOCALAPPDATA = $previousLocal
        $env:DSC_RESOURCE_PATH = $previousResourcePath
        $env:ProgramData = $previousMachine
    }
    It 'returns an empty currentUser preference when no settings file exists' {
        $result = '{}' | dsc resource get -r Microsoft.Registry.OpenContainerInitiative/RegistryList -f - 2>$TestDrive\error.log
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $TestDrive\error.log)
        $state = ($result | ConvertFrom-Json).actualState
        $state.scope | Should -BeExactly currentUser
        $state.policy | Should -BeFalse
        $state.registries | Should -HaveCount 0
    }
    It 'rejects currentUser policy' {
        '{"policy":true}' | dsc resource get -r Microsoft.Registry.OpenContainerInitiative/RegistryList -f - 2>$TestDrive\error.log
        $LASTEXITCODE | Should -Not -Be 0
    }
    It 'rejects untrusted redirected allUsers files before parsing with policy <Policy>' -ForEach @(
        @{ Policy = $false }
        @{ Policy = $true }
    ) -Skip:(-not $canIsolateMachineSettings) {
        $folder = Join-Path $env:ProgramData dsc
        New-Item -ItemType Directory -Path $folder -Force | Out-Null
        $suffix = if ($Policy) { 'policy' } else { 'settings' }
        '{invalid-machine-settings' |
            Set-Content -LiteralPath (Join-Path $folder "Microsoft.Registry.OpenContainerInitaitive.$suffix.json")
        $inputJson = @{ scope = 'allUsers'; policy = $Policy } | ConvertTo-Json
        $result = $inputJson | dsc resource get -r Microsoft.Registry.OpenContainerInitiative/RegistryList -f - 2>$TestDrive\error.log
        $LASTEXITCODE | Should -Not -Be 0
        $diagnostics = Get-Content -Raw $TestDrive/error.log
        $diagnostics | Should -Match 'must be owned and writable only by administrators'
        $diagnostics | Should -Not -Match 'Invalid registry settings file'
        $messages = @(
            '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"hostServices":["secret.get"]}}'
            '{"jsonrpc":"2.0","id":2,"method":"dsc_invoke","params":{"operation":"discover"}}'
            '{"jsonrpc":"2.0","id":3,"method":"shutdown"}'
            '{"jsonrpc":"2.0","method":"exit"}'
        )
        $responses = ($messages -join "`n") | oci_registry discover 2>$TestDrive/extension-error.log |
            ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $TestDrive/extension-error.log)
        @($responses | Where-Object method -EQ 'secret.get') | Should -HaveCount 0
        ($responses | Where-Object id -EQ 2).error.message | Should -Match 'must be owned and writable only by administrators'
    }
}

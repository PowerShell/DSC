# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

Describe 'OCI Registry get' {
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
        Copy-Item "$PSScriptRoot\..\oci_registry.dsc.resource.json" $env:DSC_RESOURCE_PATH
    }
    AfterEach {
        $env:HOME = $previousHome
        $env:LOCALAPPDATA = $previousLocal
        $env:DSC_RESOURCE_PATH = $previousResourcePath
        $env:ProgramData = $previousMachine
    }
    It 'returns the default currentUser registry without writing settings' {
        $result = '{}' | dsc resource get -r Microsoft.Registry.OpenContainerInitiative/Registry -f - 2>$TestDrive\error.log
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $TestDrive\error.log)
        $state = ($result | ConvertFrom-Json).actualState
        $state.scope | Should -BeExactly currentUser
        $state.policy | Should -BeFalse
        $registries = ($result | ConvertFrom-Json -AsHashtable).actualState.registries
        $registries.Count | Should -Be 1
        $registries['Microsoft'].location | Should -BeExactly 'orasdscartifacts.azurecr.io'
        $registries['Microsoft'].ContainsKey('authentication') | Should -BeFalse
        $folder = if ($IsWindows) { 'dsc' } else { '.dsc' }
        Join-Path $TestDrive "$folder\Microsoft.Registry.OpenContainerInitaitive.settings.json" |
            Should -Not -Exist
    }
    It 'rejects currentUser policy' {
        '{"policy":true}' | dsc resource get -r Microsoft.Registry.OpenContainerInitiative/Registry -f - 2>$TestDrive\error.log
        $LASTEXITCODE | Should -Not -Be 0
    }
    It 'reuses discovery across processes and revalidates on forced refresh' -Skip:(-not $canIsolateMachineSettings) {
        $previousAppData = $env:APPDATA
        $previousRefresh = $env:DSC_OCI_DISCOVERY_REFRESH
        $listener = [System.Net.Sockets.TcpListener]::new([System.Net.IPAddress]::Loopback, 0)
        $job = $null
        try {
            $env:APPDATA = $TestDrive
            $listener.Start()
            $location = "http://127.0.0.1:$($listener.LocalEndpoint.Port)"
            $requests = [System.Collections.Concurrent.ConcurrentQueue[string]]::new()
            $job = Start-ThreadJob -ArgumentList $listener, $requests -ScriptBlock {
                param($Listener, $Requests)
                try {
                    while ($Listener.Server.IsBound) {
                        if (-not $Listener.Pending()) {
                            Start-Sleep -Milliseconds 10
                            continue
                        }
                        $client = $Listener.AcceptTcpClient()
                        try {
                            $client.ReceiveTimeout = 5000
                            $stream = $client.GetStream()
                            $reader = [System.IO.StreamReader]::new($stream)
                            $Requests.Enqueue($reader.ReadLine())
                            do { $header = $reader.ReadLine() } while ($header)
                            $body = '{"repositories":[]}'
                            $response = "HTTP/1.1 200 OK`r`nConnection: close`r`nContent-Length: $($body.Length)`r`n`r`n$body"
                            $stream.Write([System.Text.Encoding]::ASCII.GetBytes($response))
                        }
                        finally {
                            $client.Dispose()
                        }
                    }
                }
                catch [System.Net.Sockets.SocketException] {
                    if ($Listener.Server.IsBound) { throw }
                }
            }
            $folder = Join-Path $TestDrive $(if ($IsWindows) { 'dsc' } else { '.dsc' })
            New-Item -ItemType Directory -Path $folder -Force | Out-Null
            @{ registries = @{ loopback = @{ location = $location; retries = 0 } } } |
                ConvertTo-Json -Depth 6 |
                Set-Content -LiteralPath (Join-Path $folder 'Microsoft.Registry.OpenContainerInitaitive.settings.json')
            $messages = @(
                '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}'
                '{"jsonrpc":"2.0","id":2,"method":"dsc_invoke","params":{"operation":"discover"}}'
                '{"jsonrpc":"2.0","id":3,"method":"shutdown"}'
                '{"jsonrpc":"2.0","method":"exit"}'
            ) -join "`n"
            foreach ($run in @(@{ Refresh = '0'; Count = 1 }, @{ Refresh = '0'; Count = 1 }, @{ Refresh = '1'; Count = 2 })) {
                $env:DSC_OCI_DISCOVERY_REFRESH = $run.Refresh
                $responses = $messages | oci_registry discover 2>$TestDrive/cache-error.log | ConvertFrom-Json -AsHashtable
                $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $TestDrive/cache-error.log)
                Get-Content -Raw $TestDrive/cache-error.log | Should -BeNullOrEmpty
                ($responses | Where-Object id -EQ 2).ContainsKey('result') | Should -BeTrue
                @($requests.ToArray() | Where-Object { $_ -like 'GET /v2/_catalog?*' }) |
                    Should -HaveCount $run.Count
            }
        }
        finally {
            $listener.Stop()
            if ($job) {
                Remove-Job -Job $job -Force
            }
            $env:APPDATA = $previousAppData
            $env:DSC_OCI_DISCOVERY_REFRESH = $previousRefresh
        }
    }
    It 'checks the same machine permissions for set and preview with absent policy <Policy>' -ForEach @(
        @{ Policy = $false }
        @{ Policy = $true }
    ) -Skip:(-not $canIsolateMachineSettings) {
        $folder = Join-Path $env:ProgramData dsc
        New-Item -ItemType Directory -Path $folder -Force | Out-Null
        $suffix = if ($Policy) { 'policy' } else { 'settings' }
        $settingsPath = Join-Path $folder "Microsoft.Registry.OpenContainerInitaitive.$suffix.json"
        $properties = @{ scope = 'allUsers'; policy = $Policy; registries = @{} }
        $inputJson = $properties | ConvertTo-Json
        oci_registry set --input $inputJson 2>$TestDrive/error.log | Out-Null
        $LASTEXITCODE | Should -Be 3
        $setError = Get-Content -LiteralPath $TestDrive/error.log -Raw
        $setError | Should -Match 'requires administrator privileges|must be owned and writable only by administrators'
        oci_registry set --input $inputJson --what-if 2>$TestDrive/error.log | Out-Null
        $LASTEXITCODE | Should -Be 3
        Get-Content -LiteralPath $TestDrive/error.log -Raw | Should -BeExactly $setError
        $configuration = @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
            resources = @(@{
                name = 'Registries'; type = 'Microsoft.Registry.OpenContainerInitiative/Registry'
                properties = $properties
            })
        } | ConvertTo-Json -Depth 10
        $configuration | dsc config set --what-if -f - 2>$TestDrive/error.log | Out-Null
        $LASTEXITCODE | Should -Not -Be 0
        Get-Content -LiteralPath $TestDrive/error.log -Raw |
            Should -Match 'requires administrator privileges|must be owned and writable only by administrators'
        $settingsPath | Should -Not -Exist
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
        $result = $inputJson | dsc resource get -r Microsoft.Registry.OpenContainerInitiative/Registry -f - 2>$TestDrive\error.log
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

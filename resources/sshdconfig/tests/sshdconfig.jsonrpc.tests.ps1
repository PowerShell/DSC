# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

BeforeDiscovery {
    # The resources validate configurations with `sshd -T`, which requires a loadable host key.
    # Probe with a generated key so the tests only run where sshd can validate a test-owned file.
    $canValidate = $false
    $sshd = Get-Command sshd -CommandType Application -ErrorAction Ignore | Select-Object -First 1
    $sshKeygen = Get-Command ssh-keygen -CommandType Application -ErrorAction Ignore | Select-Object -First 1
    if ($null -ne $sshd -and $null -ne $sshKeygen) {
        $probeDirectory = Join-Path ([System.IO.Path]::GetTempPath()) "sshdconfig-jsonrpc-$([guid]::NewGuid())"
        New-Item -Path $probeDirectory -ItemType Directory | Out-Null
        try {
            $probeKey = Join-Path $probeDirectory 'hostkey'
            $probeConfig = Join-Path $probeDirectory 'sshd_config'
            & $sshKeygen.Source -q -t ed25519 -N '' -f $probeKey 2>&1 | Out-Null
            Set-Content -LiteralPath $probeConfig -Value "HostKey `"$probeKey`""
            & $sshd.Source -T -f $probeConfig 2>&1 | Out-Null
            $canValidate = $LASTEXITCODE -eq 0
        }
        finally {
            Remove-Item -LiteralPath $probeDirectory -Recurse -Force -ErrorAction Ignore
        }
    }
}

Describe 'sshdconfig JSON-RPC operations' -Skip:(!$canValidate) {
    BeforeAll {
        $hostKey = Join-Path $TestDrive 'hostkey'
        ssh-keygen -q -t ed25519 -N '' -f $hostKey 2>&1 | Out-Null

        function Invoke-SshdConfigRpc {
            param([hashtable[]]$Operation)

            $requests = @(
                @{
                    jsonrpc = '2.0'
                    id = 0
                    method = 'initialize'
                    params = @{ protocolVersions = @(1) }
                }
                for ($index = 0; $index -lt $Operation.Count; $index++) {
                    $parameters = @{ executionType = 'actual' }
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
                sshdconfig jsonrpc 2>$errorLog | ConvertFrom-Json -Depth 30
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
        $configPath = Join-Path $TestDrive 'sshd_config'
        Set-Content -LiteralPath $configPath -Value @(
            "HostKey `"$hostKey`""
            'Port 22'
            'Subsystem sftp /usr/lib/sftp-server'
        )
    }

    It 'returns the schema for the Windows resource' {
        $expected = sshdconfig schema -s windows-global | ConvertFrom-Json -Depth 30 | ConvertTo-Json -Depth 30 -Compress
        $response = Invoke-SshdConfigRpc -Operation @(
            @{ operation = 'schema'; resourceType = 'Microsoft.OpenSSH.SSHD/Windows' }
        )
        $response.result | ConvertTo-Json -Depth 30 -Compress | Should -BeExactly $expected
    }

    It 'gets, previews, sets, and exports subsystems in one process' {
        $subsystem = @{ sshd_config_filepath = $configPath; subsystem = @{ name = 'test'; value = '/usr/bin/test' } }
        $responses = Invoke-SshdConfigRpc -Operation @(
            @{ operation = 'get'; resourceType = 'Microsoft.OpenSSH.SSHD/Subsystem'; properties = $subsystem }
            @{
                operation = 'set'
                executionType = 'whatIf'
                resourceType = 'Microsoft.OpenSSH.SSHD/SubsystemList'
                properties = @{ sshd_config_filepath = $configPath; subsystem = @($subsystem.subsystem) }
            }
            @{ operation = 'set'; resourceType = 'Microsoft.OpenSSH.SSHD/Subsystem'; properties = $subsystem }
            @{ operation = 'get'; resourceType = 'Microsoft.OpenSSH.SSHD/Subsystem'; properties = $subsystem }
            @{
                operation = 'export'
                resourceType = 'Microsoft.OpenSSH.SSHD/sshd_config'
                properties = @{ sshd_config_filepath = $configPath }
            }
        )

        $responses[0].result._exist | Should -BeFalse
        $responses[1].result.subsystem.name | Should -Be @('sftp', 'test')
        $responses[2].PSObject.Properties.Name | Should -Contain 'result'
        $responses[2].result | Should -BeNullOrEmpty
        $responses[3].result._exist | Should -BeTrue
        $responses[4].result | Should -HaveCount 1
        $responses[4].result[0].sshd_config_filepath | Should -BeExactly $configPath
        $responses[4].result[0].subsystem.name | Should -Be @('sftp', 'test')
        Get-Content -LiteralPath $configPath | Should -Contain 'subsystem test /usr/bin/test'
    }

    It 'previews changes without modifying the file' {
        $original = Get-Content -LiteralPath $configPath -Raw
        $response = Invoke-SshdConfigRpc -Operation @(
            @{
                operation = 'set'
                executionType = 'whatIf'
                resourceType = 'Microsoft.OpenSSH.SSHD/sshd_config'
                properties = @{ sshd_config_filepath = $configPath; port = 2222 }
            }
        )

        $response.result.port | Should -Be 2222
        Get-Content -LiteralPath $configPath -Raw | Should -BeExactly $original
    }

    It 'returns operation errors without corrupting subsequent responses' {
        $responses = Invoke-SshdConfigRpc -Operation @(
            @{ operation = 'export'; resourceType = 'Microsoft.OpenSSH.SSHD/Subsystem'; properties = @{} }
            @{
                operation = 'set'
                resourceType = 'Microsoft.OpenSSH.SSHD/Subsystem'
                properties = @{ sshd_config_filepath = $configPath; subsystem = @{ value = '/usr/bin/test' } }
            }
            @{
                operation = 'get'
                resourceType = 'Microsoft.OpenSSH.SSHD/SubsystemList'
                properties = @{ sshd_config_filepath = $configPath; subsystem = @() }
            }
        )

        $responses[0].error.code | Should -Be -32602
        $responses[1].error.code | Should -Be -32000
        $responses[1].error.message | Should -Not -BeNullOrEmpty
        $responses[2].result.subsystem.name | Should -Be 'sftp'
    }
}

Describe 'sshdconfig DSC transport integration with reuse <Reuse>' -Skip:(!$canValidate) -ForEach @(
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
        foreach ($manifestPath in Get-ChildItem -Path (Join-Path $PSScriptRoot '..') -Filter '*.dsc.resource.json') {
            $manifest = Get-Content -LiteralPath $manifestPath.FullName -Raw | ConvertFrom-Json -AsHashtable
            # A unique version prevents discovery from selecting the manifests installed beside dsc.
            $manifest.version = '99.0.0'
            if ($Reuse -eq 'true') {
                # JSON-RPC-only manifests prove these tests can't use the executable fallbacks.
                foreach ($operation in 'get', 'set', 'export') {
                    if ($manifest.ContainsKey($operation)) {
                        $manifest[$operation].Remove('executable')
                        $manifest[$operation].Remove('args')
                    }
                }
                if ($manifest.schema.ContainsKey('command')) {
                    $manifest.schema.command = @{}
                }
            }
            $manifest | ConvertTo-Json -Depth 20 |
                Set-Content -LiteralPath (Join-Path $resourceDirectory $manifestPath.Name)
        }
        $env:DSC_RESOURCE_PATH = $resourceDirectory

        $hostKey = Join-Path $TestDrive 'hostkey'
        ssh-keygen -q -t ed25519 -N '' -f $hostKey 2>&1 | Out-Null
        $errorLog = Join-Path $TestDrive 'error.log'
        $version = '=99.0.0'
    }

    BeforeEach {
        $configPath = Join-Path $TestDrive 'sshd_config'
        Set-Content -LiteralPath $configPath -Value @(
            "HostKey `"$hostKey`""
            'Port 22'
            'Subsystem sftp /usr/lib/sftp-server'
        )
        $json = @{
            sshd_config_filepath = $configPath
            subsystem = @{ name = 'test'; value = '/usr/bin/test' }
        } | ConvertTo-Json -Compress
    }

    AfterAll {
        $env:DSC_RESOURCE_REUSE = $previousReuse
        $env:DSC_RESOURCE_PATH = $previousResourcePath
        $env:DSC_RESTRICTED_PATH = $previousRestrictedPath
    }

    It 'supports set, synthetic test, and get for Subsystem' {
        $set = dsc resource set -r Microsoft.OpenSSH.SSHD/Subsystem -v $version -i $json 2>$errorLog | ConvertFrom-Json -Depth 20
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorLog -Raw)
        $set.beforeState._exist | Should -BeFalse
        $set.afterState._exist | Should -BeTrue

        $test = dsc resource test -r Microsoft.OpenSSH.SSHD/Subsystem -v $version -i $json 2>$errorLog | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorLog -Raw)
        $test.inDesiredState | Should -BeTrue

        $get = dsc resource get -r Microsoft.OpenSSH.SSHD/Subsystem -v $version -i $json 2>$errorLog | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorLog -Raw)
        $get.actualState._exist | Should -BeTrue
    }

    It 'supports set and get for sshd_config' {
        $desired = @{ sshd_config_filepath = $configPath; port = 2222; _includeDefaults = $false } | ConvertTo-Json -Compress
        $set = dsc resource set -r Microsoft.OpenSSH.SSHD/sshd_config -v $version -i $desired 2>$errorLog |
            ConvertFrom-Json -Depth 20
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorLog -Raw)
        $set.beforeState.port | Should -Be 22
        $set.afterState.port | Should -Be 2222
        Get-Content -LiteralPath $configPath | Should -Contain 'port 2222'

        $filter = @{ sshd_config_filepath = $configPath; _includeDefaults = $false } | ConvertTo-Json -Compress
        $get = dsc resource get -r Microsoft.OpenSSH.SSHD/sshd_config -v $version -i $filter 2>$errorLog |
            ConvertFrom-Json -Depth 20
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorLog -Raw)
        $get.actualState.port | Should -Be 2222
        $get.actualState.subsystem.name | Should -Be 'sftp'
    }

    It 'supports export for sshd_config' {
        $inputJson = @{ sshd_config_filepath = $configPath } | ConvertTo-Json -Compress
        $export = dsc resource export -r Microsoft.OpenSSH.SSHD/sshd_config -v $version -i $inputJson 2>$errorLog |
            ConvertFrom-Json -Depth 20
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorLog -Raw)
        $export.resources | Should -HaveCount 1
        $export.resources[0].properties.subsystem.name | Should -Be 'sftp'
    }
}

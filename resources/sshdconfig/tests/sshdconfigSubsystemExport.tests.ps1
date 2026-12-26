# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

BeforeDiscovery {
    if ($IsWindows) {
        $identity = [System.Security.Principal.WindowsIdentity]::GetCurrent()
        $principal = [System.Security.Principal.WindowsPrincipal]::new($identity)
        $isElevated = $principal.IsInRole([System.Security.Principal.WindowsBuiltInRole]::Administrator)
    }
    else {
        $isElevated = (id -u) -eq 0
    }

    $sshdExists = ($null -ne (Get-Command sshd -CommandType Application -ErrorAction Ignore))
    $skipTest = !$isElevated -or !$sshdExists
}

Describe 'Subsystem and SubsystemList export tests' -Skip:($skipTest) {
    BeforeAll {
        $TestDir = Join-Path $TestDrive 'sshd_export_test'
        New-Item -Path $TestDir -ItemType Directory -Force | Out-Null

        $script:ConfigPath = Join-Path $TestDir 'sshd_config'
        $script:EmptyConfigPath = Join-Path $TestDir 'sshd_config_no_subsystem'
        $script:PowerShellSubsystem = 'c:/progra~1/powershell/7/pwsh.exe -sshs -NoLogo'

        Set-Content -Path $script:ConfigPath -Value @"
Port 22
Subsystem sftp sftp-server.exe
Subsystem powershell $script:PowerShellSubsystem
Subsystem shell2 /usr/bin/shell2
PasswordAuthentication yes
"@
        Set-Content -Path $script:EmptyConfigPath -Value @"
Port 22
PasswordAuthentication yes
"@

        function Export-SshdResource {
            param(
                [Parameter(Mandatory)]
                [string]$Resource,
                [Parameter(Mandatory)]
                [hashtable]$Filter
            )

            $json = $Filter | ConvertTo-Json -Depth 5 -Compress
            $out = $json | dsc resource export -r $Resource -f - 2>"$TestDrive/error.log"
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw -Path "$TestDrive/error.log")
            $out | ConvertFrom-Json -Depth 10
        }
    }

    Context 'Microsoft.OpenSSH.SSHD/Subsystem' {
        It 'Declares the export capability' {
            $resource = dsc resource list 'Microsoft.OpenSSH.SSHD/Subsystem' | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0
            $resource.capabilities | Should -Contain 'export'
        }

        It 'Exports one instance per subsystem entry' {
            $out = Export-SshdResource -Resource 'Microsoft.OpenSSH.SSHD/Subsystem' -Filter @{
                sshd_config_filepath = $script:ConfigPath
            }

            $out.resources.Count | Should -Be 3
            $out.resources.type | Sort-Object -Unique | Should -BeExactly 'Microsoft.OpenSSH.SSHD/Subsystem'
            $out.resources.properties.subsystem.name | Should -Be @('sftp', 'powershell', 'shell2')
            $out.resources[0].properties.subsystem.value | Should -BeExactly 'sftp-server.exe'
            $out.resources[1].properties.subsystem.value | Should -BeExactly $script:PowerShellSubsystem
            foreach ($instance in $out.resources) {
                $instance.properties._exist | Should -BeTrue
                $instance.properties.sshd_config_filepath | Should -BeExactly $script:ConfigPath
                # Only the subsystem keyword is exported, not the other settings in the file
                $instance.properties.psobject.properties.name | Should -Not -Contain 'port'
                $instance.properties.psobject.properties.name | Should -Not -Contain 'passwordauthentication'
            }
        }

        It "Filters by subsystem name '<name>'" -TestCases @(
            @{ name = 'sftp'; expected = @('sftp') }
            @{ name = '*shell*'; expected = @('powershell', 'shell2') }
            @{ name = 's*'; expected = @('sftp', 'shell2') }
            @{ name = '*'; expected = @('sftp', 'powershell', 'shell2') }
        ) {
            param($name, $expected)

            $out = Export-SshdResource -Resource 'Microsoft.OpenSSH.SSHD/Subsystem' -Filter @{
                sshd_config_filepath = $script:ConfigPath
                subsystem            = @{ name = $name }
            }

            $out.resources.Count | Should -Be $expected.Count
            $out.resources.properties.subsystem.name | Should -Be $expected
        }

        It 'Filters by subsystem name and value' {
            $out = Export-SshdResource -Resource 'Microsoft.OpenSSH.SSHD/Subsystem' -Filter @{
                sshd_config_filepath = $script:ConfigPath
                subsystem            = @{ name = '*'; value = '/usr/bin/shell2' }
            }

            $out.resources.Count | Should -Be 1
            $out.resources[0].properties.subsystem.name | Should -BeExactly 'shell2'
        }

        It 'Returns no instances when the filter does not match' {
            $out = Export-SshdResource -Resource 'Microsoft.OpenSSH.SSHD/Subsystem' -Filter @{
                sshd_config_filepath = $script:ConfigPath
                subsystem            = @{ name = 'doesnotexist' }
            }

            $out.resources.Count | Should -Be 0
        }

        It 'Returns no instances when the file does not define a subsystem' {
            $out = Export-SshdResource -Resource 'Microsoft.OpenSSH.SSHD/Subsystem' -Filter @{
                sshd_config_filepath = $script:EmptyConfigPath
            }

            $out.resources.Count | Should -Be 0
        }

        It 'Exports instances that can be used as input for get' {
            $out = Export-SshdResource -Resource 'Microsoft.OpenSSH.SSHD/Subsystem' -Filter @{
                sshd_config_filepath = $script:ConfigPath
                subsystem            = @{ name = 'powershell' }
            }

            $instance = $out.resources[0].properties | ConvertTo-Json -Depth 5 -Compress
            $get = $instance | dsc resource get -r Microsoft.OpenSSH.SSHD/Subsystem -f - 2>"$TestDrive/error.log" | ConvertFrom-Json -Depth 10
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw -Path "$TestDrive/error.log")
            $get.actualState._exist | Should -BeTrue
            $get.actualState.subsystem.name | Should -BeExactly 'powershell'
            $get.actualState.subsystem.value | Should -BeExactly $script:PowerShellSubsystem
        }

        It 'Exports from a configuration document' {
            $yaml = @"
`$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
resources:
- name: subsystems
  type: Microsoft.OpenSSH.SSHD/Subsystem
  properties:
    sshd_config_filepath: $script:ConfigPath
"@
            $out = dsc config export -i $yaml 2>"$TestDrive/error.log" | ConvertFrom-Json -Depth 10
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw -Path "$TestDrive/error.log")
            $out.resources.Count | Should -Be 3
            $out.resources.properties.subsystem.name | Should -Be @('sftp', 'powershell', 'shell2')
        }
    }

    Context 'Microsoft.OpenSSH.SSHD/SubsystemList' {
        It 'Declares the export capability' {
            $resource = dsc resource list 'Microsoft.OpenSSH.SSHD/SubsystemList' | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0
            $resource.capabilities | Should -Contain 'export'
        }

        It 'Exports a single instance containing every subsystem entry' {
            $out = Export-SshdResource -Resource 'Microsoft.OpenSSH.SSHD/SubsystemList' -Filter @{
                sshd_config_filepath = $script:ConfigPath
            }

            $out.resources.Count | Should -Be 1
            $out.resources[0].type | Should -BeExactly 'Microsoft.OpenSSH.SSHD/SubsystemList'
            $properties = $out.resources[0].properties
            $properties.sshd_config_filepath | Should -BeExactly $script:ConfigPath
            $properties.subsystem.Count | Should -Be 3
            $properties.subsystem.name | Should -Be @('sftp', 'powershell', 'shell2')
            $properties.subsystem[1].value | Should -BeExactly $script:PowerShellSubsystem
            $properties.psobject.properties.name | Should -Not -Contain 'port'
            $properties.psobject.properties.name | Should -Not -Contain '_exist'
        }

        It 'Filters the entries in the list by subsystem name' {
            $out = Export-SshdResource -Resource 'Microsoft.OpenSSH.SSHD/SubsystemList' -Filter @{
                sshd_config_filepath = $script:ConfigPath
                subsystem            = @(
                    @{ name = 'sftp' }
                    @{ name = 'shell*' }
                )
            }

            $out.resources.Count | Should -Be 1
            $out.resources[0].properties.subsystem.name | Should -Be @('sftp', 'shell2')
        }

        It 'Exports an empty list when the file does not define a subsystem' {
            $out = Export-SshdResource -Resource 'Microsoft.OpenSSH.SSHD/SubsystemList' -Filter @{
                sshd_config_filepath = $script:EmptyConfigPath
            }

            $out.resources.Count | Should -Be 1
            @($out.resources[0].properties.subsystem).Count | Should -Be 0
        }

        It 'Exports an instance that is in the desired state when tested' {
            $out = Export-SshdResource -Resource 'Microsoft.OpenSSH.SSHD/SubsystemList' -Filter @{
                sshd_config_filepath = $script:ConfigPath
            }

            $instance = $out.resources[0].properties | ConvertTo-Json -Depth 5 -Compress
            $test = $instance | dsc resource test -r Microsoft.OpenSSH.SSHD/SubsystemList -f - 2>"$TestDrive/error.log" | ConvertFrom-Json -Depth 10
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw -Path "$TestDrive/error.log")
            $test.inDesiredState | Should -BeTrue
        }
    }

    Context 'Entries from included files' {
        BeforeAll {
            $includedPath = Join-Path $TestDir 'included.conf'
            Set-Content -Path $includedPath -Value @"
Subsystem included /usr/bin/included -a
Subsystem shared /usr/bin/shared
"@
            # sshd only treats an Include path as absolute when it starts with a forward slash
            $includePattern = $includedPath.Replace('\', '/')
            if ($IsWindows) {
                $includePattern = "/$includePattern"
            }

            $script:IncludeOnlyPath = Join-Path $TestDir 'sshd_config_include_only'
            Set-Content -Path $script:IncludeOnlyPath -Value @"
Include "$includePattern"
PasswordAuthentication yes
"@
            # The value with whitespace and the duplicate name must not hide the included entries
            $script:IncludeMixedPath = Join-Path $TestDir 'sshd_config_include_mixed'
            Set-Content -Path $script:IncludeMixedPath -Value @"
Include "$includePattern"
Subsystem powershell $script:PowerShellSubsystem
Subsystem shared /usr/bin/ignored -b
"@
        }

        It 'Exports subsystems that are only defined in an included file' {
            $filter = @{ sshd_config_filepath = $script:IncludeOnlyPath }

            $out = Export-SshdResource -Resource 'Microsoft.OpenSSH.SSHD/Subsystem' -Filter $filter
            $out.resources.properties.subsystem.name | Should -Be @('included', 'shared')

            $list = Export-SshdResource -Resource 'Microsoft.OpenSSH.SSHD/SubsystemList' -Filter $filter
            $list.resources.Count | Should -Be 1
            $list.resources[0].properties.subsystem.name | Should -Be @('included', 'shared')
        }

        It 'Exports the effective entries when the main file also defines subsystems' {
            $out = Export-SshdResource -Resource 'Microsoft.OpenSSH.SSHD/Subsystem' -Filter @{
                sshd_config_filepath = $script:IncludeMixedPath
            }

            $out.resources.properties.subsystem.name | Should -Be @('included', 'shared', 'powershell')
            # sshd uses the first definition of a subsystem
            $out.resources[1].properties.subsystem.value | Should -BeExactly '/usr/bin/shared'
            $out.resources[2].properties.subsystem.value | Should -BeExactly $script:PowerShellSubsystem
        }

        It 'Exports <type> instances that are in the desired state when tested' -TestCases @(
            @{ type = 'Microsoft.OpenSSH.SSHD/Subsystem'; count = 3 }
            @{ type = 'Microsoft.OpenSSH.SSHD/SubsystemList'; count = 1 }
        ) {
            param($type, $count)

            $out = Export-SshdResource -Resource $type -Filter @{ sshd_config_filepath = $script:IncludeMixedPath }
            $out.resources.Count | Should -Be $count
            foreach ($instance in $out.resources) {
                $json = $instance.properties | ConvertTo-Json -Depth 5 -Compress
                $test = $json | dsc resource test -r $type -f - 2>"$TestDrive/error.log" | ConvertFrom-Json -Depth 10
                $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw -Path "$TestDrive/error.log")
                $test.inDesiredState | Should -BeTrue -Because $json
            }
        }
    }

    Context 'Without input on Windows' -Skip:(!$IsWindows) {
        BeforeAll {
            # sshd and the resources resolve the default sshd_config from ProgramData, so redirect it
            # to avoid depending on the sshd_config of the machine.
            $script:OriginalProgramData = $env:ProgramData
            $programData = Join-Path $TestDrive 'mock_programdata'
            $sshDirectory = New-Item -Path (Join-Path $programData 'ssh') -ItemType Directory -Force

            # The redirected directory doesn't contain the default host keys that `sshd -T` requires
            $hostKeyPath = Join-Path $sshDirectory 'test_host_key'
            $sshKeygen = Join-Path (Split-Path -Path (Get-Command sshd -CommandType Application)[0].Source) 'ssh-keygen.exe'
            & $sshKeygen -q -t ed25519 -N '' -f $hostKeyPath
            $LASTEXITCODE | Should -Be 0

            Set-Content -Path (Join-Path $sshDirectory 'sshd_config') -Value @(
                "HostKey `"$hostKeyPath`""
                Get-Content -Path $script:ConfigPath
            )
            $env:ProgramData = $programData
        }

        AfterAll {
            $env:ProgramData = $script:OriginalProgramData
        }

        It 'Exports one Subsystem instance per entry in the default file' {
            $out = dsc resource export -r Microsoft.OpenSSH.SSHD/Subsystem 2>"$TestDrive/error.log" | ConvertFrom-Json -Depth 10
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw -Path "$TestDrive/error.log")

            $out.resources.Count | Should -Be 3
            $out.resources.type | Sort-Object -Unique | Should -BeExactly 'Microsoft.OpenSSH.SSHD/Subsystem'
            $out.resources.properties.subsystem.name | Should -Be @('sftp', 'powershell', 'shell2')
            $out.resources[1].properties.subsystem.value | Should -BeExactly $script:PowerShellSubsystem
            foreach ($instance in $out.resources) {
                $instance.properties._exist | Should -BeTrue
                $instance.properties.psobject.properties.name | Sort-Object | Should -Be @('_exist', 'subsystem')
            }
        }

        It 'Exports a single SubsystemList instance with every entry in the default file' {
            $out = dsc resource export -r Microsoft.OpenSSH.SSHD/SubsystemList 2>"$TestDrive/error.log" | ConvertFrom-Json -Depth 10
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw -Path "$TestDrive/error.log")

            $out.resources.Count | Should -Be 1
            $out.resources[0].type | Should -BeExactly 'Microsoft.OpenSSH.SSHD/SubsystemList'
            $properties = $out.resources[0].properties
            $properties.subsystem.name | Should -Be @('sftp', 'powershell', 'shell2')
            $properties.subsystem[1].value | Should -BeExactly $script:PowerShellSubsystem
            $properties.psobject.properties.name | Should -Be 'subsystem'
        }
    }

    Context 'sshdconfig command' {
        It 'Rejects a filter property other than the file path and subsystem' {
            $json = @{ sshd_config_filepath = $script:ConfigPath; port = 22 } | ConvertTo-Json -Compress
            $out = sshdconfig export -s sshd-config-repeat --input $json 2>"$TestDrive/error.log"
            $LASTEXITCODE | Should -Be 1
            $out | Should -BeNullOrEmpty
            Get-Content -Raw -Path "$TestDrive/error.log" | Should -BeLike "*export doesn't support filtering on property 'port'*"
        }

        It 'Keeps returning the full sshd_config without the setting argument' {
            $json = @{ sshd_config_filepath = $script:ConfigPath } | ConvertTo-Json -Compress
            $out = sshdconfig export --input $json 2>"$TestDrive/error.log" | ConvertFrom-Json -Depth 10
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw -Path "$TestDrive/error.log")
            $out.passwordauthentication | Should -Not -BeNullOrEmpty
            $out.subsystem.Count | Should -Be 3
        }
    }
}

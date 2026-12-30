# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

Describe 'Microsoft.Windows/EnvironmentVariableList set operation' -Skip:(!$IsWindows) {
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

    BeforeAll {
        $resourceType = 'Microsoft.Windows/EnvironmentVariableList'
        $namePrefix = "DSC_Environment_Set_$([guid]::NewGuid().ToString('N'))"
        $testNames = @(
            "${namePrefix}_Scalar"
            "${namePrefix}_Path"
            "${namePrefix}_First"
            "${namePrefix}_Second"
        )
    }

    AfterEach {
        foreach ($name in $testNames) {
            Remove-ItemProperty -Path 'HKCU:\Environment' -Name $name -ErrorAction Ignore
        }
    }

    It 'Sets a scalar value with CurrentUser and _exist defaults' {
        $json = @{
            environmentVariables = @(
                @{
                    name  = $testNames[0]
                    value = 'DSC scalar value'
                }
            )
        } | ConvertTo-Json -Compress -Depth 5

        $out = $json | dsc resource set -r $resourceType -f - 2>$testdrive/error.log
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $testdrive/error.log)
        $result = ($out | ConvertFrom-Json).afterState.environmentVariables[0]

        $result.scope | Should -BeExactly 'currentUser'
        $result.value | Should -BeExactly 'DSC scalar value'
        $result._exist | Should -BeTrue
        [Environment]::GetEnvironmentVariable(
            $testNames[0],
            [EnvironmentVariableTarget]::User) | Should -BeExactly 'DSC scalar value'
    }

    It 'Clobbers a path value by default and keeps repeated entries as given' {
        Set-ItemProperty -Path 'HKCU:\Environment' -Name $testNames[1] -Value 'C:\Old' -Type String
        $json = @{
            environmentVariables = @(
                @{
                    name      = $testNames[1]
                    value = @('C:\One', 'c:\one', 'C:\Two')
                }
            )
        } | ConvertTo-Json -Compress -Depth 5

        $out = $json | dsc resource set -r $resourceType -f - 2>$testdrive/error.log
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $testdrive/error.log)
        $result = ($out | ConvertFrom-Json).afterState.environmentVariables[0]

        ($result.value | ConvertTo-Json -Compress) |
            Should -BeExactly '["C:\\One","c:\\one","C:\\Two"]'
        [Environment]::GetEnvironmentVariable(
            $testNames[1],
            [EnvironmentVariableTarget]::User) | Should -BeExactly 'C:\One;c:\one;C:\Two'
    }

    It 'Prepends path entries and moves an existing duplicate to the front' {
        Set-ItemProperty -Path 'HKCU:\Environment' -Name $testNames[1] `
            -Value 'C:\Existing;C:\Shared' -Type String
        $json = @{
            environmentVariables = @(
                @{
                    name       = $testNames[1]
                    value     = @('c:\shared', 'C:\New')
                    setAction = 'prepend'
                }
            )
        } | ConvertTo-Json -Compress -Depth 5

        $out = $json | dsc resource set -r $resourceType -f - 2>$testdrive/error.log
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $testdrive/error.log)
        $result = ($out | ConvertFrom-Json).afterState.environmentVariables[0]

        ($result.value | ConvertTo-Json -Compress) |
            Should -BeExactly '["c:\\shared","C:\\New","C:\\Existing"]'
    }

    It 'Appends path entries and moves an existing duplicate to the end' {
        Set-ItemProperty -Path 'HKCU:\Environment' -Name $testNames[1] `
            -Value 'C:\Shared;C:\Existing' -Type String
        $json = @{
            environmentVariables = @(
                @{
                    name       = $testNames[1]
                    value     = @('c:\shared', 'C:\New')
                    setAction = 'append'
                }
            )
        } | ConvertTo-Json -Compress -Depth 5

        $out = $json | dsc resource set -r $resourceType -f - 2>$testdrive/error.log
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $testdrive/error.log)
        $result = ($out | ConvertFrom-Json).afterState.environmentVariables[0]

        ($result.value | ConvertTo-Json -Compress) |
            Should -BeExactly '["C:\\Existing","c:\\shared","C:\\New"]'
    }

    It 'Removes a variable when _exist is false' {
        Set-ItemProperty -Path 'HKCU:\Environment' -Name $testNames[0] -Value 'remove me' -Type String
        $json = @{
            environmentVariables = @(
                @{
                    name   = $testNames[0]
                    _exist = $false
                }
            )
        } | ConvertTo-Json -Compress -Depth 5

        $out = $json | dsc resource set -r $resourceType -f - 2>$testdrive/error.log
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $testdrive/error.log)
        $result = ($out | ConvertFrom-Json).afterState.environmentVariables[0]

        $result._exist | Should -BeFalse
        [Environment]::GetEnvironmentVariable(
            $testNames[0],
            [EnvironmentVariableTarget]::User) | Should -BeNullOrEmpty
    }

    It 'Sets multiple variables in one request' {
        $json = @{
            environmentVariables = @(
                @{
                    name  = $testNames[2]
                    value = 'first'
                }
                @{
                    name  = $testNames[3]
                    value = 'second'
                }
            )
        } | ConvertTo-Json -Compress -Depth 5

        $out = $json | dsc resource set -r $resourceType -f - 2>$testdrive/error.log
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $testdrive/error.log)
        $result = ($out | ConvertFrom-Json).afterState.environmentVariables

        $result.Count | Should -Be 2
        $result[0].value | Should -BeExactly 'first'
        $result[1].value | Should -BeExactly 'second'
    }

    It 'Rejects path entries containing the selected delimiter' {
        $json = @{
            environmentVariables = @(
                @{
                    name      = $testNames[0]
                    value     = @('one::two')
                    delimiter = '::'
                }
            )
        } | ConvertTo-Json -Compress -Depth 5

        $out = $json | dsc resource set -r $resourceType -f - 2>$testdrive/error.log
        $errorLog = Get-Content -Raw $testdrive/error.log
        $LASTEXITCODE | Should -Be 2 -Because $errorLog
        $out | Should -BeNullOrEmpty
        $errorLog | Should -Match 'ERROR.*\(-32602\): JSON-RPC resource diagnostic details are redacted'
        $errorLog | Should -Not -Match 'one::two'
        [Environment]::GetEnvironmentVariable(
            $testNames[0],
            [EnvironmentVariableTarget]::User) | Should -BeNullOrEmpty
    }

    It 'Returns an actionable elevation error for AllUsers' -Skip:$isAdmin {
        $machineName = "${namePrefix}_Machine"
        $json = @{
            environmentVariables = @(
                @{
                    scope = 'allUsers'
                    name  = $machineName
                    value = 'requires elevation'
                }
            )
        } | ConvertTo-Json -Compress -Depth 5

        $json | dsc resource set -r $resourceType -f - 2>$testdrive/error.log | Out-Null

        $LASTEXITCODE | Should -Not -Be 0
        Get-Content -Raw $testdrive/error.log | Should -Match 'elevation'
        [Environment]::GetEnvironmentVariable(
            $machineName,
            [EnvironmentVariableTarget]::Machine) | Should -BeNullOrEmpty
    }
}

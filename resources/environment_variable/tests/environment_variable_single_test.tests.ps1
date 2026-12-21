# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

Describe 'Microsoft.Windows/EnvironmentVariable test operation' -Skip:(!$IsWindows) {
    BeforeAll {
        $resourceType = 'Microsoft.Windows/EnvironmentVariable'
        $testName = "DSC_Environment_Single_Test_$([guid]::NewGuid().ToString('N'))"
    }

    AfterEach {
        Remove-ItemProperty -Path 'HKCU:\Environment' -Name $testName -ErrorAction Ignore
    }

    It 'Reports a matching scalar value in desired state' {
        Set-ItemProperty -Path 'HKCU:\Environment' -Name $testName -Value 'expected' -Type String
        $json = @{
            name  = $testName
            value = 'expected'
        } | ConvertTo-Json -Compress

        $out = $json | dsc resource test -r $resourceType -f - 2>$testdrive/error.log
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $testdrive/error.log)
        $result = $out | ConvertFrom-Json

        $result.inDesiredState | Should -BeTrue
        $result.actualState.name | Should -BeExactly $testName
        $result.actualState.PSObject.Properties.Name | Should -Not -Contain 'environmentVariables'
    }

    It 'Reports a different scalar value outside desired state' {
        Set-ItemProperty -Path 'HKCU:\Environment' -Name $testName -Value 'actual' -Type String
        $json = @{
            name  = $testName
            value = 'expected'
        } | ConvertTo-Json -Compress

        $out = $json | dsc resource test -r $resourceType -f - 2>$testdrive/error.log
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $testdrive/error.log)

        ($out | ConvertFrom-Json).inDesiredState | Should -BeFalse
    }
}

Describe 'Differing properties for missing and unexpected variables' -Skip:(!$IsWindows) {
    BeforeAll {
        $testName = "DSC_Environment_Differing_$([guid]::NewGuid().ToString('N'))"
    }

    AfterEach {
        Remove-ItemProperty -Path 'HKCU:\Environment' -Name $testName -ErrorAction Ignore
    }

    It 'Reports _exist and value when a <resourceType> variable is missing' -TestCases @(
        @{ resourceType = 'Microsoft.Windows/EnvironmentVariable'; value = 'expected' }
        @{ resourceType = 'Microsoft.Windows/EnvironmentPathVariable'; value = @('C:\Expected') }
    ) {
        param($resourceType, $value)

        $json = @{ name = $testName; value = $value } | ConvertTo-Json -Compress

        $test = $json | dsc resource test -r $resourceType -f - 2>$testdrive/error.log |
            ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $testdrive/error.log)
        $test.inDesiredState | Should -BeFalse
        $test.differingProperties | Should -BeExactly @('_exist', 'value')

        $config = @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
            resources = @(@{
                name       = 'missing'
                type       = $resourceType
                properties = @{ name = $testName; value = $value }
            })
        } | ConvertTo-Json -Compress -Depth 10
        $whatIf = $config | dsc config set -f - --what-if 2>$testdrive/error.log | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $testdrive/error.log)
        $whatIf.results[0].result.changedProperties | Should -BeExactly @('_exist', 'value')
        Get-ItemProperty -Path 'HKCU:\Environment' -Name $testName -ErrorAction Ignore |
            Should -BeNullOrEmpty
    }

    It 'Reports only _exist when a <resourceType> variable should be removed' -TestCases @(
        @{ resourceType = 'Microsoft.Windows/EnvironmentVariable' }
        @{ resourceType = 'Microsoft.Windows/EnvironmentPathVariable' }
    ) {
        param($resourceType)

        Set-ItemProperty -Path 'HKCU:\Environment' -Name $testName -Value 'C:\Present' -Type String
        $json = @{ name = $testName; _exist = $false } | ConvertTo-Json -Compress

        $test = $json | dsc resource test -r $resourceType -f - 2>$testdrive/error.log |
            ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $testdrive/error.log)
        $test.inDesiredState | Should -BeFalse
        $test.differingProperties | Should -BeExactly @('_exist')
    }
}

# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

Describe 'Microsoft.Windows/EnvironmentVariableList export operation' -Skip:(!$IsWindows) {
    BeforeAll {
        $resourceType = 'Microsoft.Windows/EnvironmentVariableList'
        $namePrefix = "DSC_Environment_Export_$([guid]::NewGuid().ToString('N'))"
        $scalarName = "${namePrefix}_Scalar"
        $pathName = "${namePrefix}_Path"
        Set-ItemProperty -Path 'HKCU:\Environment' -Name $scalarName -Value 'scalar value' -Type String
        Set-ItemProperty -Path 'HKCU:\Environment' -Name $pathName -Value 'C:\One;C:\Two' -Type String
    }

    AfterAll {
        Remove-ItemProperty -Path 'HKCU:\Environment' -Name $scalarName -ErrorAction Ignore
        Remove-ItemProperty -Path 'HKCU:\Environment' -Name $pathName -ErrorAction Ignore
    }

    It 'Exports all variables as scalar items by default' {
        $out = dsc resource export -r $resourceType 2>$testdrive/error.log | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $testdrive/error.log)
        $items = $out.resources[0].properties.environmentVariables
        $item = $items | Where-Object -Property name -EQ $pathName

        $item.value | Should -BeExactly 'C:\One;C:\Two'
        $item.scope | Should -BeExactly 'currentUser'
    }

    It 'Supports a case-insensitive asterisk wildcard name filter' {
        $json = @{
            environmentVariables = @(
                @{ name = "$($namePrefix.ToLower())*" }
            )
        } | ConvertTo-Json -Compress -Depth 5

        $out = $json | dsc resource export -r $resourceType -f - 2>$testdrive/error.log |
            ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $testdrive/error.log)
        $items = $out.resources[0].properties.environmentVariables

        $items.Count | Should -Be 2
        $items.name | Should -Contain $scalarName
        $items.name | Should -Contain $pathName
    }

    It 'Uses path representation for a path-shaped filter' {
        $json = @{
            environmentVariables = @(
                @{
                    name      = $pathName
                    value     = @()
                    delimiter = ';'
                }
            )
        } | ConvertTo-Json -Compress -Depth 5

        $out = $json | dsc resource export -r $resourceType -f - 2>$testdrive/error.log |
            ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $testdrive/error.log)
        $item = $out.resources[0].properties.environmentVariables[0]

        ($item.value | ConvertTo-Json -Compress) |
            Should -BeExactly '["C:\\One","C:\\Two"]'
    }

    It 'Applies AND within filters and OR across filters' {
        $json = @{
            environmentVariables = @(
                @{ scope = 'allUsers'; name = $scalarName }
                @{ scope = 'currentUser'; name = $pathName }
            )
        } | ConvertTo-Json -Compress -Depth 5

        $out = $json | dsc resource export -r $resourceType -f - 2>$testdrive/error.log |
            ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $testdrive/error.log)
        $items = $out.resources[0].properties.environmentVariables

        @($items).Count | Should -Be 1
        $items[0].name | Should -BeExactly $pathName
    }
}

Describe 'Microsoft.Windows/EnvironmentVariable and EnvironmentPathVariable export operation' -Skip:(!$IsWindows) {
    BeforeAll {
        $namePrefix = "DSC_Environment_SingleExport_$([guid]::NewGuid().ToString('N'))"
        $scalarName = "${namePrefix}_Scalar"
        $pathName = "${namePrefix}_Path"
        Set-ItemProperty -Path 'HKCU:\Environment' -Name $scalarName -Value 'scalar value' -Type String
        Set-ItemProperty -Path 'HKCU:\Environment' -Name $pathName -Value 'C:\One;C:\Two' -Type String
    }

    AfterAll {
        Remove-ItemProperty -Path 'HKCU:\Environment' -Name $scalarName -ErrorAction Ignore
        Remove-ItemProperty -Path 'HKCU:\Environment' -Name $pathName -ErrorAction Ignore
    }

    It 'Exports every variable as its own <resourceType> instance without input' -TestCases @(
        @{ resourceType = 'Microsoft.Windows/EnvironmentVariable'; expected = '"C:\\One;C:\\Two"' }
        @{ resourceType = 'Microsoft.Windows/EnvironmentPathVariable'; expected = '["C:\\One","C:\\Two"]' }
    ) {
        param($resourceType, $expected)

        $out = dsc resource export -r $resourceType 2>$testdrive/error.log | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $testdrive/error.log)
        $out.resources.type | Select-Object -Unique | Should -BeExactly $resourceType
        $properties = $out.resources.properties

        $item = $properties | Where-Object -Property name -EQ $pathName
        $item.scope | Should -BeExactly 'currentUser'
        $item._exist | Should -BeTrue
        ($item.value | ConvertTo-Json -Compress) | Should -BeExactly $expected
        $properties.name | Should -Contain $scalarName
    }

    It 'Filters <resourceType> instances by a wildcard name' -TestCases @(
        @{ resourceType = 'Microsoft.Windows/EnvironmentVariable' }
        @{ resourceType = 'Microsoft.Windows/EnvironmentPathVariable' }
    ) {
        param($resourceType)

        $json = @{ scope = 'currentUser'; name = "$($namePrefix.ToLower())*" } |
            ConvertTo-Json -Compress
        $out = $json | dsc resource export -r $resourceType -f - 2>$testdrive/error.log |
            ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $testdrive/error.log)

        $names = $out.resources.properties.name
        @($names).Count | Should -Be 2
        $names | Should -Contain $scalarName
        $names | Should -Contain $pathName
    }

    It 'Keeps a custom delimiter so the <resourceType> export can be applied again' -TestCases @(
        @{
            resourceType = 'Microsoft.Windows/EnvironmentPathVariable'
            filter       = { param($name) @{ name = $name; delimiter = '::' } }
            item         = { param($properties) $properties }
        }
        @{
            resourceType = 'Microsoft.Windows/EnvironmentVariableList'
            filter       = {
                param($name)
                @{ environmentVariables = @(@{ name = $name; value = @(); delimiter = '::' }) }
            }
            item         = { param($properties) $properties.environmentVariables[0] }
        }
    ) {
        param($resourceType, $filter, $item)

        Set-ItemProperty -Path 'HKCU:\Environment' -Name $pathName -Value 'one::two' -Type String
        $json = & $filter $pathName | ConvertTo-Json -Compress -Depth 5

        $out = $json | dsc resource export -r $resourceType -f - 2>$testdrive/error.log |
            ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $testdrive/error.log)

        @($out.resources).Count | Should -Be 1
        $properties = $out.resources[0].properties
        $exported = & $item $properties
        ($exported.value | ConvertTo-Json -Compress) | Should -BeExactly '["one","two"]'
        $exported.delimiter | Should -BeExactly '::'

        $test = $properties | ConvertTo-Json -Compress -Depth 5 |
            dsc resource test -r $resourceType -f - 2>$testdrive/error.log | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $testdrive/error.log)
        $test.inDesiredState | Should -BeTrue
        $test.differingProperties | Should -BeNullOrEmpty

        Set-ItemProperty -Path 'HKCU:\Environment' -Name $pathName -Value 'changed' -Type String
        $properties | ConvertTo-Json -Compress -Depth 5 |
            dsc resource set -r $resourceType -f - 2>$testdrive/error.log | Out-Null
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $testdrive/error.log)

        Get-ItemPropertyValue -Path 'HKCU:\Environment' -Name $pathName | Should -BeExactly 'one::two'
    }

    It 'Round-trips repeated and empty path entries through a <resourceType> export' -TestCases @(
        @{
            resourceType = 'Microsoft.Windows/EnvironmentPathVariable'
            filter       = { param($name) @{ name = $name } }
            item         = { param($properties) $properties }
        }
        @{
            resourceType = 'Microsoft.Windows/EnvironmentVariableList'
            filter       = {
                param($name)
                @{ environmentVariables = @(@{ name = $name; value = @() }) }
            }
            item         = { param($properties) $properties.environmentVariables[0] }
        }
    ) {
        param($resourceType, $filter, $item)

        $stored = 'C:\One;c:\one;;C:\Two;'
        Set-ItemProperty -Path 'HKCU:\Environment' -Name $pathName -Value $stored -Type String
        $json = & $filter $pathName | ConvertTo-Json -Compress -Depth 5

        $out = $json | dsc resource export -r $resourceType -f - 2>$testdrive/error.log |
            ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $testdrive/error.log)
        $properties = $out.resources[0].properties
        ((& $item $properties).value | ConvertTo-Json -Compress) |
            Should -BeExactly '["C:\\One","c:\\one","C:\\Two"]'

        $config = @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
            resources = @(@{ name = 'exported'; type = $resourceType; properties = $properties })
        } | ConvertTo-Json -Compress -Depth 10
        $set = $config | dsc config set -f - 2>$testdrive/error.log | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $testdrive/error.log)
        $set.results[0].result.changedProperties | Should -BeNullOrEmpty
        Get-ItemPropertyValue -Path 'HKCU:\Environment' -Name $pathName | Should -BeExactly $stored

        Set-ItemProperty -Path 'HKCU:\Environment' -Name $pathName -Value 'changed' -Type String
        $config | dsc config set -f - 2>$testdrive/error.log | Out-Null
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $testdrive/error.log)
        Get-ItemPropertyValue -Path 'HKCU:\Environment' -Name $pathName |
            Should -BeExactly 'C:\One;c:\one;C:\Two'
    }
}

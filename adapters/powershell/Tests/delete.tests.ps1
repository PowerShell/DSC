# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

BeforeDiscovery {
    $adapters = @(
        @{ Adapter = 'Microsoft.Adapter/PowerShell'; Executable = 'pwsh' }
        if ($IsWindows) {
            @{ Adapter = 'Microsoft.Adapter/WindowsPowerShell'; Executable = 'powershell' }
        }
    )
}

Describe 'Delete operation for class-based resources with <Adapter>' -ForEach $adapters {
    BeforeAll {
        $oldPSModulePath = $env:PSModulePath
        $oldRestrictedPath = $env:DSC_RESTRICTED_PATH
        $env:PSModulePath = $PSScriptRoot + [System.IO.Path]::PathSeparator + $env:PSModulePath

        # Only the adapter under test finds its executable, so `dsc resource` commands always use it
        $dscHome = Split-Path -Path (Get-Command -Name dsc -CommandType Application -ErrorAction Stop | Select-Object -First 1).Source -Parent
        $executableHome = Split-Path -Path (Get-Command -Name $Executable -CommandType Application -ErrorAction Stop | Select-Object -First 1).Source -Parent
        $env:DSC_RESTRICTED_PATH = $dscHome + [System.IO.Path]::PathSeparator + $executableHome

        $errorPath = Join-Path $TestDrive 'error.log'

        function New-DeleteConfig {
            param(
                [Parameter(Mandatory)]
                [string]$InstancePath,
                [string]$Name = 'test',
                [hashtable]$HashTableProp
            )

            $properties = @{
                name         = $Name
                instancePath = $InstancePath
                _exist       = $false
            }
            if ($HashTableProp) {
                $properties.hashTableProp = $HashTableProp
            }

            @{
                '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
                resources = @(
                    @{
                        name       = 'instance'
                        type       = 'TestClassResource/DeleteResource'
                        directives = @{ requireAdapter = $Adapter }
                        properties = $properties
                    }
                )
            } | ConvertTo-Json -Depth 10
        }
    }

    AfterAll {
        $env:PSModulePath = $oldPSModulePath
        $env:DSC_RESTRICTED_PATH = $oldRestrictedPath
    }

    BeforeEach {
        $instancePath = Join-Path $TestDrive "$([guid]::NewGuid()).txt"
        $logPath = "$instancePath.log"
        Set-Content -LiteralPath $instancePath -Value 'exists'
    }

    It 'Lists the delete capability only for a resource that has a Delete method' {
        $resources = dsc resource list -a $Adapter 'TestClassResource/*' 2> $errorPath | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorPath -Raw)
        ($resources | Where-Object -Property type -EQ 'TestClassResource/DeleteResource').capabilities | Should -Contain 'delete'
        ($resources | Where-Object -Property type -EQ 'TestClassResource/DeleteResource').capabilities | Should -Not -Contain 'setHandlesExist'
        ($resources | Where-Object -Property type -EQ 'TestClassResource/NoExport').capabilities | Should -Not -Contain 'delete'
    }

    It 'Calls the static Delete method with the input and returns no data' {
        $inputJson = @{ name = 'test'; instancePath = $instancePath; hashTableProp = @{ key = 'value' } } | ConvertTo-Json -Compress

        $out = dsc -l debug resource delete -r TestClassResource/DeleteResource -i $inputJson 2> $errorPath
        $errorLog = Get-Content -LiteralPath $errorPath -Raw
        $LASTEXITCODE | Should -Be 0 -Because $errorLog
        $out | Should -BeNullOrEmpty
        $errorLog | Should -Match ([regex]::Escape("'$Adapter'"))
        $instancePath | Should -Not -Exist
        Get-Content -LiteralPath $logPath | Should -BeExactly 'Delete test value'
    }

    It 'Fails when the Delete method <Failure>' -ForEach @(
        @{ Failure = 'throws'; Name = 'ThrowOnDelete'; Message = 'Simulated Delete failure' }
        @{ Failure = 'writes an error'; Name = 'WriteErrorOnDelete'; Message = 'Simulated Delete error' }
    ) {
        $inputJson = @{ name = $Name; instancePath = $instancePath } | ConvertTo-Json -Compress

        $out = dsc resource delete -r TestClassResource/DeleteResource -i $inputJson 2> $errorPath
        $errorLog = Get-Content -LiteralPath $errorPath -Raw
        $LASTEXITCODE | Should -Be 2 -Because $errorLog
        $out | Should -BeNullOrEmpty
        $errorLog | Should -BeLike "*$Message*"
        $instancePath | Should -Exist
    }

    It 'Fails for <Resource> because it has no matching static Delete method' -ForEach @(
        @{ Resource = 'NoExport'; HasInstancePath = $false }
        @{ Resource = 'NonStaticDelete'; HasInstancePath = $true }
        @{ Resource = 'NonVoidDelete'; HasInstancePath = $true }
        @{ Resource = 'UntypedDelete'; HasInstancePath = $true }
    ) {
        $inputProperties = @{ name = 'test' }
        if ($HasInstancePath) {
            $inputProperties.instancePath = $instancePath
        }

        $null = dsc resource delete -r "TestClassResource/$Resource" -i ($inputProperties | ConvertTo-Json -Compress) 2> $errorPath
        $errorLog = Get-Content -LiteralPath $errorPath -Raw
        $LASTEXITCODE | Should -Be 2 -Because $errorLog
        $errorLog | Should -BeLike "*Resource 'TestClassResource/$Resource' doesn't implement the method 'static ``[void``] Delete(``[$Resource``])'*"
        $instancePath | Should -Exist
    }

    It 'Fails for a script-based resource' -Skip:($Executable -ne 'powershell') {
        $null = dsc resource delete -r PSTestModule/TestPSRepository -i '{"name":"test"}' 2> $errorPath
        $errorLog = Get-Content -LiteralPath $errorPath -Raw
        $LASTEXITCODE | Should -Be 2 -Because $errorLog
        $errorLog | Should -BeLike "*Resource 'PSTestModule/TestPSRepository' doesn't support the delete operation*"
    }

    It 'Deletes the instance during config set when _exist is false' {
        $out = dsc config set -i (New-DeleteConfig -InstancePath $instancePath) 2> $errorPath | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorPath -Raw)
        $instancePath | Should -Not -Exist
        Get-Content -LiteralPath $logPath | Should -BeExactly @('Get', 'Delete test', 'Get')
        $out.results[0].result.beforeState._exist | Should -BeTrue
        $out.results[0].result.afterState._exist | Should -BeFalse
        $out.results[0].result.changedProperties | Should -BeExactly '_exist'
    }

    It 'Does not call the Delete method during config set when the instance is already absent' {
        Remove-Item -LiteralPath $instancePath

        # This instance throws when Delete is called
        $out = dsc config set -i (New-DeleteConfig -InstancePath $instancePath -Name 'ThrowOnDelete') 2> $errorPath | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorPath -Raw)
        Get-Content -LiteralPath $logPath | Should -BeExactly 'Get'
        $out.results[0].result.beforeState._exist | Should -BeFalse
        $out.results[0].result.afterState._exist | Should -BeFalse
        $out.results[0].result.changedProperties | Should -BeNullOrEmpty
    }

    It 'Changes nothing when the same config set runs again' {
        $config = New-DeleteConfig -InstancePath $instancePath
        $first = dsc config set -i $config 2> $errorPath | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorPath -Raw)
        $first.results[0].result.changedProperties | Should -BeExactly '_exist'

        $second = dsc config set -i $config 2> $errorPath | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorPath -Raw)
        $second.results[0].result.changedProperties | Should -BeNullOrEmpty
        @(Get-Content -LiteralPath $logPath) -like 'Delete*' | Should -HaveCount 1
    }

    It 'Calls the Delete method during resource delete when the instance is already absent' {
        Remove-Item -LiteralPath $instancePath
        $inputJson = @{ name = 'test'; instancePath = $instancePath } | ConvertTo-Json -Compress

        $null = dsc resource delete -r TestClassResource/DeleteResource -i $inputJson 2> $errorPath
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorPath -Raw)
        Get-Content -LiteralPath $logPath | Should -BeExactly 'Delete test'
    }

    It 'Fails config set when _exist is false and the Delete method throws' {
        $null = dsc config set -i (New-DeleteConfig -InstancePath $instancePath -Name 'ThrowOnDelete') 2> $errorPath
        $errorLog = Get-Content -LiteralPath $errorPath -Raw
        $LASTEXITCODE | Should -Be 2 -Because $errorLog
        $errorLog | Should -BeLike '*Exception: Simulated Delete failure*'
        $instancePath | Should -Exist
    }

    It 'Does not delete the instance during config set what-if' {
        $out = dsc config set --what-if -i (New-DeleteConfig -InstancePath $instancePath) 2> $errorPath | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorPath -Raw)
        $instancePath | Should -Exist
        Get-Content -LiteralPath $logPath | Should -Not -Match '^(Delete|Set)'
        $out.results[0].result.beforeState._exist | Should -BeTrue
        $out.results[0].result.afterState._exist | Should -BeFalse
        $out.results[0].result.changedProperties | Should -BeExactly '_exist'
    }

    It 'Reports the removal during resource set what-if without deleting the instance' {
        $inputJson = @{ name = 'test'; instancePath = $instancePath; _exist = $false } | ConvertTo-Json -Compress

        $out = dsc resource set --what-if -r TestClassResource/DeleteResource -i $inputJson 2> $errorPath | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorPath -Raw)
        $instancePath | Should -Exist
        Get-Content -LiteralPath $logPath | Should -Not -Match '^(Delete|Set)'
        $out.beforeState._exist | Should -BeTrue
        $out.afterState._exist | Should -BeFalse
        $out.changedProperties | Should -BeExactly '_exist'
    }

    It 'Reports no change during config set what-if when the instance is already absent' {
        Remove-Item -LiteralPath $instancePath

        # Get doesn't return this property, so it differs from the desired state
        $config = New-DeleteConfig -InstancePath $instancePath -HashTableProp @{ key = 'value' }
        $out = dsc config set --what-if -i $config 2> $errorPath | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorPath -Raw)
        Get-Content -LiteralPath $logPath | Should -Not -Match '^(Delete|Set)'
        $out.results[0].result.beforeState._exist | Should -BeFalse
        $out.results[0].result.afterState._exist | Should -BeFalse
        $out.results[0].result.afterState.hashTableProp | Should -BeNullOrEmpty
        $out.results[0].result.changedProperties | Should -BeNullOrEmpty
    }

    It 'Reports no change during resource set what-if when the instance is already absent' {
        Remove-Item -LiteralPath $instancePath
        $inputJson = @{ name = 'test'; instancePath = $instancePath; hashTableProp = @{ key = 'value' }; _exist = $false } | ConvertTo-Json -Compress

        $out = dsc resource set --what-if -r TestClassResource/DeleteResource -i $inputJson 2> $errorPath | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorPath -Raw)
        Get-Content -LiteralPath $logPath | Should -Not -Match '^(Delete|Set)'
        $out.beforeState._exist | Should -BeFalse
        $out.afterState._exist | Should -BeFalse
        $out.afterState.hashTableProp | Should -BeNullOrEmpty
        $out.changedProperties | Should -BeNullOrEmpty
    }

    It 'Validates all of the input during config set when the instance is already absent' {
        $config = @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
            resources = @(
                @{
                    name       = 'instance'
                    type       = 'TestClassResource/MandatoryDeleteResource'
                    directives = @{ requireAdapter = $Adapter }
                    properties = @{ name = 'test'; _exist = $false }
                }
            )
        }

        $null = dsc config set -i ($config | ConvertTo-Json -Depth 10) 2> $errorPath
        $errorLog = Get-Content -LiteralPath $errorPath -Raw
        $LASTEXITCODE | Should -Be 2 -Because $errorLog
        $errorLog | Should -Match 'reason'

        $config.resources[0].properties.reason = 'cleanup'
        $out = dsc config set -i ($config | ConvertTo-Json -Depth 10) 2> $errorPath | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorPath -Raw)
        $out.results[0].result.changedProperties | Should -BeNullOrEmpty
    }

    It 'Does not delete the instance during resource delete what-if' {
        $inputJson = @{ name = 'test'; instancePath = $instancePath; _exist = $false } | ConvertTo-Json -Compress

        $null = dsc resource delete --what-if -r TestClassResource/DeleteResource -i $inputJson 2> $errorPath
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorPath -Raw)
        $instancePath | Should -Exist
        Get-Content -LiteralPath $logPath | Should -Not -Match '^(Delete|Set)'
    }
}

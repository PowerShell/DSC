# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

Describe 'Tests for adapted resources' {
    BeforeAll {
        $isAdmin = if ($IsWindows) {
            $identity = [System.Security.Principal.WindowsIdentity]::GetCurrent()
            [System.Security.Principal.WindowsPrincipal]::new($identity).IsInRole([System.Security.Principal.WindowsBuiltInRole]::Administrator)
        }
        else {
            [System.Environment]::UserName -eq 'root'
        }
    }

    It 'Security context <securityContext> for operation <operation> works' -TestCases @(
        @{ securityContext = 'Elevated'; operation = 'get' },
        @{ securityContext = 'Elevated'; operation = 'test' },
        @{ securityContext = 'Elevated'; operation = 'set' },
        @{ securityContext = 'Elevated'; operation = 'delete' },
        @{ securityContext = 'Elevated'; operation = 'export' },
        @{ securityContext = 'Restricted'; operation = 'get' },
        @{ securityContext = 'Restricted'; operation = 'test' },
        @{ securityContext = 'Restricted'; operation = 'set' },
        @{ securityContext = 'Restricted'; operation = 'delete' },
        @{ securityContext = 'Restricted'; operation = 'export' },
        @{ securityContext = 'Current'; operation = 'get' },
        @{ securityContext = 'Current'; operation = 'test' },
        @{ securityContext = 'Current'; operation = 'set' },
        @{ securityContext = 'Current'; operation = 'delete' },
        @{ securityContext = 'Current'; operation = 'export' }
    ) {
        param($securityContext, $operation)

        $resourceType = "Adapted/SecurityContext$securityContext"
        $json = @{
            one = $securityContext
        } | ConvertTo-Json -Compress
        $out = dsc -l trace resource $operation -r $resourceType 2>$TestDrive/error.txt -i $json
        $errorTxt = Get-Content -Path $TestDrive/error.txt -Raw
        if ($securityContext -eq 'Elevated' -and !$isAdmin) {
            $LASTEXITCODE | Should -Be 2 -Because $errorTxt
            $errorTxt | Should -BeLike "*Operation '$operation' for resource 'Adapted/SecurityContext$securityContext' requires security context 'elevated'*"
        }
        elseif ($securityContext -eq 'Restricted' -and $isAdmin) {
            $LASTEXITCODE | Should -Be 2
            $errorTxt | Should -BeLike "*Operation '$operation' for resource 'Adapted/SecurityContext$securityContext' requires security context 'restricted'*"
        }
        else {
            $LASTEXITCODE | Should -Be 0
            if ($operation -ne 'delete') {
                $out | Should -Not -BeNullOrEmpty
            } else {
                $out | Should -BeNullOrEmpty
            }
        }
    }

    Context 'Return kind for set and test' {
        BeforeAll {
            $desired = @{ one = 'desired' } | ConvertTo-Json -Compress
        }

        It 'Inherits the return kind of the adapter for <operation> when the adapted resource does not define it' -TestCases @(
            @{ operation = 'test'; stateProperty = 'actualState' }
            @{ operation = 'set'; stateProperty = 'afterState' }
        ) {
            param($operation, $stateProperty)

            $out = dsc resource $operation -r Adapted/Three -i $desired 2>$TestDrive/error.txt | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Path $TestDrive/error.txt -Raw)
            $out.$stateProperty.one | Should -BeExactly 'value3'
        }

        It 'Uses return kind state from the adapted resource manifest for test' {
            $out = dsc -l debug resource test -r Adapted/ReturnState -i $desired 2>$TestDrive/error.txt | ConvertFrom-Json
            $errorTxt = Get-Content -Path $TestDrive/error.txt -Raw
            $LASTEXITCODE | Should -Be 0 -Because $errorTxt
            $out.actualState.one | Should -BeExactly 'fromOperation'
            $out.inDesiredState | Should -BeFalse
            $out.differingProperties | Should -Be @('one')
            $errorTxt | Should -BeLike "*Adapted resource 'Adapted/ReturnState' defines return kind 'state' for operation 'test'*"
        }

        It 'Uses return kind stateAndDiff from the adapted resource manifest for test' {
            $out = dsc -l debug resource test -r Adapted/ReturnStateAndDiff -i $desired 2>$TestDrive/error.txt | ConvertFrom-Json
            $errorTxt = Get-Content -Path $TestDrive/error.txt -Raw
            $LASTEXITCODE | Should -Be 0 -Because $errorTxt
            $out.actualState.one | Should -BeExactly 'fromOperation'
            $out.inDesiredState | Should -BeFalse
            $out.differingProperties | Should -Be @('fromAdapter')
            $errorTxt | Should -BeLike "*Adapted resource 'Adapted/ReturnStateAndDiff' defines return kind 'stateAndDiff' for operation 'test'*"
        }

        It 'Uses return kind state from the adapted resource manifest for set' {
            $out = dsc -l debug resource set -r Adapted/ReturnState -i $desired 2>$TestDrive/error.txt | ConvertFrom-Json
            $errorTxt = Get-Content -Path $TestDrive/error.txt -Raw
            $LASTEXITCODE | Should -Be 0 -Because $errorTxt
            $out.beforeState.one | Should -BeExactly 'fromGet'
            $out.afterState.one | Should -BeExactly 'fromOperation'
            $out.changedProperties | Should -Be @('one')
            $errorTxt | Should -BeLike "*Adapted resource 'Adapted/ReturnState' defines return kind 'state' for operation 'set'*"
        }

        It 'Uses return kind stateAndDiff from the adapted resource manifest for set' {
            $out = dsc -l debug resource set -r Adapted/ReturnStateAndDiff -i $desired 2>$TestDrive/error.txt | ConvertFrom-Json
            $errorTxt = Get-Content -Path $TestDrive/error.txt -Raw
            $LASTEXITCODE | Should -Be 0 -Because $errorTxt
            $out.beforeState.one | Should -BeExactly 'fromGet'
            $out.afterState.one | Should -BeExactly 'fromOperation'
            $out.changedProperties | Should -Be @('fromAdapter')
            $errorTxt | Should -BeLike "*Adapted resource 'Adapted/ReturnStateAndDiff' defines return kind 'stateAndDiff' for operation 'set'*"
        }

        It 'Uses the return kind from the adapted resource manifest in a configuration' {
            $config = @{
                '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
                resources = @(
                    @{
                        name       = 'state and diff'
                        type       = 'Adapted/ReturnStateAndDiff'
                        properties = @{ one = 'desired' }
                    }
                )
            } | ConvertTo-Json -Depth 5 -Compress
            $out = dsc config test -i $config 2>$TestDrive/error.txt | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Path $TestDrive/error.txt -Raw)
            $out.results[0].result.actualState.one | Should -BeExactly 'fromOperation'
            $out.results[0].result.differingProperties | Should -Be @('fromAdapter')
        }

        It 'Inherits the return kind the adapter defines for <operation> when the adapted resource does not define it' -TestCases @(
            @{ operation = 'test'; stateProperty = 'actualState'; diffProperty = 'differingProperties' }
            @{ operation = 'set'; stateProperty = 'afterState'; diffProperty = 'changedProperties' }
        ) {
            param($operation, $stateProperty, $diffProperty)

            $out = dsc -l debug resource $operation -r AdaptedReturn/Inherit -i $desired 2>$TestDrive/error.txt | ConvertFrom-Json
            $errorTxt = Get-Content -Path $TestDrive/error.txt -Raw
            $LASTEXITCODE | Should -Be 0 -Because $errorTxt
            $out.$stateProperty.one | Should -BeExactly 'fromOperation'
            $out.$diffProperty | Should -Be @('fromAdapter')
            $errorTxt | Should -Not -BeLike "*Adapted resource 'AdaptedReturn/Inherit' defines return kind*"
        }

        It 'Prefers the return kind of the adapted resource over the one the adapter defines for <operation>' -TestCases @(
            @{ operation = 'test'; stateProperty = 'actualState'; diffProperty = 'differingProperties' }
            @{ operation = 'set'; stateProperty = 'afterState'; diffProperty = 'changedProperties' }
        ) {
            param($operation, $stateProperty, $diffProperty)

            $out = dsc -l debug resource $operation -r AdaptedReturn/Override -i $desired 2>$TestDrive/error.txt | ConvertFrom-Json
            $errorTxt = Get-Content -Path $TestDrive/error.txt -Raw
            $LASTEXITCODE | Should -Be 0 -Because $errorTxt
            $out.$stateProperty.one | Should -BeExactly 'fromOperation'
            $out.$diffProperty | Should -Be @('one')
            $errorTxt | Should -BeLike "*Adapted resource 'AdaptedReturn/Override' defines return kind 'state' for operation '$operation'*"
        }

        It 'Uses the return kind of the legacy whatIf method of the adapter instead of the one the adapted resource defines for set' {
            $out = dsc -l debug resource set --what-if -r AdaptedReturn/Override -i $desired 2>$TestDrive/error.txt | ConvertFrom-Json
            $errorTxt = Get-Content -Path $TestDrive/error.txt -Raw
            $LASTEXITCODE | Should -Be 0 -Because $errorTxt
            $out.afterState.one | Should -BeExactly 'fromWhatIf'
            $out.changedProperties | Should -Be @('fromWhatIf')
            $errorTxt | Should -Not -BeLike "*Adapted resource 'AdaptedReturn/Override' defines return kind 'state' for operation 'set'*"
        }

        It 'Uses whatIfReturns of the adapter instead of the return kind the adapted resource defines for set during native what-if' {
            $out = dsc resource set --what-if -r AdaptedWhatIfReturns/Override -i $desired 2>$TestDrive/error.txt | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Path $TestDrive/error.txt -Raw)
            $out.beforeState.one | Should -BeExactly 'fromGet'
            $out.afterState.one | Should -BeExactly 'fromWhatIf'
            $out.changedProperties | Should -Be @('one')
        }

        It 'Uses the return kind the adapted resource defines for set during native what-if when the adapter does not define whatIfReturns' {
            $out = dsc -l debug resource set --what-if -r AdaptedWhatIf/Override -i $desired 2>$TestDrive/error.txt | ConvertFrom-Json
            $errorTxt = Get-Content -Path $TestDrive/error.txt -Raw
            $LASTEXITCODE | Should -Be 0 -Because $errorTxt
            $out.beforeState.one | Should -BeExactly 'fromGet'
            $out.afterState.one | Should -BeExactly 'fromWhatIf'
            $out.changedProperties | Should -Be @('one')
            $errorTxt | Should -BeLike "*Adapted resource 'AdaptedWhatIf/Override' defines return kind 'state' for operation 'set'*"
        }

        It 'Redacts secure values in the before state when <resourceType> defines the return kind for set' -TestCases @(
            @{ resourceType = 'Adapted/ReturnState' }
            @{ resourceType = 'Adapted/ReturnStateAndDiff' }
        ) {
            param($resourceType)

            $secret = @{ one = 'desired'; secret = @{ secureString = 'topSecret' } } | ConvertTo-Json -Compress
            $out = dsc resource set -r $resourceType -i $secret 2>$TestDrive/error.txt | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Path $TestDrive/error.txt -Raw)
            $out.beforeState.one | Should -BeExactly 'fromGet'
            $out.beforeState.secret | Should -BeExactly '<secureValue>'
        }

        It 'Skips set in a configuration when the test of <resourceType> reports the desired state' -TestCases @(
            @{ resourceType = 'Adapted/ReturnState' }
            @{ resourceType = 'Adapted/ReturnStateAndDiff' }
        ) {
            param($resourceType)

            $config = @{
                '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
                resources = @(
                    @{
                        name       = 'compliant'
                        type       = $resourceType
                        properties = @{ one = 'fromOperation' }
                    }
                )
            } | ConvertTo-Json -Depth 5 -Compress
            # The adapter writes this file when it's invoked for the set operation
            $setLog = Join-Path $TestDrive "compliant-$($resourceType -replace '/', '-').json"
            $oldSetLog = $env:DSC_TEST_ADAPTER_PATH_LOG
            try {
                $env:DSC_TEST_ADAPTER_PATH_LOG = $setLog
                $out = dsc config set -i $config 2>$TestDrive/error.txt | ConvertFrom-Json
                $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Path $TestDrive/error.txt -Raw)
            }
            finally {
                $env:DSC_TEST_ADAPTER_PATH_LOG = $oldSetLog
            }
            $setLog | Should -Not -Exist
            $out.results[0].result.afterState.one | Should -BeExactly 'fromGet'
            $out.results[0].result.changedProperties | Should -BeNullOrEmpty
        }

        It 'Invokes set in a configuration when the test of <resourceType> reports differences' -TestCases @(
            @{ resourceType = 'Adapted/ReturnState'; changedProperties = @('one') }
            @{ resourceType = 'Adapted/ReturnStateAndDiff'; changedProperties = @('fromAdapter') }
        ) {
            param($resourceType, $changedProperties)

            $config = @{
                '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
                resources = @(
                    @{
                        name       = 'noncompliant'
                        type       = $resourceType
                        properties = @{ one = 'desired' }
                    }
                )
            } | ConvertTo-Json -Depth 5 -Compress
            # The adapter writes this file when it's invoked for the set operation
            $setLog = Join-Path $TestDrive "noncompliant-$($resourceType -replace '/', '-').json"
            $oldSetLog = $env:DSC_TEST_ADAPTER_PATH_LOG
            try {
                $env:DSC_TEST_ADAPTER_PATH_LOG = $setLog
                $out = dsc config set -i $config 2>$TestDrive/error.txt | ConvertFrom-Json
                $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Path $TestDrive/error.txt -Raw)
            }
            finally {
                $env:DSC_TEST_ADAPTER_PATH_LOG = $oldSetLog
            }
            $setLog | Should -Exist
            $out.results[0].result.afterState.one | Should -BeExactly 'fromOperation'
            $out.results[0].result.changedProperties | Should -Be $changedProperties
        }

        It 'Rejects an adapted resource manifest with an invalid return kind for <operation>' -TestCases @(
            @{ operation = 'set' }
            @{ operation = 'test' }
        ) {
            param($operation)

            $manifest = @{
                '$schema'      = 'https://aka.ms/dsc/schemas/v3/bundled/resource/adapted/manifest.json'
                type           = 'Adapted/InvalidReturn'
                kind           = 'resource'
                version        = '1.0.0'
                capabilities   = @('get', 'set', 'test')
                requireAdapter = 'Test/Adapter'
                path           = 'invalidReturn.dsc.adaptedResource.json'
                $operation     = @{ return = 'diff' }
                schema         = @{ embedded = @{ type = 'object' } }
            } | ConvertTo-Json -Depth 5
            $manifestDir = Join-Path $TestDrive "invalidReturn-$operation"
            $null = New-Item -Path $manifestDir -ItemType Directory
            Set-Content -Path (Join-Path $manifestDir 'invalidReturn.dsc.adaptedResource.json') -Value $manifest

            $oldPath = $env:DSC_RESOURCE_PATH
            $oldRestrictedPath = $env:DSC_RESTRICTED_PATH
            try {
                # DSC_RESTRICTED_PATH takes precedence over DSC_RESOURCE_PATH
                $env:DSC_RESTRICTED_PATH = $null
                $env:DSC_RESOURCE_PATH = $manifestDir + [System.IO.Path]::PathSeparator + (Split-Path (Get-Command dsctest).Source)
                $out = dsc resource list 'Adapted/InvalidReturn' 2>$TestDrive/error.txt
                $errorTxt = Get-Content -Path $TestDrive/error.txt -Raw
                # Discovery skips the invalid manifest with a warning instead of failing
                $LASTEXITCODE | Should -Be 0 -Because $errorTxt
                $out | Should -BeNullOrEmpty
                $errorTxt | Should -BeLike '*unknown variant*diff*'
            }
            finally {
                $env:DSC_RESOURCE_PATH = $oldPath
                $env:DSC_RESTRICTED_PATH = $oldRestrictedPath
            }
        }
    }
}

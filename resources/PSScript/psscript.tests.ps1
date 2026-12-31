# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

BeforeDiscovery {
    $testCases = if ($IsWindows) {
        @(
            @{
                resourceType = 'Microsoft.DSC.Transitional/PowerShellScript'
            }
            @{
                resourceType = 'Microsoft.DSC.Transitional/WindowsPowerShellScript'
            }
        )
    } else {
        @(
            @{
                resourceType = 'Microsoft.DSC.Transitional/PowerShellScript'
            }
        )
    }
}

Describe 'Tests for PSScript resource' {
    BeforeAll {
        $redactedDiagnostic = '(?:JSON-RPC resource|Child process) diagnostic details are redacted'
    }

    It 'Get operation returns the script content for <resourceType>' -TestCases $testCases {
        param($resourceType)

        $yaml = @"
        getScript: |
          "Hello, World!"
          1+1
        setScript: |
          throw 'This should not be executed'
"@
        $result = dsc resource get -r $resourceType -i $yaml 2> $TestDrive/error.txt | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.txt -Raw | Out-String)
        $result.actualState.output.Count | Should -Be 2 -Because ($result | ConvertTo-Json | Out-String)
        $result.actualState.output[0] | Should -BeExactly "Hello, World!"
        $result.actualState.output[1] | Should -BeExactly 2
    }

    It 'Set operation executes the script for <resourceType>' -TestCases $testCases {
        param($resourceType)

        $yaml = @"
        setScript: |
          "Hello, World!"
          1+1
"@
        $result = dsc resource set -r $resourceType -i $yaml 2> $TestDrive/error.txt | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.txt -Raw | Out-String)
        $result.afterState.output.Count | Should -Be 2 -Because ($result | ConvertTo-Json | Out-String)
        $result.afterState.output[0] | Should -BeExactly "Hello, World!"
        $result.afterState.output[1] | Should -BeExactly 2
    }

    It 'Get w/ Set operation succeeds for <resourceType>' -TestCases $testCases {
        param($resourceType)

        $yaml = @"
        getScript: |
          "Hello, World!"
          1+1
        setScript: |
          "Hello, World!"
          2+2
"@
        $result = dsc resource set -r $resourceType -i $yaml 2> $TestDrive/error.txt | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.txt -Raw | Out-String)
        $result.beforeState.output.Count | Should -Be 2 -Because ($result | ConvertTo-Json | Out-String)
        $result.beforeState.output[0] | Should -BeExactly "Hello, World!"
        $result.beforeState.output[1] | Should -BeExactly 2
        $result.afterState.output.Count | Should -Be 2
        $result.afterState.output[0] | Should -BeExactly "Hello, World!"
        $result.afterState.output[1] | Should -BeExactly 4
    }

    It 'Test operation returns in desired state for <resourceType>' -TestCases $testCases {
        param($resourceType)

        $yaml = @'
        testScript: |
            $true
'@
        $result = dsc resource test -r $resourceType -i $yaml 2> $TestDrive/error.txt | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.txt -Raw | Out-String)
        $result.InDesiredState | Should -BeTrue
    }

    It 'Test operation returns not in desired state for <resourceType>' -TestCases $testCases {
        param($resourceType)

        $yaml = @'
        testScript: |
            $false
'@
        $result = dsc resource test -r $resourceType -i $yaml 2> $TestDrive/error.txt | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.txt -Raw | Out-String)
        $result.InDesiredState | Should -BeFalse
    }

    It 'Test operation returns error for non-boolean result for <resourceType>' -TestCases $testCases {
        param($resourceType)

        $yaml = @'
        testScript: |
            "This is not a boolean"
'@
        $result = dsc resource test -r $resourceType -i $yaml 2> $TestDrive/error.txt | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 2 -Because (Get-Content $TestDrive/error.txt -Raw | Out-String)
        $result | Should -BeNullOrEmpty -Because "Test operation should return an error"
        $errorLog = Get-Content $TestDrive/error.txt -Raw
        $errorLog | Should -Match "\bERROR\b.*$redactedDiagnostic"
        $errorLog | Should -Not -Match 'Test operation did not return a single boolean value'
    }

    It 'Test operation returns error for multiple boolean results for <resourceType>' -TestCases $testCases {
        param($resourceType)

        $yaml = @'
        testScript: |
            $true
            $false
'@
        $result = dsc resource test -r $resourceType -i $yaml 2> $TestDrive/error.txt | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 2 -Because (Get-Content $TestDrive/error.txt -Raw | Out-String)
        $result | Should -BeNullOrEmpty -Because "Test operation should return an error"
        $errorLog = Get-Content $TestDrive/error.txt -Raw
        $errorLog | Should -Match "\bERROR\b.*$redactedDiagnostic"
        $errorLog | Should -Not -Match 'Test operation did not return a single boolean value'
    }

    It 'Empty setScript is ignored for <resourceType>' -TestCases $testCases {
        param($resourceType)

        $yaml = @'
        getScript: |
          "Hello, World!"
          1+1
        testScript: |
          $true
'@

        $result = dsc resource set -r $resourceType -i $yaml 2> $TestDrive/error.txt | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.txt -Raw | Out-String)
        $result.beforeState.output.Count | Should -Be 2 -Because ($result | ConvertTo-Json | Out-String)
        $result.beforeState.output[0] | Should -BeExactly "Hello, World!"
        $result.beforeState.output[1] | Should -BeExactly 2
        $result.afterState.output.Count | Should -Be 0
    }

    It 'Empty getScript is ignored for <resourceType>' -TestCases $testCases {
        param($resourceType)

        $yaml = @'
        setScript: |
          "Hello, World!"
          1+1
        testScript: |
          $true
'@
        $result = dsc resource get -r $resourceType -i $yaml 2> $TestDrive/error.txt | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.txt -Raw | Out-String)
        $result.actualState.output.Count | Should -Be 0 -Because ($result | ConvertTo-Json | Out-String)
    }

    It 'Empty testScript is ignored for <resourceType>' -TestCases $testCases {
        param($resourceType)

        $yaml = @'
        getScript: |
          "Hello, World!"
          1+1
        setScript: |
          "Hello, World!"
          2+2
'@
        $result = dsc resource test -r $resourceType -i $yaml 2> $TestDrive/error.txt | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.txt -Raw | Out-String)
        $result.InDesiredState | Should -BeTrue
    }

    It 'Write-Warning shows up as warn traces for <resourceType>' -TestCases $testCases {
        param($resourceType)

        $yaml = @'
        getScript: |
          Write-Warning "This is a warning"
          Write-Warning "This is second warning"
'@

        $result = dsc resource get -r $resourceType -i $yaml 2> $TestDrive/error.txt | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.txt -Raw | Out-String)
        $result.actualState.output.Count | Should -Be 0 -Because ($result | ConvertTo-Json | Out-String)
        $errorLog = Get-Content $TestDrive/error.txt -Raw
        [regex]::Matches($errorLog, "\bWARN\b.*$redactedDiagnostic").Count | Should -Be 2 -Because $errorLog
        $errorLog | Should -Not -Match 'This is (a|second) warning'
    }

    It 'Write-Error shows up as error traces for <resourceType>' -TestCases $testCases {
        param($resourceType)

        $yaml = @'
        getScript: |
          Write-Error "This is an error"
'@

        $result = dsc resource get -r $resourceType -i $yaml 2> $TestDrive/error.txt | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 2 -Because (Get-Content $TestDrive/error.txt -Raw | Out-String)
        $errorLog = Get-Content $TestDrive/error.txt -Raw
        $result.actualState.output.Count | Should -Be 0 -Because ($result | ConvertTo-Json | Out-String)
        $errorLog | Should -Match "\bERROR\b.*$redactedDiagnostic"
        $errorLog | Should -Not -Match 'This is an error'
    }

    It 'Write-Verbose shows up as info traces for <resourceType>' -TestCases $testCases {
        param($resourceType)

        $yaml = @'
        getScript: |
          Write-Verbose "This is a verbose message"
'@
        $result = dsc -l info resource get -r $resourceType -i $yaml 2> $TestDrive/error.txt | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.txt -Raw | Out-String)
        $errorLog = Get-Content $TestDrive/error.txt -Raw
        $result.actualState.output.Count | Should -Be 0 -Because ($result | ConvertTo-Json | Out-String)
        $errorLog | Should -Match "\bINFO\b.*$redactedDiagnostic"
        $errorLog | Should -Not -Match 'This is a verbose message'
    }

    It 'Write-Debug shows up as debug traces for <resourceType>' -TestCases $testCases {
        param($resourceType)

        $yaml = @'
        getScript: |
          Write-Debug "This is a debug message"
'@
        $result = dsc -l debug resource get -r $resourceType -i $yaml 2> $TestDrive/error.txt | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.txt -Raw | Out-String)
        $errorLog = Get-Content $TestDrive/error.txt -Raw
        $result.actualState.output.Count | Should -Be 0 -Because ($result | ConvertTo-Json | Out-String)
        $errorLog | Should -Match "\bDEBUG\b.*$redactedDiagnostic"
        $errorLog | Should -Not -Match 'This is a debug message'
    }

    It 'Write-Information shows up as trace traces for <resourceType>' -TestCases $testCases {
        param($resourceType)

        $yaml = @'
        getScript: |
          $InformationPreference = 'Continue'
          Write-Information "This is an information message"
'@
        $result = dsc -l trace resource get -r $resourceType -i $yaml 2> $TestDrive/error.txt | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.txt -Raw | Out-String)
        $errorLog = Get-Content $TestDrive/error.txt -Raw
        $result.actualState.output.Count | Should -Be 0 -Because ($result | ConvertTo-Json | Out-String)
        $errorLog | Should -Match "\bTRACE\b.*$redactedDiagnostic"
        $errorLog | Should -Not -Match 'This is an information message'
    }

    It 'A thrown exception results in an error for <resourceType>' -TestCases $testCases {
        param($resourceType)

        $yaml = @'
        getScript: |
          throw "This is an exception"
'@
        $result = dsc resource get -r $resourceType -i $yaml 2> $TestDrive/error.txt | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 2 -Because (Get-Content $TestDrive/error.txt -Raw | Out-String)
        $errorLog = Get-Content $TestDrive/error.txt -Raw
        $result.actualState.output.Count | Should -Be 0 -Because ($result | ConvertTo-Json | Out-String)
        $errorLog | Should -Match "\bERROR\b.*$redactedDiagnostic"
        $errorLog | Should -Not -Match 'This is an exception'
    }

    It 'Sample config works' {
        $configPath = Join-Path $PSScriptRoot '../../dsc/examples/psscript.dsc.yaml'
        $result = dsc config get -f $configPath 2> $TestDrive/error.txt | ConvertFrom-Json -Depth 10
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.txt -Raw | Out-String)
        $result.results[0].result.actualState.output.Count | Should -Be 2 -Because ($result | ConvertTo-Json -Depth 10 | Out-String)
        $result.results[0].result.actualState.output[0] | Should -BeExactly 'My name is Steve'
        $result.results[0].result.actualState.output[1] | Should -BeExactly 'My color is green'
    }

    It 'Input can be a string for <resourceType>' -TestCases $testCases {
        param($resourceType)

        $yaml = @'
        getScript: |
          param($inputObj)
          "Input: $inputObj"
        input: "This is a string"
'@
        $result = dsc resource get -r $resourceType -i $yaml 2> $TestDrive/error.txt | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.txt -Raw | Out-String)
        $result.actualState.output.Count | Should -Be 1 -Because ($result | ConvertTo-Json -Depth 10 | Out-String)
        $result.actualState.output.GetType().Name | Should -Be 'String'
        $result.actualState.output | Should -BeExactly "Input: This is a string"
    }

    It 'Input without param block is an error for <resourceType>' -TestCases $testCases {
        param($resourceType)

        $yaml = @'
        getScript: |
          "This should fail"
        input: "This is a string"
'@
        dsc resource get -r $resourceType -i $yaml 2> $TestDrive/error.txt | ConvertFrom-Json
        $errorLog = Get-Content $TestDrive/error.txt -Raw
        $LASTEXITCODE | Should -Be 2 -Because $errorLog
        $errorLog | Should -Match "\bERROR\b.*$redactedDiagnostic"
        $errorLog | Should -Not -Match 'Input was provided but script does not have a parameter to accept input'
    }

    It 'Param without input is an error for <resourceType>' -TestCases $testCases {
        param($resourceType)

        $yaml = @'
        getScript: |
          param($inputObj)
          "This should fail"
'@
        dsc resource get -r $resourceType -i $yaml 2> $TestDrive/error.txt | ConvertFrom-Json
        $errorLog = Get-Content $TestDrive/error.txt -Raw
        $LASTEXITCODE | Should -Be 2 -Because $errorLog
        $errorLog | Should -Match "\bERROR\b.*$redactedDiagnostic"
        $errorLog | Should -Not -Match "Script has a parameter 'inputObj' but no input was provided"
    }

    It 'Write-Host results in an info message for <resourceType>' -TestCases $testCases {
        param($resourceType)

        $yaml = @'
        getScript: |
          Write-Warning "This is a warning"
          Write-Host "This is a host message"
          Write-Verbose "This is a verbose message"
'@
        $result = dsc -l trace resource get -r $resourceType -i $yaml 2> $TestDrive/error.txt | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.txt -Raw | Out-String)
        $errorLog = Get-Content $TestDrive/error.txt -Raw
        $result.actualState.output.Count | Should -Be 0 -Because ($result | ConvertTo-Json | Out-String)
        $errorLog | Should -Match "\bWARN\b.*$redactedDiagnostic"
        [regex]::Matches($errorLog, "\bINFO\b.*$redactedDiagnostic").Count | Should -Be 2 -Because $errorLog
        $errorLog | Should -Not -Match 'This is a (warning|host message|verbose message)'
    }

    It 'Non-terminating errors do not cause script to fail' -TestCases $testCases {
        param($resourceType)

        $yaml = @'
        getScript: |
          Get-Item "ThisFileDoesNotExist.txt" -ErrorAction SilentlyContinue
          "This should still be output"
'@
        $result = dsc -l debug resource get -r $resourceType -i $yaml 2> $TestDrive/error.txt | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content $TestDrive/error.txt -Raw | Out-String)
        $result.actualState.output.Count | Should -Be 1 -Because ($result | ConvertTo-Json -Depth 10 | Out-String)
        $result.actualState.output.GetType().Name | Should -Be 'String'
        $result.actualState.output | Should -BeExactly "This should still be output"
        $errorLog = Get-Content $TestDrive/error.txt -Raw
        $errorLog | Should -Match "\bDEBUG\b.*$redactedDiagnostic"
        $errorLog | Should -Not -Match 'Non-terminating errors occurred during script execution'
    }

    It 'Terminating errors result in an error for <resourceType>' -TestCases $testCases {
        param($resourceType)

        $yaml = @'
        getScript: |
            Get-Item "ThisFileDoesNotExist.txt" -ErrorAction Stop
'@
        $result = dsc resource get -r $resourceType -i $yaml 2> $TestDrive/error.txt | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 2 -Because (Get-Content $TestDrive/error.txt -Raw | Out-String)
        $result.actualState.output.Count | Should -Be 0 -Because ($result | ConvertTo-Json | Out-String)
        $errorLog = Get-Content $TestDrive/error.txt -Raw
        $errorLog | Should -Match "\bERROR\b.*$redactedDiagnostic"
        $errorLog | Should -Not -Match 'Cannot find path'
    }
}

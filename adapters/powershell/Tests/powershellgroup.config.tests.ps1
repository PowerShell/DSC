# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

Describe 'PowerShell adapter resource tests' {

  BeforeAll {
    $OldPSModulePath = $env:PSModulePath
    $env:PSModulePath += [System.IO.Path]::PathSeparator + $PSScriptRoot
    $pwshConfigPath = Join-path $PSScriptRoot "class_ps_resources.dsc.yaml"

    if ($IsLinux -or $IsMacOS) {
      $cacheFilePath = Join-Path $env:HOME ".dsc" "PSAdapterCache.json"
    }
    else {
      $cacheFilePath = Join-Path $env:LocalAppData "dsc" "PSAdapterCache.json"
    }
  }

  AfterAll {
    $env:PSModulePath = $OldPSModulePath
  }

  BeforeEach {
    Remove-Item -Force -ErrorAction Ignore -Path $cacheFilePath
  }

  It 'Get works on config with class-based resources' {

    $r = Get-Content -Raw $pwshConfigPath | dsc -l trace config get -f - 2> $TestDrive/tracing.txt
    $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw -Path $TestDrive/tracing.txt)
    $res = $r | ConvertFrom-Json
    $res.results[0].result.actualState.result[0].properties.Prop1 | Should -BeExactly 'ValueForProp1'
    $res.results[0].result.actualState.result[0].properties.EnumProp | Should -BeExactly 'Expected'
  }

  It 'Get does not work on config when module does not exist' {

    $yaml = @'
            $schema: https://raw.githubusercontent.com/PowerShell/DSC/main/schemas/2024/04/config/document.json
            resources:
            - name: Working with class-based resources
              type: Microsoft.DSC/PowerShell
              properties:
                resources:
                - name: Class-resource Info
                  type: TestClassResourceNotExist/TestClassResourceNotExist
'@
    $yaml | dsc -l trace config get -f - 2> "$TestDrive/tracing.txt"
    $logContent = Get-Content -Raw -Path "$TestDrive/tracing.txt"
    $LASTEXITCODE | Should -Be 2 -Because $logContent
    $logContent | Should -Match 'ERROR.*\[exit code 1\] Child process diagnostic details are redacted'
    $logContent | Should -Not -Match "DSC resource 'TestClassResourceNotExist/TestClassResourceNotExist' module not found"
  }

  It 'Test works on config with class-based resources' {

    $r = Get-Content -Raw $pwshConfigPath | dsc config test -f -
    $LASTEXITCODE | Should -Be 0
    $res = $r | ConvertFrom-Json
    $res.results[0].result.actualState.result[0] | Should -Not -BeNull
  }

  It 'Set works on config with class-based resources' {

    $r = Get-Content -Raw $pwshConfigPath | dsc config set -f -
    $LASTEXITCODE | Should -Be 0
    $res = $r | ConvertFrom-Json
    $res.results.result.afterState.result[0].type | Should -Be "TestClassResource/TestClassResource"
  }

  It 'Export works on config with class-based resources' {

    $yaml = @'
            $schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            resources:
            - name: Working with class-based resources
              type: Microsoft.DSC/PowerShell
              properties:
                resources:
                - name: Class-resource Info
                  type: TestClassResource/TestClassResource
'@
    $out = $yaml | dsc config export -f -
    $LASTEXITCODE | Should -Be 0
    $res = $out | ConvertFrom-Json
    $res.'$schema' | Should -BeExactly 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
    $res.'resources' | Should -Not -BeNullOrEmpty
    $res.resources[0].properties.result.count | Should -Be 5
    $res.resources[0].properties.result[0].Name | Should -Be "Object1"
    $res.resources[0].properties.result[0].Prop1 | Should -Be "Property of object1"
  }

  It 'Export fails when class-based resource does not implement' {
    $yaml = @'
            $schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            resources:
            - name: Working with class-based resources
              type: Microsoft.DSC/PowerShell
              properties:
                resources:
                - name: Class-resource Info
                  type: TestClassResource/NoExport
'@
    $null = $yaml | dsc -l trace config export -f - 2>$TestDrive/error.log
    $logContent = Get-Content -Raw -Path $TestDrive/error.log
    $LASTEXITCODE | Should -Be 2 -Because $logContent
    $logContent | Should -Match 'ERROR.*\[exit code 1\] Child process diagnostic details are redacted'
    $logContent | Should -Not -Match 'Export method not implemented by resource'
  }

  It 'Export works with filtered export property' {
    $yaml = @'
            $schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            resources:
            - name: Working with class-based resources
              type: Microsoft.DSC/PowerShell
              properties:
                resources:
                - name: Class-resource Info
                  type: TestClassResource/FilteredExport
                  properties:
                    Name: 'FilteredExport'
'@
    $out = $yaml | dsc -l trace config export -f - 2> "$TestDrive/export_trace.txt"
    $LASTEXITCODE | Should -Be 0
    $res = $out | ConvertFrom-Json
    $res.'$schema' | Should -BeExactly 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
    $res.'resources' | Should -Not -BeNullOrEmpty
    $res.resources[0].properties.result.count | Should -Be 1
    $res.resources[0].properties.result[0].Name | Should -Be "FilteredExport"
    $res.resources[0].properties.result[0].Prop1 | Should -Be "Filtered Property for FilteredExport"
    $traceLog = Get-Content -Raw -Path "$TestDrive/export_trace.txt"
    $traceLog | Should -Not -Match 'Properties provided for filtered export'
  }

  It 'Export fails when filtered export is requested but not implemented' {
    $yaml = @'
            $schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            resources:
            - name: Working with class-based resources
              type: Microsoft.DSC/PowerShell
              properties:
                resources:
                - name: Class-resource Info
                  type: TestClassResource/NoExport
                  properties:
                    Name: 'SomeFilter'
'@
    $out = $yaml | dsc config export -f - 2>&1 | Out-String
    $LASTEXITCODE | Should -Be 2
    $out | Should -Not -BeNullOrEmpty
    $out | Should -Match 'ERROR.*\[exit code 1\] Child process diagnostic details are redacted'
    $out | Should -Not -Match 'Export method with parameters not implemented by resource'
  }

  It 'Custom psmodulepath in config works' {

    $OldPSModulePath = $env:PSModulePath
    Copy-Item -Recurse -Force -Path "$PSScriptRoot/TestClassResource" -Destination $TestDrive
    Rename-Item -Path "$PSScriptRoot/TestClassResource" -NewName "_TestClassResource"

    try {
      $psmp = "`$env:PSModulePath" + [System.IO.Path]::PathSeparator + $TestDrive
      $yaml = @"
            `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            resources:
            - name: Working with class-based resources
              type: Microsoft.DSC/PowerShell
              properties:
                psmodulepath: $psmp
                resources:
                - name: Class-resource Info
                  type: TestClassResource/TestClassResource
"@
      $out = $yaml | dsc config export -f -
      $LASTEXITCODE | Should -Be 0
      $res = $out | ConvertFrom-Json
      $res.'$schema' | Should -BeExactly 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
      $res.'resources' | Should -Not -BeNullOrEmpty
      $res.resources[0].properties.result.count | Should -Be 5
      $res.resources[0].properties.result[0].Name | Should -Be "Object1"
      $res.resources[0].properties.result[0].Prop1 | Should -Be "Property of object1"
    }
    finally {
      Rename-Item -Path "$PSScriptRoot/_TestClassResource" -NewName "TestClassResource"
      $env:PSModulePath = $OldPSModulePath
    }
  }

  It 'DSCConfigRoot macro is working when config is from a file' {

    $yaml = @"
            `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            resources:
            - name: Working with class-based resources
              type: Microsoft.DSC/PowerShell
              properties:
                resources:
                - name: Class-resource Info
                  type: TestClassResource/TestClassResource
                  properties:
                    Name: "[envvar('DSC_CONFIG_ROOT')]"
"@

    $config_path = "$TestDrive/test_config.dsc.yaml"
    $yaml | Set-Content -Path $config_path

    $out = dsc config get --file $config_path
    $LASTEXITCODE | Should -Be 0
    $res = $out | ConvertFrom-Json
    $res.results.result.actualState.result.properties.Name | Should -Be $TestDrive
    $res.results.result.actualState.result.properties.Prop1 | Should -Be $TestDrive
  }

  It 'DSC_CONFIG_ROOT env var is cwd when config is piped from stdin' {

    $yaml = @"
            `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            resources:
            - name: Working with class-based resources
              type: Microsoft.DSC/PowerShell
              properties:
                resources:
                - name: Class-resource Info
                  type: TestClassResource/TestClassResource
                  properties:
                    Name: "[envvar('DSC_CONFIG_ROOT')]"
"@
    $out = $yaml | dsc config get -f - | ConvertFrom-Json
    $LASTEXITCODE | Should -Be 0
    $out.results[0].result.actualState.result[0].properties.Name | Should -BeExactly (Get-Location).Path
  }

  It 'DSC Configuration Document with key-value pair works' {
    $yaml = @"
            `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            resources:
            - name: Working with class-based resources
              type: Microsoft.DSC/PowerShell
              properties:
                resources:
                - name: Class-resource Info
                  type: TestClassResource/TestClassResource
                  properties:
                    Name: 'TestClassResource1'
                    HashTableProp:
                      Name: 'DSCv3'
"@

    $out = $yaml | dsc config get -f - | ConvertFrom-Json
    $LASTEXITCODE | Should -Be 0
    $out.results.result.actualState.result.properties.HashTableProp.Name | Should -BeExactly 'DSCv3'
  }

  It 'Config calling PS Resource directly works for <operation> with metadata <metadata> and adapter <adapter>' -TestCases @(
    @{ Operation = 'get'; directive = 'requireAdapter: '; adapter = 'Microsoft.DSC/PowerShell' }
    @{ Operation = 'set'; directive = 'requireAdapter: '; adapter = 'Microsoft.DSC/PowerShell' }
    @{ Operation = 'test'; directive = 'requireAdapter: '; adapter = 'Microsoft.DSC/PowerShell' }
    @{ Operation = 'get'; directive = 'requireAdapter: '; adapter = 'Microsoft.Adapter/PowerShell' }
    @{ Operation = 'set'; directive = 'requireAdapter: '; adapter = 'Microsoft.Adapter/PowerShell' }
    @{ Operation = 'test'; directive = 'requireAdapter: '; adapter = 'Microsoft.Adapter/PowerShell' }
    @{ Operation = 'get'; directive = '' }
    @{ Operation = 'set'; directive = '' }
    @{ Operation = 'test'; directive = '' }
  ) {
    param($Operation, $directive, $adapter)

    $yaml = @"
            `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            resources:
            - name: Class-resource Info
              type: TestClassResource/TestClassResource
              directives:
                $directive$adapter
              properties:
                name: 'TestClassResource1'
                hashTableProp:
                  Name: 'DSCv3'
                prop1: foo
"@
    $out = dsc -l trace config $operation -i $yaml 2> $TestDrive/tracing.txt
    $text = $out | Out-String
    $out = $out | ConvertFrom-Json
    $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw -Path $TestDrive/tracing.txt)
    switch ($Operation) {
      'get' {
        $out.results[0].result.actualState.Name | Should -BeExactly 'TestClassResource1' -Because ("$text`n" + (Get-Content -Raw -Path $TestDrive/tracing.txt))
      }
      'set' {
        $out.results[0].result.beforeState.Name | Should -BeExactly 'TestClassResource1' -Because $text
        $out.results[0].result.afterState.Name | Should -BeExactly 'TestClassResource1' -Because $text
      }
      'test' {
        $out.results[0].result.inDesiredState | Should -BeFalse -Because $text
      }
    }
    if ($directive -eq 'requireAdapter: ') {
      "$TestDrive/tracing.txt" | Should -FileContentMatch "Invoking $Operation for '$adapter'" -Because (Get-Content -Raw -Path $TestDrive/tracing.txt)
    }
    if ($adapter -eq 'Microsoft.DSC/PowerShell') {
      (Get-Content -Raw -Path $TestDrive/tracing.txt) | Should -Match "Resource 'Microsoft.DSC/PowerShell' is deprecated" -Because (Get-Content -Raw -Path $TestDrive/tracing.txt)
    }
  }

  It 'Config works with credential object' {
    $yaml = @"
        `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
        parameters:
          Credential:
            type: secureObject
            defaultValue:
              username: User
              password: Password
        resources:
        - name: Working with classic DSC resources
          type: Microsoft.DSC/PowerShell
          properties:
            resources:
            - name: Class-resource Info
              type: TestClassResource/TestClassResource
              properties:
                Name: TestClassResource1
                Prop1: ValueForProp1
                Credential: "[parameters('Credential')]"
"@
    $out = dsc config get -i $yaml | ConvertFrom-Json
    $LASTEXITCODE | Should -Be 0
    $out.results.result.actualstate.result.properties.Credential.UserName | Should -Be 'User'
    $out.results.result.actualState.result.properties.Credential.Password.Length | Should -Not -BeNullOrEmpty
  }

  It 'Config does not work when credential properties are missing required fields' {
    $yaml = @"
        `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
        resources:
        - name: Class-resource credential info
          type: TestClassResource/TestClassResource
          properties:
            name: 'TestClassResource'
            credential:
              UserName: 'User'
              OtherProperty: 'Password'
"@
    $out = dsc config get -i $yaml 2>&1 | Out-String
    $LASTEXITCODE | Should -Be 2
    $out | Should -Not -BeNullOrEmpty
    $out | Should -Match 'ERROR.*(\[exit code 1\] Child process|JSON-RPC resource) diagnostic details are redacted'
    $out | Should -Not -Match "requires both 'username' and 'password' properties"
  }

  It 'Config get is able to return proper enum value' {
    $yaml = @"
        `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
        resources:
        - name: Class-resource Info
          type: TestClassResource/TestClassResource
          properties:
            name: 'TestClassResource'
            ensure: 'Present'
"@

    $out = dsc config get -i $yaml | ConvertFrom-Json
    $LASTEXITCODE | Should -Be 0
    $out.results.result.actualState.Ensure | Should -Be 'Present'
  }

  It 'Config export is able to return proper enum value' {
    $yaml = @"
      `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
      resources:
      - name: Working with class-based resources
        type: Microsoft.DSC/PowerShell
        properties:
          resources:
          - name: Class-resource Info
            type: TestClassResource/TestClassResource
"@

    $out = dsc config export -i $yaml | ConvertFrom-Json
    $LASTEXITCODE | Should -Be 0
    $out.resources[0].properties.result.count | Should -Be 5
    $out.resources[0].properties.result[0].Name | Should -Be "Object1"
    $out.resources[0].properties.result[0].Prop1 | Should -Be "Property of object1"
  }

  It 'Expressions get passed correctly to adapted resource' {
    $yaml = @"
        `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
        resources:
        - name: Class-resource Info
          type: TestClassResource/TestClassResource
          properties:
            name: EchoBack
            prop1: "[[this is a string literal]"
            enumProp: 'Expected'
"@
    $out = dsc config get -i $yaml | ConvertFrom-Json
    $LASTEXITCODE | Should -Be 0
    $out.results.result.actualState.Name | Should -BeExactly 'EchoBack'
    $out.results.result.actualState.Prop1 | Should -BeExactly '[this is a string literal]'
    $out.results.result.actualState.EnumProp | Should -BeExactly 'Expected'
  }

  Context 'Pretest behavior during set' {
    BeforeAll {
      $script:pretestOldPSModulePath = $env:PSModulePath
      $probeModuleDir = Join-Path $TestDrive 'PretestProbe' '1.0.0'
      New-Item -ItemType Directory -Path $probeModuleDir -Force | Out-Null

      @'
@{
    RootModule           = 'PretestProbe.psm1'
    ModuleVersion        = '1.0.0'
    GUID                 = '7f42a6b0-4d3e-4c11-9c2d-8840d29521a1'
    Author               = 'Microsoft Corporation'
    Description          = 'Probe resource for verifying adapter pretest behavior'
    DscResourcesToExport = @('Probe')
}
'@ | Set-Content -LiteralPath (Join-Path $probeModuleDir 'PretestProbe.psd1') -Force

      @'
[DscResource()]
class Probe {
    [DscProperty(Key)]
    [string] $Name

    [DscProperty()]
    [string] $LogPath

    [DscProperty()]
    [string] $DesiredValue

    [DscProperty()]
    [bool] $InDesiredState

    [DscProperty()]
    [bool] $ThrowOnTest

    [Probe] Get() {
        if ($this.LogPath) {
            Add-Content -LiteralPath $this.LogPath -Value 'Get'
        }
        $statePath = "$($this.LogPath).state"
        $current = if ($this.LogPath -and (Test-Path -LiteralPath $statePath)) {
            Get-Content -LiteralPath $statePath -Raw
        } else {
            'initial'
        }
        $result = [Probe]::new()
        $result.Name = $this.Name
        $result.LogPath = $this.LogPath
        $result.DesiredValue = $current
        $result.InDesiredState = $this.InDesiredState
        $result.ThrowOnTest = $this.ThrowOnTest
        return $result
    }

    [bool] Test() {
        if ($this.LogPath) {
            Add-Content -LiteralPath $this.LogPath -Value 'Test'
        }
        if ($this.ThrowOnTest) {
            throw 'Simulated Test failure'
        }
        return $this.InDesiredState
    }

    [void] Set() {
        if ($this.LogPath) {
            Add-Content -LiteralPath $this.LogPath -Value 'Set'
            Set-Content -LiteralPath "$($this.LogPath).state" -Value $this.DesiredValue -NoNewline
        }
    }
}
'@ | Set-Content -LiteralPath (Join-Path $probeModuleDir 'PretestProbe.psm1') -Force

      $env:PSModulePath = "$TestDrive" + [System.IO.Path]::PathSeparator + $env:PSModulePath

      function New-PretestConfig {
        param(
          [Parameter(Mandatory)]
          [string]$LogPath,
          [Parameter(Mandatory)]
          [string]$DesiredValue,
          [Parameter(Mandatory)]
          [bool]$InDesiredState,
          [switch]$ThrowOnTest,
          [switch]$IncludeChangedOutput
        )

        $properties = @{
          name           = 'probe1'
          logPath        = $LogPath
          desiredValue   = $DesiredValue
          inDesiredState = $InDesiredState
        }
        if ($ThrowOnTest) {
          $properties.throwOnTest = $true
        }

        $config = @{
          '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
          resources = @(
            @{
              name       = 'probe'
              type       = 'PretestProbe/Probe'
              directives = @{ requireAdapter = 'Microsoft.Adapter/PowerShell' }
              properties = $properties
            }
          )
        }
        if ($IncludeChangedOutput) {
          $config.outputs = @{
            changed = @{
              type  = 'bool'
              value = "[stateChanged(resourceId('PretestProbe/Probe', 'probe'))]"
            }
          }
        }

        return $config
      }
    }

    AfterAll {
      $env:PSModulePath = $script:pretestOldPSModulePath
    }

    It 'Skips Set() during dsc config set when Test() returns true' {
      $logPath = Join-Path $TestDrive 'pretest-true.log'
      $config = New-PretestConfig -LogPath $logPath -DesiredValue 'changed' -InDesiredState $true -IncludeChangedOutput

      $errorPath = Join-Path $TestDrive 'pretest-true-err.log'
      $out = dsc config set -i ($config | ConvertTo-Json -Depth 10) 2> $errorPath | ConvertFrom-Json
      $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorPath -Raw)
      $calls = @(Get-Content -LiteralPath $logPath)
      $calls | Should -Be @('Test', 'Get')
      $out.outputs.changed | Should -BeFalse
      $out.results[0].result.beforeState.desiredValue | Should -BeExactly 'initial'
      $out.results[0].result.beforeState.PSObject.Properties.Name | Should -Not -Contain '_inDesiredState'
      $out.results[0].result.afterState.desiredValue | Should -BeExactly 'initial'
      $out.results[0].result.afterState.PSObject.Properties.Name | Should -Not -Contain '_inDesiredState'
      $out.results[0].result.changedProperties | Should -BeNullOrEmpty
    }

    It 'Calls Test() before Set() during dsc config set when Test() returns false' {
      $logPath = Join-Path $TestDrive 'pretest-false.log'
      $config = New-PretestConfig -LogPath $logPath -DesiredValue 'updated' -InDesiredState $false -IncludeChangedOutput

      $errorPath = Join-Path $TestDrive 'pretest-false-err.log'
      $out = dsc config set -i ($config | ConvertTo-Json -Depth 10) 2> $errorPath | ConvertFrom-Json
      $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorPath -Raw)
      $calls = @(Get-Content -LiteralPath $logPath)
      $calls | Should -Contain 'Test'
      $calls | Should -Contain 'Set'
      [Array]::IndexOf($calls, 'Test') | Should -BeLessThan ([Array]::IndexOf($calls, 'Set'))
      $out.outputs.changed | Should -BeTrue
      $out.results[0].result.beforeState.desiredValue | Should -BeExactly 'initial'
      $out.results[0].result.afterState.desiredValue | Should -BeExactly 'updated'
      $out.results[0].result.changedProperties | Should -Contain 'desiredValue'
    }

    It 'Aborts before Set() during dsc config set when Test() throws' {
      $logPath = Join-Path $TestDrive 'pretest-throw.log'
      $config = New-PretestConfig -LogPath $logPath -DesiredValue 'should-not-apply' -InDesiredState $false -ThrowOnTest

      $errorPath = Join-Path $TestDrive 'pretest-throw-err.log'
      $null = dsc config set -i ($config | ConvertTo-Json -Depth 10) 2> $errorPath
      $errorLog = Get-Content -LiteralPath $errorPath -Raw
      $LASTEXITCODE | Should -Not -Be 0 -Because $errorLog
      $errorLog | Should -Match 'Simulated Test failure'
      $calls = @(Get-Content -LiteralPath $logPath)
      $calls | Should -Contain 'Test'
      $calls | Should -Not -Contain 'Set'
    }

    It 'Still invokes Set() directly during dsc resource set even when Test() returns true' {
      $logPath = Join-Path $TestDrive 'resource-set-direct.log'
      $inputJson = @{
        name           = 'probe1'
        logPath        = $logPath
        desiredValue   = 'direct'
        inDesiredState = $true
      } | ConvertTo-Json -Compress

      $errorPath = Join-Path $TestDrive 'resource-set-direct-err.log'
      $out = dsc resource set -r 'PretestProbe/Probe' -i $inputJson 2> $errorPath | ConvertFrom-Json
      $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorPath -Raw)
      $calls = @(Get-Content -LiteralPath $logPath)
      $calls | Should -Not -Contain 'Test'
      $calls | Should -Contain 'Set'
      $out.afterState.desiredValue | Should -BeExactly 'direct'
    }

    It 'Supports synthetic what-if during dsc config set --what-if without calling Set()' {
      $logPath = Join-Path $TestDrive 'config-set-whatif.log'
      $config = New-PretestConfig -LogPath $logPath -DesiredValue 'preview' -InDesiredState $false

      $errorPath = Join-Path $TestDrive 'config-set-whatif-err.log'
      $out = dsc config set --what-if -i ($config | ConvertTo-Json -Depth 10) 2> $errorPath | ConvertFrom-Json
      $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorPath -Raw)
      $calls = @(Get-Content -LiteralPath $logPath)
      $calls | Should -Contain 'Test'
      $calls | Should -Not -Contain 'Set'
      $out.results[0].result.beforeState.desiredValue | Should -BeExactly 'initial'
      $out.results[0].result.beforeState.PSObject.Properties.Name | Should -Not -Contain '_inDesiredState'
      $out.results[0].result.afterState.desiredValue | Should -BeExactly 'preview'
      $out.results[0].result.afterState.PSObject.Properties.Name | Should -Not -Contain '_inDesiredState'
      $out.results[0].result.changedProperties | Should -Contain 'desiredValue'
    }

    It 'Reports no changes during synthetic what-if when Test() returns true' {
      $logPath = Join-Path $TestDrive 'config-set-whatif-compliant.log'
      $config = New-PretestConfig -LogPath $logPath -DesiredValue 'preview' -InDesiredState $true

      $errorPath = Join-Path $TestDrive 'config-set-whatif-compliant-err.log'
      $out = dsc config set --what-if -i ($config | ConvertTo-Json -Depth 10) 2> $errorPath | ConvertFrom-Json
      $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorPath -Raw)
      $calls = @(Get-Content -LiteralPath $logPath)
      $calls | Should -Be @('Test', 'Get')
      $out.results[0].result.beforeState.desiredValue | Should -BeExactly 'initial'
      $out.results[0].result.beforeState.PSObject.Properties.Name | Should -Not -Contain '_inDesiredState'
      $out.results[0].result.afterState.desiredValue | Should -BeExactly 'initial'
      $out.results[0].result.afterState.PSObject.Properties.Name | Should -Not -Contain '_inDesiredState'
      $out.results[0].result.changedProperties | Should -BeNullOrEmpty
    }
  }
}

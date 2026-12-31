# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

BeforeDiscovery {
    if ($IsWindows) {
        $identity = [System.Security.Principal.WindowsIdentity]::GetCurrent()
        $principal = [System.Security.Principal.WindowsPrincipal]::new($identity)
        $isElevated = $principal.IsInRole([System.Security.Principal.WindowsBuiltInRole]::Administrator)
    }
}

Describe 'WindowsPowerShell adapter resource tests - requires elevated permissions' -Skip:(!$IsWindows -or !$isElevated) {

  BeforeAll {
    $OldPSModulePath = $env:PSModulePath
    $dscHome = Split-Path (Get-Command dsc -ErrorAction Stop).Source -Parent
    $psexeHome = Split-Path (Get-Command powershell -ErrorAction Stop).Source -Parent
    $ps7exeHome = Split-Path (Get-Command pwsh -ErrorAction Stop).Source -Parent
    $oldDscRestrictedPath = $env:DSC_RESTRICTED_PATH
    $env:DSC_RESTRICTED_PATH = $dscHome + [System.IO.Path]::PathSeparator + $psexeHome + [System.IO.Path]::PathSeparator + $ps7exeHome
    $windowsPowerShellPath = Join-Path $testDrive 'WindowsPowerShell' 'Modules'
    $moduleFile = @"
@{
    RootModule           = 'PSClassResource.psm1'
    ModuleVersion        = '0.1.0'
    GUID                 = '1b2e177b-1819-4f51-8bc9-795dd8fae984'
    Author               = 'Microsoft Corporation'
    CompanyName          = 'Microsoft Corporation'
    Copyright            = '(c) Microsoft Corporation. All rights reserved.'
    Description          = 'DSC Resource for Windows PowerShell Class'
    PowerShellVersion    = '5.1'
    DscResourcesToExport = @(
        'PSClassResource'
    )
    PrivateData          = @{
        PSData = @{
            Tags       = @(
                'PSDscResource_PSClassResource'
            )
            DscCapabilities = @(
            'get'
            'test'
            'set'
            'export'
            )
        }
    }
}
"@
    $moduleFilePath = Join-Path $windowsPowerShellPath 'PSClassResource' '0.1.0' 'PSClassResource.psd1'
    if (-not (Test-Path -Path $moduleFilePath)) {
      New-Item -Path $moduleFilePath -ItemType File -Value $moduleFile -Force | Out-Null
    }

    $module = @'
enum Ensure {
    Present
    Absent
}

[DSCResource()]
class PSClassResource {
    [DscProperty(Key)]
    [string] $Name

    [string] $NonDscProperty

    hidden
    [string] $HiddenNonDscProperty

    [DscProperty()]
    [Ensure] $Ensure = [Ensure]::Present

    [DscProperty()]
    [PSCredential] $Credential

    PSClassResource() {
    }

    [PSClassResource] Get() {
        return $this
    }

    [bool] Test() {
        return $true
    }

    [void] Set() {
        if ($null -eq $this.Credential) {
          throw 'Credential property is required'
        }

        if ($this.Credential.UserName -ne 'MyUser') {
            throw 'Invalid user name'
        }
    }

    [string] WhatIf() {
        return 'What if'
    }

    static [PSClassResource[]] Export()
    {
        $resultList = [System.Collections.Generic.List[PSClassResource]]::new()
        $resultCount = 5
        if ($env:PSClassResourceResultCount) {
            $resultCount = $env:PSClassResourceResultCount
        }
        1..$resultCount | %{
            $obj = New-Object PSClassResource
            $obj.Name = "Object$_"
            $obj.Ensure = [Ensure]::Present
            $resultList.Add($obj)
        }

        return $resultList.ToArray()
    }
}
'@

    $modulePath = Join-Path $windowsPowerShellPath 'PSClassResource' '0.1.0' 'PSClassResource.psm1'
    if (-not (Test-Path -Path $modulePath)) {
      New-Item -Path $modulePath -ItemType File -Value $module -Force | Out-Null
    }

    ## Add script base Classs for testing and credential object

    $moduleFileScriptRootPSD1 = @"
@{
        # Script module or binary module file associated with this manifest.
        RootModule            = 'TestScriptBaseDSC.psm1'

        # Version number of this module.
        moduleVersion        = '0.0.1'

        # ID used to uniquely identify this module
        GUID                 = 'c3775be8-84a1-43f5-a99c-1b9f2d6bc178'

        # Author of this module
        Author               = ''

        # Company or vendor of this module
        CompanyName          = ''

        # Copyright statement for this module
        Copyright            = ''

        # Description of the functionality provided by this module
        Description          = ''

        # Minimum version of the Windows PowerShell engine required by this module
        PowerShellVersion    = '5.0'

        # Cmdlets to export from this module
        CmdletsToExport      = @()

        # Variables to export from this module
        VariablesToExport    = @()

        # Aliases to export from this module
        AliasesToExport      = @()

        # Dsc Resources to export from this module
        DscResourcesToExport = @('CredentialValidation')

        # Private data to pass to the module specified in RootModule/ModuleToProcess. This may also contain a PSData hashtable with additional module metadata used by PowerShell.
        PrivateData          = @{

            PSData = @{

                # Tags applied to this module. These help with module discovery in online galleries.
                Tags         = @('DesiredStateConfiguration', 'DSC', 'DSCResourceKit', 'DSCResource')

                # A URL to the license for this module.
                LicenseUri   = ''

                # A URL to the main website for this project.
                ProjectUri   = ''

                # A URL to an icon representing this module.
                IconUri      = ''

                # ReleaseNotes of this module
                ReleaseNotes = ''

                # Set to a prerelease string value if the release should be a prerelease.
                Prerelease   = ''
            } # End of PSData hashtable
        } # End of PrivateData hashtable
    }
"@

    $moduleScriptRootPSM1 = @"
    # Root module for CredentialValidationDsc
    # No code required
"@

    $moduleScriptCredentialValidationPSM1 = @'


    $VerbosePreference = 'SilentlyContinue'
    $InformationPreference = 'SilentlyContinue'
    $ProgressPreference = 'Continue'
    $ErrorActionPreference = 'SilentlyContinue'

    function Get-TargetResource {
        [System.Diagnostics.CodeAnalysis.SuppressMessageAttribute('PSAvoidGlobalVars', '')]
        [OutputType([Hashtable])]
        param (
            [Parameter(Mandatory)]
            [string] $Name,

            [Parameter(Mandatory = $true)]
            [System.Management.Automation.PSCredential]
            $Credential
        )
        Write-Verbose "[GET] Get Function running"
        return @{
                Name = $Name
                Credential = $Credential
        }

    }

    function Test-TargetResource {
        [System.Diagnostics.CodeAnalysis.SuppressMessageAttribute('PSAvoidGlobalVars', '')]
        [OutputType([System.Boolean])]
        param (
            [Parameter(Mandatory)]
            [string] $Name,

            [Parameter(Mandatory = $true)]
            [System.Management.Automation.PSCredential]
            $Credential

        )
        Write-Verbose "[TEST]Checking credentials"
        Write-Verbose "[TEST]Checking credentials UserName:  $($Credential.UserName)"
        Write-Verbose "[TEST]Checking credentials Password:  <redacted>"

      if ($null -eq $Credential) {
              $inDesiredState = $false
              return $false
            }

        if ($Credential.UserName -ne 'MyUser') {
                $inDesiredState = $false
        } else {
                $inDesiredState = $true
        }


        return $inDesiredState

    }

    function Set-TargetResource {
        [System.Diagnostics.CodeAnalysis.SuppressMessageAttribute('PSAvoidGlobalVars', '')]
        [CmdletBinding()]
        param (
            [Parameter(Mandatory)]
            [string] $Name,

            [Parameter(Mandatory = $true)]
            [System.Management.Automation.PSCredential]
            $Credential

        )

          if ($null -eq $Credential) {
              $inDesiredState = $false
              return $false
            }

            if ($Credential.UserName -ne 'MyUser') {
                    $inDesiredState = $false
            } else {
                    $inDesiredState = $true
            }


            return $inDesiredState
        Write-Verbose "[SET]Credential cannot be remediated by DSC."
    }

'@

    $moduleScriptCredentialValidationSchemaMof = @"
    [ClassVersion("1.0.0.0"), FriendlyName("CredentialValidation")]
    class CredentialValidation : OMI_BaseResource
    {
        [Key] string Name;
        [Required, Description("Test Credentials for Script Base"), EmbeddedInstance("MSFT_Credential")] String Credential;
    };
"@

    $ProgramFileModule = "$env:ProgramFiles\WindowsPowerShell\Modules"

    $modulePathRootPSM1 = Join-Path $ProgramFileModule 'TestScriptBaseDSC' '0.0.1' 'TestScriptBaseDSC.psm1'
        if (-not (Test-Path -Path $modulePathRootPSM1)) {
        New-Item -Path $modulePathRootPSM1 -ItemType File -Value $moduleScriptRootPSM1 -Force | Out-Null
    }


    $modulePathRootPSD1 = Join-Path $ProgramFileModule 'TestScriptBaseDSC' '0.0.1' 'TestScriptBaseDSC.psd1'
        if (-not (Test-Path -Path $modulePathRootPSD1)) {
        New-Item -Path $modulePathRootPSD1 -ItemType File -Value $moduleFileScriptRootPSD1 -Force | Out-Null
    }


    $modulePathScriptCredentialValidationPSM1 = Join-Path $ProgramFileModule 'TestScriptBaseDSC' '0.0.1' 'DSCResources' 'CredentialValidation' 'CredentialValidation.psm1'
    if (-not (Test-Path -Path $modulePathScriptCredentialValidationPSM1)) {
        #Write-Host "File will be created: $modulePathScriptCredentialValidationPSM1"
        New-Item -Path $modulePathScriptCredentialValidationPSM1 -ItemType File -Value $moduleScriptCredentialValidationPSM1 -Force | Out-Null
    }

    $modulePathScriptCredentialValidationSchemaMof = Join-Path $ProgramFileModule 'TestScriptBaseDSC' '0.0.1' 'DSCResources' 'CredentialValidation' 'CredentialValidation.schema.mof'
    if (-not (Test-Path -Path $modulePathScriptCredentialValidationSchemaMof)) {
        #Write-Host "File will be created: $modulePathScriptCredentialValidationSchemaMof"
        New-Item -Path $modulePathScriptCredentialValidationSchemaMof -ItemType File -Value $moduleScriptCredentialValidationSchemaMof -Force | Out-Null
    }

    $env:PSModulePath = $windowsPowerShellPath + [System.IO.Path]::PathSeparator + $env:PSModulePath + [System.IO.Path]::PathSeparator + $ProgramFileModule

    #Remove-Item "$env:LOCALAPPDATA\dsc\WindowsPSAdapterCache.json" -Force -ErrorAction SilentlyContinue

    #Invoke-DscCacheRefresh -Module "TestScriptBaseDSC"

    #$DscResource = Get-DscResource
    #write-host "Available DSC Resources: $($DscResource.Name -join ', ')"

  }


  AfterAll {
    $env:PSModulePath = $OldPSModulePath
    $env:DSC_RESTRICTED_PATH = $oldDscRestrictedPath
  }

  It '_inDesiredState is returned correction: <Context>' -TestCases @(
    @{ Context = 'Both running'; FirstState = 'Running'; SecondState = 'Running' }
    @{ Context = 'Both stopped'; FirstState = 'Stopped'; SecondState = 'Stopped' }
    @{ Context = 'First Stopped'; FirstState = 'Stopped'; SecondState = 'Running' }
    @{ Context = 'First Running'; FirstState = 'Running'; SecondState = 'Stopped' }
  ) {
    param($Context, $FirstState, $SecondState)
    $yaml = @"
`$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
resources:
  - name: Use Windows PowerShell resources
    type: Microsoft.Windows/WindowsPowerShell
    properties:
      resources:
      - name: Check Spooler service 1
        type: PsDesiredStateConfiguration/Service
        properties:
          Name: Spooler
          State: $FirstState
      - name: Check Spooler service 2
        type: PsDesiredStateConfiguration/Service
        properties:
          Name: Spooler
          State: $SecondState
"@

    $inDesiredState = if ($FirstState -eq $SecondState) {
      $FirstState -eq (Get-Service Spooler).Status
    }
    else {
      $false
    }

    $out = dsc -l trace config test -i $yaml 2>"$testdrive/error.log" | ConvertFrom-Json
    $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Path "$testdrive/error.log" -Raw | Out-String)
    $out.results[0].result.inDesiredState | Should -Be $inDesiredState
  }

  It 'Config works with credential object' {
  $yaml = @'
$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
resources:
  - name: Cred test
    type: PSClassResource/PSClassResource
    properties:
      name: Test
      credential:
        UserName: 'MyUser'
        Password: 'MyPassword'
'@

    $out = dsc -l debug config set -i $yaml 2> "$testdrive/error.log" | ConvertFrom-Json
    $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Path "$testdrive/error.log" -Raw | Out-String)
  }

  It 'Config does not work when credential properties are missing required fields' {
    $yaml = @'
        $schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
        resources:
        - name: Service info
          type: PsDesiredStateConfiguration/Service
          properties:
            name: Spooler
            credential:
              UserName: 'User'
              OtherProperty: 'Password'
'@
    # Compared to PowerShell we use test here as it filters out the properties
    $out = dsc -l debug config test -i $yaml 2> "$testdrive/error.log" | Out-String
    $errorLog = Get-Content -Path "$testdrive/error.log" -Raw
    $LASTEXITCODE | Should -Be 2 -Because $errorLog
    $out | Should -BeNullOrEmpty
    $errorLog | Should -Match 'ERROR.*(\[exit code 1\] Child process|JSON-RPC resource) diagnostic details are redacted'
    $errorLog | Should -Not -Match "requires both 'username' and 'password' properties"
  }

  ## Script base resources test running

It 'Config works with credential object Script base resources' {

$inDesiredState = $true

$yaml = @'
$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
resources:
- name: Working with classic DSC resources
  type: Microsoft.Windows/WindowsPowerShell
  properties:
    resources:
    - name: Script-resource Info
      type: TestScriptBaseDSC/CredentialValidation
      properties:
        Name: TestScriptResource1
        Credential:
           UserName: MyUser
           Password: Password
'@

$out = dsc -l trace config test -i $yaml 2>"$testdrive/error.log" | ConvertFrom-Json
$LASTEXITCODE | Should -Be 0 -Because (Get-Content -Path "$testdrive/error.log" -Raw | Out-String)
$out.results[0].result.inDesiredState | Should -Be $inDesiredState
}


# This works
It 'Not Valid credentials with Script base resources - wrong properties' {


$yaml = @'
$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
resources:
- name: Working with classic DSC resources
  type: Microsoft.Windows/WindowsPowerShell
  properties:
    resources:
    - name: Script-resource Info
      type: TestScriptBaseDSC/CredentialValidation
      properties:
        Name: TestScriptResource1
        Credential:
           username: MyUser
           Notpassword: Password
'@

$out = dsc -l trace config test -i $yaml 2>"$testdrive/error.log" | Out-String
$errorLog = Get-Content -Path "$testdrive/error.log" -Raw
$LASTEXITCODE | Should -Be 2 -Because $errorLog
$out | Should -BeNullOrEmpty
$errorLog | Should -Match 'ERROR.*\[exit code 1\] Child process diagnostic details are redacted'
$errorLog | Should -Not -Match "requires both 'username' and 'password' properties"

}



  It 'List works with class-based PS DSC resources' {
    $out = dsc resource list --adapter Microsoft.Windows/WindowsPowerShell 2> "$testdrive/error.log" | ConvertFrom-Json
    $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Path "$testdrive/error.log" -Raw | Out-String)
    $out.type | Should -Contain 'PSClassResource/PSClassResource' -Because ($out.type | Out-String)
    $out | Where-Object -Property type -EQ PSClassResource/PSClassResource | Select-Object -ExpandProperty implementedAs | Should -Be 1
    $capabilities = ($out | Where-Object -Property type -EQ 'PSClassResource/PSClassResource').capabilities
    $capabilities | Should -Contain 'setWhatIf'
    $capabilities | Should -Not -Contain 'whatIf'
    $capabilities | Should -BeIn @('get', 'test', 'set', 'export', 'setWhatIf')
  }

  It 'Get works with class-based PS DSC resources' {
    $out = dsc resource get -r PSClassResource/PSClassResource --input (@{name = 'TestName' } | ConvertTo-Json) 2> "$testdrive/error.log" | ConvertFrom-Json
    $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Path "$testdrive/error.log" -Raw | Out-String)
    $out.actualState.Name | Should -Be 'TestName'
    $out.actualState.Ensure | Should -Be 'Present'
    $propCount = $out.actualState | Get-Member -MemberType NoteProperty
    $propCount.Count | Should -Be 2 -Because ($out | Out-String)
  }

  It 'Set works with class-based PS DSC resources' {
    $out = dsc resource set -r PSClassResource/PSClassResource --input (@{name = 'TestName'; credential = @{"UserName" = "MyUser"; "Password" = "MyPassword"} } | ConvertTo-Json) 2> "$testdrive/error.log" | ConvertFrom-Json
    $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Path "$testdrive/error.log" -Raw | Out-String)
    $out.changedProperties.Count | Should -Be 0 -Because ($out | ConvertTo-Json -Depth 10 | Out-String)
  }

  It 'Export works with class-based PS DSC resources' {
    $out = dsc -l trace resource export -r PSClassResource/PSClassResource 2> "$testdrive/error.log" | ConvertFrom-Json
    $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Path "$testdrive/error.log" -Raw | Out-String)
    $out | Should -Not -BeNullOrEmpty
    $out.resources.count | Should -Be 5
    $out.resources[0].properties.Ensure | Should -Be 'Present' # Check for enum property
  }

  It 'Config calling PS Resource directly works for <operation> with metadata <metadata> and adapter <adapter>' -TestCases @(
    @{ Operation = 'get'; directive = 'requireAdapter: '; adapter = 'Microsoft.Windows/WindowsPowerShell' }
    @{ Operation = 'set'; directive = 'requireAdapter: '; adapter = 'Microsoft.Windows/WindowsPowerShell' }
    @{ Operation = 'test'; directive = 'requireAdapter: '; adapter = 'Microsoft.Windows/WindowsPowerShell' }
    @{ Operation = 'get'; directive = 'requireAdapter: '; adapter = 'Microsoft.Adapter/WindowsPowerShell' }
    @{ Operation = 'set'; directive = 'requireAdapter: '; adapter = 'Microsoft.Adapter/WindowsPowerShell' }
    @{ Operation = 'test'; directive = 'requireAdapter: '; adapter = 'Microsoft.Adapter/WindowsPowerShell' }
    @{ Operation = 'get'; directive = ''; adapter = '' }
    @{ Operation = 'set'; directive = ''; adapter = '' }
    @{ Operation = 'test'; directive = ''; adapter = '' }
  ) {
    param($Operation, $directive, $adapter)

    $yaml = @"
            `$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            resources:
            - name: Class-resource Info
              type: PSClassResource/PSClassResource
              directives:
                $directive$adapter
              properties:
                name: TestInstance
                credential:
                  UserName: 'MyUser'
                  Password: 'MyPassword'
"@
    $out = dsc -l trace config $operation -i $yaml 2> $TestDrive/tracing.txt
    $text = $out | Out-String
    $out = $out | ConvertFrom-Json
    $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw -Path $TestDrive/tracing.txt)
    switch ($Operation) {
      'get' {
        $out.results[0].result.actualState.Name | Should -BeExactly 'TestInstance' -Because ("$text`n" + (Get-Content -Raw -Path $TestDrive/tracing.txt))
      }
      'set' {
        $out.results[0].result.beforeState.Name | Should -BeExactly 'TestInstance' -Because $text
        if ($adapter -eq 'Microsoft.Adapter/WindowsPowerShell') {
          # the `single` mode of the adapter performs a `get` after `set` and returns that result so we can validate it
          $out.results[0].result.afterState.Name | Should -BeExactly 'TestInstance' -Because $text
        }
      }
      'test' {
        $out.results[0].result.inDesiredState | Should -BeTrue -Because $text
      }
    }
    if ($directive -eq 'requireAdapter: ') {
      "$TestDrive/tracing.txt" | Should -FileContentMatch "Invoking $Operation for '$adapter'" -Because (Get-Content -Raw -Path $TestDrive/tracing.txt)

    }
  }

  Context 'Pretest behavior during set' {
    BeforeAll {
      $winProbeDir = Join-Path $windowsPowerShellPath 'WinPretestProbe' '1.0.0'
      New-Item -ItemType Directory -Path $winProbeDir -Force | Out-Null

      @'
@{
    RootModule           = 'WinPretestProbe.psm1'
    ModuleVersion        = '1.0.0'
    GUID                 = 'a85b6d21-6c44-4d2c-8e77-1590b8f392c3'
    Author               = 'Microsoft Corporation'
    Description          = 'Windows PowerShell probe resource for verifying adapter pretest behavior'
    PowerShellVersion    = '5.1'
    DscResourcesToExport = @('WinProbe')
    PrivateData          = @{
        PSData = @{
            DscCapabilities = @('get', 'test', 'set')
        }
    }
}
'@ | Set-Content -LiteralPath (Join-Path $winProbeDir 'WinPretestProbe.psd1') -Force

      @'
[DscResource()]
class WinProbe {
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

    [WinProbe] Get() {
        if ($this.LogPath) {
            Add-Content -LiteralPath $this.LogPath -Value 'Get'
        }
        $statePath = "$($this.LogPath).state"
        $current = if ($this.LogPath -and (Test-Path -LiteralPath $statePath)) {
            Get-Content -LiteralPath $statePath -Raw
        } else {
            'initial'
        }
        $result = [WinProbe]::new()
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
'@ | Set-Content -LiteralPath (Join-Path $winProbeDir 'WinPretestProbe.psm1') -Force

      function New-WinPretestConfig {
        param(
          [Parameter(Mandatory)]
          [string]$ResourceType,
          [Parameter(Mandatory)]
          [hashtable]$Properties,
          [switch]$IncludeChangedOutput
        )

        $config = @{
          '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
          resources = @(
            @{
              name       = 'probe'
              type       = $ResourceType
              directives = @{ requireAdapter = 'Microsoft.Adapter/WindowsPowerShell' }
              properties = $Properties
            }
          )
        }
        if ($IncludeChangedOutput) {
          $config.outputs = @{
            changed = @{
              type  = 'bool'
              value = "[stateChanged(resourceId('$ResourceType', 'probe'))]"
            }
          }
        }

        return $config
      }
    }

    BeforeEach {
      Remove-Item -Force -ErrorAction Ignore -Path (Join-Path $env:LocalAppData 'dsc' 'WindowsPSAdapterCache.json')
    }

    It 'Skips Set() during dsc config set when Test() returns true' {
      $logPath = Join-Path $TestDrive 'win-pretest-true.log'
      $config = New-WinPretestConfig -ResourceType 'WinPretestProbe/WinProbe' -IncludeChangedOutput -Properties @{
        name           = 'probe1'
        logPath        = $logPath
        desiredValue   = 'changed'
        inDesiredState = $true
      }

      $errorPath = Join-Path $TestDrive 'win-pretest-true-err.log'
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
      $logPath = Join-Path $TestDrive 'win-pretest-false.log'
      $config = New-WinPretestConfig -ResourceType 'WinPretestProbe/WinProbe' -IncludeChangedOutput -Properties @{
        name           = 'probe1'
        logPath        = $logPath
        desiredValue   = 'updated'
        inDesiredState = $false
      }

      $errorPath = Join-Path $TestDrive 'win-pretest-false-err.log'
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
      $logPath = Join-Path $TestDrive 'win-pretest-throw.log'
      $config = New-WinPretestConfig -ResourceType 'WinPretestProbe/WinProbe' -Properties @{
        name           = 'probe1'
        logPath        = $logPath
        desiredValue   = 'should-not-apply'
        inDesiredState = $false
        throwOnTest    = $true
      }

      $errorPath = Join-Path $TestDrive 'win-pretest-throw-err.log'
      $null = dsc config set -i ($config | ConvertTo-Json -Depth 10) 2> $errorPath
      $errorLog = Get-Content -LiteralPath $errorPath -Raw
      $LASTEXITCODE | Should -Not -Be 0 -Because $errorLog
      $errorLog | Should -Match 'Simulated Test failure'
      $calls = @(Get-Content -LiteralPath $logPath)
      $calls | Should -Contain 'Test'
      $calls | Should -Not -Contain 'Set'
    }

    It 'Still invokes Set() directly during dsc resource set even when Test() returns true' {
      $logPath = Join-Path $TestDrive 'win-resource-set-direct.log'
      $inputJson = @{
        name           = 'probe1'
        logPath        = $logPath
        desiredValue   = 'direct'
        inDesiredState = $true
      } | ConvertTo-Json -Compress

      $errorPath = Join-Path $TestDrive 'win-resource-set-direct-err.log'
      $previousRestrictedPath = $env:DSC_RESTRICTED_PATH
      try {
        # Exclude pwsh so discovery routes exclusively through Microsoft.Adapter/WindowsPowerShell
        $env:DSC_RESTRICTED_PATH = $dscHome + [System.IO.Path]::PathSeparator + $psexeHome
        $out = dsc -l trace resource set -r 'WinPretestProbe/WinProbe' -i $inputJson 2> $errorPath | ConvertFrom-Json
      } finally {
        $env:DSC_RESTRICTED_PATH = $previousRestrictedPath
      }
      $errorLog = Get-Content -LiteralPath $errorPath -Raw
      $LASTEXITCODE | Should -Be 0 -Because $errorLog
      $errorLog | Should -Match "Invoking set for 'Microsoft\.Adapter/WindowsPowerShell'"
      $calls = @(Get-Content -LiteralPath $logPath)
      $calls | Should -Not -Contain 'Test'
      $calls | Should -Contain 'Set'
      $out.afterState.desiredValue | Should -BeExactly 'direct'
    }

    It 'Supports synthetic what-if during dsc config set --what-if without calling Set()' {
      $logPath = Join-Path $TestDrive 'win-config-set-whatif.log'
      $config = New-WinPretestConfig -ResourceType 'WinPretestProbe/WinProbe' -Properties @{
        name           = 'probe1'
        logPath        = $logPath
        desiredValue   = 'preview'
        inDesiredState = $false
      }

      $errorPath = Join-Path $TestDrive 'win-config-set-whatif-err.log'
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
      $logPath = Join-Path $TestDrive 'win-config-set-whatif-compliant.log'
      $config = New-WinPretestConfig -ResourceType 'WinPretestProbe/WinProbe' -Properties @{
        name           = 'probe1'
        logPath        = $logPath
        desiredValue   = 'preview'
        inDesiredState = $true
      }

      $errorPath = Join-Path $TestDrive 'win-config-set-whatif-compliant-err.log'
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

    It 'Pretests script-based PSDesiredStateConfiguration/Script resource when <Scenario>' -ForEach @(
      @{ Scenario = 'compliant'; InDesiredState = $true; ExpectedResult = 'initial'; ExpectedChanged = $false }
      @{ Scenario = 'noncompliant'; InDesiredState = $false; ExpectedResult = 'updated'; ExpectedChanged = $true }
    ) {
      $logPath = Join-Path $TestDrive "win-script-pretest-$Scenario.log"
      $statePath = Join-Path $TestDrive "win-script-pretest-$Scenario.state"
      $escapedLogPath = $logPath -replace "'", "''"
      $escapedStatePath = $statePath -replace "'", "''"
      $testReturn = if ($InDesiredState) { '$true' } else { '$false' }

      $config = New-WinPretestConfig -ResourceType 'PSDesiredStateConfiguration/Script' -IncludeChangedOutput -Properties @{
        getScript  = "Add-Content -LiteralPath '$escapedLogPath' -Value 'Get'; `$c = if (Test-Path -LiteralPath '$escapedStatePath') { Get-Content -LiteralPath '$escapedStatePath' -Raw } else { 'initial' }; @{ Result = `$c }"
        testScript = "Add-Content -LiteralPath '$escapedLogPath' -Value 'Test'; return $testReturn"
        setScript  = "Add-Content -LiteralPath '$escapedLogPath' -Value 'Set'; Set-Content -LiteralPath '$escapedStatePath' -Value 'updated' -NoNewline"
      }

      $errorPath = Join-Path $TestDrive "win-script-pretest-$Scenario-err.log"
      $out = dsc config set -i ($config | ConvertTo-Json -Depth 10) 2> $errorPath | ConvertFrom-Json
      $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorPath -Raw)
      $calls = @(Get-Content -LiteralPath $logPath)
      $calls | Should -Contain 'Test'
      $out.outputs.changed | Should -Be $ExpectedChanged
      $out.results[0].result.beforeState.result | Should -BeExactly 'initial'
      $out.results[0].result.afterState.result | Should -BeExactly $ExpectedResult
      if ($InDesiredState) {
        $calls | Should -Not -Contain 'Set'
        $out.results[0].result.changedProperties | Should -BeNullOrEmpty
      } else {
        $calls | Should -Contain 'Set'
        [Array]::IndexOf($calls, 'Test') | Should -BeLessThan ([Array]::IndexOf($calls, 'Set'))
        $out.results[0].result.changedProperties | Should -Contain 'result'
      }
    }

    It 'Pretests binary PSDesiredStateConfiguration/File resource when <Scenario>' -ForEach @(
      @{ Scenario = 'compliant'; PreCreate = $true; ExpectedChanged = $false }
      @{ Scenario = 'noncompliant'; PreCreate = $false; ExpectedChanged = $true }
    ) {
      $targetFile = Join-Path $TestDrive "win-binary-pretest-$Scenario.txt"
      $originalWriteTime = (Get-Date).ToUniversalTime().AddMinutes(-5)
      if ($PreCreate) {
        Set-Content -LiteralPath $targetFile -Value 'HelloWorld' -NoNewline -Force
        (Get-Item -LiteralPath $targetFile).LastWriteTimeUtc = $originalWriteTime
        $originalWriteTime = (Get-Item -LiteralPath $targetFile).LastWriteTimeUtc
      }

      $config = New-WinPretestConfig -ResourceType 'PSDesiredStateConfiguration/File' -IncludeChangedOutput -Properties @{
        destinationPath = $targetFile
        type            = 'File'
        ensure          = 'Present'
        contents        = 'HelloWorld'
      }

      $errorPath = Join-Path $TestDrive "win-binary-pretest-$Scenario-err.log"
      $out = dsc -l info config set -i ($config | ConvertTo-Json -Depth 10) 2> $errorPath | ConvertFrom-Json
      $infoLog = Get-Content -LiteralPath $errorPath -Raw
      $LASTEXITCODE | Should -Be 0 -Because $infoLog
      $infoLog | Should -Match "No pretest, invoking test on 'PSDesiredStateConfiguration/File'"
      $out.outputs.changed | Should -Be $ExpectedChanged
      $out.results[0].result.afterState.destinationPath | Should -BeExactly $targetFile
      $out.results[0].result.afterState.ensure | Should -BeExactly 'present'
      Get-Content -LiteralPath $targetFile -Raw | Should -BeExactly 'HelloWorld'
      if ($PreCreate) {
        $infoLog | Should -Not -Match "Getting current state for set by invoking get on 'PSDesiredStateConfiguration/File'"
        (Get-Item -LiteralPath $targetFile).LastWriteTimeUtc | Should -Be $originalWriteTime
        $out.results[0].result.beforeState.destinationPath | Should -BeExactly $targetFile
        $out.results[0].result.beforeState.ensure | Should -BeExactly 'present'
        $out.results[0].result.changedProperties | Should -BeNullOrEmpty
      } else {
        $infoLog | Should -Match "Getting current state for set by invoking get on 'PSDesiredStateConfiguration/File'"
        $out.results[0].result.beforeState.ensure | Should -BeExactly 'absent'
        $out.results[0].result.changedProperties | Should -Not -BeNullOrEmpty
      }
    }
  }
}

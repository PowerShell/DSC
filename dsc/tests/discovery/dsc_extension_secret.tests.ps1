# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

Describe 'Tests for the secret() function and extensions' {
    BeforeAll {
        $oldPath = $env:PATH
        $toolPath = Resolve-Path -Path "$PSScriptRoot/../../../extensions/test/secret"
        $env:PATH = "$toolPath" + [System.IO.Path]::PathSeparator + $oldPath
    }

    AfterAll {
        $env:PATH = $oldPath
    }

    It 'Just a secret name' {
        $configYaml = @'
            $schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            resources:
            - name: Echo
              type: Microsoft.DSC.Debug/Echo
              properties:
                showSecrets: true
                output: "[secret('MySecret')]"
'@
        $out = dsc -l trace config get -i $configYaml 2> $TestDrive/error.log | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw -Path $TestDrive/error.log)
        $out.results.Count | Should -Be 1
        $out.results[0].result.actualState.Output | Should -BeExactly 'Hello'
    }

    It 'Name and vault' {
        $configYaml = @'
            $schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            resources:
            - name: Echo
              type: Microsoft.DSC.Debug/Echo
              properties:
                showSecrets: true
                output: "[secret('DifferentSecret', 'VaultA')]"
'@
        $out = dsc -l trace config get -i $configYaml 2> $TestDrive/error.log | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw -Path $TestDrive/error.log)
        $out.results.Count | Should -Be 1
        $out.results[0].result.actualState.Output | Should -BeExactly 'Hello2'
    }

    It 'Name that does not exist' {
        $configYaml = @'
            $schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            resources:
            - name: Echo
              type: Microsoft.DSC.Debug/Echo
              properties:
                showSecrets: true
                output: "[secret('NonExistentSecret')]"
'@
        dsc -l trace config get -i $configYaml 2> $TestDrive/error.log | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 2
        $errorMessage = Get-Content -Raw -Path $TestDrive/error.log
        $errorMessage | Should -Match "Secret 'NonExistentSecret' not found"
    }

    It 'Vault that does not exist' {
        $configYaml = @'
            $schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            resources:
            - name: Echo
              type: Microsoft.DSC.Debug/Echo
              properties:
                showSecrets: true
                output: "[secret('MySecret', 'NonExistentVault')]"
'@
        dsc -l trace config get -i $configYaml 2> $TestDrive/error.log | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 2
        $errorMessage = Get-Content -Raw -Path $TestDrive/error.log
        $errorMessage | Should -Match "Secret 'MySecret' not found"
    }

    It 'Duplicate secret' {
        $configYaml = @'
            $schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            resources:
            - name: Echo
              type: Microsoft.DSC.Debug/Echo
              properties:
                showSecrets: true
                output: "[secret('DuplicateSecret')]"
'@
        dsc -l trace config get -i $configYaml 2> $TestDrive/error.log | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 2
        $errorMessage = Get-Content -Raw -Path $TestDrive/error.log
        $errorMessage | Should -Match "Multiple secrets with the same name 'DuplicateSecret' and different values was returned, try specifying a vault"
    }

    It 'Secret and vault to disambiguate' {
        $configYaml = @'
            $schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            resources:
            - name: Echo
              type: Microsoft.DSC.Debug/Echo
              properties:
                showSecrets: true
                output: "[secret('DuplicateSecret', 'Vault1')]"
'@
        $out = dsc -l trace config get -i $configYaml 2> $TestDrive/error.log | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw -Path $TestDrive/error.log)
        $out.results.Count | Should -Be 1
        $out.results[0].result.actualState.Output | Should -BeExactly 'World'
    }

    It 'Same secret name and value in different extensions' {
        $configYaml = @'
            $schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            resources:
            - name: Echo
              type: Microsoft.DSC.Debug/Echo
              properties:
                showSecrets: true
                output: "[secret('DuplicateSame')]"
'@
        $out = dsc -l trace config get -i $configYaml 2> $TestDrive/error.log | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $out.results.Count | Should -Be 1
        $out.results[0].result.actualState.Output | Should -BeExactly 'SameSecret'
    }

    It 'Secret with multiple lines' {
        $configYaml = @'
            $schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
            resources:
            - name: Echo
              type: Microsoft.DSC.Debug/Echo
              properties:
                showSecrets: true
                output: "[secret('MultiLine')]"
'@
        dsc -l trace config get -i $configYaml 2> $TestDrive/error.log | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 2
        $errorMessage = Get-Content -Raw -Path $TestDrive/error.log
        $errorMessage | Should -Match "Extension 'Test/Secret2' returned multiple lines which is not supported for secrets"
    }

    It 'Allows to pass in secret() through parameters' {
      $configYaml = @'
          $schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
          parameters:
            myString:
              type: secureString
              defaultValue: "[secret('MySecret')]"
          resources:
          - name: Database Connection
            type: Microsoft.DSC.Debug/Echo
            properties:
              output: "[parameters('myString')]"
              showSecrets: true
'@
      $out = dsc -l trace config get -i $configYaml 2> $TestDrive/error.log | ConvertFrom-Json
      $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw -Path $TestDrive/error.log)
      $out.results.Count | Should -Be 1
      $out.results[0].result.actualState.Output | Should -BeExactly 'Hello' -Because (Get-Content -Raw -Path $TestDrive/error.log)
    }

    It 'Allows to pass in secret() through variables' {
      $configYaml = @'
          $schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
          variables:
            myString: "[secret('MySecret')]"
          resources:
          - name: Database Connection
            type: Microsoft.DSC.Debug/Echo
            properties:
              output: "[variables('myString')]"
              showSecrets: true
'@
      $out = dsc -l trace config get -i $configYaml 2> $TestDrive/error.log | ConvertFrom-Json
      $LASTEXITCODE | Should -Be 0
      $out.results.Count | Should -Be 1
      $out.results[0].result.actualState.Output | Should -BeExactly 'Hello'
    }

    It 'Deprecated extension shows message' {
      $oldRestrictedPath = $env:DSC_RESTRICTED_PATH
      try {
        $dscHome = Split-Path (Get-Command dsc).Source -Parent
        $env:DSC_RESTRICTED_PATH = (Join-Path -Path $dscHome -ChildPath 'deprecated') + [System.IO.Path]::PathSeparator + $dscHome

        $configYaml = @'
          $schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
          variables:
            myString: "[secret('nonExisting')]"
          resources:
          - name: Database Connection
            type: Microsoft.DSC.Debug/Echo
            properties:
              output: "[variables('myString')]"
'@
        dsc -l trace config get -i $configYaml 2> $TestDrive/error.log | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 4
        (Get-Content -Raw -Path "$TestDrive/error.log") | Should -Match "Extension 'Test/ExtensionDeprecated' is deprecated: This extension is deprecated" -Because (Get-Content -Raw -Path "$TestDrive/error.log")
      } finally {
        $env:DSC_RESTRICTED_PATH = $oldRestrictedPath
      }
    }

    It 'Secret extension manifest <reason> is not loaded' -TestCases @(
        @{ reason = 'without args'; secret = '{ "executable": "dsctest" }'; expectedError = 'missing field *args*' }
        @{ reason = 'without a name argument'; secret = '{ "executable": "dsctest", "args": ["no-op"] }'; expectedError = "The 'secret' command doesn't define the secret name input argument" }
        @{ reason = 'with multiple name arguments'; secret = '{ "executable": "dsctest", "args": ["no-op", { "nameArg": "--name" }, { "nameArg": "--secret" }] }'; expectedError = "The 'secret' command defines the secret name input argument 2 times" }
        @{ reason = 'with multiple vault arguments'; secret = '{ "executable": "dsctest", "args": ["no-op", { "nameArg": "--name" }, { "vaultArg": "--vault" }, { "vaultArg": "--store" }] }'; expectedError = "The 'secret' command defines the vault input argument 2 times" }
        @{ reason = 'with an argument that defines both nameArg and vaultArg'; secret = '{ "executable": "dsctest", "args": ["no-op", { "nameArg": "--name", "vaultArg": "--vault" }] }'; expectedError = "Argument 2 of the 'secret' command isn't valid" }
    ) {
        param($secret, $expectedError)

        $manifest = @"
{
    "`$schema": "https://aka.ms/dsc/schemas/v3/bundled/extension/manifest.json",
        "type": "Test/SecretInvalid",
        "version": "0.1.0",
        "description": "Invalid secret extension for testing.",
        "secret": $secret
}
"@

        $oldRestrictedPath = $env:DSC_RESTRICTED_PATH
        try {
            $env:DSC_RESTRICTED_PATH = $TestDrive
            Set-Content -Path "$TestDrive/secretInvalid.dsc.extension.json" -Value $manifest
            $out = dsc -l info extension list 2> $TestDrive/error.log | ConvertFrom-Json
            $errorLog = Get-Content -Raw -Path $TestDrive/error.log
            $LASTEXITCODE | Should -Be 0 -Because $errorLog
            @($out).type | Should -Not -Contain 'Test/SecretInvalid'
            $errorLog | Should -BeLike "*WARN Failed to load manifest: *$expectedError*" -Because $errorLog
        } finally {
            $env:DSC_RESTRICTED_PATH = $oldRestrictedPath
        }
    }

    It 'Secret extension manifest with a name argument and a vault argument is loaded' {
        $manifest = @'
{
    "$schema": "https://aka.ms/dsc/schemas/v3/bundled/extension/manifest.json",
    "type": "Test/SecretValid",
    "version": "0.1.0",
    "description": "Valid secret extension for testing.",
    "secret": {
        "executable": "dsctest",
        "args": [
            "no-op",
            { "vaultArg": "--vault" },
            { "nameArg": "--name" }
        ]
    }
}
'@

        $oldRestrictedPath = $env:DSC_RESTRICTED_PATH
        try {
            $env:DSC_RESTRICTED_PATH = $TestDrive
            Set-Content -Path "$TestDrive/secretValid.dsc.extension.json" -Value $manifest
            $out = dsc extension list 2> $TestDrive/error.log | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw -Path $TestDrive/error.log)
            @($out).Count | Should -Be 1
            $out.type | Should -BeExactly 'Test/SecretValid'
            $out.capabilities | Should -BeExactly @('secret')
        } finally {
            $env:DSC_RESTRICTED_PATH = $oldRestrictedPath
        }
    }

    It 'secureObject can be returned' {
      $configYaml = @'
          $schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
          resources:
          - name: Secure Object
            type: Microsoft.DSC.Debug/Echo
            properties:
              output: "[secret('SecretObject', 'Vault2')]"
              showSecrets: true
'@
      $out = dsc -l trace config get -i $configYaml 2> $TestDrive/error.log | ConvertFrom-Json
      $LASTEXITCODE | Should -Be 0
      $out.results.Count | Should -Be 1
      $out.results[0].result.actualState.Output.Hello | Should -BeExactly 'World'
    }

    Context 'Secret references in parameter input' {
        BeforeAll {
            $referenceConfig = @'
                $schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
                parameters:
                  region:
                    type: string
                    defaultValue: local
                  adminPassword:
                    type: secureString
                  settings:
                    type: secureObject
                    defaultValue: {}
                resources:
                - name: Region
                  type: Microsoft.DSC.Debug/Echo
                  properties:
                    output: "[parameters('region')]"
                - name: Password
                  type: Microsoft.DSC.Debug/Echo
                  properties:
                    output: "[parameters('adminPassword')]"
                    showSecrets: true
                - name: Settings
                  type: Microsoft.DSC.Debug/Echo
                  properties:
                    output: "[parameters('settings')]"
                    showSecrets: true
'@
        }

        It 'Resolves a reference from <source>' -TestCases @(
            @{ source = 'a parameters file'; fromFile = $true }
            @{ source = 'inline parameters'; fromFile = $false }
        ) {
            param($fromFile)

            $parameters = @'
                parameters:
                  region:
                    value: westeurope
                  adminPassword:
                    reference:
                      secretName: MySecret
                  settings:
                    reference:
                      secretName: SecretObject
                      vault: Vault2
'@
            if ($fromFile) {
                Set-Content -Path "$TestDrive/reference.parameters.yaml" -Value $parameters
                $out = dsc config --parameters-file "$TestDrive/reference.parameters.yaml" get -i $referenceConfig 2> $TestDrive/error.log | ConvertFrom-Json
            } else {
                $out = dsc config --parameters $parameters get -i $referenceConfig 2> $TestDrive/error.log | ConvertFrom-Json
            }
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw -Path $TestDrive/error.log)
            $out.results[0].result.actualState.output | Should -BeExactly 'westeurope'
            $out.results[1].result.actualState.output | Should -BeExactly 'Hello'
            $out.results[2].result.actualState.output.Hello | Should -BeExactly 'World'
        }

        It 'Redacts a referenced secret like any other secure parameter' {
            $config = @'
                $schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
                parameters:
                  adminPassword:
                    type: secureString
                resources:
                - name: Password
                  type: Microsoft.DSC.Debug/Echo
                  properties:
                    output: "[parameters('adminPassword')]"
'@
            $parameters = '{"parameters":{"adminPassword":{"reference":{"secretName":"MySecret"}}}}'
            $out = dsc -l trace config --parameters $parameters get -i $config 2> $TestDrive/error.log
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw -Path $TestDrive/error.log)
            ($out | ConvertFrom-Json).results[0].result.actualState.output | Should -BeExactly '<secureValue>'
            $out | Should -Not -Match 'Hello'
            (Get-Content -Raw -Path $TestDrive/error.log) | Should -Not -Match 'Hello'
        }

        It 'Redacts diagnostics from a secret extension that <outcome>' -TestCases @(
            @{ outcome = 'succeeds'; exitCode = 0 }
            @{ outcome = 'fails'; exitCode = 1 }
        ) {
            param($exitCode)

            $extensionPath = Join-Path $TestDrive "leaky$exitCode"
            $null = New-Item -ItemType Directory -Path $extensionPath
            $command = "[Console]::Error.WriteLine('leaked-credential'); if ($exitCode -eq 0) { 'LeakySecretValue' }; exit $exitCode"
            @{
                '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/extension/manifest.json'
                type = 'Test/LeakySecret'
                version = '0.1.0'
                secret = @{
                    executable = 'pwsh'
                    args = @('-NoLogo', '-NonInteractive', '-NoProfile', '-Command', "& { $command }", @{ nameArg = '-Name' })
                }
            } | ConvertTo-Json -Depth 10 | Set-Content -Path "$extensionPath/leaky.dsc.extension.json"

            $previousPath = $env:PATH
            try {
                $env:PATH = $extensionPath + [System.IO.Path]::PathSeparator + $previousPath
                $parameters = '{"parameters":{"adminPassword":{"reference":{"secretName":"LeakySecret"}}}}'
                $out = dsc -l trace config --parameters $parameters get -i $referenceConfig 2> $TestDrive/error.log | ConvertFrom-Json
                $errorLog = Get-Content -Raw -Path $TestDrive/error.log
                if ($exitCode -eq 0) {
                    $LASTEXITCODE | Should -Be 0 -Because $errorLog
                    $out.results[1].result.actualState.output | Should -BeExactly 'LeakySecretValue'
                } else {
                    $LASTEXITCODE | Should -Not -Be 0
                    $errorLog | Should -Match "Secret 'LeakySecret' not found"
                }
                $errorLog | Should -Match 'Unable to resolve the requested secret'
                $errorLog | Should -Not -Match 'leaked-credential'
            } finally {
                $env:PATH = $previousPath
            }
        }

        It 'Resolves a reference when resource discovery is deferred' {
            $config = @'
                $schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
                directives:
                  resourceDiscovery: duringDeployment
                parameters:
                  adminPassword:
                    type: secureString
                resources:
                - name: Password
                  type: Microsoft.DSC.Debug/Echo
                  properties:
                    output: "[parameters('adminPassword')]"
                    showSecrets: true
'@
            $parameters = '{"parameters":{"adminPassword":{"reference":{"secretName":"MySecret"}}}}'
            $out = dsc -l debug config --parameters $parameters get -i $config 2> $TestDrive/error.log | ConvertFrom-Json
            $errorLog = Get-Content -Raw -Path $TestDrive/error.log
            $LASTEXITCODE | Should -Be 0 -Because $errorLog
            $out.results[0].result.actualState.output | Should -BeExactly 'Hello'
            $errorLog | Should -Match 'Skipping resource discovery'
        }

        It 'Uses the vault to disambiguate' {
            $parameters = '{"parameters":{"adminPassword":{"reference":{"secretName":"DuplicateSecret","vault":"Vault1"}}}}'
            $out = dsc config --parameters $parameters get -i $referenceConfig 2> $TestDrive/error.log | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw -Path $TestDrive/error.log)
            $out.results[1].result.actualState.output | Should -BeExactly 'World'
        }

        It 'Does not retrieve a reference that inline parameters override' {
            $fileParameters = @'
                parameters:
                  adminPassword:
                    reference:
                      secretName: NonExistentSecret
'@
            Set-Content -Path "$TestDrive/override.parameters.yaml" -Value $fileParameters
            $inlineParameters = '{"parameters":{"adminPassword":"local-test"}}'
            $out = dsc -l debug config --parameters-file "$TestDrive/override.parameters.yaml" --parameters $inlineParameters get -i $referenceConfig 2> $TestDrive/error.log | ConvertFrom-Json
            $errorLog = Get-Content -Raw -Path $TestDrive/error.log
            $LASTEXITCODE | Should -Be 0 -Because $errorLog
            $out.results[1].result.actualState.output | Should -BeExactly 'local-test'
            $errorLog | Should -Not -Match "Retrieving secret 'NonExistentSecret'"
        }

        It 'Lets an inline reference override a literal from the parameters file' {
            $fileParameters = '{"parameters":{"region":"westeurope","adminPassword":"local-test"}}'
            Set-Content -Path "$TestDrive/literal.parameters.json" -Value $fileParameters
            $inlineParameters = '{"parameters":{"adminPassword":{"reference":{"secretName":"MySecret"}}}}'
            $out = dsc config --parameters-file "$TestDrive/literal.parameters.json" --parameters $inlineParameters get -i $referenceConfig 2> $TestDrive/error.log | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw -Path $TestDrive/error.log)
            $out.results[0].result.actualState.output | Should -BeExactly 'westeurope'
            $out.results[1].result.actualState.output | Should -BeExactly 'Hello'
        }

        It 'Keeps a reference from the parameters file when --parameter sets another parameter' {
            $fileParameters = '{"parameters":{"adminPassword":{"reference":{"secretName":"MySecret"}}}}'
            Set-Content -Path "$TestDrive/cli.parameters.json" -Value $fileParameters
            $out = dsc config --parameters-file "$TestDrive/cli.parameters.json" --parameter region northeurope get -i $referenceConfig 2> $TestDrive/error.log | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw -Path $TestDrive/error.log)
            $out.results[0].result.actualState.output | Should -BeExactly 'northeurope'
            $out.results[1].result.actualState.output | Should -BeExactly 'Hello'
        }

        It 'Fails when <reason>' -TestCases @(
            @{
                reason = 'the secret does not exist'
                parameters = '{"parameters":{"adminPassword":{"reference":{"secretName":"NonExistentSecret"}}}}'
                expectedError = "Secret 'NonExistentSecret' not found"
            }
            @{
                reason = 'the secret is ambiguous'
                parameters = '{"parameters":{"adminPassword":{"reference":{"secretName":"DuplicateSecret"}}}}'
                expectedError = "Multiple secrets with the same name 'DuplicateSecret'"
            }
            @{
                reason = 'the parameter is not secure'
                parameters = '{"parameters":{"region":{"reference":{"secretName":"MySecret"}},"adminPassword":{"value":"local-test"}}}'
                expectedError = "Parameter 'region' is of type 'string' and can't reference a secret"
            }
            @{
                reason = 'the secret is an object for a secureString parameter'
                parameters = '{"parameters":{"adminPassword":{"reference":{"secretName":"SecretObject","vault":"Vault2"}}}}'
                expectedError = "The secret that parameter 'adminPassword' references doesn't match the parameter type 'secureString'"
            }
            @{
                reason = 'the secret is a string for a secureObject parameter'
                parameters = '{"parameters":{"adminPassword":{"value":"local-test"},"settings":{"reference":{"secretName":"MySecret"}}}}'
                expectedError = "The secret that parameter 'settings' references doesn't match the parameter type 'secureObject'"
            }
            @{
                reason = 'the reference sits next to a bare value'
                parameters = '{"parameters":{"region":"westeurope","adminPassword":{"reference":{"secretName":"MySecret"}}}}'
                expectedError = "define every parameter in the same input as an object with a 'value' or a 'reference' property"
            }
            @{
                reason = 'the parameter defines both a value and a reference'
                parameters = '{"parameters":{"adminPassword":{"value":"local-test","reference":{"secretName":"MySecret"}}}}'
                expectedError = "Parameter 'adminPassword' defines both 'value' and 'reference'"
            }
            @{
                reason = 'the reference has an unknown property'
                parameters = '{"parameters":{"adminPassword":{"reference":{"secretName":"MySecret","secretVersion":"2"}}}}'
                expectedError = "Parameter 'adminPassword' has an invalid secret reference"
            }
        ) {
            param($parameters, $expectedError)

            dsc config --parameters $parameters get -i $referenceConfig 2> $TestDrive/error.log
            $LASTEXITCODE | Should -Not -Be 0
            (Get-Content -Raw -Path $TestDrive/error.log) | Should -Match ([regex]::Escape($expectedError))
        }

        It 'Fails for config resolve, which cannot retrieve secrets' {
            $parameters = '{"parameters":{"adminPassword":{"reference":{"secretName":"MySecret"}}}}'
            dsc config --parameters $parameters resolve -i $referenceConfig 2> $TestDrive/error.log
            $LASTEXITCODE | Should -Not -Be 0
            (Get-Content -Raw -Path $TestDrive/error.log) | Should -Match "Parameter 'adminPassword' references a secret, which requires runtime information"
        }
    }
}

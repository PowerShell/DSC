# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

Describe 'Tests for PS adapted manifests' {
    It 'Adapted resource is found' {
        $out = dsc resource list 'PSAdapted*' | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $out.count | Should -Be 1
        $out.type | Should -BeExactly 'PSAdaptedTestClassResource/PSAdaptedTestClass'
        $out.kind | Should -BeExactly 'resource'
        $out.path | Should -Match 'PSAdaptedTestClassResource\.psd1$'
        $out.requireAdapter | Should -BeExactly 'Microsoft.Adapter/PowerShell'
        $out.schema | Should -Not -BeNullOrEmpty
    }

    It 'Get operation works for adapted resource' {
        $out = dsc resource get -r 'PSAdaptedTestClassResource/PSAdaptedTestClass' -i '{"name":"hello"}' | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0
        $out.actualState.Name | Should -BeExactly 'hello' -Because ($out | ConvertTo-Json)
        $out.actualState.Value | Should -Be 42
    }

    It 'Test output fits the authored adapted schema including the compliance flag' {
        $out = dsc resource test -r 'PSAdaptedTestClassResource/PSAdaptedTestClass' -i '{"name":"hello","value":42}' 2> (Join-Path $TestDrive 'test-error.log')
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw (Join-Path $TestDrive 'test-error.log'))
        ($out | ConvertFrom-Json).actualState._inDesiredState | Should -BeOfType ([bool])
    }

    It 'Rejects input that does not match the adapted resource embedded schema' -ForEach @(
        @{ Json = '{"name":42}' }
        @{ Json = '{"name":"hello","value":"invalid"}' }
        @{ Json = '{"name":"hello","unknown":true}' }
    ) {
        $null = dsc resource get -r 'PSAdaptedTestClassResource/PSAdaptedTestClass' -i $Json 2> (Join-Path $TestDrive 'schema-error.log')
        $LASTEXITCODE | Should -Not -Be 0
        Get-Content -Raw (Join-Path $TestDrive 'schema-error.log') | Should -Match 'schema|properties'
    }

    It 'Get operation works if adapted resource is in a path with spaces' {
        $resourcePath = Join-Path -Path $TestDrive -ChildPath 'Path with spaces'
        New-Item -Path $resourcePath -ItemType Directory | Out-Null
        Copy-Item -Path (Join-Path -Path $PSScriptRoot -ChildPath 'PSAdaptedTestClassResource*') -Destination $resourcePath
        $oldPath = $env:PATH
        try {
            $env:PATH = $resourcePath + [System.IO.Path]::PathSeparator + $env:PATH
            $out = dsc resource get -r 'PSAdaptedTestClassResource/PSAdaptedTestClass' -i '{"name":"hello"}' | ConvertFrom-Json
            $LASTEXITCODE | Should -Be 0
            $out.actualState.Name | Should -BeExactly 'hello'
        } finally {
            $env:PATH = $oldPath
        }
    }
}

# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

Describe 'Save-DscSchemaFixture' {
    BeforeAll {
        $tool = Join-Path $PSScriptRoot 'Save-DscSchemaFixture.ps1'
        function git {
            if ($args -contains 'rev-parse') { return 'fixture-commit' }
            $output = $args | Where-Object { $_ -like '--output=*' }
            [IO.File]::WriteAllText($output.Substring(9),'tag')
        }
        function gh {
            if ($args -contains 'view') {
                $assets = foreach ($arch in 'aarch64','x86_64') {
                    foreach ($os in 'apple-darwin.tar.gz','linux.tar.gz','pc-windows-msvc.zip') {
                        @{name="DSC-3.3.0-$arch-$os";size=3;digest="sha256:$hash"}
                    }
                }
                return ConvertTo-Json @{assets=@($assets)} -Depth 3
            }
            $path = Join-Path $args[($args.IndexOf('--dir')+1)] $args[($args.IndexOf('--pattern')+1)]
            [IO.File]::WriteAllText($path,$payload)
        }
        $hash = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes('abc'))).ToLowerInvariant()
    }
    It 'writes a receipt only for verified files and refuses to overwrite an existing acquisition' {
        $payload = 'abc'
        $dest = "$TestDrive\complete"
        $r = & $tool -RepositoryRoot $TestDrive -Version 'v3.3.0' -Destination $dest
        $r.VerifiedPackages | Should -Be 6
        "$dest\receipt.json" | Should -Exist
        { & $tool -RepositoryRoot $TestDrive -Version 'v3.3.0' -Destination $dest } | Should -Throw '*already exists*'
    }
    It 'rejects a wrong digest even when the asset has the expected size' {
        $payload = 'bad'
        $dest = "$TestDrive\incomplete"
        { & $tool -RepositoryRoot $TestDrive -Version 'v3.3.0' -Destination $dest } | Should -Throw '*Invalid release asset*'
        "$dest\receipt.json" | Should -Not -Exist
    }
}

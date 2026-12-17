# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.
#requires -Modules yayaml

Describe 'New-DscSchemaPreview' {
    BeforeAll {
        $runner = Join-Path $PSScriptRoot 'New-DscSchemaPreview.ps1'
        $config = @'
version: v3.3.0
bundle_schemas:
  - ConfigFilePath: example.json
    OutputDirectory: bundled
    Name: example
    OutputFormat: [Json, JsonVSCode]
'@
        $publisher = @'
[CmdletBinding()]param([string]$OutputDirectory)
if ($PWD.Path -ne $PSScriptRoot) { throw 'Expected to run from the input snapshot.' }
$null = New-Item -ItemType Directory -Path "$OutputDirectory/v3.3.0/bundled" -Force
foreach ($file in 'example.json','bundled/example.json','bundled/example.vscode.json') {
    Copy-Item -LiteralPath "$PSScriptRoot/src/example.yaml" -Destination "$OutputDirectory/v3.3.0/$file"
}
'@
    }
    BeforeEach {
        $base = Join-Path $TestDrive ([guid]::NewGuid().ToString())
        $source = [IO.Directory]::CreateDirectory("$base\schemas\src")
        $root = $source.Parent.FullName
        $session = [IO.Directory]::CreateDirectory("$base\session").FullName
        [IO.File]::WriteAllText("$root\schemas.config.yaml",$config)
        [IO.File]::WriteAllText("$root\build.ps1",$publisher)
        [IO.File]::WriteAllText("$root\src\example.yaml",'{"type":"string"}')
        $params = @{SchemaRoot=$root; ExpectedVersion='v3.3.0'; SessionDirectory=$session}
    }
    It 'keeps independent snapshots and builds without writing into the source tree' {
        $first = & $runner @params
        [IO.File]::WriteAllText("$root\src\example.yaml",'{"type":"number"}')
        $second = & $runner @params
        $second.PreviewDirectory | Should -Not -Be $first.PreviewDirectory
        [IO.File]::ReadAllText("$($first.InputDirectory)\src\example.yaml") | Should -BeExactly '{"type":"string"}'
        [IO.File]::ReadAllText("$($second.VersionDirectory)\example.json") | Should -BeExactly '{"type":"number"}'
        $second.Inventory.Summary.ActualFiles | Should -Be 3
        "$root\v3.3.0" | Should -Not -Exist
        "$root\out" | Should -Not -Exist
    }
    It 'does not invoke the publisher with a mismatched pin' {
        [IO.File]::WriteAllText("$root\build.ps1","throw 'should not execute'")
        $params.ExpectedVersion = 'v3.2'
        { & $runner @params } | Should -Throw '*Input inventory failed*VersionMismatch*'
        (Get-ChildItem -LiteralPath $session -Directory).Count | Should -Be 1
    }
    It 'rejects a session inside the schema tree before creating a preview' {
        $params.SessionDirectory = $source.FullName
        { & $runner @params } | Should -Throw '*outside the input schema tree*'
        @(Get-ChildItem -LiteralPath $source.FullName -Directory).Count | Should -Be 0
    }
    It 'does not return an apparently successful partial build (<Failure>)' -ForEach @(
        @{ Failure='nonzero publisher exit'; Body='exit 7'; Message='*publisher exited with code 7*' }
        @{ Failure='absent bundle'; Body='Remove-Item -LiteralPath "$OutputDirectory/v3.3.0/bundled/example.json"'; Message='*MissingOutput*bundle*' }
    ) {
        [IO.File]::WriteAllText("$root\build.ps1",($publisher + "`n$Body"))
        { & $runner @params } | Should -Throw $Message
    }
}

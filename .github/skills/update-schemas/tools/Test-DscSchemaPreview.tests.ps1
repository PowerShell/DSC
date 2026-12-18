# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.
#requires -Modules yayaml

Describe 'Test-DscSchemaPreview' {
    BeforeAll {
        $tool = Join-Path $PSScriptRoot 'Test-DscSchemaPreview.ps1'
        $schema = '{"$schema":"https://json-schema.org/draft/2020-12/schema","$id":"https://example.invalid/schema/v1/thing.json","type":"object","properties":{"key":{"type":"integer","examples":[2]}},"examples":[{"key":1}]}'
        $config = @'
host: https://example.invalid
prefix: schema
version: v1
bundle_schemas:
  - {ConfigFilePath: thing.json, Name: thing, OutputDirectory: bundled, OutputFormat: [Json, JsonVSCode]}
'@
    }
    BeforeEach {
        $preview = Join-Path $TestDrive ([guid]::NewGuid().ToString())
        $inputs = [IO.Directory]::CreateDirectory("$preview\inputs\src").Parent.FullName
        $out = [IO.Directory]::CreateDirectory("$preview\out\v1\bundled").Parent.FullName
        [IO.File]::WriteAllText("$inputs\schemas.config.yaml",$config)
        [IO.File]::WriteAllText("$inputs\src\thing.yaml",$schema)
        foreach ($p in 'thing.json','bundled\thing.json','bundled\thing.vscode.json') { [IO.File]::WriteAllText((Join-Path $out $p),$schema) }
        $params = @{PreviewDirectory=$preview; ExpectedVersion='v1'}
    }
    It 'checks examples in their subschema and compares bytes, not just paths' {
        $copy = "$preview\copy"
        Copy-Item -LiteralPath $out -Destination $copy -Recurse
        [IO.File]::WriteAllText("$out\bundled\thing.json",$schema.Replace('[2]','["invalid"]'))
        $r = & $tool @params -ComparisonDirectory $copy
        $r.Outcome | Should -BeExactly 'Failed'
        $r.ByteIdentical | Should -Be 2
        $r.Content.Examples | Should -Be 6
        $r.Findings | Should -Contain 'Invalid example 0: bundled/thing.json#/properties/key'
        $r.Findings | Should -Contain 'Different bytes: bundled/thing.json'
    }
    It 'does not borrow a missing standalone bundle dependency even for an unexercised property' {
        [IO.File]::WriteAllText("$out\bundled\thing.json", $schema.Replace('"examples":[2]','"$ref":"https://example.invalid/missing"'))
        { & $tool @params } | Should -Throw '*missing*'
    }
}

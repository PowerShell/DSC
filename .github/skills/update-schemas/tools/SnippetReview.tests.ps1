# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.
#requires -Modules yayaml

Describe 'DSC snippet review tools' {
    BeforeAll {
        $inventory = Join-Path $PSScriptRoot 'Get-DscSchemaSnippet.ps1'
        $prepare = Join-Path $PSScriptRoot 'New-DscSnippetReviewWorkspace.ps1'
        $caseFile = Join-Path $PSScriptRoot 'cases\snippet-policy.yaml'
        $root = [IO.Directory]::CreateDirectory("$TestDrive\version").FullName
        $folder = [IO.Directory]::CreateDirectory("$root\bundled\settings\sources").FullName
        $bundle = Join-Path $folder 'policyFile.vscode.json'
        $text = @'
{"$id":"https://example.invalid/dsc/vNext/policy.json","type":"object","examples":[{"defaultSnippets":[{"label":"not a schema"}]}],"properties":{"defaultSnippets":{"type":"string"}},"$defs":{"dsc":{"vNext":{"option.json":{"defaultSnippets":[{"label":"Nested","bodyText":"1"},{"label":"Nested"}]}}}},"defaultSnippets":[{"label":" Prevent skipping preference files","body":{"forbidIgnoreSettingsFile":true}}]}
'@
        [IO.File]::WriteAllText($bundle,$text)
    }

    It 'counts schema declarations, not instance data, and reports ambiguous or unusable entries' {
        $items = @(& $inventory -Root $root -Path 'bundled\settings\sources\policyFile.vscode.json')
        $items | Should -HaveCount 3
        $nested = @($items | Where-Object SchemaPointer -CEQ '/$defs/dsc/vNext/option.json')
        $nested | Should -HaveCount 2
        $nested[0].Advisories | Should -Contain 'Duplicate label at this location.'
        $nested[1].Errors | Should -Contain 'No insertion body.'
    }

    It 'keeps only matching sample names at the root and points both providers at the colocated schema' {
        $review = & $prepare -VersionDirectory $root -CaseFile $caseFile -SessionDirectory $TestDrive
        $stem = 'prevent-skipping-preference-files'
        $copied = Join-Path $review.Directory '.vscode\schemas\bundled\settings\sources\policyFile.vscode.json'
        (Get-FileHash -LiteralPath $copied).Hash | Should -BeExactly (Get-FileHash -LiteralPath $bundle).Hash
        $names = @(Get-ChildItem -LiteralPath $review.Directory -File -Force | ForEach-Object Name)
        $names | Should -HaveCount 2
        $names | Should -Contain "$stem.json"
        $names | Should -Contain "$stem.yaml"
        [IO.File]::ReadAllText((Join-Path $review.Directory "$stem.json")) | Should -BeExactly ''
        [IO.File]::ReadAllText((Join-Path $review.Directory "$stem.yaml")).TrimEnd() |
            Should -BeExactly '# yaml-language-server: $schema=./.vscode/schemas/bundled/settings/sources/policyFile.vscode.json'
        $review.JsonCursor | Should -BeExactly ((Join-Path $review.Directory "$stem.json")+':1:1')
        $review.YamlCursor | Should -BeExactly ((Join-Path $review.Directory "$stem.yaml")+':2:1')
        $settings = Get-Content -Raw -LiteralPath (Join-Path $review.Directory '.vscode\settings.json') | ConvertFrom-Json -AsHashtable
        $settings['json.schemas'][0].fileMatch | Should -Contain "/$stem.json"
        $settings['json.schemas'][0].url | Should -BeExactly ([uri]$copied).AbsoluteUri
        $settings['yaml.schemas'][([uri]$copied).AbsoluteUri] | Should -Contain "**/$stem.yaml"
    }

    It 'preserves input order and shares a schema between pairs without overwriting samples' {
        $second = Get-Content -Raw -LiteralPath $caseFile | yayaml\ConvertFrom-Yaml
        $second.id = 'another-policy'
        $other = Join-Path $TestDrive 'other-policy.json'
        [IO.File]::WriteAllText($other,(ConvertTo-Json $second -Depth 20))
        $a,$b = & $prepare -VersionDirectory $root -CaseFile $other,$caseFile -SessionDirectory $TestDrive
        $a.Directory | Should -BeExactly $b.Directory
        $a.CaseId | Should -BeExactly 'another-policy'
        $b.CaseId | Should -BeExactly 'prevent-skipping-preference-files'
        @(Get-ChildItem -LiteralPath $a.Directory -File -Force) | Should -HaveCount 4
        @(Get-ChildItem -LiteralPath $a.SchemaDirectory -Recurse -File) | Should -HaveCount 1
        $settings = Get-Content -Raw -LiteralPath (Join-Path $a.Directory '.vscode\settings.json') | ConvertFrom-Json -AsHashtable
        $settings['json.schemas'] | Should -HaveCount 1
        $settings['json.schemas'][0].fileMatch | Should -HaveCount 2
        @($settings['yaml.schemas'].Values)[0] | Should -HaveCount 2
        { & $prepare -VersionDirectory $root -CaseFile $other,$other -SessionDirectory $TestDrive } | Should -Throw '*Duplicate sample basename*'
    }

    It 'keeps distinct same-named bundles and maps a required document selector to the right copy' {
        $otherBundle = [IO.Directory]::CreateDirectory("$root\bundled\other").FullName
        $otherText = $text.Replace('https://example.invalid/dsc/vNext/policy.json','https://example.invalid/other')
        [IO.File]::WriteAllText((Join-Path $otherBundle 'policyFile.vscode.json'),$otherText)
        $second = Get-Content -Raw -LiteralPath $caseFile | yayaml\ConvertFrom-Yaml
        $second.id = 'define-policy.dsc.resource'
        $second.bundle = 'bundled/other/policyFile.vscode.json'
        $second.selector = 'https://example.invalid/selector'
        $other = Join-Path $TestDrive 'other-selector.json'
        [IO.File]::WriteAllText($other,(ConvertTo-Json $second -Depth 20))
        $a,$b = & $prepare -VersionDirectory $root -CaseFile $caseFile,$other -SessionDirectory $TestDrive
        @(Get-ChildItem -LiteralPath $a.SchemaDirectory -Recurse -File) | Should -HaveCount 2
        $b.JsonCursor | Should -BeExactly ((Join-Path $a.Directory 'define-policy.dsc.resource.json')+':1:1')
        $b.YamlCursor | Should -BeExactly ((Join-Path $a.Directory 'define-policy.dsc.resource.yaml')+':2:1')
        $settings = Get-Content -Raw -LiteralPath (Join-Path $a.Directory '.vscode\settings.json') | ConvertFrom-Json -AsHashtable
        $association = $settings['json.schemas'] | Where-Object url -CEQ $second.selector
        $local = [uri]$association.schema.'$ref'
        [IO.File]::ReadAllText($local.LocalPath) | Should -BeExactly $otherText
        $association.fileMatch | Should -Contain '/define-policy.dsc.resource.json'
    }

    It 'rejects a wrong declaration pointer even if the label exists elsewhere in the root' {
        $case = Get-Content -Raw -LiteralPath $caseFile | yayaml\ConvertFrom-Yaml
        $case.schemaPointer = '/properties/defaultSnippets'
        $bad = Join-Path $TestDrive 'wrong-pointer.json'
        [IO.File]::WriteAllText($bad,(ConvertTo-Json $case -Depth 20))
        { & $prepare -VersionDirectory $root -CaseFile $bad -SessionDirectory $TestDrive } | Should -Throw '*Expected one usable*'
    }

    It 'does not pass a shortened set of string choice expectations' {
        $case = Get-Content -Raw -LiteralPath $caseFile | yayaml\ConvertFrom-Yaml
        $case.instancePointer = '/mode'
        $case.choice = @{tabStop=1;values=@('one','two')}
        $case.runs = @(@{tabs=@(); expected=@{mode='one'}})
        $bad = Join-Path $TestDrive 'missing-choice.json'
        [IO.File]::WriteAllText($bad,(ConvertTo-Json $case -Depth 20))
        { & $prepare -VersionDirectory $root -CaseFile $bad -SessionDirectory $TestDrive } | Should -Throw '*exercise every distinct choice*'
    }

    It 'checks the textual picker choices without turning expected booleans into strings' {
        $case = Get-Content -Raw -LiteralPath $caseFile | yayaml\ConvertFrom-Yaml
        $case.choice = @{tabStop=1;values=@('false','true')}
        $case.runs = @(foreach ($flag in $false,$true) { @{tabs=@(); expected=@{forbidIgnoreSettingsFile=$flag}} })
        $path = Join-Path $TestDrive 'boolean-picker.json'
        [IO.File]::WriteAllText($path,(ConvertTo-Json $case -Depth 20))
        $review = & $prepare -VersionDirectory $root -CaseFile $path -SessionDirectory $TestDrive
        $spec = Get-Content -Raw -LiteralPath (Join-Path $review.CaseDirectory 'review-case.json') | ConvertFrom-Json
        $spec.choiceToken | Should -BeExactly '${1|false,true|}'
        $spec.runs[0].expected.forbidIgnoreSettingsFile | Should -BeOfType ([bool])
        $spec.runs[1].expected.forbidIgnoreSettingsFile | Should -BeOfType ([bool])
        $case.runs = @($case.runs[0])
        [IO.File]::WriteAllText($path,(ConvertTo-Json $case -Depth 20))
        { & $prepare -VersionDirectory $root -CaseFile $path -SessionDirectory $TestDrive } | Should -Throw '*exercise every distinct choice*'
    }

    It 'rejects a numeric YAML exit-code key rather than comparing it as a JSON string key' {
        . "$PSScriptRoot\private\CaseData.ps1"
        { Read-CaseElement 'exitCodes: {-2: Bad input}' 'insertion.yaml' } | Should -Throw '*Cannot read*'
        $doc = Read-CaseElement 'exitCodes: {"-2": Bad input}' 'insertion.yaml'
        $doc.GetProperty('exitCodes').GetProperty('-2').GetString() | Should -BeExactly 'Bad input'
    }
}

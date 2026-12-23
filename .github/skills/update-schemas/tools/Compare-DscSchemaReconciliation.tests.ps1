# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.
#requires -Modules yayaml

Describe 'Compare-DscSchemaReconciliation' {
    BeforeAll {
        $tool = Join-Path $PSScriptRoot 'Compare-DscSchemaReconciliation.ps1'
        function Set-TestSchema ($Root, $Text, $Name = 'document.yaml') {
            [IO.File]::WriteAllText((Join-Path $Root $Name), $Text)
        }
    }
    BeforeEach {
        $parent = Join-Path $TestDrive ([guid]::NewGuid().ToString())
        $b, $r, $w = foreach ($name in 'baseline','replay','reviewed') {
            [IO.Directory]::CreateDirectory((Join-Path $parent $name)).FullName
        }
        $params = @{ BaselineRoot = $b; ReplayRoot = $r; ReviewedRoot = $w }
    }

    It 'separates independent and identical edits within one file and treats reordered arrays as units' {
        Set-TestSchema $b '{"title":"Old","required":["a","b"],"properties":{"a":{},"b":{}}}'
        Set-TestSchema $r '{"title":"New","required":["b","a"],"properties":{"a":{"description":"Replay"},"b":{}}}'
        Set-TestSchema $w '{"title":"New","required":["a"],"properties":{"a":{},"b":{"type":"number"}}}'
        $report = & $tool @params
        $changes = $report.Files[0].Changes
        $changes | Should -HaveCount 4
        ($changes | Where-Object Pointer -CEQ '/properties/a/description').Verdict | Should -BeExactly 'ReplayOnly'
        ($changes | Where-Object Pointer -CEQ '/properties/b/type').Verdict | Should -BeExactly 'ReviewedOnly'
        ($changes | Where-Object Pointer -CEQ '/title').Verdict | Should -BeExactly 'SameChange'
        ($changes | Where-Object Pointer -CEQ '/required').Verdict | Should -BeExactly 'NeedsReview'
        $report.Summary.NeedsReview | Should -Be 1
    }

    It 'distinguishes deleting a key or file from supplying an explicit null or editing the file' {
        Set-TestSchema $b 'default: 1'
        Set-TestSchema $r '{}'
        Set-TestSchema $w 'default: null'
        Set-TestSchema $b 'type: string' 'gone.yaml'
        Set-TestSchema $w 'type: boolean' 'gone.yaml'
        Set-TestSchema $w 'type: array' 'new.yaml'
        $files = (& $tool @params).Files
        $c = ($files | Where-Object Path -CEQ 'document.yaml').Changes[0]
        $c.Verdict | Should -BeExactly 'NeedsReview'
        $c.Replay.Present | Should -BeFalse
        $c.Reviewed.Present | Should -BeTrue
        ($null -eq $c.Reviewed.Value) | Should -BeTrue
        $gone = ($files | Where-Object Path -CEQ 'gone.yaml').Changes[0]
        $gone.Pointer | Should -BeExactly ''
        $gone.Verdict | Should -BeExactly 'NeedsReview'
        ($files | Where-Object Path -CEQ 'new.yaml').Changes[0].Verdict | Should -BeExactly 'ReviewedOnly'
    }

    It 'reports byte-only differences without inventing a parsed change' {
        $initial = "type: string`ntitle: Name`n"
        Set-TestSchema $b $initial
        Set-TestSchema $r "# replay note`r`ntitle: 'Name'`r`ntype: string`r`n"
        Set-TestSchema $w $initial
        $file = (& $tool @params).Files[0]
        $file.Changes | Should -HaveCount 0
        $file.TextOnlyPairs | Should -HaveCount 2
        $file.TextOnlyPairs | Should -Contain 'Baseline/Replay'
        $file.TextOnlyPairs | Should -Contain 'Replay/Reviewed'
    }

    It 'does not classify unreadable YAML as a change' {
        Set-TestSchema $w "type: string`ntype: array"
        { & $tool @params } | Should -Throw '*Cannot compare*'
    }
}

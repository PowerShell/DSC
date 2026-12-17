# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.
#requires -Modules yayaml

Describe 'Pinned DSC schema runtime comparison' {
    BeforeAll {
        $newReceipt = Join-Path $PSScriptRoot 'New-DscSchemaRuntimeReceipt.ps1'
        $compare = Join-Path $PSScriptRoot 'Compare-DscSchemaRuntime.ps1'
        . "$PSScriptRoot\private\RuntimeDiscovery.ps1"
        function New-RecordLine ($Path, $Type) {
            ConvertTo-Json -Compress @{kind='configResource';path=$Path;type=$Type}
        }
        function New-TraceLine ($Level, $Message) {
            ConvertTo-Json -Compress @{level=$Level;target='dsc_lib::discovery::command_discovery';fields=@{message=$Message}}
        }
    }
    BeforeEach {
        $dir = [IO.Directory]::CreateDirectory((Join-Path $TestDrive ([guid]::NewGuid().ToString()))).FullName
        $exe = Join-Path $dir 'fixture.exe'
        [IO.File]::WriteAllText($exe,'non-executable test bytes')
        $receiptPath = Join-Path $dir 'receipt.json'
        $receipt = & $newReceipt -Executable $exe -Destination $receiptPath
        $root = [IO.Directory]::CreateDirectory((Join-Path $dir 'schemas')).FullName
        $folder = [IO.Directory]::CreateDirectory((Join-Path $root 'configResource')).FullName
        [IO.File]::WriteAllText((Join-Path $folder 'configResource.yaml'),'{"type":"object","required":["manifest"]}')
        $caseFile = Join-Path $dir 'cases.yaml'
        [IO.File]::WriteAllText($caseFile,'cases: [{id: input, instance: {manifest: {type: Example/Input}}}]')
        $params = @{ReceiptFile=$receiptPath; ConfirmedReceiptSha256=$receipt.ReceiptSha256; CaseFile=$caseFile
            SchemaSet=@{Name='candidate';Root=$root;Form='Source'}}
        $control = Join-Path $dir 'control.dsc.configResource.json'
        $sample = Join-Path $dir 'sample.dsc.configResource.json'
        $listed = New-RecordLine $control 'Example/Control'
    }

    It 'pins the exact bytes without running the executable or assigning it an upstream revision' {
        $receipt.Source | Should -BeExactly 'Unknown'
        $receipt.sha256 | Should -BeExactly (Get-FileHash -LiteralPath $exe).Hash
        $receipt.ReceiptSha256 | Should -BeExactly (Get-FileHash -LiteralPath $receiptPath).Hash
        (Get-Content -Raw -LiteralPath $receiptPath | ConvertFrom-Json -AsHashtable).Contains('revision') | Should -BeFalse
        { & $newReceipt -Executable $exe -Destination $receiptPath } | Should -Throw '*already exists*'
        [IO.File]::AppendAllText($receiptPath,' ')
        { & $compare @params } | Should -Throw '*not the confirmed receipt*'
    }

    It 'refuses a replaced executable before starting any process' {
        [IO.File]::AppendAllText($exe,'replacement')
        { & $compare @params } | Should -Throw '*Executable no longer matches*'
    }

    It 'accepts only a listed fixture with its known-good control and no stray resources' {
        $run = @{ExitCode=0;Stdout="$listed`n$(New-RecordLine $sample 'Example/Input')";Stderr=''}
        (Get-DiscoveryVerdict $run $sample $control 'Example/Control').State | Should -BeExactly 'Accepted'
        $run.Stdout = New-RecordLine $sample 'Example/Input'
        (Get-DiscoveryVerdict $run $sample $control 'Example/Control').State | Should -BeExactly 'NotTested'
        $run.Stdout = "$listed`n$(New-RecordLine "$sample.other" 'Example/Input')"
        (Get-DiscoveryVerdict $run $sample $control 'Example/Control').State | Should -BeExactly 'NotTested'
    }

    It 'requires a loader warning associated with this fixture, not just stderr or an absent record' {
        $warn = New-TraceLine 'WARN' "Failed to load manifest: Property 'port' of configuration resource 'Example/Input' must have the same type in parameters and outputs"
        $run = @{ExitCode=0;Stdout=$listed;Stderr="$(New-TraceLine 'TRACE' "Found manifest: $sample")`n$warn"}
        $verdict = Get-DiscoveryVerdict $run $sample $control 'Example/Control'
        $verdict.State | Should -BeExactly 'Rejected'
        $verdict.Detail | Should -Match 'must have the same type'
        $run.Stderr = "$(New-TraceLine 'TRACE' "Found manifest: $sample")`n$(New-TraceLine 'WARN' 'Failed to load manifest: I/O: access denied')"
        (Get-DiscoveryVerdict $run $sample $control 'Example/Control').State | Should -BeExactly 'NotTested'
        $run.Stderr = "$(New-TraceLine 'TRACE' "Found manifest: $sample")`n$(New-TraceLine 'TRACE' "Found manifest: $control")`n$warn"
        (Get-DiscoveryVerdict $run $sample $control 'Example/Control').State | Should -BeExactly 'NotTested'
        $run.Stderr = New-TraceLine 'WARN' 'Executable home is not in the restricted discovery path.'
        (Get-DiscoveryVerdict $run $sample $control 'Example/Control').State | Should -BeExactly 'NotTested'
        $run.Stdout = 'not json'
        (Get-DiscoveryVerdict $run $sample $control 'Example/Control').State | Should -BeExactly 'NotTested'
        (Get-DiscoveryVerdict @{Failure='DSC timed out.'} $sample $control 'Example/Control').State | Should -BeExactly 'NotTested'
    }

    It 'compares the same typed instance from disk without executing instructions from the case' {
        [IO.File]::WriteAllText((Join-Path $dir 'resource.yaml'),"manifest: {type: Example/Input}`nparameters: {port: {type: int, defaultValue: 3}}")
        [IO.File]::WriteAllText($caseFile,'cases: [{id: from-file, instancePath: resource.yaml}, {id: mismatch, instance: {}}]')
        Mock Invoke-PinnedDsc {
            if ($VersionOnly) { return @{ExitCode=0;Stdout='dsc 0.0.0-test';Stderr=''} }
            $ctrl = Join-Path $Directory 'control.dsc.configResource.json'
            $fixture = Join-Path $Directory 'sample.dsc.configResource.json'
            $name = (Get-Content -Raw -LiteralPath $ctrl | ConvertFrom-Json).manifest.type
            $doc = Get-Content -Raw -LiteralPath $fixture | ConvertFrom-Json -AsHashtable
            if ($doc.Contains('parameters')) { $doc.parameters.port.defaultValue | Should -BeOfType ([long]) }
            @{ExitCode=0;Stdout="$(New-RecordLine $ctrl $name)`n$(New-RecordLine $fixture 'Example/Input')";Stderr=''}
        }
        $r = & $compare @params
        $r.Version | Should -BeExactly 'dsc 0.0.0-test'
        $r.Rows | Should -HaveCount 2
        $r.Rows[0].Verdict | Should -BeExactly 'Agree'
        $r.Rows[1].Verdict | Should -BeExactly 'Disagree'
        $r.Rows[1].SchemaValid | Should -BeFalse
        [IO.File]::WriteAllText($caseFile,'cases: [{id: unsafe, instance: {}, command: "untrusted"}]')
        { & $compare @params } | Should -Throw '*Unknown key*'
        Should -Invoke Invoke-PinnedDsc -Times 3 -Exactly
    }

    It 'reports agreement, disagreement and missing evidence separately for the documented case plan' {
        $params.CaseFile = Join-Path $PSScriptRoot 'cases\runtime-config-resource.yaml'
        Mock Invoke-PinnedDsc {
            if ($VersionOnly) { return @{ExitCode=0;Stdout='dsc 0.0.0-test';Stderr=''} }
            $ctrl = Join-Path $Directory 'control.dsc.configResource.json'
            $fixture = Join-Path $Directory 'sample.dsc.configResource.json'
            $name = (Get-Content -Raw -LiteralPath $ctrl | ConvertFrom-Json).manifest.type
            $doc = Get-Content -Raw -LiteralPath $fixture | ConvertFrom-Json -AsHashtable
            $list = New-RecordLine $ctrl $name
            if (!$doc.outputs.Count) {return @{ExitCode=0;Stdout=$list;Stderr=''}}
            if ($doc.parameters.count.type -ceq 'string') {
                $warning = "Failed to load manifest: Property 'count' of configuration resource 'Example/Counter' must have the same type in parameters and outputs"
                return @{ExitCode=0;Stdout=$list;Stderr="$(New-TraceLine 'TRACE' "Found manifest: $fixture")`n$(New-TraceLine 'WARN' $warning)"}
            }
            @{ExitCode=0;Stdout="$list`n$(New-RecordLine $fixture 'Example/Counter')";Stderr=''}
        }
        $r = & $compare @params
        $r.Outcome | Should -BeExactly 'Incomplete'
        $r.Summary.Agree | Should -Be 1
        $r.Summary.Disagree | Should -Be 1
        $r.Summary.NoComparison | Should -Be 1
        $r.Rows[1].Runtime | Should -BeExactly 'Rejected'
        $r.Rows[2].Runtime | Should -BeExactly 'NotTested'
    }
}

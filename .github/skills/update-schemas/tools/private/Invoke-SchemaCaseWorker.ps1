# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.
#requires -Version 7.5
#requires -Modules yayaml

$ErrorActionPreference = 'Stop'
[Console]::InputEncoding = [Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
$temporaryStores = [Collections.Generic.List[IO.DirectoryInfo]]::new()
try {
    $request = ConvertFrom-Json -InputObject ([Console]::In.ReadToEnd()) -AsHashtable -DateKind String
    . "$PSScriptRoot\Initialize-SchemaValidator.ps1"
    . "$PSScriptRoot\SourceEndpoint.ps1"
    . "$PSScriptRoot\SchemaRole.ps1"
    . "$PSScriptRoot\CaseData.ps1"
    . "$PSScriptRoot\CaseEvaluation.ps1"
    $plans = @(Get-CasePlan $request)
    $states = [Collections.Generic.Dictionary[string,object]]::new([StringComparer]::Ordinal)
    $sets = foreach ($set in $request.Sets) {
        $ep = Resolve-SourceEndpoint $set.Root $set.Revision $set.RemoteBranch
        $state = @{Endpoint=$ep; Form=$set.Form; Bundles=[Collections.Generic.Dictionary[string,object]]::new([StringComparer]::Ordinal)}
        if ($set.Form -cin 'Source','Canonical') {
            $state.Shared = Initialize-CaseRegistry $false
            foreach ($path in (Get-CaseSchemaPath $ep $set.Form)) { Add-CaseSchema $state.Shared $ep $set.Form $path }
        }
        $states.Add($set.Name,$state)
        $ep.Info + @{Name=$set.Name; Form=$set.Form}
    }
    $evaluations = $mismatched = 0
    $cases = foreach ($plan in $plans) {
        $instance = [System.Text.Json.Nodes.JsonNode]::Parse($plan.Json)
        $results = foreach ($run in $plan.Runs) {
            try { $row = Invoke-CaseEvaluation $states[$run.Set] $run $instance }
            catch { throw "Case '$($plan.Id)', set '$($run.Set)', schema '$($run.Path)': $_" }
            $evaluations++
            if ($row.Outcome -ceq 'Mismatched') { $mismatched++ }
            $row
        }
        [ordered]@{Id=$plan.Id; Evaluations=@($results)}
    }
    $report = [ordered]@{
        Outcome=if ($mismatched) { 'Failed' } else { 'Passed' }
        Summary=@{Cases=$plans.Count; Evaluations=$evaluations; Matched=$evaluations-$mismatched; Mismatched=$mismatched}
        Validator=[Json.Schema.JsonSchema].Assembly.FullName
        SchemaSets=@($sets); Cases=@($cases)
    }
    [Console]::Out.Write((ConvertTo-Json -InputObject $report -Depth 100 -Compress -WarningAction Stop))
} catch {
    [Console]::Error.WriteLine($_.Exception.Message)
    exit 1
} finally {
    foreach ($store in $temporaryStores) { Remove-Item -LiteralPath $store.FullName -Recurse -Force -ErrorAction Stop }
}

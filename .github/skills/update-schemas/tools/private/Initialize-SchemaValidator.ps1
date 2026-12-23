# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

# Only load in a dedicated worker: JsonSchema.Net also consults its process-wide registry.
$null = Test-Json -Json '{}' -Schema '{}'
$metaSchemas = [Collections.Generic.Dictionary[string,object]]::new([StringComparer]::Ordinal)
foreach ($draft in 'Draft6','Draft7','Draft201909','Draft202012') {
    $uri = [Json.Schema.MetaSchemas]::("${draft}Id")
    $metaSchemas.Add($uri.AbsoluteUri.TrimEnd('#'),[Json.Schema.MetaSchemas]::$draft)
}
$metaOptions = [Json.Schema.EvaluationOptions]::new()
[Json.Schema.SchemaRegistry]::Global.Fetch = { $null }
$metaOptions.SchemaRegistry.Fetch = [Json.Schema.SchemaRegistry]::Global.Fetch
[Json.Schema.ErrorMessages]::Required = '[[missing]]'

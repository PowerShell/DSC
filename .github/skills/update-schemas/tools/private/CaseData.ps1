# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

function Read-CaseElement {
    param([string]$Text, [string]$Label)
    try {
        if ([string]::IsNullOrWhiteSpace($Text)) { throw 'Expected a document, not an empty file.' }
        if ($Label -match '\.ya?ml\z') {
            $docs = @(yayaml\ConvertFrom-Yaml -InputObject $Text -NoEnumerate -ErrorAction Stop)
            if ($docs.Count -ne 1) { throw 'Expected one YAML document.' }
            $Text = ConvertTo-Json -InputObject $docs[0] -Depth 100 -Compress -WarningAction Stop
        }
        $doc = [System.Text.Json.JsonDocument]::Parse($Text)
        try { return $doc.RootElement.Clone() } finally { $doc.Dispose() }
    } catch { throw "Cannot read '$Label': $_" }
}

function Assert-CaseObject {
    param([System.Text.Json.JsonElement]$Object, [string]$At, [string[]]$Required, [string[]]$Optional)
    if ($Object.ValueKind -ne 'Object') { throw "Expected an object at $At." }
    $keys = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($prop in $Object.EnumerateObject()) {
        if (!$keys.Add($prop.Name)) { throw "Duplicate key '$($prop.Name)' at $At." }
        if ($prop.Name -cnotin $Required -and $prop.Name -cnotin $Optional) { throw "Unknown key '$($prop.Name)' at $At." }
    }
    foreach ($key in $Required) { if (!$keys.Contains($key)) { throw "Missing '$key' at $At." } }
}

function Get-CaseArray {
    param($Parent, [string]$Key)
    $array = $Parent.GetProperty($Key)
    if ($array.ValueKind -ne 'Array' -or $array.GetArrayLength() -eq 0) { throw "Expected a nonempty '$Key' array." }
    $array.EnumerateArray()
}

function Read-CaseInstancePath ($Endpoint, [string]$Path, [string]$Id) {
    if (!(Test-SourceRelativePath $Path) -or $Path -notmatch '\.(?:ya?ml|json)\z') { throw "Invalid instancePath in '$Id'." }
    $read = Read-SourceFile $Endpoint ($Path.Replace('\','/'))
    if (!$read.Present) { throw "Missing instancePath '$Path' for '$Id'." }
    Read-CaseElement $read.Text $read.Label
}

function Get-CasePlan {
    param($Request)
    $caseFile = $Request.CaseFile
    $caseRoot = [IO.Path]::GetDirectoryName($caseFile)
    $fileEndpoint = @{Info=@{Kind='FileSystem'}; Directory=$caseRoot}
    $data = Read-CaseElement ([IO.File]::ReadAllText($caseFile)) $caseFile
    Assert-CaseObject $data 'case file' @('cases')
    $ids = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    $selection = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($id in $Request.Ids) { if (!$selection.Add($id)) { throw "Repeated -CaseId '$id'." } }
    foreach ($case in (Get-CaseArray $data cases)) {
        Assert-CaseObject $case 'case' @('id','checks') @('instance','instancePath')
        $id = $case.GetProperty('id').GetString()
        if ([string]::IsNullOrWhiteSpace($id) -or !$ids.Add($id)) { throw "Empty or duplicate case ID '$id'." }
        $inline = [System.Text.Json.JsonElement]::new()
        $pathField = [System.Text.Json.JsonElement]::new()
        $hasInline = $case.TryGetProperty('instance', [ref]$inline)
        if ($hasInline -eq $case.TryGetProperty('instancePath', [ref]$pathField)) {
            throw "Case '$id' needs exactly one of instance and instancePath."
        }
        if ($selection.Count -and !$selection.Contains($id)) { continue }
        if (!$hasInline) {
            $inline = Read-CaseInstancePath $fileEndpoint $pathField.GetString() $id
        }
        $runs = foreach ($check in (Get-CaseArray $case checks)) {
            Assert-CaseObject $check "checks of '$id'" @('schema','expect')
            $schemas = $check.GetProperty('schema'); $expect = $check.GetProperty('expect')
            Assert-CaseObject $schemas "schema of '$id'" @() @('Source','Canonical','Bundle','EditorBundle')
            if ($expect.ValueKind -ne 'Object') { throw "Expected a map of set names in '$id'." }
            Assert-CaseObject $expect "expect of '$id'" @() @($expect.EnumerateObject() | ForEach-Object Name)
            foreach ($set in $Request.Sets) {
                $field = [System.Text.Json.JsonElement]::new()
                if (!$schemas.TryGetProperty([string]$set.Form,[ref]$field)) { throw "No $($set.Form) schema path for '$id'." }
                $path = $field.GetString()
                $extension = if ($set.Form -ceq 'Source') { '\.ya?ml\z' } else { '\.json\z' }
                if (!(Test-SourceRelativePath $path) -or $path -notmatch $extension) { throw "Invalid $($set.Form) schema path '$path'." }
                if (!$expect.TryGetProperty([string]$set.Name,[ref]$field)) { throw "No '$($set.Name)' expectation in '$id'." }
                Assert-CaseObject $field "expectation for '$id' / '$($set.Name)'" @('valid') @('diagnostic')
                $valid = $field.GetProperty('valid').GetBoolean()
                $d = [System.Text.Json.JsonElement]::new()
                $diagnostic = $null
                if ($field.TryGetProperty('diagnostic',[ref]$d)) {
                    if ($valid) { throw "A valid expectation cannot require a diagnostic in '$id'." }
                    Assert-CaseObject $d "diagnostic for '$id'" @('instancePointer','keyword') @('missingProperty')
                    $at = $d.GetProperty('instancePointer').GetString()
                    $keyword = $d.GetProperty('keyword').GetString()
                    if ($null -eq $at -or $at -cnotmatch '^(?:/(?:[^~/]|~[01])*)*\z' -or [string]::IsNullOrWhiteSpace($keyword)) {
                        throw "Invalid diagnostic pointer or keyword in '$id'."
                    }
                    $diagnostic = [ordered]@{InstancePointer=$at; Keyword=$keyword}
                    $missing = [System.Text.Json.JsonElement]::new()
                    if ($d.TryGetProperty('missingProperty',[ref]$missing)) {
                        if ($keyword -cne 'required' -or $missing.ValueKind -ne 'String') { throw "missingProperty requires a 'required' diagnostic and a string in '$id'." }
                        $diagnostic.MissingProperty = $missing.GetString()
                    }
                }
                [pscustomobject]@{Set=$set.Name; Path=$path.Replace('\','/'); Valid=$valid; Diagnostic=$diagnostic}
            }
        }
        [pscustomobject]@{ Id=$id; Json=$inline.GetRawText(); Runs=@($runs) }
    }
    foreach ($id in $selection) { if (!$ids.Contains($id)) { throw "Unknown case ID '$id'." } }
}

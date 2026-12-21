# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

function Read-PreviewFixtureEntry ([string]$Origin, [string]$Name, [IO.Stream]$Stream) {
    $explicitKind = $null
    if ($Name -match '\.dsc\.(resource|adaptedresource|manifests|config|extension)\.(?:json|ya?ml)\z') {
        $explicitKind = $Matches[1]
    } elseif ($Origin -cne 'tag' -or $Name -notmatch '\.(?:json|ya?ml)\z' -or
        $Name -cmatch '^schemas/(?:v|src/|202|bundled/)') { return }
    if (!$Stream) { throw "Missing file stream: '$Origin/$Name'." }
    $buffer = [IO.MemoryStream]::new()
    try {
        $Stream.CopyTo($buffer)
        $buffer.Position = 0
        $digest = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($buffer))
        $buffer.Position = 0
        $reader = [IO.StreamReader]::new($buffer,[Text.UTF8Encoding]::new($false,$true),$true,4096,$true)
        try { $text = $reader.ReadToEnd() } finally { $reader.Dispose() }
    } finally { $buffer.Dispose() }
    if (!$explicitKind -and $text -cnotmatch 'aka\.ms/dsc/schemas|/DSC/main/schemas') { return }
    $element = Read-CaseElement $text $Name
    $root = if ($explicitKind) { $kinds[$explicitKind] } elseif ($element.ValueKind -eq 'Object') {
        $field = [Text.Json.JsonElement]::new()
        if ($element.TryGetProperty('$schema',[ref]$field) -and $field.ValueKind -eq 'String') {
            $uri = $field.GetString()
            foreach ($value in $kinds.Values) {
                if ($uri.EndsWith("/$value",[StringComparison]::Ordinal)) { $value; break }
            }
            if ($uri.EndsWith('/adaptedresource/manifest.json',[StringComparison]::Ordinal)) { $kinds.adaptedresource }
        }
    }
    if (!$root) { return }
    $cacheKey = "$root/$digest"
    if (!$cache.ContainsKey($cacheKey)) {
        $instance = [Text.Json.Nodes.JsonNode]::Parse($element.GetRawText())
        $results = foreach ($release in $previous,$candidate) {
            $canonical = $null
            foreach ($form in 'Canonical','Bundle','EditorBundle') {
                $path = $mapping[$root][$form]
                $registry = Get-CaseRegistry $release[$form] $path
                $verdict = $registry.ByPath[$path].Evaluate($instance,$registry.Options)
                $errors = [Collections.Generic.SortedSet[string]]::new([StringComparer]::Ordinal)
                foreach ($d in (Get-CaseDiagnostic $verdict)) {
                    $null = $errors.Add((ConvertTo-Json @($d.InstancePointer,$d.Keyword,$d.MissingProperty) -Compress))
                }
                if ($form -ceq 'Canonical') { $canonical = @{Valid=$verdict.IsValid; Errors=$errors} }
                elseif ($verdict.IsValid -ne $canonical.Valid -or !$canonical.Errors.SetEquals($errors)) {
                    $failures.Add("Fixture form disagreement: '$Origin/$Name', $form, $($release[$form].Endpoint.Directory).")
                }
            }
            $canonical
        }
        $cache.Add($cacheKey,$results)
    }
    $before,$after = $cache[$cacheKey]
    $group = if ($Origin -ceq 'tag') { $tagStats } else { $packageStats }
    $null = $group.Payloads.Add($cacheKey)
    $group.Total++
    if ($before.Valid -and !$after.Valid) {
        $group.Regressions++
        $failures.Add("Newly failing fixture: $Origin/$Name $($after.Errors -join '; ')")
    } elseif (!$before.Valid -and $after.Valid) {
        $group.NewlyPassing++
        $improvements.Add("$Origin/$Name")
    } elseif ($after.Valid) { $group.PassedBoth++ }
    else {
        $group.FailedBoth++
        if ($group.FailedBoth -eq 1) { $group.FirstInheritedFailure = @{Origin=$Origin; Path=$Name; Errors=[string[]]$after.Errors} }
    }
}

function Compare-PreviewFixture ($Request, $Candidate, $Mapping, $Failures) {
    $fixture = Resolve-SourceEndpoint $Request.FixtureDirectory
    $receipt = ConvertFrom-Json -AsHashtable -InputObject (Read-SourceFile $fixture 'receipt.json').Text
    if ($receipt.version -cne $Request.Version -or $receipt.packages.Count -ne 6) { throw 'Wrong fixture release or archive count.' }
    $previous = New-PublicationState $Request.BaselineDirectory
    $kinds = @{resource='resource/manifest.json'; adaptedresource='resource/adapted/manifest.json'
        extension='extension/manifest.json'; config='config/document.json'; manifests='manifests/list.json'}
    $cache = [Collections.Generic.Dictionary[string,object]]::new([StringComparer]::Ordinal)
    $improvements = [Collections.Generic.List[string]]::new()
    $tagStats,$packageStats = foreach ($i in 1,2) {
        @{Total=0; PassedBoth=0; FailedBoth=0; NewlyPassing=0; Regressions=0
          Payloads=[Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)}
    }
    $names = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($asset in @(@{name='tag.tar'; sha256=$receipt.tagSha256}) + $receipt.packages) {
        $name = $asset.name
        $tag = $name -ceq 'tag.tar'
        $prefix = [regex]::Escape("DSC-$($receipt.version.Substring(1))-")
        if ((!$tag -and $name -cnotmatch "^$prefix(?:aarch64|x86_64)-(?:apple-darwin\.tar\.gz|linux\.tar\.gz|pc-windows-msvc\.zip)\z") -or !$names.Add($name)) {
            throw "Unexpected or repeated archive name: '$name'."
        }
        $file = Get-Item -LiteralPath (Join-Path $fixture.Directory $name)
        if ($file.Attributes -band [IO.FileAttributes]::ReparsePoint -or
            (Get-FileHash -LiteralPath $file.FullName).Hash -ine $asset.sha256) { throw "Fixture integrity check failed: '$name'." }
        if ($name.EndsWith('.zip')) {
            $zip = [IO.Compression.ZipFile]::OpenRead($file.FullName)
            try {
                foreach ($entry in $zip.Entries) {
                    if ($entry.Name -notmatch '\.dsc\.[^.]+\.(json|ya?ml)\z') { continue }
                    $stream = $entry.Open()
                    try { Read-PreviewFixtureEntry $name $entry.FullName $stream } finally { $stream.Dispose() }
                }
            } finally { $zip.Dispose() }
        } else {
            $stream = $file.OpenRead()
            try {
                $origin = if ($tag) { 'tag' } else { $name }
                $tarStream = if ($tag) { $stream } else { [IO.Compression.GZipStream]::new($stream,[IO.Compression.CompressionMode]::Decompress) }
                $tar = [System.Formats.Tar.TarReader]::new($tarStream)
                try {
                    while ($null -ne ($entry = $tar.GetNextEntry())) {
                        if ($entry.EntryType -in 'RegularFile','V7RegularFile') {
                            Read-PreviewFixtureEntry $origin $entry.Name $entry.DataStream
                        }
                    }
                } finally { $tar.Dispose() }
            } finally { $stream.Dispose() }
        }
    }
    foreach ($stats in $tagStats,$packageStats) {
        if (!$stats.Total) { throw 'Fixture selection returned no comparable manifests.' }
        $stats.UniquePayloads = $stats.Payloads.Count; $stats.Remove('Payloads')
    }
    @{Tag=$tagStats; Packages=$packageStats; PackageCount=6; NewlyPassing=$improvements.ToArray(); TagCommit=$receipt.commit}
}

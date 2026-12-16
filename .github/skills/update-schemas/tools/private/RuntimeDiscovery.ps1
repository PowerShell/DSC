# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

function Invoke-PinnedDsc ($Receipt, [string]$Directory, [switch]$VersionOnly) {
    $file = Get-Item -LiteralPath $Receipt.executable
    if ($file -isnot [IO.FileInfo] -or $file.Attributes -band [IO.FileAttributes]::ReparsePoint -or
        ($IsWindows -and $file.Extension -ine '.exe') -or
        (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash -ine $Receipt.sha256) {
        throw 'Executable no longer matches the confirmed receipt; do not run it.'
    }
    $start = [Diagnostics.ProcessStartInfo]::new()
    $start.FileName = $file.FullName
    $start.WorkingDirectory = $Directory
    $start.UseShellExecute = $false
    $start.RedirectStandardInput = $start.RedirectStandardOutput = $start.RedirectStandardError = $true
    $start.StandardOutputEncoding = $start.StandardErrorEncoding = [Text.Encoding]::UTF8
    $start.Environment['DSC_RESTRICTED_PATH'] = $Directory
    $null = $start.Environment.Remove('DSC_RESOURCE_PATH')
    $start.Environment['PATH'] = $Directory
    $start.Environment['OTEL_SDK_DISABLED'] = 'true'
    $start.Environment['LLVM_PROFILE_FILE'] = Join-Path $Directory 'coverage.profraw'
    $arguments = if ($VersionOnly) { '--version' } else {
        '--trace-level','trace','--trace-format','json','resource','list','--output-format','json'
    }
    foreach ($arg in $arguments) { $start.ArgumentList.Add($arg) }
    try { $process = [Diagnostics.Process]::Start($start) }
    catch [ComponentModel.Win32Exception] { return @{Failure="Could not start DSC: $($_.Exception.Message)"} }
    try {
        $process.StandardInput.Close()
        $stdout = $process.StandardOutput.ReadToEndAsync()
        $stderr = $process.StandardError.ReadToEndAsync()
        if (!$process.WaitForExit(30000)) {
            $process.Kill($true)
            $process.WaitForExit()
            return @{Failure='DSC timed out after 30 seconds.'}
        }
        if (![Threading.Tasks.Task]::WaitAll([Threading.Tasks.Task[]]@($stdout,$stderr),5000)) {
            return @{Failure='DSC exited without closing its output streams.'}
        }
        @{ExitCode=$process.ExitCode; Stdout=$stdout.GetAwaiter().GetResult(); Stderr=$stderr.GetAwaiter().GetResult()}
    } finally { $process.Dispose() }
}

function Get-DiscoveryVerdict ($Run, [string]$SamplePath, [string]$ControlPath, [string]$ControlType) {
    if ($Run.Failure) { return @{State='NotTested'; Detail=$Run.Failure} }
    if ($Run.ExitCode -ne 0) { return @{State='NotTested'; Detail="Resource listing exited $($Run.ExitCode)."} }
    $paths = if ($IsWindows) { [StringComparer]::OrdinalIgnoreCase } else { [StringComparer]::Ordinal }
    $control = $found = $false
    foreach ($line in ($Run.Stdout -split '\r?\n')) {
        if ([string]::IsNullOrWhiteSpace($line)) { continue }
        try { $row = ConvertFrom-Json -AsHashtable -DateKind String -NoEnumerate -InputObject $line -ErrorAction Stop }
        catch [ArgumentException] { return @{State='NotTested'; Detail='Resource listing was not JSON Lines.'} }
        if ($row -isnot [Collections.IDictionary] -or $row.kind -cne 'configResource' -or
            $row.type -isnot [string] -or !$row.type -or $row.path -isnot [string]) {
            return @{State='NotTested'; Detail='Unexpected resource record in restricted discovery.'}
        }
        if (!$control -and $paths.Equals($row.path,$ControlPath) -and $row.type -ceq $ControlType) { $control=$true }
        elseif (!$found -and $paths.Equals($row.path,$SamplePath)) { $found=$true }
        else { return @{State='NotTested'; Detail='Unexpected or duplicate resource path in restricted discovery.'} }
    }
    if (!$control) { return @{State='NotTested'; Detail='Known-good control was not discovered.'} }
    if ($found) { return @{State='Accepted'; Detail='Listed as a configuration resource at the fixture path.'} }

    # The failure warning has no path. Pair it with the preceding discovery of this same manifest.
    $readingSample = $false
    foreach ($line in ($Run.Stderr -split '\r?\n')) {
        if ([string]::IsNullOrWhiteSpace($line)) { continue }
        try { $event = ConvertFrom-Json -AsHashtable -DateKind String -NoEnumerate -InputObject $line -ErrorAction Stop }
        catch [ArgumentException] { return @{State='NotTested'; Detail='Cannot attribute an unstructured discovery diagnostic.'} }
        if ($event.target -cne 'dsc_lib::discovery::command_discovery') { continue }
        $message = $event.fields.message
        if ($message -isnot [string]) { continue }
        if ($event.level -ceq 'TRACE' -and $message.StartsWith('Found manifest: ',[StringComparison]::Ordinal)) {
            $readingSample = $paths.Equals($message.Substring('Found manifest: '.Length),$SamplePath)
        } elseif ($readingSample -and $event.level -ceq 'WARN' -and
            $message -cmatch '^Failed to load manifest: \S') {
            # load_manifest also reports file I/O through this warning. Only diagnose known
            # deserialization and configuration-resource contract failures as rejections.
            if ($message -cmatch '^Failed to load manifest: (JSON: \S|A configuration resource requires its configuration-resource schema URI,|Property .+ of configuration resource .+ must have the same type in parameters and outputs\z)') {
                return @{State='Rejected'; Detail=$message}
            }
            return @{State='NotTested'; Detail="Unclassified loader failure: $message"}
        }
    }
    @{State='NotTested'; Detail='Fixture was not listed; no attributable loader rejection.'}
}

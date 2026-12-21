# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.
param([string]$Worker, [string]$Request)
$ErrorActionPreference = 'Stop'
$start = [Diagnostics.ProcessStartInfo]::new()
$start.FileName = Join-Path $PSHOME $(if ($IsWindows) { 'pwsh.exe' } else { 'pwsh' })
foreach ($arg in @('-NoLogo','-NoProfile','-NonInteractive','-File',(Join-Path $PSScriptRoot $Worker))) {
    $start.ArgumentList.Add($arg)
}
$start.UseShellExecute = $false
$start.RedirectStandardInput = $start.RedirectStandardOutput = $start.RedirectStandardError = $true
$utf8 = [Text.UTF8Encoding]::new($false)
$start.StandardInputEncoding = $start.StandardOutputEncoding = $start.StandardErrorEncoding = $utf8
$process = [Diagnostics.Process]::Start($start)
try {
    $stdout = $process.StandardOutput.ReadToEndAsync()
    $stderr = $process.StandardError.ReadToEndAsync()
    $process.StandardInput.Write($Request)
    $process.StandardInput.Close()
    $process.WaitForExit()
    if ($process.ExitCode -ne 0) {
        $message = $stderr.GetAwaiter().GetResult().Trim()
        if ($message.Length -gt 3000) { $message = $message.Substring(0,3000) + ' [truncated]' }
        throw "$Worker failed (exit $($process.ExitCode)): $message"
    }
    $report = ConvertFrom-Json -InputObject $stdout.GetAwaiter().GetResult() -AsHashtable -DateKind String -NoEnumerate
    if ($report.Outcome -cnotin 'Passed','Failed') { throw "$Worker returned an incomplete report." }
    [pscustomobject]$report
} finally { $process.Dispose() }

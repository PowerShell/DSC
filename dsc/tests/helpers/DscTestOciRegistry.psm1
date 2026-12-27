# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

<#
    .SYNOPSIS
    Local OCI registry for Pester tests.

    .DESCRIPTION
    Runs resource discovery with a test extension that queries a loopback OCI
    catalog instead of loading the installed OCI extension and its settings.
#>

$script:ServerScript = {
    param(
        [System.Net.Sockets.TcpListener]$Listener,
        [System.Collections.Concurrent.ConcurrentQueue[string]]$Request,
        [System.Threading.CancellationToken]$CancellationToken
    )

    # Poll instead of blocking in AcceptTcpClient: on Unix, stopping a listener
    # blocked in a synchronous accept from another thread doesn't return.
    while (-not $CancellationToken.IsCancellationRequested) {
        if (-not $Listener.Pending()) {
            Start-Sleep -Milliseconds 10
            continue
        }
        $client = $Listener.AcceptTcpClient()

        try {
            $client.ReceiveTimeout = 5000
            $client.SendTimeout = 5000
            $stream = $client.GetStream()
            $reader = [System.IO.StreamReader]::new($stream, [System.Text.Encoding]::ASCII, $false, 1024, $true)
            $requestLine = $reader.ReadLine()
            while (-not [string]::IsNullOrEmpty($reader.ReadLine())) {
            }

            $method, $target = if ($requestLine) { $requestLine.Split(' ')[0, 1] } else { '', '' }
            $path = ($target -split '\?', 2)[0]
            $Request.Enqueue($target)

            $status, $body = if ($method -ne 'GET') {
                '405 Method Not Allowed', '{"errors":[{"code":"UNSUPPORTED","message":"method not allowed"}]}'
            } elseif ($path -eq '/v2/') {
                '200 OK', '{}'
            } elseif ($path -eq '/v2/_catalog') {
                '200 OK', '{"repositories":[]}'
            } else {
                '404 Not Found', '{"errors":[{"code":"NAME_UNKNOWN","message":"repository name not known to registry"}]}'
            }

            $content = [System.Text.Encoding]::UTF8.GetBytes($body)
            $header = @(
                "HTTP/1.1 $status"
                'Content-Type: application/json'
                'Docker-Distribution-API-Version: registry/2.0'
                "Content-Length: $($content.Length)"
                'Connection: close'
                ''
                ''
            ) -join "`r`n"
            $headerBytes = [System.Text.Encoding]::ASCII.GetBytes($header)
            $stream.Write($headerBytes, 0, $headerBytes.Length)
            $stream.Write($content, 0, $content.Length)
            $stream.Flush()
        } catch {
            # A failed exchange affects only that client; keep serving others.
        } finally {
            $client.Dispose()
        }
    }
}

function Start-DscTestOciRegistry {
    <#
        .SYNOPSIS
        Starts a loopback OCI catalog and creates an isolated discovery fixture.

        .DESCRIPTION
        Starts a loopback-only OCI Distribution API server on an ephemeral port
        that serves an empty repository catalog. Copies the DSC executable
        into a fixture directory so DSC's executable-home discovery does not
        load the installed OCI extension. A test network discovery extension
        queries the loopback catalog without reading any registry settings.

        Always call `Stop-DscTestOciRegistry` with the returned object to stop
        the server.

        .PARAMETER Path
        The folder for the discovery fixture, such as `$TestDrive`.

        .OUTPUTS
        The fixture's DSC executable and received request targets, along with
        the state needed to stop the registry.
    #>
    [CmdletBinding()]
    [OutputType([pscustomobject])]
    param(
        [Parameter(Mandatory)]
        [ValidateNotNullOrEmpty()]
        [string]$Path
    )

    $dsc = Get-Command dsc -CommandType Application -ErrorAction Stop | Select-Object -First 1
    $source = Get-Item -LiteralPath $dsc.Source -ErrorAction Stop
    $source = $source.ResolveLinkTarget($true) ?? $source
    $fixture = (New-Item -ItemType Directory -Path (Join-Path $Path ([guid]::NewGuid().ToString())) -ErrorAction Stop).FullName
    $executable = Join-Path $fixture $dsc.Name
    Copy-Item -LiteralPath $source.FullName -Destination $executable -ErrorAction Stop
    Copy-Item -LiteralPath (Join-Path $source.DirectoryName 'echo.dsc.resource.json') -Destination $fixture -ErrorAction Stop
    # Prefer the system launcher to keep the manifest search path small.
    $curlPath = if ($IsWindows) { Join-Path ([Environment]::SystemDirectory) 'curl.exe' } else { '/usr/bin/curl' }
    if (-not (Test-Path -LiteralPath $curlPath -PathType Leaf)) {
        $curlPath = (Get-Command curl -CommandType Application -ErrorAction Stop | Select-Object -First 1).Source
    }
    $curl = Get-Item -LiteralPath $curlPath -ErrorAction Stop
    $manifestPath = Join-Path $fixture 'local-oci.dsc.extension.json'
    $catalogPath = Join-Path $fixture 'catalog.json'
    $listener = [System.Net.Sockets.TcpListener]::new([System.Net.IPAddress]::Loopback, 0)
    $request = [System.Collections.Concurrent.ConcurrentQueue[string]]::new()
    $cancellation = [System.Threading.CancellationTokenSource]::new()
    $server = [powershell]::Create()
    try {
        $listener.Start()
        $location = 'http://127.0.0.1:{0}' -f $listener.LocalEndpoint.Port
        @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/extension/manifest.json'
            type = 'Test/LocalOciDiscovery'
            version = '0.1.0'
            discover = @{
                network = $true
                executable = $curl.Name
                args = @('-q', '--silent', '--show-error', '--fail', '--noproxy', '*', '--max-time', '5',
                    '--output', $catalogPath, "$location/v2/_catalog?n=100")
            }
        } | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath $manifestPath -ErrorAction Stop

        $null = $server.AddScript($script:ServerScript).
            AddArgument($listener).
            AddArgument($request).
            AddArgument($cancellation.Token)
        $handle = $server.BeginInvoke()
    } catch {
        $server.Dispose()
        $listener.Stop()
        $cancellation.Dispose()
        throw
    }
    [pscustomobject]@{
        Executable     = $executable
        RestrictedPath = @($fixture, $curl.DirectoryName) -join [IO.Path]::PathSeparator
        ManifestPath   = $manifestPath
        Request        = $request
        Listener       = $listener
        Server         = $server
        Handle         = $handle
        Cancellation   = $cancellation
    }
}

function Stop-DscTestOciRegistry {
    <#
        .SYNOPSIS
        Stops a local OCI registry.

        .PARAMETER Registry
        The object returned by `Start-DscTestOciRegistry`.
    #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)]
        [pscustomobject]$Registry
    )

    $Registry.Cancellation.Cancel()
    try {
        $null = $Registry.Server.EndInvoke($Registry.Handle)
    } finally {
        $Registry.Server.Dispose()
        $Registry.Listener.Stop()
        $Registry.Cancellation.Dispose()
    }
}

function Invoke-DscWithTestOciRegistry {
    <#
        .SYNOPSIS
        Runs DSC with only the test discovery extension available.

        .DESCRIPTION
        Checks extension manifests without invoking discovery, then runs DSC
        with a temporary restricted path. Passes through DSC output and exit
        status, and restores the previous path even if the invocation fails.

        .PARAMETER Registry
        The object returned by Start-DscTestOciRegistry.

        .PARAMETER ArgumentList
        The arguments to pass to DSC.
    #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)]
        [pscustomobject]$Registry,

        [Parameter(Mandatory)]
        [string[]]$ArgumentList
    )

    $previousRestrictedPath = $env:DSC_RESTRICTED_PATH
    try {
        $env:DSC_RESTRICTED_PATH = $Registry.RestrictedPath
        $extensions = & $Registry.Executable -p none extension list --output-format json
        if ($LASTEXITCODE -ne 0) {
            throw "Could not list fixture extension manifests (exit code $LASTEXITCODE)."
        }
        $manifests = @($extensions | ConvertFrom-Json -ErrorAction Stop)
        if ($manifests.Count -ne 1 -or $manifests[0].path -ne $Registry.ManifestPath) {
            $policyPath = if ($IsWindows) {
                Join-Path $env:ProgramData 'dsc/dsc.policy.json'
            } elseif ($IsMacOS) {
                '/Library/Application Support/dsc/dsc.policy.json'
            } else {
                '/etc/dsc/dsc.policy.json'
            }
            if ((Test-Path -LiteralPath $policyPath -PathType Leaf) -and
                ($null -ne (Get-Content -LiteralPath $policyPath -Raw -ErrorAction Stop | ConvertFrom-Json -ErrorAction Stop).resourcePath)) {
                Set-ItResult -Skipped -Because 'DSC resourcePath policy does not permit isolated fixture discovery'
                return
            }
            throw 'DSC discovery did not find exactly the test extension.'
        }
        & $Registry.Executable @ArgumentList
    } finally {
        $env:DSC_RESTRICTED_PATH = $previousRestrictedPath
    }
}

Export-ModuleMember -Function Start-DscTestOciRegistry, Stop-DscTestOciRegistry, Invoke-DscWithTestOciRegistry

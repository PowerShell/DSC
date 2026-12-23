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
        Starts a local OCI registry and configures DSC's OCI discovery to use it.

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
    $fixture = (New-Item -ItemType Directory -Path (Join-Path $Path ([guid]::NewGuid().ToString())) -ErrorAction Stop).FullName
    $executable = Join-Path $fixture $dsc.Name
    Copy-Item -LiteralPath $dsc.Source -Destination $executable -ErrorAction Stop
    Copy-Item -LiteralPath (Join-Path (Split-Path $dsc.Source) 'echo.dsc.resource.json') -Destination $fixture -ErrorAction Stop
    $listener = [System.Net.Sockets.TcpListener]::new([System.Net.IPAddress]::Loopback, 0)
    $request = [System.Collections.Concurrent.ConcurrentQueue[string]]::new()
    $cancellation = [System.Threading.CancellationTokenSource]::new()
    $server = [powershell]::Create()
    try {
        $listener.Start()
        $location = 'http://127.0.0.1:{0}' -f $listener.LocalEndpoint.Port
        $command = "`$ErrorActionPreference = 'Stop'; " +
            "`$catalog = Invoke-RestMethod -Uri '$location/v2/_catalog?n=100' -NoProxy -TimeoutSec 5; " +
            "if (`$null -eq `$catalog.repositories -or `$catalog.repositories.Count -ne 0) { throw 'Expected an empty OCI catalog' }"
        @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/extension/manifest.json'
            type = 'Test/LocalOciDiscovery'
            version = '0.1.0'
            discover = @{
                network = $true
                executable = 'pwsh'
                args = @('-NoProfile', '-NonInteractive', '-Command', $command)
            }
        } | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath (Join-Path $fixture 'local-oci.dsc.extension.json') -ErrorAction Stop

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
        RestrictedPath = @($fixture, $PSHOME) -join [IO.Path]::PathSeparator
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
        & $Registry.Executable @ArgumentList
    } finally {
        $env:DSC_RESTRICTED_PATH = $previousRestrictedPath
    }
}

Export-ModuleMember -Function Start-DscTestOciRegistry, Stop-DscTestOciRegistry, Invoke-DscWithTestOciRegistry

# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

<#
    .SYNOPSIS
    Local OCI registry for Pester tests.

    .DESCRIPTION
    Resource discovery queries the OCI registries configured for the
    `Microsoft.Registry.OpenContainerInitiative/Discover` extension. Without a
    user settings file, that is the public default registry, so test results
    can depend on network availability and rate limiting (for example, HTTP
    429). This module serves a minimal OCI Distribution API on loopback and
    points the extension's user settings at it for the duration of a test.
#>

$script:SettingsFileName = 'Microsoft.Registry.OpenContainerInitaitive.settings.json'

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
        that serves an empty repository catalog. Then writes the OCI registry
        extension's user settings under the specified folder so the server is
        the only registry, and redirects the extension's settings location
        (`LOCALAPPDATA` on Windows, `HOME` elsewhere) to that folder. On
        non-Windows platforms, `XDG_CONFIG_HOME` is set to DSC's current user
        settings parent folder so DSC's own user settings are unaffected.

        Always call `Stop-DscTestOciRegistry` with the returned object to stop
        the server and restore the environment.

        .PARAMETER Path
        The folder for the redirected settings location, such as `$TestDrive`.

        .OUTPUTS
        An object with the registry `Location` and the received `Request`
        targets, along with the state needed to stop the registry.
    #>
    [CmdletBinding()]
    [OutputType([pscustomobject])]
    param(
        [Parameter(Mandatory)]
        [ValidateNotNullOrEmpty()]
        [string]$Path
    )

    $listener = [System.Net.Sockets.TcpListener]::new([System.Net.IPAddress]::Loopback, 0)
    $listener.Start()
    $location = 'http://127.0.0.1:{0}' -f $listener.LocalEndpoint.Port
    $request = [System.Collections.Concurrent.ConcurrentQueue[string]]::new()
    $cancellation = [System.Threading.CancellationTokenSource]::new()
    $server = [powershell]::Create()
    $null = $server.AddScript($script:ServerScript).
        AddArgument($listener).
        AddArgument($request).
        AddArgument($cancellation.Token)
    $handle = $server.BeginInvoke()

    $environment = @{}
    foreach ($name in 'HOME', 'LOCALAPPDATA', 'XDG_CONFIG_HOME') {
        $environment[$name] = [System.Environment]::GetEnvironmentVariable($name)
    }

    $root = Join-Path -Path $Path -ChildPath 'oci-registry-home'
    $settingsFolder = Join-Path -Path $root -ChildPath ($IsWindows ? 'dsc' : '.dsc')
    $null = New-Item -ItemType Directory -Path $settingsFolder -Force
    $settings = @{ registries = @{ Test = @{ location = $location } } } | ConvertTo-Json -Depth 3
    Set-Content -LiteralPath (Join-Path -Path $settingsFolder -ChildPath $script:SettingsFileName) -Value $settings

    if ($IsWindows) {
        $env:LOCALAPPDATA = $root
    } else {
        if ([string]::IsNullOrEmpty($env:XDG_CONFIG_HOME)) {
            $env:XDG_CONFIG_HOME = if ($IsMacOS) {
                Join-Path -Path $env:HOME -ChildPath 'Library/Application Support'
            } else {
                Join-Path -Path $env:HOME -ChildPath '.config'
            }
        }
        $env:HOME = $root
    }

    [pscustomobject]@{
        Location    = $location
        Request     = $request
        Listener     = $listener
        Server       = $server
        Handle       = $handle
        Cancellation = $cancellation
        Environment  = $environment
    }
}

function Stop-DscTestOciRegistry {
    <#
        .SYNOPSIS
        Stops a local OCI registry and restores the environment.

        .PARAMETER Registry
        The object returned by `Start-DscTestOciRegistry`.
    #>
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)]
        [pscustomobject]$Registry
    )

    foreach ($name in $Registry.Environment.Keys) {
        $value = $Registry.Environment[$name]
        if ($null -eq $value) {
            Remove-Item -Path "Env:$name" -ErrorAction Ignore
        } else {
            Set-Item -Path "Env:$name" -Value $value
        }
    }
    $Registry.Cancellation.Cancel()
    try {
        $null = $Registry.Server.EndInvoke($Registry.Handle)
    } finally {
        $Registry.Server.Dispose()
        $Registry.Listener.Stop()
        $Registry.Cancellation.Dispose()
    }
}

Export-ModuleMember -Function Start-DscTestOciRegistry, Stop-DscTestOciRegistry

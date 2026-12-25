# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.
[CmdletBinding()]
param(
    [Parameter(Mandatory, Position = 0)]
    [ValidateSet('Get', 'Set', 'Test', 'JsonRpc')]
    [string]$Operation,
    [Parameter(Position = 1, ValueFromPipeline)]
    [string]$JsonInput,
    [int]$WorkerParentId
)

$ErrorActionPreference = 'Stop'

function Write-DscTrace {
    param(
        [string]$Level,
        [AllowEmptyString()]
        [string]$Message
    )

    $host.UI.WriteErrorLine((@{ $Level = $Message } | ConvertTo-Json -Compress))
}

function ConvertTo-ResourceJson {
    param([object]$Value)

    $options = @{ InputObject = $Value; Compress = $true; Depth = 10; ErrorAction = 'Stop' }
    if ($PSVersionTable.PSVersion.Major -ge 6) {
        $options.EnumsAsStrings = $true
    }
    ConvertTo-Json @options -WarningAction SilentlyContinue -WarningVariable serializationWarning
    foreach ($warning in $serializationWarning) {
        Write-DscTrace -Level warn -Message $warning.Message
    }
}

function Write-TraceQueue {
    param($Queue)

    $trace = $null
    while ($Queue.TryDequeue([ref]$trace)) {
        $host.UI.WriteErrorLine($trace)
    }
}

function Invoke-ResourceScript {
    param(
        [string]$Operation,
        [pscustomobject]$Properties,
        [System.Diagnostics.Process]$WorkerParent
    )

    $scriptProperty = $Properties.PSObject.Properties["${Operation}Script"]
    if ($null -eq $scriptProperty) {
        Write-DscTrace -Level info -Message "No script found for operation '$Operation'."
        if ($Operation -eq 'Test') {
            return @{ _inDesiredState = $true }
        }
        return @{}
    }

    $scriptText = $scriptProperty.Value
    if ($scriptText -isnot [string] -or $scriptText.Length -eq 0) {
        throw [ArgumentException]::new("The ${Operation}Script property must be a nonempty string.")
    }
    $tokens = $null
    $parseErrors = $null
    $ast = [System.Management.Automation.Language.Parser]::ParseInput($scriptText, [ref]$tokens, [ref]$parseErrors)
    if ($parseErrors.Count -gt 0) {
        throw [ArgumentException]::new("Script has syntax errors: $parseErrors")
    }
    $paramName = if ($null -ne $ast.ParamBlock) {
        if ($ast.ParamBlock.Parameters.Count -ne 1) {
            throw [ArgumentException]::new('Script must have exactly one parameter.')
        }
        $ast.ParamBlock.Parameters[0].Name.VariablePath.UserPath
    }
    if ($null -ne $Properties.input -and $null -eq $paramName) {
        throw [ArgumentException]::new('Input was provided but script does not have a parameter to accept input.')
    }
    if ($null -eq $Properties.input -and $null -ne $paramName) {
        throw [ArgumentException]::new("Script has a parameter '$paramName' but no input was provided.")
    }

    # A new PowerShell instance owns a new runspace; never bind it to the server's runspace.
    $ps = [PowerShell]::Create()
    $traceQueue = [System.Collections.Concurrent.ConcurrentQueue[object]]::new()
    $subscriptions = [System.Collections.Generic.List[object]]::new()
    try {
        $null = $ps.AddScript({
            $DebugPreference = 'Continue'
            $VerbosePreference = 'Continue'
            $ErrorActionPreference = 'Stop'
        }).AddStatement().AddScript($scriptText)
        if ($null -ne $paramName) {
            $null = $ps.AddParameter($paramName, $Properties.input)
        }

        $levels = @{ Error = 'error'; Warning = 'warn'; Verbose = 'info'; Debug = 'debug'; Information = 'trace' }
        foreach ($stream in $levels.Keys) {
            $traceData = @{ Queue = $traceQueue; Level = $levels[$stream] }
            $subscription = Register-ObjectEvent -InputObject $ps.Streams.$stream -EventName DataAdding -MessageData $traceData -ErrorAction Stop -Action {
                $item = $EventArgs.ItemAdded
                $level = $Event.MessageData.Level
                if ($item -is [System.Management.Automation.InformationRecord]) {
                    if ($null -eq $item.MessageData) {
                        return
                    }
                    if ($item.Tags -contains 'PSHOST') {
                        $level = 'info'
                    }
                    $message = $item.MessageData.ToString()
                } else {
                    $message = [string]$item
                }
                $Event.MessageData.Queue.Enqueue((@{ $level = $message } | ConvertTo-Json -Compress))
            }
            $subscriptions.Add($subscription)
        }

        $asyncResult = $ps.BeginInvoke()
        while (-not $asyncResult.IsCompleted) {
            if ($null -ne $WorkerParent -and $WorkerParent.HasExited) {
                [Environment]::Exit(1)
            }
            Write-TraceQueue -Queue $traceQueue
            Start-Sleep -Milliseconds 100
        }
        if ($ps.InvocationStateInfo.State -eq 'Failed') {
            $reason = $ps.InvocationStateInfo.Reason
            $record = $reason.ErrorRecord
            if ($null -ne $record) {
                throw "Script failed with terminating error at line $($record.InvocationInfo.ScriptLineNumber) for statement ``$($record.InvocationInfo.Line)`` - $($record.Exception)"
            }
            throw "Script failed with terminating error: $reason"
        }
        $outputObjects = $ps.EndInvoke($asyncResult)
        if ($ps.HadErrors) {
            Write-DscTrace -Level debug -Message 'Non-terminating errors occurred during script execution.'
        }

        if ($Operation -eq 'Test') {
            if ($outputObjects.Count -ne 1 -or $outputObjects[0] -isnot [bool]) {
                throw 'Test operation did not return a single boolean value.'
            }
            return @{ _inDesiredState = [bool]$outputObjects[0] }
        }
        if ($outputObjects.Count -eq 1) {
            return @{ output = $outputObjects[0] }
        }
        if ($outputObjects.Count -gt 1) {
            return @{ output = $outputObjects }
        }
        return @{}
    } finally {
        $ps.Dispose()
        Write-TraceQueue -Queue $traceQueue
        foreach ($subscription in $subscriptions) {
            Unregister-Event -SourceIdentifier $subscription.Name
            Remove-Job -Job $subscription -Force
        }
    }
}

function Invoke-IsolatedResourceScript {
    param(
        [string]$Operation,
        [string]$RequestJson
    )

    $startInfo = [System.Diagnostics.ProcessStartInfo]::new()
    $startInfo.FileName = (Get-Process -Id $PID -ErrorAction Stop).Path
    $startInfo.UseShellExecute = $false
    $startInfo.RedirectStandardInput = $true
    $startInfo.RedirectStandardOutput = $true
    $startInfo.StandardOutputEncoding = [Text.UTF8Encoding]::new($false)
    $arguments = '-NoLogo', '-NonInteractive', '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File'
    if ($PSVersionTable.PSVersion.Major -ge 6) {
        foreach ($argument in ($arguments + @($PSCommandPath, $Operation, '-WorkerParentId', "$PID"))) {
            $startInfo.ArgumentList.Add($argument)
        }
    } else {
        $startInfo.Arguments = "$($arguments -join ' ') `"$PSCommandPath`" $Operation -WorkerParentId $PID"
    }

    $process = [System.Diagnostics.Process]::Start($startInfo)
    try {
        $outputTask = $process.StandardOutput.ReadToEndAsync()
        # Forward the original request to avoid changing values or imposing a serialization depth limit.
        $inputStream = $process.StandardInput
        try {
            $bytes = [Text.Encoding]::UTF8.GetBytes($RequestJson)
            $inputStream.BaseStream.Write($bytes, 0, $bytes.Length)
        } finally {
            $inputStream.Close()
        }
        $process.WaitForExit()
        $output = $outputTask.GetAwaiter().GetResult()
        if ($process.ExitCode -eq 3) {
            throw [ArgumentException]::new('Invalid isolated PowerShell script parameters. See the worker error trace for details.')
        }
        if ($process.ExitCode -ne 0) {
            throw "Isolated PowerShell script failed with exit code $($process.ExitCode)."
        }
        $resultJson = $output.Trim()
        if (-not $resultJson.StartsWith('{') -or $resultJson.Contains("`n")) {
            throw 'Isolated PowerShell script did not return a single JSON object.'
        }
        # Validate without projecting JSON keys onto PowerShell object property names.
        if ($PSVersionTable.PSEdition -eq 'Desktop') {
            Add-Type -AssemblyName System.Web.Extensions
            $serializer = [System.Web.Script.Serialization.JavaScriptSerializer]::new()
            $serializer.MaxJsonLength = [int]::MaxValue
            $null = $serializer.DeserializeObject($resultJson)
        } else {
            $null = ConvertFrom-Json -InputObject $resultJson -AsHashtable -ErrorAction Stop
        }
        return $resultJson
    } finally {
        if (-not $process.HasExited) {
            $process.Kill()
            $process.WaitForExit()
        }
        $process.Dispose()
    }
}

function Start-ResourceJsonRpc {
    $encoding = [Text.UTF8Encoding]::new($false, $true)
    $reader = [IO.StreamReader]::new([Console]::OpenStandardInput(), $encoding)
    $writer = [IO.StreamWriter]::new([Console]::OpenStandardOutput(), [Text.UTF8Encoding]::new($false))
    $writer.NewLine = "`n"
    $writer.AutoFlush = $true
    [Console]::SetIn([IO.TextReader]::Null)
    [Console]::SetOut([IO.TextWriter]::Null)
    $resourceType = if ($PSVersionTable.PSEdition -eq 'Desktop') {
        'Microsoft.DSC.Transitional/WindowsPowerShellScript'
    } else {
        'Microsoft.DSC.Transitional/PowerShellScript'
    }
    $state = 'Uninitialized'
    try {
        :requestLoop while ($null -ne ($line = $reader.ReadLine())) {
            if ($encoding.GetByteCount($line) -gt 16MB) {
                throw 'JSON-RPC request exceeds 16 MiB.'
            }
            $response = @{ jsonrpc = '2.0'; id = $null }
            try {
                $request = ConvertFrom-Json -InputObject $line -ErrorAction Stop
            } catch {
                $response.error = @{ code = -32700; message = $_.Exception.Message }
                $writer.WriteLine((ConvertTo-ResourceJson -Value $response))
                continue
            }

            $hasId = $request -is [pscustomobject] -and $null -ne $request.PSObject.Properties['id']
            if ($request -isnot [pscustomobject] -or -not $line.TrimStart().StartsWith('{') -or
                $request.jsonrpc -isnot [string] -or $request.jsonrpc -cne '2.0' -or
                $request.method -isnot [string] -or ($hasId -and $request.id -isnot [long] -and $request.id -isnot [int] -and
                    ($request.id -isnot [bigint] -or $request.id -lt 0 -or $request.id -gt [ulong]::MaxValue)) -or
                $request.PSObject.Properties['result'] -or $request.PSObject.Properties['error']) {
                $response.error = @{ code = -32600; message = 'Invalid JSON-RPC request.' }
            } elseif (-not $hasId) {
                if ($request.method -ceq 'exit') {
                    if ($state -ne 'Shutdown') {
                        throw 'JSON-RPC exit received before shutdown.'
                    }
                    return
                }
                continue
            } else {
                $response.id = $request.id
                $parameters = $request.params
                switch -CaseSensitive ($request.method) {
                    'initialize' {
                        if ($state -ne 'Uninitialized') {
                            $response.error = @{ code = -32600; message = 'JSON-RPC server is already initialized.' }
                        } elseif ($parameters.protocolVersions -isnot [array] -or
                            $parameters.protocolVersions -notcontains 1 -or
                            @($parameters.protocolVersions | Where-Object { ($_ -isnot [long] -and $_ -isnot [int]) -or $_ -lt 0 }).Count) {
                            $response.error = @{ code = -32602; message = 'Expected protocolVersions to contain protocol version 1.' }
                        } else {
                            $state = 'Running'
                            $response.result = @{ protocolVersion = 1 }
                        }
                    }
                    'dsc_invoke' {
                        if ($state -ne 'Running') {
                            $response.error = @{ code = -32600; message = 'JSON-RPC server is not running.' }
                        } else {
                            try {
                                if ($parameters -isnot [pscustomobject] -or
                                    $parameters.resourceType -isnot [string] -or $parameters.resourceType -ine $resourceType -or
                                    $parameters.operation -isnot [string] -or $parameters.operation -cnotin ('get', 'set', 'test') -or
                                    $parameters.executionType -isnot [string] -or $parameters.executionType -cne 'actual' -or
                                    ($parameters.PSObject.Properties['properties'] -and $parameters.properties -isnot [pscustomobject])) {
                                    throw [ArgumentException]::new("Expected an actual get, set, or test for '$resourceType' with optional object properties.")
                                }
                                $properties = if ($null -ne $parameters.properties) { $parameters.properties } else { [pscustomobject]@{} }
                                if ($properties.PSObject.Properties['requireProcessIsolation'] -and $properties.requireProcessIsolation -isnot [bool]) {
                                    throw [ArgumentException]::new('The requireProcessIsolation property must be a boolean.')
                                }
                                $resultJson = if ($properties.requireProcessIsolation) {
                                    Invoke-IsolatedResourceScript -Operation $parameters.operation -RequestJson $line
                                } else {
                                    $result = Invoke-ResourceScript -Operation $parameters.operation -Properties $properties
                                    ConvertTo-ResourceJson -Value $result
                                }
                                # The worker already serialized its result; don't coerce JSON values by deserializing it.
                                $idJson = ConvertTo-ResourceJson -Value $request.id
                            } catch {
                                $message = $_.Exception.Message
                                Write-DscTrace -Level error -Message $message
                                $code = if ($_.Exception -is [ArgumentException]) { -32602 } else { -32000 }
                                $response.error = @{ code = $code; message = $message }
                            }
                            if (-not $response.ContainsKey('error')) {
                                $writer.WriteLine(('{{"jsonrpc":"2.0","id":{0},"result":{1}}}' -f $idJson, $resultJson))
                                continue requestLoop
                            }
                        }
                    }
                    'shutdown' {
                        if ($state -ne 'Running') {
                            $response.error = @{ code = -32600; message = 'JSON-RPC server is not running.' }
                        } else {
                            $state = 'Shutdown'
                            $response.result = $null
                        }
                    }
                    default {
                        $response.error = @{ code = -32601; message = "Unknown JSON-RPC method '$($request.method)'." }
                    }
                }
            }
            $writer.WriteLine((ConvertTo-ResourceJson -Value $response))
        }
        throw 'JSON-RPC input closed before exit.'
    } finally {
        $reader.Dispose()
        $writer.Dispose()
    }
}

if ($Operation -eq 'JsonRpc') {
    Start-ResourceJsonRpc
    exit 0
}

if ($WorkerParentId) {
    # DSC can terminate the server on timeout. The worker monitors it while running the script.
    $workerParent = [System.Diagnostics.Process]::GetProcessById($WorkerParentId)
    $encoding = [Text.UTF8Encoding]::new($false, $true)
    $reader = [IO.StreamReader]::new([Console]::OpenStandardInput(), $encoding)
    $writer = [IO.StreamWriter]::new([Console]::OpenStandardOutput(), [Text.UTF8Encoding]::new($false))
    try {
        $JsonInput = $reader.ReadToEnd()
    } finally {
        $reader.Dispose()
    }
    [Console]::SetIn([IO.TextReader]::Null)
    [Console]::SetOut([IO.TextWriter]::Null)
}
try {
    $properties = if (-not $WorkerParentId -and [string]::IsNullOrEmpty($JsonInput)) {
        [pscustomobject]@{}
    } else {
        ConvertFrom-Json -InputObject $JsonInput -ErrorAction Stop
    }
    if ($WorkerParentId) {
        $properties = $properties.params.properties
    }
    if ($properties -isnot [pscustomobject]) {
        throw [ArgumentException]::new('Script input must be a JSON object.')
    }
    $result = Invoke-ResourceScript -Operation $Operation -Properties $properties -WorkerParent $workerParent
    $json = ConvertTo-ResourceJson -Value $result
    if ($WorkerParentId) {
        $writer.WriteLine($json)
    } else {
        $json
    }
} catch {
    Write-DscTrace -Level error -Message $_.Exception.Message
    if ($_.Exception -is [ArgumentException]) {
        exit 3
    }
    exit 1
} finally {
    if ($WorkerParentId) {
        $writer.Dispose()
        $workerParent.Dispose()
    }
}

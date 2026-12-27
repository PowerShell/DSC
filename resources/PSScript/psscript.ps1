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

function Initialize-ProtocolIo {
    Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using Microsoft.Win32.SafeHandles;

public sealed class DscPSScriptProtocol
{
    private readonly Stream input;
    private readonly byte[] buffer = new byte[8192];
    private int offset;
    private int count;
    private static readonly Encoding Utf8 = new UTF8Encoding(false, true);
    private const int MaxFrameBytes = 16 * 1024 * 1024;

    public DscPSScriptProtocol(Stream input)
    {
        this.input = input;
    }

    public string ReadFrame()
    {
        using (var frame = new MemoryStream())
        {
            bool terminated = false;
            while (!terminated)
            {
                if (offset == count)
                {
                    count = input.Read(buffer, 0, buffer.Length);
                    offset = 0;
                    if (count == 0)
                        break;
                }
                int newline = Array.IndexOf(buffer, (byte)'\n', offset, count - offset);
                int end = newline < 0 ? count : newline;
                int length = end - offset;
                long total = frame.Length + length;
                // A trailing CR belongs to the line ending, not to the payload.
                if (total > MaxFrameBytes &&
                    (total != MaxFrameBytes + 1L || (length == 0
                        ? frame.GetBuffer()[MaxFrameBytes] : buffer[end - 1]) != '\r'))
                    throw new InvalidDataException("JSON-RPC request exceeds 16 MiB.");
                frame.Write(buffer, offset, length);
                offset = end;
                if (newline >= 0)
                {
                    offset++;
                    terminated = true;
                }
            }
            int size = (int)frame.Length;
            if (size == 0 && !terminated)
                return null;
            byte[] bytes = frame.GetBuffer();
            if (size > 0 && bytes[size - 1] == '\r')
                size--;
            return Utf8.GetString(bytes, 0, size);
        }
    }

    public static void WatchParent(Process parent)
    {
        parent.Exited += delegate { Environment.Exit(1); };
        parent.EnableRaisingEvents = true;
    }

    public static Stream DetachStandardStream(int descriptor)
    {
        bool reading = descriptor == 0;
        FileAccess access = reading ? FileAccess.Read : FileAccess.Write;
        SafeFileHandle channel;
        if (Environment.OSVersion.Platform == PlatformID.Win32NT)
        {
            int standardHandle = reading ? -10 : -11;
            IntPtr original = GetStdHandle(standardHandle);
            IntPtr self = GetCurrentProcess();
            if (!DuplicateHandle(self, original, self, out channel, 0, false, 2))
                throw new Win32Exception();
            try
            {
                PreventPipeHandleInheritance(self, original);
                using (SafeFileHandle replacement = CreateFileW("NUL", reading ? 0x80000000u : 0x40000000u,
                    3, IntPtr.Zero, 3, 0, IntPtr.Zero))
                {
                    if (replacement.IsInvalid ||
                        !SetHandleInformation(replacement.DangerousGetHandle(), 1, 1) ||
                        !SetStdHandle(standardHandle, replacement.DangerousGetHandle()))
                        throw new Win32Exception();
                    // Leave the replacement owned by the process, not this wrapper.
                    replacement.SetHandleAsInvalid();
                }
            }
            catch
            {
                channel.Dispose();
                throw;
            }
        }
        else
        {
            IntPtr duplicate = DuplicateCloseOnExec((IntPtr)descriptor);
            if (duplicate == new IntPtr(-1))
                throw new Win32Exception();
            channel = new SafeFileHandle(duplicate, true);
            try
            {
                using (var replacement = new FileStream("/dev/null", FileMode.Open, access))
                {
                    if (dup2(replacement.SafeFileHandle.DangerousGetHandle().ToInt32(), descriptor) < 0)
                        throw new Win32Exception();
                }
            }
            catch
            {
                channel.Dispose();
                throw;
            }
        }
        try
        {
            return new FileStream(channel, access);
        }
        catch
        {
            channel.Dispose();
            throw;
        }
    }

    private static void PreventPipeHandleInheritance(IntPtr process, IntPtr pipe)
    {
        // Windows PowerShell can retain aliases of a redirected handle from startup.
        // Keep those aliases valid for the host, but do not let children inherit them.
        const int CaptureHandles = 4;
        const int WalkHandles = 2;
        const int NoMoreItems = 259;
        IntPtr snapshot;
        int error = PssCaptureSnapshot(process, CaptureHandles, 0, out snapshot);
        if (error != 0)
            throw new Win32Exception(error);
        try
        {
            IntPtr marker;
            error = PssWalkMarkerCreate(IntPtr.Zero, out marker);
            if (error != 0)
                throw new Win32Exception(error);
            try
            {
                int entrySize = Marshal.SizeOf(typeof(PssHandleEntry));
                PssHandleEntry entry;
                while ((error = PssWalkSnapshot(snapshot, WalkHandles, marker, out entry, entrySize)) == 0)
                {
                    uint flags;
                    if (GetHandleInformation(entry.Handle, out flags) && (flags & 1) != 0 &&
                        CompareObjectHandles(entry.Handle, pipe) && !SetHandleInformation(entry.Handle, 1, 0))
                        throw new Win32Exception();
                }
                if (error != NoMoreItems)
                    throw new Win32Exception(error, "PssWalkSnapshot: " + new Win32Exception(error).Message);
            }
            finally { PssWalkMarkerFree(marker); }
        }
        finally { PssFreeSnapshot(process, snapshot); }
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct PssHandleEntry
    {
        public IntPtr Handle;
        public uint Flags, ObjectType;
        public System.Runtime.InteropServices.ComTypes.FILETIME CaptureTime;
        public uint Attributes, GrantedAccess, HandleCount, PointerCount, PagedPoolCharge, NonPagedPoolCharge;
        public System.Runtime.InteropServices.ComTypes.FILETIME CreationTime;
        public ushort TypeNameLength;
        public IntPtr TypeName;
        public ushort ObjectNameLength;
        public IntPtr ObjectName;
        public PssHandleTypeInformation TypeSpecificInformation;
    }

    [StructLayout(LayoutKind.Explicit)]
    private struct PssHandleTypeInformation
    {
        // Thread determines the size of the union; Section preserves LARGE_INTEGER alignment.
        [FieldOffset(0)] public PssThreadInformation Thread;
        [FieldOffset(0)] public PssSectionInformation Section;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct PssThreadInformation
    {
        public uint ExitStatus;
        public IntPtr TebBaseAddress;
        public uint ProcessId, ThreadId;
        public UIntPtr AffinityMask;
        public int Priority, BasePriority;
        public IntPtr Win32StartAddress;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct PssSectionInformation
    {
        public IntPtr BaseAddress;
        public uint AllocationAttributes;
        public long MaximumSize;
    }

    // The .NET PAL duplicates with close-on-exec using the platform's fcntl calling convention.
    [DllImport("System.Native", EntryPoint = "SystemNative_Dup", SetLastError = true)]
    private static extern IntPtr DuplicateCloseOnExec(IntPtr fd);
    [DllImport("libc", SetLastError = true)] private static extern int dup2(int source, int destination);
    [DllImport("kernel32.dll")] private static extern IntPtr GetCurrentProcess();
    [DllImport("kernel32.dll", SetLastError = true)] private static extern IntPtr GetStdHandle(int handle);
    [DllImport("kernel32.dll", SetLastError = true)] private static extern bool SetStdHandle(int handle, IntPtr value);
    [DllImport("kernel32.dll", SetLastError = true)] private static extern bool GetHandleInformation(IntPtr handle, out uint flags);
    [DllImport("kernel32.dll", SetLastError = true)] private static extern bool SetHandleInformation(IntPtr handle, uint mask, uint flags);
    [DllImport("kernelbase.dll")] private static extern bool CompareObjectHandles(IntPtr first, IntPtr second);
    [DllImport("kernel32.dll")] private static extern int PssCaptureSnapshot(IntPtr process, int flags, int contextFlags, out IntPtr snapshot);
    [DllImport("kernel32.dll")] private static extern int PssFreeSnapshot(IntPtr process, IntPtr snapshot);
    [DllImport("kernel32.dll")] private static extern int PssWalkMarkerCreate(IntPtr allocator, out IntPtr marker);
    [DllImport("kernel32.dll")] private static extern int PssWalkMarkerFree(IntPtr marker);
    [DllImport("kernel32.dll")] private static extern int PssWalkSnapshot(IntPtr snapshot, int informationClass,
        IntPtr marker, out PssHandleEntry entry, int bufferLength);
    [DllImport("kernel32.dll", SetLastError = true)] private static extern bool DuplicateHandle(
        IntPtr source, IntPtr handle, IntPtr target, out SafeFileHandle duplicate, uint access, bool inherit, uint options);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, ExactSpelling = true, SetLastError = true)]
    private static extern SafeFileHandle CreateFileW(string path, uint access, uint share, IntPtr security,
        uint mode, uint flags, IntPtr template);
}
'@
    [Console]::SetIn([IO.TextReader]::Null)
    [Console]::SetOut([IO.TextWriter]::Null)
}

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
        [pscustomobject]$Properties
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
    Initialize-ProtocolIo
    $inputStream = [DscPSScriptProtocol]::DetachStandardStream(0)
    $reader = [DscPSScriptProtocol]::new($inputStream)
    $writer = [IO.StreamWriter]::new([DscPSScriptProtocol]::DetachStandardStream(1), [Text.UTF8Encoding]::new($false))
    $writer.NewLine = "`n"
    $writer.AutoFlush = $true
    $resourceType = if ($PSVersionTable.PSEdition -eq 'Desktop') {
        'Microsoft.DSC.Transitional/WindowsPowerShellScript'
    } else {
        'Microsoft.DSC.Transitional/PowerShellScript'
    }
    $state = 'Uninitialized'
    try {
        :requestLoop while ($null -ne ($line = $reader.ReadFrame())) {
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
        $inputStream.Dispose()
        $writer.Dispose()
    }
}

if ($Operation -eq 'JsonRpc') {
    Start-ResourceJsonRpc
    exit 0
}

if ($WorkerParentId) {
    Initialize-ProtocolIo
    $workerParent = [System.Diagnostics.Process]::GetProcessById($WorkerParentId)
    [DscPSScriptProtocol]::WatchParent($workerParent)
    $encoding = [Text.UTF8Encoding]::new($false, $true)
    $reader = [IO.StreamReader]::new([DscPSScriptProtocol]::DetachStandardStream(0), $encoding)
    $writer = [IO.StreamWriter]::new([DscPSScriptProtocol]::DetachStandardStream(1), [Text.UTF8Encoding]::new($false))
    try {
        $JsonInput = $reader.ReadToEnd()
    } finally {
        $reader.Dispose()
    }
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
    $result = Invoke-ResourceScript -Operation $Operation -Properties $properties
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

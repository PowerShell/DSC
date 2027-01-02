---
description: >-
  How to write a DSC resource that runs its operations using a single process over JSON-RPC.
ms.date:     01/02/2027
ms.topic:    conceptual
title:       Authoring a JSON-RPC resource
---

# Authoring a JSON-RPC resource

Normally, DSC starts a resource executable for each operation. If your configuration has 10
resource instances, this could result in DSC starting 30 or more processes for those instances.
If your resource starts slowly, for example, a script that loads a runtime, then most of the time
is spent launching these processes.

With JSON-RPC, DSC launches the resource once, submits each operation as a request to the same
process, and then shuts down the process once all requests have completed.

This topic details how to represent a JSON-RPC resource in the resource manifest, the structure of
messages sent by DSC to the resource, and the resource’s response. For information on individual
operation types and the properties each takes and returns, see [DSC resource operations][01].

## Requirements

JSON-RPC resources are supported in DSC version 3.4.0 and later. Previous versions of DSC do not
support JSON-RPC and therefore will not find a resource manifest containing `jsonrpc`.

If you wish to make your resource compatible with DSC versions 3.2 and 3.3, also publish a version
of the resource without `jsonrpc` in the manifest.

## How DSC uses the process

1. When DSC needs to use a resource for an operation, it will launch the resource process.
1. First, DSC will send an `initialize` request. The resource responds with its supported protocol
   version.
1. After this, DSC sends a `dsc_invoke` request for each operation and waits for a response
   before it sends the next request.
1. When the configuration finishes, or fails, DSC sends a `shutdown` request and then an `exit`
   notification. The resource ends the process.

`dsc resource` commands use the same steps as above to execute a single operation.

DSC starts one process for each resource type and version. Within a configuration, ten instances
of the same resource will run within the same process. Resources declared within nested
configurations, will run in separate processes.

## Declare the resource in the manifest

Add the `jsonrpc` property to the manifest of the resource. This property describes how the
process is started.

```json
{
    "$schema": "https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json",
    "type": "Example/Note",
    "version": "0.1.0",
    "jsonrpc": {
        "executable": "pwsh",
        "args": ["-NoLogo", "-NoProfile", "-NonInteractive", "-File", "./note.resource.ps1"],
        "initializeTimeoutMS": 5000,
        "shutdownTimeoutMS": 5000
    },
    "get": {},
    "set": {
        "return": "state",
        "supportsWhatIf": true
    },
    "delete": {
        "supportsWhatIf": true
    }
}
```

The `jsonrpc` property has the following fields:

- `executable` (required): The command to start. This will be started from the directory that
  contains the manifest.
- `args`: The arguments for the command. Each argument is a fixed string. DSC will not pass the
  instance properties as an argument.
- `initializeTimeoutMS`, `requestTimeoutMS`, and `shutdownTimeoutMS` - The time DSC waits for a
  response. For more information, see [Timeouts](#timeouts).

### Declare the operations

Supported operations of the resource are defined in the resource manifest. These operations, as
with any other resource, describe the [capabilities][02] of the resource. JSON-RPC does not change
this.

An operation has one of two forms:

- **JSON-RPC only.** This operation does not specify `executable`. It also cannot specify `args`
  or `input`. An empty object is valid, like `"get": {}`.
- **JSON-RPC with a fallback.** This operation specifies `executable`, `args`, and `input` just
  like in a resource without JSON-RPC. DSC will use these when it cannot use the process. For more
  information see [When DSC uses the executable](#when-dsc-uses-the-executable).

The meanings of other fields in the operation do not change. For example, `set.return` defines
what the **Set** operation returns, and `set.handlesExist` still defines whether it handles the `_exist`
property.

To implement what-if mode over JSON-RPC, set `supportsWhatIf` to true on the **Set** or **Delete**
operation. The `whatIfArg` is specific to the executable, therefore if an operation with a
fallback sets `supportsWhatIf` then `whatIfArg` must also be defined in `args`.

The following limits apply:

- An adapter declaring `jsonrpc` must use `single` as its `inputKind`. DSC always uses the
  executable to list the adapted resources.
- [Action resources][03] can’t declare `jsonrpc`.

## Messages

DSC sends requests to the stdin of the process, and receives responses on stdout. Requests and
responses must follow these rules:

- Each message is represented by a single UTF-8 encoded JSON-RPC 2.0 object.
- The resource must flush the stdout stream after writing each message.
- The id of a request must be an integer, and the response must contain the same id.
- Responses can contain only `result` or `error`, not both.
- No other text should be sent to stdout. Diagnostics should be sent to stderr or a
  [notification](#notifications).

### The initialize request

The first request is always `initialize`:

```json
{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"dscVersion":"3.4.0","protocolVersions":[1],"traceLevel":"warn","traceFormat":"default","securityContext":"restricted","hostServices":["secret.get"]}}
```

The `params` object has the following fields:

- `dscVersion` - The version of DSC that launched the process.
- `protocolVersions` - Protocol versions supported by DSC. The only version is `1`.
- `traceLevel` and `traceFormat` - Trace settings set by the DSC command.
- `securityContext` - Specifies if DSC is running with `elevated` or `restricted` privileges.
- `hostServices` - Services the resource can request from DSC. See
  [Requesting a secret](#requesting-a-secret).
- `configRoot` - Directory path of the configuration document. This is sent only for configuration
  operation.

The resource answers with the protocol version it selected:

```json
{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}
```

If the resource returns any other value, DSC will stop the process and generate an error.

### The dsc_invoke request

DSC sends one `dsc_invoke` request for every operation:

```json
{"jsonrpc":"2.0","id":2,"method":"dsc_invoke","params":{"operation":"set","executionType":"actual","resourceType":"Example/Note","context":{"targetResource":null},"properties":{"path":"C:/temp/note.txt","content":"hello"}}}
```

The `params` object has the following fields:

- `operation` - Name of the operation to perform. Supported values are: `get`, `set`, `test`,
  `delete`, `export`, `schema`, `validate`, and `resolve`. DSC will send only operations defined
  in the manifest.
- `executionType` - Can be either `actual` or `whatIf`. DSC uses `whatIf` for `set` and `delete`
  operations. For a `whatIf` operation, the resource should not change any state on the system.
- `resourceType` - Type of the resource. Since a single process can serve multiple resources,
  check this value. Compare type names without regard to case.
- `properties` - Value of the properties for the instance, represented as an object. DSC leaves
  this field out if the operation has no input.
- `context` - Extra information that can be used by adapters and schema requests. For an adapted
  resource, `context.targetResource` describes the resource to invoke. For a `schema` request,
  `context.schemaKind` is `resource` or `exportInput`.

### The result

The JSON-RPC `result` will contain the output of the operation. This is similar to writing the
result to stdout for a non-JSON-RPC resource.

| Operation                     | Result                                                          |
|:------------------------------|:----------------------------------------------------------------|
| `get`                         | The actual state of the instance as an object.                  |
| `test` with `return: state`   | The actual state as an object.                                  |
| `set` with `return: state`    | The state after the change as an object.                        |
| `set` without `return`        | `null`                                                          |
| `test` or `set` with `return: stateAndDiff` | An object with `actualState` and `diff`.          |
| `delete`                      | `null`                                                          |
| `delete` in what-if mode      | An object. It can contain messages in `_metadata.whatIf`.       |
| `export`                      | An array with one object for each instance.                     |
| `schema`                      | The JSON Schema as an object.                                   |

In the case of a `get` operation on an instance that does not exist, the response is:

```json
{"jsonrpc":"2.0","id":2,"result":{"path":"C:/temp/note.txt","_exist":false}}
```

For `stateAndDiff`, return both values in one object:

```json
{"jsonrpc":"2.0","id":3,"result":{"actualState":{"path":"C:/temp/note.txt","content":"hello"},"diff":["content"]}}
```

### Errors

If an operation cannot be completed, return an `error` object with a `code` and a `message`. DSC
will display this message to the user and mark the operation as failed.

```json
{"jsonrpc":"2.0","id":2,"error":{"code":-32000,"message":"The 'path' property is required"}}
```

Use the following codes:

| Code     | Meaning                                                                    |
|:---------|:---------------------------------------------------------------------------|
| `-32000` | The operation failed.                                                      |
| `-32602` | The request isn't valid, like an unsupported resource type or operation.   |
| `-32603` | The resource failed internally, like an error while it wrote the result.   |
| `-32601` | The resource doesn't know the method.                                      |

An error does not mean you should exit the process. Keep the process running to accept further
requests.

### Notifications

The resource can send notifications to DSC while executing an operation.

Set `params.requestId` to the request ID of the corresponding request, if there is one. DSC will
not reply to these notifications.

- `dsc_trace` - Sends a trace message to DSC. Set `level` to `error`, `warn`, `info`, `debug`, or
  `trace`.
- `dsc_progress` - Sends a progress message to DSC. Can include optional properties `completed`
  and `total`.

```json
{"jsonrpc":"2.0","method":"dsc_trace","params":{"requestId":2,"level":"debug","message":"Reading C:/temp/note.txt"}}
```

A notification doesn't extend the time DSC waits for the response.

### The shutdown request and exit notification

When DSC is finished using the process, it will send a `shutdown` request. The resource must
respond to this request with `null` as the result:

```json
{"jsonrpc":"2.0","id":4,"method":"shutdown"}
{"jsonrpc":"2.0","id":4,"result":null}
```

DSC will send an `exit` notification. Upon receiving this notification, the resource should stop
the process.

```json
{"jsonrpc":"2.0","method":"exit"}
```

### Requesting a secret

While executing a `dsc_invoke` request, the resource can ask DSC for a secret. DSC will look for
and retrieve the secret using the available secret extensions. This service is represented as
`secret.get` in `hostServices` of the `initialize` request.

For the request and response format, see [Reverse secret requests][04].

## When DSC uses the executable

DSC prefers the JSON-RPC process. It only runs the executable of an operation in two cases:

- **Resource reuse is disabled.** A user or an administrator has configured resources to not be
  reused, for all resources, for one configuration document, or for one instance.
- **The size of the request is over 16 MiB.** This is the total size of the `dsc_invoke` message.
  DSC doesn't send a larger message to the process.

What happens next depends on the operation:

| Case                | Operation with a fallback       | JSON-RPC only operation                      |
|:--------------------|:--------------------------------|:---------------------------------------------|
| Reuse is disabled   | DSC runs the executable.        | DSC starts a new process for each operation. |
| Request over 16 MiB | DSC runs the executable.        | DSC raises an error.                         |

Keep the fallback logic for operations that have large inputs, like a resource that takes the
content of a file as a property. Each of these paths should return the same value.

Reuse is disabled in the following ways:

- `resourceReuse` is set to `false` in a DSC settings file or policy.
- The `DSC_RESOURCE_REUSE` environment variable is set to `false`.
- The configuration document has set the [reuseResources][05] directive to `false`.
- The instance has set the [reuseResource][06] directive to `false`.

These only turn reuse off. It cannot be turned on by any instance if reuse is turned off in the
document or the settings file.

## Timeouts

The `jsonrpc` property defines how long DSC waits for a response:

| Field                 | Applies to                  | Default                |
|:----------------------|:----------------------------|:-----------------------|
| `initializeTimeoutMS` | The `initialize` request    | 1000 milliseconds      |
| `requestTimeoutMS`    | Each `dsc_invoke` request   | `0`, which is no limit |
| `shutdownTimeoutMS`   | The `shutdown` request      | 1000 milliseconds      |

If a response is not received within the timeout period, DSC will abort the process and fail the
operation. It will not retry.

One second is often too short for a resource to start its runtime. If your resource is a script,
increase `initializeTimeoutMS`. In this article, it is set to five seconds.

Users can change these defaults using the `resourceTimeouts` setting. This value will take
preference over what’s in the manifest, even if it is lower.

## Example resource

This resource modifies the content of a text file. `path` specifies the file location and
`content` specifies the new file contents. Though written in PowerShell, the structure can be
modified for use with other languages.

Save the manifest as `note.dsc.resource.json`:

```json
{
    "$schema": "https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json",
    "type": "Example/Note",
    "version": "0.1.0",
    "description": "Manages the content of a text file.",
    "jsonrpc": {
        "executable": "pwsh",
        "args": ["-NoLogo", "-NoProfile", "-NonInteractive", "-File", "./note.resource.ps1"],
        "initializeTimeoutMS": 5000,
        "shutdownTimeoutMS": 5000
    },
    "get": {},
    "set": {
        "return": "state",
        "supportsWhatIf": true
    },
    "delete": {
        "supportsWhatIf": true
    },
    "schema": {
        "embedded": {
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "title": "Note",
            "type": "object",
            "required": ["path"],
            "additionalProperties": false,
            "properties": {
                "path": { "type": "string", "minLength": 1 },
                "content": { "type": "string" },
                "_exist": { "type": "boolean", "default": true },
                "_metadata": { "type": "object", "readOnly": true }
            }
        }
    }
}
```

The what-if messages return value is defined by the `_metadata` property in the schema. DSC
verifies all results with the schema. DSC rejects the result of a what-if in case `_metadata` is not
included in the schema.

Save the script as `note.resource.ps1` in the same folder:

```powershell
# A minimal DSC resource that serves every operation over JSON-RPC.
# It manages a text file: `path` identifies the file and `content` is its text.

function Get-Note {
    param($Properties)

    if (Test-Path -LiteralPath $Properties.path -PathType Leaf) {
        $content = [System.IO.File]::ReadAllText($Properties.path)
        return [ordered]@{ path = $Properties.path; content = $content }
    }

    return [ordered]@{ path = $Properties.path; _exist = $false }
}

function Set-Note {
    param($Properties, [bool]$WhatIf)

    if (-not $WhatIf) {
        [System.IO.File]::WriteAllText($Properties.path, [string]$Properties.content)
        return Get-Note -Properties $Properties
    }

    # Project the state without changing the system.
    return [ordered]@{
        path      = $Properties.path
        content   = [string]$Properties.content
        _metadata = @{ whatIf = @("Would write '$($Properties.path)'") }
    }
}

function Remove-Note {
    param($Properties, [bool]$WhatIf)

    if ($WhatIf) {
        return @{ _metadata = @{ whatIf = @("Would delete '$($Properties.path)'") } }
    }

    Remove-Item -LiteralPath $Properties.path -ErrorAction Ignore
    return $null
}

function Invoke-Operation {
    param($Params)

    if ($Params.resourceType -ne 'Example/Note') {
        throw "Unsupported resource type '$($Params.resourceType)'"
    }
    if ([string]::IsNullOrEmpty($Params.properties.path)) {
        throw "The 'path' property is required"
    }

    $whatIf = $Params.executionType -eq 'whatIf'
    switch ($Params.operation) {
        'get'    { return Get-Note -Properties $Params.properties }
        'set'    { return Set-Note -Properties $Params.properties -WhatIf $whatIf }
        'delete' { return Remove-Note -Properties $Params.properties -WhatIf $whatIf }
        default  { throw "Unsupported operation '$($Params.operation)'" }
    }
}

function Write-Message {
    param([hashtable]$Message)

    # One complete JSON value per line, flushed after every write.
    [Console]::Out.WriteLine(($Message | ConvertTo-Json -Depth 20 -Compress))
    [Console]::Out.Flush()
}

while ($null -ne ($line = [Console]::In.ReadLine())) {
    $request = $line | ConvertFrom-Json
    $response = @{ jsonrpc = '2.0'; id = $request.id }

    switch ($request.method) {
        'initialize' { $response.result = @{ protocolVersion = 1 } }
        'shutdown'   { $response.result = $null }
        'exit'       { exit 0 }
        'dsc_invoke' {
            try {
                $response.result = Invoke-Operation -Params $request.params
            } catch {
                # Report the failure and keep serving later requests.
                $response.error = @{ code = -32000; message = "$_" }
            }
        }
        default {
            $response.error = @{ code = -32601; message = "Method not found: $($request.method)" }
        }
    }

    Write-Message -Message $response
}
```

The script has three parts:

- The `Get-Note`, `Set-Note`, and `Remove-Note` functions implement the operations. They know
  nothing about JSON-RPC.
- The `Invoke-Operation` function performs logic checks on requests and passes them along to the
  corresponding operation function.
- The final loop creates and outputs responses for each request in order.

### Try the resource

Add the folder containing the two files to the `DSC_RESOURCE_PATH` environment variable and invoke
‘Set’.

```powershell
dsc resource set --resource Example/Note --input '{"path":"C:/temp/note.txt","content":"hello"}'
```

```json
{"beforeState":{"path":"C:/temp/note.txt","_exist":false},"afterState":{"path":"C:/temp/note.txt","content":"hello"},"changedProperties":["content","_exist"]}
```

For this command, DSC sends the following requests to the script:

```json
{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"dscVersion":"3.4.0","protocolVersions":[1],"traceLevel":"warn","traceFormat":"default","securityContext":"restricted","hostServices":["secret.get"]}}
{"jsonrpc":"2.0","id":2,"method":"dsc_invoke","params":{"operation":"get","executionType":"actual","resourceType":"Example/Note","context":{"targetResource":null},"properties":{"path":"C:/temp/note.txt","content":"hello"}}}
{"jsonrpc":"2.0","id":3,"method":"dsc_invoke","params":{"operation":"set","executionType":"actual","resourceType":"Example/Note","context":{"targetResource":null},"properties":{"path":"C:/temp/note.txt","content":"hello"}}}
{"jsonrpc":"2.0","id":4,"method":"shutdown"}
{"jsonrpc":"2.0","method":"exit"}
```

DSC executes ‘Get’ first to log the current state, and both ‘Get’ and ‘Set’ are executed in the
same process.

The resource is also usable in a configuration document. The second instance in the following
document defines `_exist` as `false`. This instance is then deleted using the resource’s ‘Delete’
operation as the resource doesn’t define `set.handlesExist` to indicate that the ‘Set’
operation handles `_exist`.

```yaml
$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
resources:
  - name: Keep
    type: Example/Note
    properties:
      path: C:/temp/keep.txt
      content: hello
  - name: Remove
    type: Example/Note
    properties:
      path: C:/temp/remove.txt
      _exist: false
```

```powershell
dsc config set --file note.dsc.config.yaml --what-if
```

With the `--what-if` option, DSC sends `"executionType":"whatIf"` for the `set` and `delete`
requests. The script returns messages in `_metadata.whatIf` and does not change files.

## Implementation guidance

- **Keep stdout for the protocol.** Writing other text to stdout corrupts the message stream. DSC
  stops the process and fails the operation.
- **Empty stdin for child processes.** Child processes, if they inherit stdin, may read the next
  request before the resource does.
- **Don’t cache system state.** This process is run for the entire duration of the configuration.
  In between requests other configuration instances may have run and altered system state.
- **Return error for every failed request.** Catch every failure and return an `error` response.
- **Test fallback logic.** Run your tests once with `DSC_RESOURCE_REUSE` set to `true` and once
  with `false`.

### Rust resources

A resource written in Rust for the DSC repository doesn’t need to implement the protocol as other
languages would have to. `dsc-lib-jsonrpc` will handle some aspects of the JSON RPC communication
including initialization, termination and exit.

The resource will only provide a function to handle requests and return results.

## Related content

- [DSC resource operations][01]
- [Anatomy of a command-based DSC Resource][07]
- [Command-based DSC Resource manifest schema reference][08]

<!-- Link reference definitions -->
[01]: ./operations.md
[02]: ./capabilities.md
[03]: ./actions.md
[04]: ../../reference/schemas/extension/manifest/root.md#reverse-secret-requests
[05]: ../../reference/schemas/config/directives.md#reuseresources
[06]: ../../reference/schemas/config/resource.md#reuseresource
[07]: ./anatomy.md#json-rpc-resources
[08]: ../../reference/schemas/resource/manifest/root.md#jsonrpc

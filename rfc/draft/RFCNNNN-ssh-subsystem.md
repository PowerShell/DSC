---
RFC:          RFCNNNN # WG will set the number after submission
Author:       "@Gijsreyn"
Sponsor:      null    # <@GitHubUserName>
Status:       Draft   # <Draft | Experimental | Accepted | Final>
SupercededBy: null    # <Superceding RFC Number>
Version:      0.2     # <Major>.<Minor>
Area:         Remoting
CommentsDue:  2027-01-23
---

# DSC Remoting with an SSH Subsystem

Use `dsc` to remotely configure a system using a `dsc server` running on the system. The current MCP server will be used as the remote server, and current `dsc config` commands will get a new `--target` parameter. The method of communication between the two is provided via an extension. DSC provides an extension based on OpenSSH and a subsystem on the target. Any other transport can be added through a manifest.

## Motivation

> As an operator of a deployment pipeline
> I would like to send a configuration document from a runner to a system using a single `dsc` command
> in order to apply and verify changes without having to log in to the systems.

> As a manager of a managed system
> I would like to use SSH, which is already secured and audited for remoting DSC
> in order to avoid creating additional ports/certificates/access-lists.

> As an integrator with non-ssh accessible systems
> I would like to provide custom transports to `dsc`
> in order to support other channels such as WinRM, containers or proprietary channels.

Currently, there is no remote capability in DSC v3. `dsc` only works on the local machine, and for remote management, people have to manually transfer the document and execute `dsc` on the remote machine. While this approach does work, it forces everyone to deal with issues related to transferring files, quoting, secrets, parsing results, etc.

All the required components are present in DSC for a better experience:

- `dsc server` is a server mode that takes a configuration document and parameters as an inline string and produces the same type of result objects as the CLI.
- There is the ability to create a subsystem in `sshd_config` using `Microsoft.OpenSSH.SSHD/Subsystem` and restart the SSH service using `Microsoft.Windows.Action/RestartService`.
- DSC already has extensions which allow starting external programs for import/secrets/discovery purposes and even keeping the program alive for multiple requests.
- OpenSSH is supported on all platforms supported by DSC and provides authentication, authorization, encryption, host verification, jump hosts, and enterprise PKIs.

This RFC describes how these can be combined together. It focuses on pushing a document to a single target. The pull model and the push model, where push just instructs the target to pull, are beyond the scope of this RFC and are covered in [Alternate Proposals and Considerations](#alternate-proposals-and-considerations).

## Proposed experience

### Preparing a target

DSC provides a configuration file which will register the subsystem and restart the SSH service if
the registration was modified. To use it, just run it once on the target system with elevated privileges:

```powershell
dsc config set --file "$(Split-Path (Get-Command dsc).Source)/ssh_subsystem.dsc.yaml"
```

And you will have this single line in `sshd_config`, which will take effect for the next SSH connection:

```text
Subsystem dsc "/usr/bin/dsc" --trace-format json --trace-level trace server
```

### Pushing a configuration

To push a configuration, all the operator has to do is specify the `--target` option to the usual local command.
Configuration files and parameter files are read from the operator side. The only requirement on the target is the presence of `dsc`.

```powershell
dsc --target ssh://admin@web01:2222 config set --file web.dsc.yaml --parameters-file prod.yaml
```

```yaml
metadata:
  Microsoft.DSC:
    version: 3.5.0
    operation: set
    executionType: actual
    securityContext: elevated
    # ... same fields as a local run, reported by the target
results:
- name: Web tier marker
  type: Microsoft.Windows/Registry
  result:
    beforeState:
      keyPath: HKLM\Software\Contoso\Web
      _exist: false
    afterState:
      keyPath: HKLM\Software\Contoso\Web
    changedProperties:
    - _exist
messages: []
hadErrors: false
```

This is the output from the target formatted using local `--output-format`. All other configuration commands can be used similarly:

```powershell
dsc --target ssh://admin@web01 config test --file web.dsc.yaml --output-format json
dsc --target ssh://admin@web01 config set --file web.dsc.yaml --what-if
dsc --target ssh://admin@web01 config export --file inventory.dsc.yaml
Get-Content web.dsc.yaml | dsc --target ssh://web01 config get --file -
```

### Authentication

Remote commands are always authenticated non-interactively. They authenticate as the user currently logged in as the operator using the same method as `ssh admin@web01` would without any interaction (using a key from the agent or a key file, using an SSH certificate or using Kerberos if enabled in the SSH configuration). All aliases and jump hosts, etc., from `~/.ssh/config` are also respected.

If there is a need for a password, key passphrase, or host key acceptance on the target, the command will fail immediately with an error like:

```text
2026-11-12T10:15:00.431Z ERROR Could not connect to 'ssh://admin@web01:2222': admin@web01: Permission denied (publickey,password,keyboard-interactive).
```

### Traces

Local `--trace-level` and `--trace-format` options are supported for the entire operation. Traces from the target are shown on local stderr marked as coming from the target:

```powershell
dsc --trace-level debug --target ssh://web01 config test --file web.dsc.yaml
```

```text
2026-11-12T10:15:02.640Z  WARN web01: Adapted resource manifest 'C:\...\WinGetPackage.dsc.adaptedResource.json' uses the deprecated schema URI ...
```

### Transport addition

Transport is an extension manifest. Here is an example of such a transport (not included in DSC) which allows access to a WSL distribution using `dsc --target wsl://Ubuntu-24.04 config get --file web.dsc.yaml`:

```json
{
  "$schema": "https://aka.ms/dsc/schemas/v3/bundled/extension/manifest.json",
  "type": "Contoso.WSL/Connect",
  "version": "1.0.0",
  "description": "Connects dsc to a dsc server in a WSL distribution.",
  "connect": {
    "schemes": ["wsl"],
    "executable": "wsl",
    "args": [
      { "hostArg": "--distribution" },
      { "userArg": "--user" },
      "--exec", "dsc", "--trace-format", "json", "--trace-level", "trace", "server"
    ]
  }
}
```

If there is an executable that can be used to launch a process on the remote system and forward the output, then no code is required. A transport that has no such executable, WinRM for instance, has to ship its own relay executable and specify it in the manifest.

## Specification

### Components

| Component                                                | Status                               | Role                                                                                        |
| -------------------------------------------------------- | ------------------------------------ | ------------------------------------------------------------------------------------------- |
| `dsc server`                                             | Exists (`dsc/src/server`)            | Remote part which communicates via MCP (JSON-RPC 2.0) using stdin/stdout.                   |
| `invoke_dsc_config` tool                                 | Exists                               | Execute get/set/test/export commands against a document and arguments.                      |
| `--target` and corresponding client                      | New, implemented in `dsc`            | Local reading of arguments, execution of the transport and the tool, outputting.            |
| `connect` extension                                      | New, implemented in `dsc-lib`        | Extension to associate a URI scheme with a command to access a `dsc server` on some target. |
| `Microsoft.OpenSSH/Connect`                              | New, shipped with DSC                | The `connect` extension for `ssh://` which is a manifest to launch `ssh`.                   |
| `sshd` on target and `ssh` on client                     | Exists (OpenSSH)                     | Provides transport, authentication, authorization and encryption.                           |
| `Microsoft.OpenSSH.SSHD/Subsystem`                       | Exists, needs one fix                | Generates the `Subsystem` entry and checks the configuration with `sshd -T`.                |
| `Microsoft.Windows.Action/RestartService`                | Exists, needs Linux equivalent       | Restarts the SSH service when the configuration has been modified.                          |
| `ssh_subsystem.dsc.yaml`                                 | New, shipped with DSC                | Service registration and re-start script.                                                   |
| Error information, tracing filter, server identification | Changed, implemented in `dsc server` | For proper communication with a remote client, including version checking.                  |

The client part of `rmcp` (which already provides the server part) is used through the stdin and stdout of the transport process. There is no crypto or SSH library dependency in DSC.

```text
operator machine                                  target
┌─────────────────────────────┐                   ┌──────────────────────────────────┐
│ dsc --target ssh://...      │                   │ sshd                             │
│   reads file, parameters    │                   │   authenticates the user         │
│   finds the connect         │                   │   starts subsystem "dsc":        │
│   extension for "ssh"       │                   │     dsc ... server               │
│   starts it: ssh -s ... dsc │ ═══ SSH channel ══│       invoke_dsc_config          │
│   MCP client on its         │   stdin / stdout  │         Configurator, resources  │
│   stdin and stdout          │   stderr (traces) │                                  │
│   prints the result         │                   │                                  │
└─────────────────────────────┘                   └──────────────────────────────────┘
```

All the protocol is handled between the two `dsc` processes. The transport just transports bytes so all transports will receive the version check, exit codes, traces etc. from the server without having to implement them.

### The `--target` option

There is a new global option besides `--trace-level`, `--trace-format` and `--progress-format`:

```text
dsc [--target <URI>] <subcommand> ...
```

The argument is a URI of this format:

```text
<scheme>://[<user>@]<host>[:<port>][/<path>][?<query>]
```

- `scheme`: specifies which transport should be used. Case-insensitive match against the list of
  supported schemes provided by the installed `connect` extensions. If there is no such scheme then
  a message listing the available schemes is printed and the program exits with code `1`.
- `host`: mandatory argument. Passed directly to the chosen transport after stripping IPv6 brackets.
  Depending on the transport it can be a DNS name, IP address or even a `Host` alias defined in the
  users SSH config file if using `ssh` transport.
- `user` and `port`: optional arguments. Defaults are taken from the transport itself if they are
  missing.
- Using a password or fragment part of the URI is considered as an error.
- An element of the URI that is unsupported by the `args` of the extension is considered as an error.
  For example, since the default SSH extension supports only `user`, `host` and `port`, the path part
  (`ssh://web01/path`) will lead to an error.
- User/host starting with `-` or containing whitespace/control characters are not allowed (thus it is
  impossible to inject some option into the commandline of the underlying transport).

The following commands/options support `--target`:

| Command         | Options honored                                                             |
| --------------- | --------------------------------------------------------------------------- |
| `config get`    | `--input`, `--file`, `--parameters`, `--parameters-file`, `--output-format` |
| `config set`    | The same, plus `--what-if`                                                  |
| `config test`   | The same as `config get`                                                    |
| `config export` | The same as `config get`                                                    |

In all other cases (including `config resolve`, `config --system-root`, `action`, `resource`,
`extension`, `function`, `schema`, `server`, `completer`, hidden options like `--as-group`,
`--as-assert`, `--as-include`) usage of `--target` leads to immediate error with exit code `1` without establishing any connections. This restriction exists because resources tools implemented in the server are not identical with current `dsc resource` commands (see [Open Questions](#open-questions))

Using `--progress-format` does nothing when connecting remotely at this moment.

### Connect extension ability

Extension manifests have new optional property called `connect` and `dsc extension list` shows also
the ability named `connect` for extensions supporting it.

```json
{
  "type": "object",
  "required": ["schemes", "executable"],
  "additionalProperties": false,
  "properties": {
    "schemes": {
      "type": "array",
      "minItems": 1,
      "uniqueItems": true,
      "items": { "type": "string", "pattern": "^[a-z][a-z0-9+.-]*$" },
      "description": "The URI schemes of --target that this extension supports."
    },
    "executable": {
      "type": "string",
      "minLength": 1,
      "description": "Command which will be used to connect to the target."
    },
    "args": {
      "type": "array",
      "items": {
        "oneOf": [
          { "type": "string" },
          { "type": "object", "required": ["hostArg"],   "additionalProperties": false, "properties": { "hostArg":   { "type": "string" } } },
          { "type": "object", "required": ["portArg"],   "additionalProperties": false, "properties": { "portArg":   { "type": "string" } } },
          { "type": "object", "required": ["userArg"],   "additionalProperties": false, "properties": { "userArg":   { "type": "string" } } },
          { "type": "object", "required": ["targetArg"], "additionalProperties": false, "properties": { "targetArg": { "type": "string" } } }
        ]
      }
    },
    "initializeTimeoutMS": { "type": "integer", "minimum": 1, "default": 60000 },
    "shutdownTimeoutMS":   { "type": "integer", "minimum": 1, "default": 10000 }
  }
}
```

Arguments are given sequentially and not via a shell:

| Argument    | Value passed                                            | When the component is absent |
| ----------- | ------------------------------------------------------- | ---------------------------- |
| A string    | The string.                                             |                              |
| `hostArg`   | The option followed by the host.                        | Never, host is mandatory.    |
| `portArg`   | The option followed by the port.                        | Neither one is present       |
| `userArg`   | The option followed by the user.                        | Neither one is present       |
| `targetArg` | The option followed by the uri as provided by the user. | Never                        |

If option is an empty string just the value is passed like `fileArg` in import extensions.
There has to be either `hostArg` or `targetArg` in args and only one of each type. If the extension requires additional parsing or query/path use `targetArg`.

`initializeTimeoutMS` and `shutdownTimeoutMS` are as defined in the `jsonrpc` block of the manifest. These are there since the transport can tell what time it needs for initialization.

#### Requirements for the command

A `connect` command is a pipeline to the target. There is no request sent and no response printed by DSC. It has to:

1. Run `dsc --trace-format json --trace-level trace server` or connect to such a process.
2. Forward its own stdin to the stdin of that `dsc server` process, and the stdout of that process to its own stdout, byte by byte in both directions till one of them closes.
3. Forward the stderr of that `dsc server` process to its own stderr. The command can also output its own debug information to stderr as text lines.
4. Log in as the user who runs `dsc`. No input from stdin or terminal is used. If this cannot be done then it will exit with non zero exit code. DSC does not provide any credentials.
5. Return exit code `0` when DSC closes stdin. DSC terminates a running command after `shutdownTimeoutMS`.

Top level `exitCodes` in the manifest specify the exit codes of the command like for other extensions.

#### Selecting an extension

DSC discovers extensions as it does today and selects the one whose `connect.schemes` contains the
scheme of the target. When several versions of one extension type declare the scheme, the highest
version is used. When different extension types declare the same scheme, the command fails with
exit code `1` and names them; DSC does not guess.

A `connect` extension sees everything the client sends, including parameter values. It is trusted
exactly as a resource or any other extension that DSC finds on `PATH` is trusted.

### The SSH extension

DSC ships `ssh.dsc.extension.json` next to `dsc` on all platforms:

```json
{
  "$schema": "https://aka.ms/dsc/schemas/v3/bundled/extension/manifest.json",
  "type": "Microsoft.OpenSSH/Connect",
  "version": "0.1.0",
  "description": "Connects dsc to the dsc subsystem of an SSH server with the OpenSSH client.",
  "connect": {
    "schemes": ["ssh"],
    "executable": "ssh",
    "args": [
      "-o", "BatchMode=yes",
      "-s",
      { "portArg": "-p" },
      { "userArg": "-l" },
      "--",
      { "hostArg": "" },
      "dsc"
    ]
  },
  "exitCodes": {
    "0": "Success",
    "255": "The SSH client could not connect, verify the host or authenticate"
  }
}
```

`dsc --target ssh://admin@web01:2222 ...` therefore starts:

```text
ssh -o BatchMode=yes -s -p 2222 -l admin -- web01 dsc
```

- `-s` requests the subsystem named `dsc`. The executable is `ssh` resolved from `PATH`.
- `--` ends option parsing before the host.
- `-o BatchMode=yes` is how the extension meets the rule that a transport does not prompt. It
  turns off password, keyboard-interactive and passphrase prompts and makes an unknown host key a
  failure instead of a question. An option on the command line takes precedence over the user's
  SSH configuration, so the behavior is the same on every machine.
- Everything else comes from the user's and the system's SSH configuration: identity files, the
  agent, certificates, `GSSAPIAuthentication`, `ProxyJump`, `Host` aliases and `known_hosts`.

#### Authentication

Single sign-on is available for this version (i.e., using the security context of the operator).

| Method                                       | Works | Notes                                                         |
| -------------------------------------------- | ----- | ------------------------------------------------------------- |
| Public key from an agent                     | Yes   | Typically used for users and scripts.                         |
| Public key from a file without passphrase    | Yes   | For services, make sure the file is secure.                   |
| SSH certificate                              | Yes   | Enterprise PKI solution, no need to manage `authorized_keys`. |
| GSSAPI (Kerberos)                            | Yes   | If configured in the SSH config of the client and server.     |
| Key file with passphrase but not in an agent | No    | Put the key in the agent first.                               |
| Password (keyboard interactive)              | No    | See [Open Questions](#open-questions).                        |
| Unknown or changed host key                  | No    | Run once with `ssh` or share `known_hosts` entries.           |

To setup a system which only allows password authentication (e.g. new OS installation) do one interactive `ssh` session to setup a public key and run `ssh_subsystem.dsc.yaml`. After that, `dsc --target` will be able to run without interaction.

### Client behavior

When running a supported command with `--target` the client will:

1. Parse the target and choose the extension. In case of an error, it will exit with code `1`.
2. Load the input and parameters in the same way a local execution would (`--input`, `--file` (also `-` for stdin and imported extensions if installed), `--parameters` and `--parameters-file`) and combine the parameters. Errors in input will have their current exit codes.
3. Execute the command of the extension with redirected stdin, stdout and stderr.
4. Make an MCP `initialize` request and validate the answer (see [Version check](#version-check)).
5. Make a single `tools/call` request for `invoke_dsc_config`.
6. Output the result using the current output writer, close stdin of the command, wait for it to finish, and return the exit code as specified in [Errors and exit codes](#errors-and-exit-codes).

There is one connection and one tool call per command. The client does not maintain connections between commands.

The tool call will look like this based on the command line:

| Argument        | Value                                                                                                        |
| --------------- | ------------------------------------------------------------------------------------------------------------ |
| `operation`     | `get`, `set`, `test` or `export`.                                                                            |
| `configuration` | The configuration as a JSON string after local import and normalization.                                     |
| `parameters`    | The combined parameters as a JSON string including the top-level `parameters` key or empty if no parameters. |
| `what_if`       | Present with value `true` if `--what-if` is used, otherwise not present.                                     |

```json
{
  "jsonrpc": "2.0",
  "id": 2,
  "method": "tools/call",
  "params": {
    "name": "invoke_dsc_config",
    "arguments": {
      "operation": "set",
      "configuration": "{\"$schema\":\"https://aka.ms/dsc/schemas/v3/bundled/config/document.json\",\"resources\":[]}",
      "parameters": "{\"parameters\":{\"environment\":\"prod\"}}",
      "what_if": true
    }
  }
}
```

Client outputs the `structuredContent.result` from the tool response. In case of `export` it outputs the
`result` property of this object, which corresponds to the local behavior of `dsc config export`. The client passes the JSON as-is and doesn't transform it to its result types, allowing new targets to have additional information.

#### Connection rules

- **Initialize timeout** - if no valid `initialize` response is received within the extension's `initializeTimeoutMS` time since the start of the command, then the client terminates the command and returns exit code `11`.
- **Stdin remains open** - the client will leave the stdin of the command open until it receives a tool response. `dsc server` will cease reading from its stdin and won't reply to an ongoing call when its stdin gets closed.
- **Simultaneous read of stdout/stderr** - the client simultaneously reads stdout and stderr during the entire execution. A target tracing at `trace` level produces much more output on stderr compared to stdout, and sequential reading of either stream would cause blocking of both processes.
- **Non-json-rpc lines on stdout** - non-json-rpc lines like shell profile output on the target side are skipped before receiving the `initialize` response. They are also skipped and logged at `debug` level after receiving the `initialize` response.
- **Large message handling** - `dsc server` silently ignores large (> 16 MiB) incoming messages and doesn't respond. So the client will fail with exit code `4` if it tries to send such a big request. The client supports responses up to 64 MiB.

### Target registration

There is a file called `ssh_subsystem.dsc.yaml` distributed with DSC, located next to `dsc`:

On Windows, it looks like:

```yaml
$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
directives:
  securityContext: elevated
parameters:
  dscPath:
    type: string
    defaultValue: "[tryWhich('dsc')]"
    metadata:
      description: Full path of the dsc executable that sshd starts.
resources:
- name: DSC subsystem
  type: Microsoft.OpenSSH.SSHD/Subsystem
  properties:
    subsystem:
      name: dsc
      value: >-
        [concat('"', parameters('dscPath'), '" --trace-format json --trace-level trace server')]
- name: Restart the SSH service
  type: Microsoft.Windows.Action/RestartService
  condition: "[stateChanged(resourceId('Microsoft.OpenSSH.SSHD/Subsystem', 'DSC subsystem'))]"
  dependsOn:
  - "[resourceId('Microsoft.OpenSSH.SSHD/Subsystem', 'DSC subsystem')]"
  properties:
    name: sshd
```

- Subsystem name is `dsc`. The SSH extension always asks for this.
- The default value for `dscPath` is the `dsc` present on `PATH` of the session where the document is applied. It can be specified by an administrator if `dsc` is not available on `PATH`.
- The path is given in double quotes. For example using OpenSSH for Windows 9.5 if you have a subsystem with space in its unquoted path like `C:\Program Files\...` then it will not work but the quoted version will.
- Using `--trace-format json` allows parsing of traces from the remote side. Use `--trace-level trace` to get all information from the target (the client controls what is displayed; see [Tracing](#tracing)).
- Restarting happens only if the `Subsystem` instance modified the file; therefore, re-applying the document manually or via some scheduled baseline won't affect the SSH service. To preview both instances, use `dsc config set --what-if`.
- To remove the subsystem, apply the `Subsystem` instance with `_exist: false`.

This document has the same parameters and name across platforms. However, the restart instance varies since DSC resolves all types used in documents before evaluating conditions, and thus a document referencing an unknown type will fail:

| Platform | Restart instance                                                                                                                                                                               |
| -------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Windows  | As shown using `Microsoft.Windows.Action/RestartService` for `sshd`.                                                                                                                           |
| Linux    | Equivalent to above for Linux (see [Required changes](#required-changes-elsewhere)) with a default `serviceName` parameter of `sshd`. Note that for debian/ubuntu this service is named `ssh`. |
| macOS    | No restart of the instance is required since `launchd` spawns a new `sshd` per connection, which will pick up the updated file.                                                                |

No DSC-related setting/port/certificate/service, etc. is created. Access to the subsystem is controlled purely through `sshd` configuration.

### Server changes

There are three changes needed to `dsc server`. The interface, transports, and commands remain the
same. These changes are all backward compatible and visible to the MCP clients.

#### Server identity

The `initialize` response will now identify DSC rather than the MCP library. Currently the response
is `{"name": "rmcp", "version": "3.15.0"}`, which gives no information about the server.

```json
{
  "jsonrpc": "2.0",
  "id": 1,
  "result": {
    "serverInfo": { "name": "dsc", "version": "3.5.0" },
    "capabilities": { "tools": {} }
  }
}
```

The `version` field is the semantic version returned by `dsc --version`. The rest of the fields
are unchanged and not shown here.

#### Error data

In case of an error in a tool call, the JSON-RPC error will include the exit code that would be
returned by the local CLI for the same error:

```json
{
  "jsonrpc": "2.0",
  "id": 2,
  "error": {
    "code": -32600,
    "message": "Failed to set parameters: Parameter 'environment' is not defined",
    "data": { "exitCode": 4 }
  }
}
```

```json
{
  "type": "object",
  "required": ["exitCode"],
  "properties": {
    "exitCode": {
      "type": "integer",
      "minimum": 1,
      "maximum": 255,
      "description": "The exit code the dsc CLI returns for this failure when run locally."
    }
  }
}
```

This allows the client to distinguish between errors like `5` (validation failed) and `7` (resource
not found) instead of just knowing if it was an internal error or invalid request.

#### No payloads in traces

DSC already masks sensitive data in its own traces. However, the MCP library doesn't mask data in
its traces. In particular, at `trace` it logs all requests it gets, and these requests for
`tools/call` have the parameter values in plain text. For instance, with the current build, a `set`
with a single `secureString` parameter generates two such log events from the target `rmcp::service`
at level `TRACE`.

So `dsc server` will not generate any events from the MCP library lower than `debug`. This means
that using `--trace-level trace` on the subsystem line will not reveal anything more than running
a local `dsc --trace-level trace`.

### Version check

Following `initialize` the client will also verify that:

- `serverInfo.name` is `dsc` and
- `serverInfo.version` is greater than or equal to the first version of DSC supporting this RFC.

Otherwise, the client will terminate the connection without invoking any tool and fail with exit code
`11`, with a message showing the detected version and the required version.

This is required because of the behavior of older servers with respect to the unknown parameter. If the server is older than
the `what_if` argument, it will not understand it and therefore `config set --what-if` will actually make the changes.
The only correct action is to refuse. The client performs this check end-to-end and applies it to all transports.

If the server is newer than the client, it is allowed.

### Tracing

The server will always trace at `trace` level, and the client will filter. The level of tracing for both sides can be controlled by the user using the familiar `--trace-level` option without any need to negotiate with the server or configure it.

- The server outputs trace messages in JSON format to stderr, which is forwarded by the transport to its stderr.
- The client reads stderr during execution, and if it contains a DSC trace message, it is passed through the client's tracing at the same level with the target hostname prepended. The client's `--trace-level` and `--trace-format` options are then used as normal. This is how DSC currently handles starting `dsc` for a group resource.
- All other messages on stderr are generated by the transport (e.g. host key warning or authentication failure from `ssh`) and are logged at `debug` level as they are received. The most recent ones are also added to the error message in case of a connection failure.
- The trace level in the subsystem line is a ceiling. If the administrator reduces it there, it will limit the visibility for any client.

There is a price to pay for sending all this information. In a local test with a debug build, a `set` of four instances produced about 1,200 trace lines (260 KB) on the server side (all except 14 were at `debug` and `trace` level), which the client filters out at the default level. This is fine for one operation per connection, but there is a possibility to improve this later (see [Open Questions](#open-questions)).

Reporting of progress remotely is not implemented in this version.

### Errors and exit codes

A new exit code is introduced:

| Code | Constant             | Meaning                                                                                                                             |
| ---- | -------------------- | ----------------------------------------------------------------------------------------------------------------------------------- |
| `11` | `EXIT_REMOTE_FAILED` | Remote endpoint was not reachable, handshake failed, version check failed, or connection was closed before a response was received. |

The exit code of the client is determined as follows:

| Condition                                                                                                       | Exit code                                       |
| --------------------------------------------------------------------------------------------------------------- | ----------------------------------------------- |
| Invalid target, unknown or ambiguous scheme, unsupported command                                                | `1`.                                            |
| Local input error before connecting                                                                             | Unchanged (`3` or `4`).                         |
| Transport executable not found, transport exits before a tool response, handshake timeout, version check failed | `11`.                                           |
| Tool error with `data.exitCode`                                                                                 | That code.                                      |
| Tool error without `data.exitCode`                                                                              | `2`.                                            |
| Tool result with `hadErrors: true`                                                                              | `2`, after printing the result, as a local run. |
| Tool result otherwise                                                                                           | `0`.                                            |
| Ctrl+C on the client                                                                                            | `6`.                                            |

The tool error message is printed to `error`. Connection errors are printed once, including the last stderr output of the transport and the `exitCodes` information from the manifest.

`config test` will also return `0` if the target is not in the correct state (same behavior as local)—the state is shown in the result.

### Security

- **Authentication and authorization** are performed by the transport, for SSH by `sshd`. DSC adds
  no credential store and no access list, never receives a credential and never passes one to a
  transport. Anyone who may open an SSH session as a user can already run `dsc` as that user, so
  the subsystem grants nothing new. Administrators restrict it with the usual `sshd` controls.
- **No prompts.** A transport authenticates as the current security context or fails. A pipeline
  cannot hang on a question and a person is never asked to type a secret into `dsc`.
- **Identity.** Operations run as the authenticated user on the target. DSC does not elevate. A
  resource or document that requires an elevated security context fails on the target with the
  same error as a local run by that user.
- **Where expressions run.** The whole document is evaluated on the target. `secret()`,
  `envvar()`, `systemRoot()` and every other function read the target's environment, extensions
  and vaults, not the client's.
- **Parameters** are sent inline over the transport's channel, including values for `secureString`
  and `secureObject` parameters. They are never placed on a command line. A transport that does
  not encrypt must only be used where that is acceptable, as with a local container or WSL.
- **Traces** carry no request payloads after the change under
  [No payloads in traces](#no-payloads-in-traces), and each caller only receives the traces of its
  own connection.
- **Host verification** is the SSH client's. `dsc` never disables or relaxes it, and with
  `BatchMode` an unknown host is refused rather than accepted on first use.
- **Extensions** that provide `connect` are in the path of every remote operation. They are
  discovered and trusted like every other extension.

### Behavior that differs from a local run

- **Included files.** A `Microsoft.DSC/Include` instance with a `configurationFile` or
  `parametersFile` path is resolved on the target, relative to the working directory the transport
  gives the server. `DSC_CONFIG_ROOT` is not set. When the document sent contains a
  `Microsoft.DSC/Include` instance, the client logs a warning that says so. Documents that use
  `configurationContent` are unaffected. A document whose expressions do not need runtime
  information can be made self-contained first:

  ```powershell
  dsc config --parameters-file prod.yaml resolve --file web.dsc.yaml |
      dsc --target ssh://web01 config set --file -
  ```

- **Cancellation.** Ctrl+C, a client timeout or a dropped connection ends the client. It does not
  stop an operation the target has already started; the target runs it to completion and discards
  the result. After an interrupted `set`, run `config test` to learn the target's state.
- **Startup cost.** Every command starts a new `dsc` process on the target, which performs its own
  resource discovery.

### Required changes elsewhere

These were found while testing the pieces this RFC builds on. Each is small and is needed for the
shipped registration document to behave as described.

| Change                                                        | Why                                                                                                                                                                                                                                                                                                                                                                      |
| ------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `Microsoft.OpenSSH.SSHD/Subsystem` reads a quoted value back. | With the current build the resource writes `subsystem dsc "C:\Program Files\DSC\dsc.exe" ...` correctly and does not duplicate it, but `get` then reports `_exist: false` and `set` reports no changed properties. An unquoted value reads back with `_exist: true`. Until this is fixed, `config test` reports the target as not registered and the restart never runs. |
| `stateChanged()` returns `false` outside a `set`.             | Today a document that uses it in a `condition` fails `config get` and `config test` with "No state change information available". The registration document must be testable.                                                                                                                                                                                            |
| A restart-service action for Linux.                           | The counterpart of `Microsoft.Windows.Action/RestartService` for `systemd`, supporting `set` and what-if. Its name and manifest are decided with that action; this RFC only needs it to exist.                                                                                                                                                                           |

### Packaging

- `ssh.dsc.extension.json` is copied on all platforms and listed in the package file lists for
  every package type. It has no executable of its own.
- `ssh_subsystem.dsc.yaml` is added as a configuration project with one source file per platform,
  each copied under the same name.
- The `rmcp` `client` feature is enabled for the `dsc` crate. No new third-party crate is
  introduced; URI parsing uses the `url` crate that is already a workspace dependency.
- The remote client is implemented in `dsc-lib`, so a later client API can reuse it without the
  CLI.

## Open Questions

- **Interactive authentication.** Feedback on the first draft asked for password sign-in, because
  a freshly installed machine often has nothing else. This version answers it with a one-time
  interactive `ssh` session. Should a later version add an opt-in, for example a
  `--target-interactive` switch that lets the extension drop `BatchMode`, and how would a
  transport declare that it can prompt on the terminal without touching stdin?
- **Trace volume.** If always sending `trace` proves too costly on slow links, MCP has a
  `logging/setLevel` request that the client could send after `initialize`. It needs a reloadable
  filter in `dsc server` and nothing else in this RFC changes. Is that worth doing before there is
  evidence of a problem?
- **Includes.** Should the client replace literal `configurationFile` and `parametersFile` paths
  with `configurationContent` and `parametersContent` before sending, so that a repository
  checked out on a runner works unchanged? `dsc config resolve` already does this, but it rejects
  documents that use `reference()`, `secret()`, `envvar()` and other runtime functions.
- **Cancellation.** Should `dsc server` honor MCP cancellation and stop between resource
  instances? This needs the configurator to observe a cancellation signal.
- **Restart over the connection it serves.** When the registration document is applied through
  `--target ssh://` and changes the line, the restart happens while the result still has to travel
  back. Is the connection kept on every platform, or should the client treat a lost connection
  after such a restart differently?
- **Elevation on Linux and macOS.** A non-root SSH user cannot apply resources that need root.
  Options are documenting root login with keys, or a second subsystem line that starts `dsc`
  through `sudo` for users with a matching sudoers rule.
- **Scheme ownership.** Is failing on two extension types that declare the same scheme enough, or
  is a setting needed that picks one?
- **Resource commands.** `dsc resource set` skips the test and routes `_exist: false` to delete,
  while the `invoke_dsc_resource` tool does neither, and `dsc resource list` returns more than
  `list_dsc_resources`. Should the tools be aligned so `resource` commands can accept `--target`?
- **Experimental marking.** DSC has no experimental-feature switch. Should this ship as
  experimental under the RFC process, and how would users see that?

## Alternate Proposals and Considerations

### SSH built into `dsc` instead of an extension

The first draft of this RFC started `ssh` from code in `dsc` and left other transports to a later
RFC. Review asked for the extension model now. Doing so costs one manifest and removes the special
case: SSH is selected, started and supervised by the same code path a third-party transport uses,
so that path is exercised by everything DSC ships.

### A transport that speaks a protocol with DSC

The extension could be a JSON-RPC peer that receives "run this operation on that target" and
returns the result, like the `jsonrpc` form of the other extension capabilities. Every transport
author would then implement the request, the result shapes, the version check and trace
forwarding, and each new server tool would need every transport to be updated. A byte pipe keeps
all of that in DSC and reduces most transports to a manifest.

### Embedding an SSH library

A Rust SSH implementation would remove the dependency on an installed `ssh` client. It would also
move key handling, host verification, agent and configuration parsing, and cryptography into DSC,
and users would lose their existing SSH configuration. PowerShell remoting over SSH made the same
choice as this RFC and starts the system client. Rejected.

### An HTTPS listener in `dsc server`

`dsc server` could listen on a port. DSC would then own certificate provisioning and rotation,
authentication, authorization and a long-running service on every target, which is the work SSH
already does. It remains possible later as another scheme for `--target` without changing the
operation contract.

### Running `dsc` as a remote command

`ssh host dsc config set --input '<document>'` needs no subsystem. The document then passes through
the target's default shell, which differs between `cmd`, PowerShell and POSIX shells, is limited by
command-line length, and appears in process listings together with any parameters. A subsystem
gives the same stdin and stdout on every platform. Rejected as the supported path.

### A fixed, lower trace level on the target

The first draft fixed the target at `warn` and offered `info` at most, to keep request bodies out
of the trace stream. That made remote failures hard to diagnose, because raising the level meant
editing `sshd_config` on the target. Removing the payload events at the source solves the exposure
and lets the client's `--trace-level` work end to end.

### A DSC-specific protocol instead of MCP

A small protocol such as the JSON-RPC profile used for long running resources would be simpler to
implement in other languages. The server contract for configuration operations already exists in
MCP, is documented and has clients. A second protocol for the same operations would have to be
kept in step with it. Rejected.

### Other client surfaces

- `dsc config set --server <host> --port <port>`, as first suggested in the issue, repeats the
  options on every subcommand, cannot express another transport, and `--server` reads like the
  existing `dsc server` subcommand.
- `dsc remote <target> config set ...` keeps global options untouched but duplicates the command
  tree.

A single global `--target` URI keeps commands identical for local and remote use, and its scheme
is what selects the transport.

### Notify-to-pull

A target can also be told to fetch its configuration from a trusted registry instead of receiving
it inline. That depends on OCI artifact support and trusted-registry settings that are still being
designed. Once they exist, the push described here extends to it by adding one server tool; the
transport, registration and client stay the same.

### Pull servers and agents

A scheduled pull with a local agent addresses drift correction rather than on-demand deployment.
It complements this proposal and is not replaced by it.

## Related work items

- [DSC as a SSH subsystem #1495](https://github.com/PowerShell/DSC/issues/1495) - The request and
  the discussion this RFC answers.
- [Add Microsoft.Windows.Action/RestartService action #1796](https://github.com/PowerShell/DSC/pull/1796) -
  The action the registration document uses on Windows.
- [RFC for long running resources #1792](https://github.com/PowerShell/DSC/pull/1792) - Defines the
  JSON-RPC profile for resources and extensions over stdio; this RFC uses the existing MCP contract
  for remote operations instead.

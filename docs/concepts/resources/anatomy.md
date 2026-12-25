---
description: >-
  Describes the components of a DSC command resource, how DSC uses them, and what DSC requires of
  them.
ms.date: 03/25/2025
title:   Anatomy of a command-based DSC Resource
---

# Anatomy of a command-based DSC Resource

DSC Resources provide a standardized interface for managing the settings of a system. A resource
defines properties you can manage and implements the code needed to get an instance of the
resource.

DSC command resources are defined with at least two files:

1. A DSC resource manifest that tells DSC how to interact with the resource.
1. One or more executable files and their dependencies to manage instances of the resource.

## DSC resource manifests

DSC resource manifests are defined as data files. For DSC to recognize a data file as a manifest,
the file must meet the following criteria:

1. The data in the file must be formatted as YAML or JSON.
1. The file must use UTF-8 encoding.
1. The file must be discoverable in the `PATH` environment variable.
1. The filename must end with one of the following suffixes:

   - `.dsc.resource.json`
   - `.dsc.resource.yaml`
   - `.dsc.resource.yml`

When DSC searches the local system for available command resources, it searches every folder in the
`PATH` for files that use the DSC resource manifest naming convention. DSC then parses each of
those discovered files and validates them against the [DSC Resource Manifest JSON schema][01].

If the JSON file validates against the schema, DSC can use the DSC Resource.

At a minimum, the manifest must define:

- The semantic version (SemVer) of the DSC resource manifest JSON schema it's compatible with.
- The fully qualified name of the resource, like `Microsoft.Windows/Registry`. The fully qualified
  name syntax is `<owner>[.<group>][.<area>]/<name>`. The group and area components of the fully
  qualified name enable organizing resources into namespaces.
- How DSC can call the command to get the current state of a resource instance.
- A way to validate an instance. Options for validating an instance include:
  - A JSON schema that describes an instance
  - A command DSC must call to get the schema at runtime
  - A command to validate nested DSC Resources. This last option only applies to DSC group
    resources and DSC adapter resources.

The manifest can define:

- The kind of resource the manifest describes: `adapter`, `group`, `importer`, or `resource`.

  If the manifest doesn't define the resource kind, it defaults to `resource` and is interpreted as
  a typical resource that directly manages an instance.
- How DSC can call the command to test whether an instance is in the desired state.

  If the manifest doesn't define how to test an instance of the resource, DSC performs a synthetic
  test for resource instances. DSC's synthetic test always gets the actual state of an instance and
  does a strict case-sensitive comparison of the instance's properties to the desired state. If any
  of the properties aren't exactly the same as the defined desired state, DSC reports the instance
  as being non-compliant.
- How DSC can call the command to set an instance to the desired state.

  If the manifest doesn't define how to set an instance of the DSC Resource, DSC can't use the
  resource to enforce desired state.
- The meaning of the nonzero exit codes returned by the command.

  If the manifest doesn't define the meaning for exit codes, all nonzero exit codes are reported
  as a generic failure.
- How DSC can call the command to export a list of every instance of that resource on the machine.
- How DSC can call the command to delete a specific instance of the resource.
- Metadata about the resource, like its author and a short description.

The manifest doesn't need to specify the same executable file for every operation. The definition
for each operation is independent.

## DSC resource executables

Command resources always require an executable file for DSC to run. The manifest doesn't need to be
bundled with the executable. The executable can be any executable file, such as a binary
application or a shell script. A resource can use different executables for different operations.

For DSC to use an executable, it must be discoverable in the `PATH` environment variable. DSC calls
the executable once per operation, using the exit code returned by the executable to determine if
the command was successful. DSC treats exit code `0` as a success and all other exit codes as an
error. Resources can instead opt into a reusable JSON-RPC process.

### JSON-RPC resources

Declare a `jsonrpc` entry point to let DSC invoke multiple operations in one process:

```json
{
  "$schema": "https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json",
  "type": "Example/Reusable",
  "version": "1.0.0",
  "jsonrpc": {
    "executable": "example-resource",
    "args": ["jsonrpc"],
    "initializeTimeoutMS": 1000,
    "requestTimeoutMS": 0,
    "shutdownTimeoutMS": 1000
  },
  "get": {},
  "set": {"return": "stateAndDiff", "supportsWhatIf": true},
  "schema": {"embedded": {"type": "object"}}
}
```

Operation declarations still determine which operations are available. An empty declaration like
`get: {}` uses JSON-RPC without an executable fallback. An operation can also declare its existing
`executable`, `args`, and `input` as a fallback. These fields only apply to executable invocation;
the JSON-RPC entry point accepts static string arguments and receives properties in request params.
Without `jsonrpc`, operations still require an executable. JSON-RPC adapters must use
`inputKind: single`; adapter enumeration continues to use its executable command.

DSC prefers JSON-RPC while reuse is enabled. It starts the process on first use, sends `initialize`,
and invokes operations sequentially through `dsc_invoke`. Messages are UTF-8 JSON-RPC 2.0 objects,
one complete JSON value per newline, flushed after writing. Request IDs are integers. The resource
must respond with the same ID and exactly one of `result` or `error`.

DSC checks `dsc_invoke` requests against a 16 MiB limit for the complete serialized JSON-RPC
message, excluding the line ending. If a request exceeds that limit, DSC uses the operation's
executable fallback without sending the request. If the operation is JSON-RPC-only, DSC reports
an error, even when reuse is disabled.

An initialize response selects `protocolVersion: 1`. An invocation includes `operation`,
`executionType` (`actual` or `whatIf`), `resourceType`, optional object `properties`, and `context`.
For adapted resources, `context.targetResource` describes the target while the process belongs to
the adapter host. Schema requests set `context.schemaKind` to `resource` or `exportInput`.

Initialize params also advertise `hostServices: ["secret.get"]`. While a `dsc_invoke` request is
pending, the resource can send optional reverse requests to retrieve secrets from loaded Secret
extensions. The resource must dispatch callback responses while awaiting completion of its
operation. Callback IDs have an independent namespace and may be strings or integers.
See [reverse secret requests](../../reference/schemas/extension/manifest/root.md#reverse-secret-requests)
for params, secure result wrappers, errors, and deadline rules.

Return the existing logical operation output as a single `result` value. For `stateAndDiff`, return
`{"actualState": {...}, "diff": ["propertyName"]}`. Export returns an array of instances. Operations
without declared return output and actual delete return `null`. Schema commands return a JSON
Schema value. Existing group results remain arrays. Native set or delete what-if requires
`supportsWhatIf: true`; if that operation also has an executable fallback, it must retain a
`whatIfArg` in its fallback arguments. A fallback's `whatIfArg` only declares what-if support for
executable invocation; it doesn't enable native JSON-RPC what-if.

During an invocation, the resource can send `dsc_trace` or `dsc_progress` notifications correlated
by `params.requestId`. Progress accepts a message and optional fractional `completed` and `total`.
Completed work must be nonnegative and nondecreasing. A total requires completed work, must be
positive and stable, and can't be below completed work. Notifications don't extend request deadlines.

After configuration completion or failure, DSC sends `shutdown`, expects `result: null`, sends
the `exit` notification, and waits for process termination. Standalone `dsc resource` commands use
the same transport preference and clean up before returning. Malformed protocol messages,
initialization failures, or timeouts terminate the process without retrying.

Rust command resources in this repository can use the [`dsc-lib-jsonrpc` crate](../../../lib/dsc-lib-jsonrpc)
to serve this protocol. Pass locked stdin and stdout to `dsc_lib_jsonrpc::serve` and supply a
handler for `InvokeParams`. The crate manages line framing, version negotiation, lifecycle,
error responses, and per-invocation trace notifications. The handler decides which resource
types and operations it supports and returns the output shape declared in the manifest. The
server accepts requests up to 16 MiB, excluding the line ending, and doesn't issue reverse
requests. Give any child process started by the handler `Stdio::null()` for stdin so it cannot
read the protocol stream.

On Windows, a set result requesting `_metadata._refreshEnv` also shuts down cached resource
processes after refreshing the environment. Later operations start new processes so they receive
the updated environment.

#### Reuse and timeout settings

`resourceReuse` defaults to `true`. Preference files and policy can set it, and
`DSC_RESOURCE_REUSE=false` disables reuse through the environment setting. Existing settings
precedence applies, including policy enforcement. A document can further restrict reuse with
`directives.reuseResources: false`, and an instance with `directives.reuseResource: false`.
Restrictions combine: an inner scope can't re-enable reuse forbidden by an outer scope.

When reuse is disabled, DSC prefers the selected operation's executable fallback. Without a
fallback, it initializes a fresh JSON-RPC process for each underlying call and shuts it down
immediately afterward. Nested configurations have their own process pools. A document-wide
prohibition is inherited by nested engines; an instance-only prohibition isn't.

Preference files and policy can override individual timeout fields:

```json
{
  "resourceReuse": true,
  "resourceTimeouts": {
    "initializeTimeoutMS": 500,
    "requestTimeoutMS": 30000,
    "shutdownTimeoutMS": 500
  }
}
```

An explicitly configured timeout overrides the manifest value, even when it is smaller.
Otherwise, DSC uses the manifest value, then the defaults shown in the manifest example above.
Initialize and shutdown timeouts must be positive; a request timeout of `0` means no deadline.

### Inputs

DSC sends input to command resources in one of the following ways:

- A JSON data blob over stdin.

  When DSC sends the input as JSON over stdin, the data blob is the JSON representation of an
  instance's desired state. This input option supports complex properties with nested objects.
- A JSON data blob as the value to a specific argument.

  When the resource defines a JSON input argument, DSC invokes the command with the defined
  argument and passes the JSON representation of an instance's desired state to that argument. This
  input option supports complex properties with nested objects.
- A set of argument flags and values.

  When DSC sends the input as arguments, it generates a pair of arguments for each of the specified
  properties. The first argument is the name of the property prefixed with `--`, such as
  `--duration`. The second argument is the property's value. The ordering of the argument pairs
  isn't guaranteed. This input method doesn't support complex properties.
- Environment variables.

  When DSC sends the input as environment variables, it defines an environment variable for each
  property of the resource instance and sets the value to the string representation of that
  property. These environment variables are only defined for the execution of the command for that
  specific operation. The environment variables don't affect any other processes.

Input handling is defined per-operation in the resource manifest. A resource can define different
input handling for the operations it supports.

### Outputs

The executable for a command resource must return JSON data to stdout when called by DSC. The
output encoding must be UTF-8. When the resource returns the state of an instance, DSC validates
the JSON data against the resource's instance schema.

For adapter resources, DSC expects the executable to pass through the instance states for the
resources it manages as either a single JSON array or as a series of [JSON Lines][04].

Command resources can report logging information to DSC by emitting JSON Lines to stderr.
Each log entry must be a JSON object that includes two keys:

1. The `message` key defines the human-readable string for the log entry.
1. The `level` key defines whether the message represents an `error`, a `warning`, or
   `information`.

DSC collects messages from resources and displays them in the results for a configuration
operation. When DSC invokes a resource directly outside of a configuration, it doesn't collect the
messages. Instead, DSC emits the messages to stderr.

## Related Content

- [DSC Resource Manifest schema reference][01]
- [DSC Resources][02]

[01]: ../../reference/schemas/resource/manifest/root.md
[02]: overview.md
[04]: https://jsonlines.org/

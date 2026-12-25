# JSON-RPC resource interface

Every new command resource must implement the DSC JSON-RPC interface, and resources gaining new
operations should serve them through it. Read the
[transport contract](../../../docs/concepts/resources/anatomy.md#json-rpc-resources) for the
protocol; this reference covers the repository's conventions and the pitfalls found while
migrating existing resources.

Exceptions: action manifests don't support a `jsonrpc` launcher, and adapter enumeration still
uses its executable command. JSON-RPC adapters must declare `inputKind: single`.

## Checklist

- [ ] The manifest declares a `jsonrpc` launcher and sets explicit lifecycle timeouts when
      the resource needs longer or supports older engines with shorter defaults.
- [ ] Each operation the resource supports is served through `dsc_invoke` with the same output
      shape the manifest declares for it.
- [ ] Set and delete operations that support preview declare `supportsWhatIf: true` and handle
      `executionType: "whatIf"` without mutating state.
- [ ] The handler matches resource type names case-insensitively and rejects unsupported types,
      operations, and malformed properties with JSON-RPC errors instead of exiting.
- [ ] Child processes started by the resource use a null stdin.
- [ ] Executable fallbacks are kept where requests can exceed 16 MiB.
- [ ] Transport tests run with resource reuse enabled and disabled, and run in CI.

## Manifest

Add the launcher next to the operations. Keep the executable `args` on operations that retain a
command-line fallback:

```json
"jsonrpc": {
    "executable": "<resource_name>",
    "args": ["jsonrpc"],
    "initializeTimeoutMS": 5000,
    "shutdownTimeoutMS": 5000
},
"get": {
    "executable": "<resource_name>",
    "args": ["get", { "jsonInputArg": "--input", "mandatory": true }]
},
"set": {
    "supportsWhatIf": true,
    "executable": "<resource_name>",
    "args": [
        "set",
        { "jsonInputArg": "--input", "mandatory": true },
        { "whatIfArg": "--what-if" }
    ],
    "return": "state",
    "whatIfReturns": "state"
}
```

- DSC defaults `initializeTimeoutMS` and `shutdownTimeoutMS` to 1000 ms. Set a higher manifest
  value when startup or native cleanup needs longer, or to support older engines with shorter
  defaults. Set `requestTimeoutMS` only for intentionally long operations.
- An operation can be JSON-RPC-only (`"get": {}`), but then it must not declare `executable`,
  `args`, or `input`; manifest validation rejects leftovers. A hybrid operation keeps all three.
- DSC sends requests over 16 MiB to the executable fallback, and fails JSON-RPC-only operations.
  Keep the executable operation where inputs can be large.
- `whatIfArg` only enables preview for executable invocation. Native JSON-RPC what-if requires
  `supportsWhatIf: true`, and a hybrid operation with `supportsWhatIf: true` must also keep its
  `whatIfArg`. This applies to every set with a what-if argument, including `implementsPretest`.
  See the [what-if reference](./what-if.md).
- With resource reuse disabled, DSC uses the executable fallback when one exists, and otherwise
  starts a fresh JSON-RPC process for each call. Both paths must behave identically.

## Rust server

Use the shared `dsc-lib-jsonrpc` crate rather than implementing framing, version negotiation, or
lifecycle handling. Add `dsc-lib-jsonrpc = { workspace = true }` to the resource's dependencies,
add a `jsonrpc` subcommand, and pass locked stdio to `serve`:

```rust
SubCommand::JsonRpc => {
    if let Err(err) = dsc_lib_jsonrpc::serve(
        std::io::stdin().lock(),
        &mut std::io::stdout().lock(),
        |params, _notifications| jsonrpc::invoke(params),
    ) {
        write_error(&err.to_string());
        return ExitCode::from(EXIT_JSONRPC_ERROR);
    }
}
```

Put request dispatch in a `jsonrpc` module that reuses the same operation functions as the CLI:

```rust
use dsc_lib_jsonrpc::{ExecutionType, InvokeParams, Operation, RpcError};

const RESOURCE_TYPE: &str = "Microsoft.<Namespace>/<Resource>";

pub fn invoke(params: InvokeParams) -> Result<Value, RpcError> {
    if params.resource_type.to_lowercase() != RESOURCE_TYPE.to_lowercase() {
        return Err(RpcError::invalid_params(t!("jsonrpc.unsupportedResource", resource = params.resource_type)));
    }
    let what_if = params.execution_type == ExecutionType::WhatIf;
    match params.operation {
        Operation::Get => to_value(get(&parse(params.properties)?)?),
        Operation::Set => to_value(set(&parse(params.properties)?, what_if)?),
        Operation::Export => to_value(export()?),
        operation => Err(RpcError::invalid_params(t!("jsonrpc.unsupportedOperation", operation = operation.as_str()))),
    }
}
```

- Match type names case-insensitively with Unicode-aware `to_lowercase()`, as DSC's
  `FullyQualifiedTypeName` comparison does; `eq_ignore_ascii_case` rejects non-ASCII equivalents.
- Return the logical operation result: one instance for get, an array of instances for export,
  `null` for actual set without declared return output and for actual delete, and JSON Schema
  for schema. Native delete what-if returns a delete result object, such as `{}` or one with
  `_metadata.whatIf` messages, not `null`.
- Map invalid input to `RpcError::invalid_params`, resource failures to `RpcError::resource`, and
  serialization failures to `RpcError::internal`. Don't panic or exit inside the handler; the
  server must keep serving later requests.
- Keep stdout exclusively for the protocol. Prefer the `Notifications` argument for `dsc_trace`
  messages correlated with an invocation; DSC still logs JSON Lines written to stderr.
- Spawn any child process with `.stdin(Stdio::null())` so it can't consume protocol messages.
- State captured by the handler persists across invocations while reuse is enabled. Don't cache
  system state that can change between operations.
- Add Rust unit tests for dispatch, such as unsupported types and operations, case-insensitive
  type matching, and result shapes. Factor operations behind a trait, as in
  `resources/windows_security_policy/src/jsonrpc.rs`, when they would otherwise change the system.

Reference implementations include `resources/windows_security_policy`, `resources/registry`, and
the minimal fixture `resources/test_jsonrpc_resource`.

## Other languages

Resources not written in Rust must implement the same protocol: newline-delimited UTF-8 JSON-RPC
2.0 messages on stdin and stdout, flushed after each write; integer request IDs echoed in each
response; `initialize` negotiating `protocolVersion: 1`; `dsc_invoke` requests; and `shutdown`
followed by the `exit` notification. Follow the
[transport contract](../../../docs/concepts/resources/anatomy.md#json-rpc-resources) for message
shapes, errors, notifications, and reverse secret requests.

## Tests

Add a JSON-RPC test file using the resource's existing naming convention, following
`resources/windows_security_policy/tests/windows_security_policy_user_right_jsonrpc.tests.ps1`:

- **Protocol contract:** Drive the `jsonrpc` launcher directly through `initialize`, `dsc_invoke`,
  `shutdown`, and `exit`. Cover each supported operation, what-if, an unsupported type or
  operation returning an error without ending the session, and integer ID correlation.
- **Engine integration:** Copy the manifest to `$TestDrive` with a unique version such as
  `99.0.0`, so DSC can't select the installed manifest. Pin it with `-v '=99.0.0'` for
  `dsc resource` commands and `requireVersion = '=99.0.0'` in configuration documents.
- Run the integration tests with `DSC_RESOURCE_REUSE` set to `true` and `false`. For the reuse run,
  remove `executable`, `args`, and `input` from the copied operations so a fallback can't pass the
  test.
- Tests that set `DSC_RESOURCE_PATH` must save and clear `DSC_RESTRICTED_PATH` in `BeforeAll` and
  restore every changed variable in `AfterAll`; the restricted path takes precedence.
- If the resource's tests are excluded from the generic Pester matrix in
  `.github/workflows/rust.yml`, add a matrix entry so the JSON-RPC tests run in CI.

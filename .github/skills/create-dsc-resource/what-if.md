# Resource what-if support

Read this reference when adding or changing native what-if behavior. Preserve the existing
resource's CLI and library layout; the engine contract does not require a `ConfigSubCommand`
enum, a separate `dsc-lib-*` crate, or a particular helper method name.

## Required behavior

1. Preview mutations without changing the system, including during setup and error handling.
2. For set returning state, include identity and projected properties so DSC can compare
   before/after state. Native delete returns a metadata result, not a projected resource instance.
3. Use `_metadata.whatIf` for localized explanatory messages when the resource supports them.
4. Return exit `0` only for a successful projection. Invalid input, failed inspection, unsupported
   platforms, and security failures remain failures.

Do not add a blanket `handle_error_or_what_if` helper that converts errors into successful
projected state. A narrowly recoverable condition may be modeled only when the resource contract
documents it, the projected state remains reliable, and focused tests cover that condition.

## Manifest and transport

For command-line execution, add a `whatIfArg` to set and to delete if delete supports preview.
Declare `whatIfReturns: "state"` on set when it emits projected state. Match the executable's
existing subcommands:

```json
"set": {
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

For a new CLI, prefer `--what-if`, optionally with the short alias `-w`, and a Rust field named
`what_if`. Existing manifests may intentionally use `-w`; do not rename a working public flag
just to match this example. Tests must exercise the exact spelling passed by the manifest.

With clap, an illustrative flag is:

```rust
#[clap(short = 'w', long, help = t!("args.whatIfHelp").to_string())]
what_if: bool,
```

Pass preview mode to the operation before any side-effecting call. Keep validation, permission
checks, and platform restrictions consistent with the normal operation.

For JSON-RPC, define the manifest's `jsonrpc` launcher and set `supportsWhatIf: true` on each
supported set/delete operation. Handle `executionType: "whatIf"` in the `dsc_invoke` request
without mutating state. `whatIfArg` does not enable native JSON-RPC preview. An RPC-only operation
must not declare command `args` without an executable fallback. A hybrid operation needs both
`supportsWhatIf: true` and a `whatIfArg` in its fallback arguments. See the
[transport contract](../../../docs/concepts/resources/anatomy.md#json-rpc-resources).

## Implementation

Reuse the resource's existing result types and helpers. If a helper needs a `what_if` field,
initialize it to `false` in every constructor. Change return types only when needed; avoid
unnecessary public API changes.

Gate every mutation, not just the final OS write. This includes creating directories, copying
configuration files, enabling privileges with persistent effects, or invoking helper processes
that modify state.

```rust
if self.what_if {
    messages.push(t!("resource.whatIfCreate", name = name).to_string());
} else {
    self.create_instance(name)?;
}
```

For set returning state, serialize the computed projected state through the existing helper and
propagate serialization failures. For native delete preview, return a `DeleteResult` object with
optional `_metadata.whatIf` messages, not a resource state. The configuration engine rereads get
after delete and uses that unchanged observed value for `afterState`; it carries the delete
preview's what-if metadata separately into the configuration result. Never use `unwrap()` or emit
a success-shaped empty state on failure. For list variants, preserve the declared aggregate shape.

Where `_metadata.whatIf` is supported, reuse the crate's metadata type or define one once:

```rust
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Metadata {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub what_if: Option<Vec<String>>,
}
```

Attach it to state as an optional field renamed `_metadata`, skipping serialization when absent.
Update generated or embedded schemas to describe the actual output. Use localized messages such
as `Would create %{name}`, `Would update %{name}`, and `Would delete %{name}`.

If set handles `_exist: false`, declare `set.handlesExist: true` and route it through preview-aware
deletion logic. Otherwise, configuration set dispatches `_exist: false` to the separate delete
operation, or fails if delete is absent. Do not require a delete operation or a particular
property count in resources whose contracts do not expose them.

## Tests

Add focused coverage in the existing resource tests, or create a dedicated what-if file following
nearby naming conventions. Use both layers:

- **Transport contract:** For command-line execution, call the executable with the manifest's
  exact arguments, including its what-if flag. Test `-w` separately only when exposed. For JSON-RPC,
  send a `dsc_invoke` set/delete request with `executionType: "whatIf"` through the declared launcher.
  For hybrid resources, cover both the reusable RPC path and executable fallback.
- **Engine integration:** Invoke `dsc config set --what-if` with a configuration document containing
  the resource. Verify that manifest discovery and transport forwarding actually select native
  preview. For set returning state, assert projected `afterState` and metadata. For native delete,
  assert unchanged observed `afterState` and the delete preview's what-if metadata instead.

For every supported mutation (create, update, and deletion paths), capture observed state before
and after preview and assert equality. Use isolated fixtures and full cleanup rather than changing
system-owned services or other shared system objects. Verify exit codes for the observations as
well as the preview operation, so failed reads cannot make the no-mutation assertion pass.

Capture stderr to `$TestDrive` and include it in failed assertions. Assert native projected output
where supported, not merely exit `0`: the engine can otherwise fall back to a synthetic preview.
Add invalid-input or failed-inspection coverage proving errors remain nonzero in what-if mode.

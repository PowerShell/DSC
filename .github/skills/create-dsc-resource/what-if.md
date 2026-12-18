# Resource what-if support

Read this reference when adding or changing native what-if behavior. Preserve the existing
resource's CLI and library layout; the engine contract does not require a `ConfigSubCommand`
enum, a separate `dsc-lib-*` crate, or a particular helper method name.

## Required behavior

1. Project the final state without changing the system, including during setup and error handling.
2. Include identity and projected properties so DSC can compare before/after state.
3. Use `_metadata.whatIf` for localized explanatory messages when the resource supports them.
4. Return exit `0` only for a successful projection. Invalid input, failed inspection, unsupported
   platforms, and security failures remain failures.

Do not add a blanket `handle_error_or_what_if` helper that converts errors into successful
projected state. A narrowly recoverable condition may be modeled only when the resource contract
documents it, the projected state remains reliable, and focused tests cover that condition.

## Manifest and CLI

Add a `whatIfArg` to set and to delete if delete supports preview. Declare `whatIfReturns: "state"`
on set when it emits projected state. Match the executable's existing subcommands:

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

Return the computed projected state through the existing serialization helper and propagate
serialization failures. Never use `unwrap()` or emit a success-shaped empty state on failure.
For list variants, preserve the declared aggregate result shape.

Where `_metadata.whatIf` is supported, reuse the crate's metadata type or define one once:

```rust
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Metadata {
    #[serde(rename = "whatIf", skip_serializing_if = "Option::is_none")]
    pub what_if: Option<Vec<String>>,
}
```

Attach it to state as an optional field renamed `_metadata`, skipping serialization when absent.
Update generated or embedded schemas to describe the actual output. Use localized messages such
as `Would create %{name}`, `Would update %{name}`, and `Would delete %{name}`.

If `_exist: false` means deletion for this resource, route that path through the same preview-aware
deletion logic as an explicit delete operation. Do not require a delete operation or a particular
property count in resources whose contracts do not expose them.

## Tests

Add focused coverage in the existing resource tests, or create a dedicated what-if file following
nearby naming conventions. Use both layers:

- **Executable contract:** Call the executable directly with the manifest's exact arguments,
  including its what-if flag. Test `-w` separately only when the CLI exposes that alias.
- **Engine integration:** Invoke `dsc config set --what-if` with a configuration document containing
  the resource. Verify that manifest discovery and argument forwarding actually select native
  preview, and assert on the projected state and metadata in the configuration result.

For every supported mutation (create, update, and deletion paths), capture observed state before
and after preview and assert equality. Use isolated fixtures and full cleanup rather than changing
system-owned services or other shared system objects. Verify exit codes for the observations as
well as the preview operation, so failed reads cannot make the no-mutation assertion pass.

Capture stderr to `$TestDrive` and include it in failed assertions. Assert native projected output
where supported, not merely exit `0`: the engine can otherwise fall back to a synthetic preview.
Add invalid-input or failed-inspection coverage proving errors remain nonzero in what-if mode.

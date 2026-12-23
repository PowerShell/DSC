# Rust resource setup and implementation

Read this reference when creating a Rust resource. Follow the structure of the closest existing
resource, rather than imposing a new CLI or library layout on an existing implementation.

## Project setup

Create the binary under `resources/` with `cargo new --bin <resource_name>`. Register its path in
the root `Cargo.toml` under both `workspace.members` and `workspace.default-members`, and in every
supported platform list under `workspace.metadata.groups`. The build helper rewrites
`default-members` from the selected platform group; a targeted build alone does not prove that an
unfiltered platform build includes the resource. Use `{ workspace = true }` for dependencies,
adding workspace entries when necessary. Keep platform-only dependencies under the relevant target table.

Example `Cargo.toml`:

```toml
[package]
name = "<resource_name>"
version = "0.1.0"
edition = "2024"

[[bin]]
name = "<resource_name>"
path = "src/main.rs"

[package.metadata.i18n]
available-locales = ["en-us"]
default-locale = "en-us"
load-path = "locales"

[dependencies]
dsc-lib-jsonrpc = { workspace = true }
rust-i18n = { workspace = true }
serde = { workspace = true }
serde_json = { workspace = true }

[target.'cfg(windows)'.dependencies]
windows = { workspace = true }
```

Add a `.project.data.json` file to control build discovery and copying:

```json
{
    "Name": "<resource_name>",
    "Kind": "Resource",
    "IsRust": true,
    "SupportedPlatformOS": "Windows",
    "Binaries": ["<resource_name>"],
    "CopyFiles": {
        "Windows": ["<resource_name>.dsc.resource.json"]
    }
}
```

Omit `SupportedPlatformOS` for cross-platform resources. Use `CopyFiles.All` for cross-platform
files and platform-specific sections for other files. Building and copying do not automatically
include files in released packages; follow the packaging step in [the workflow](./SKILL.md).

For shipped Windows executables, follow existing resource `build.rs`/`winresource` patterns to
embed file and product version metadata.

Start source files with the Microsoft copyright and MIT license header, using the language's
comment syntax (`//` for Rust, `#` for PowerShell).

## Resource manifest

Create `<resource_name>.dsc.resource.json`, or add a resource entry to an existing
`*.dsc.manifests.json` bundle when the implementation already uses one. Use the resource entry in
`resources/windows_service/windows_service.dsc.manifests.json` as a reference.

The following illustrative Windows resource accepts a required identity named `name` and serves
its operations through JSON-RPC, keeping executable fallbacks. Adjust properties, operations,
version, security context, and arguments to the actual implementation. See the
[JSON-RPC reference](./jsonrpc.md) for the launcher, timeouts, and JSON-RPC-only operations:

```json
{
    "$schema": "https://aka.ms/dsc/schemas/v3/bundled/resource/manifest.json",
    "type": "Microsoft.<Namespace>/<Resource>",
    "description": "Short description of the resource",
    "tags": ["Windows"],
    "version": "0.1.0",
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
        "executable": "<resource_name>",
        "args": ["set", { "jsonInputArg": "--input", "mandatory": true }],
        "implementsPretest": false,
        "return": "state",
        "requireSecurityContext": "elevated"
    },
    "export": {
        "executable": "<resource_name>",
        "args": ["export"]
    },
    "exitCodes": {
        "0": "Success",
        "1": "Invalid arguments",
        "2": "Invalid input",
        "3": "Resource-specific error"
    },
    "schema": {
        "embedded": {
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "type": "object",
            "required": ["name"],
            "properties": {
                "name": { "type": "string" }
            },
            "additionalProperties": false
        }
    }
}
```

- Match the executable's actual input contract. Other resources use stdin or different subcommands.
- `implementsPretest: false` enables engine pretesting during configuration set. Direct
  `dsc resource set` does not exercise that configuration-engine path.
- Use `return: "state"` only if set emits final state. Honor each operation's declared return shape.
- Enforce required identity fields in the implementation as well as the schema. Use `Option<T>`
  for genuinely optional desired-state fields; do not make every field optional indiscriminately.
- Match schema annotations to actual behavior: mark output-only properties `readOnly` and secret
  inputs `writeOnly`. `_exist` can be a configurable deletion request; it is not inherently read-only.
- Follow the canonical property schema references used by the relevant resource. Do not invent
  resource-specific properties beginning with `_`.

## Rust implementation

- Initialize localization with `rust_i18n::i18n!("locales", fallback = "en-us");`. Define user-facing
  strings in `locales/en-us.toml` and reference them with `t!("section.key", variable = value)`.
- Add a `jsonrpc` subcommand that calls `dsc_lib_jsonrpc::serve` with a handler reusing the same
  operation functions as the command-line subcommands. See the [JSON-RPC reference](./jsonrpc.md#rust-server).
- Return `std::process::ExitCode` from `main`. Do not call `std::process::exit`, which bypasses
  cleanup and coverage collection.
- Define named `u8` exit constants matching the manifest, for example `EXIT_INVALID_INPUT`.
- Keep parsing and output handling at the executable boundary. Reuse existing helpers or define
  small `require_input`, `print_json`, and `write_error` helpers that return failures explicitly.
- Use `Result` in operation handlers. Do not use `unwrap()` or success-shaped defaults to hide
  parsing, native API, or serialization failures.
- Derive Serde types that match the schema. Use `rename_all = "camelCase"` for resource properties
  where applicable and explicit renames for canonical properties.
- Keep native APIs in a platform-gated module. Use RAII/`Drop` for OS handles and design for x64
  and ARM64. Preserve platform and security-context enforcement in preview paths.
- Use the repository's Clippy configuration and follow existing localization and error patterns
  for script resources rather than imposing Rust-specific helpers.

Example locale entries:

```toml
_version = 1

[main]
missingInput = "Missing --input argument"
invalidJson = "Invalid JSON input: %{error}"

[get]
failed = "Failed to retrieve the instance: %{error}"

[set]
failed = "Failed to update the instance: %{error}"
```

## Output and errors

Keep stdout exclusively for operation results. Write errors as JSON Lines to stderr, for example
`{"error":"<localized message>"}`, and warnings as `{"warn":"<localized message>"}`. Return nonzero
for invalid input and operational failures. Warnings alone do not change a successful exit code.

Do not interchange executable output and the DSC CLI's result wrapper:

| Operation / transport | Successful executable output |
|-----------------------|------------------------------|
| Command-line get | One JSON instance object |
| Command-line set with `return: "state"` | One JSON object containing final state |
| Command-line export | One compact JSON instance per line |
| JSON-RPC export | An array of instances in the protocol result |

For command-line export, a valid filter matching zero instances means exit `0` with **no instance
lines on stdout**. Do not emit `[]` or `{"updates":[]}` unless that is genuinely the schema of a
single exported instance. A resource whose instance is itself an aggregate object may return an
empty collection inside that object, but that still represents one instance.

Test, group, adapter, delete, and `stateAndDiff` responses have their own contracts. Read the
manifest and corresponding protocol documentation before implementing them.

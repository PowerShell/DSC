---
name: create-dsc-resource
description: |
    Create or extend a DSC resource in this repository, including its manifest, JSON-RPC interface, implementation, tests, and packaging. Use the JSON-RPC reference for every new resource and the what-if reference when adding native preview support.
---

# Create or extend a DSC resource

## Workflow

1. Inspect the nearest comparable resource, its `.project.data.json`, manifest, schema, source,
   tests, and packaging entries. Establish the resource type, supported platforms, identity fields,
   operations, and required privileges before writing code.
2. Implement the JSON-RPC interface in every new resource, following the
   [JSON-RPC reference](./jsonrpc.md). Action manifests are the exception because they don't
   support it. When extending an existing resource that already serves JSON-RPC, route new
   operations through it as well.
3. For a new Rust resource, read the [setup and implementation template](./resource-template.md)
   and serve the protocol with the shared `dsc-lib-jsonrpc` crate. For script resources, implement
   the protocol directly, follow the existing language-specific patterns, and apply the
   [PowerShell guidance](../../instructions/powershell.instructions.md) where applicable.
4. Keep the manifest, schema, and implementation consistent. Use optional fields only where the
   contract permits partial desired state; required identity fields still need validation.
   Localize user-facing Rust strings in `locales/en-us.toml` using `rust-i18n`'s `t!` macro.
5. When changing an existing resource, bump its version according to the behavior change: patch
   for compatible fixes, minor for compatible features, and major for breaking changes at `1.0.0`
   or later. Before `1.0.0`, breaking changes require a minor bump. Keep the implementation package,
   lockfile, manifests sharing that package's version, and documented versions synchronized.
6. Register build and packaging files as described below. Project discovery alone does not add a
   resource to released packages.
7. Add focused tests for the changed behavior, including JSON-RPC transport tests with resource
   reuse enabled and disabled. For native what-if changes, read the
   [what-if implementation and testing reference](./what-if.md).
8. Build and validate the selected project with the repository-root `./build.ps1`, and update
   directly related documentation using the [resource documentation skill](../create-resource-doc/SKILL.md).

## Packaging

Use the root `data.build.json` and the [build guide](../../instructions/instructions.md#resource-zip-packages)
as the authoritative packaging definitions:

- `.project.data.json` controls building and copying artifacts, not release inclusion.
- `PackageFiles` controls the DSC distribution. Put distribution manifests, scripts, and support
  files in the applicable `Windows`, `Linux`, or `macOS` lists. Shared files must be repeated in
  each supported platform list; unlike `CopyFiles` and `ResourcePackageFiles`, `PackageFiles`
  does not support an `All` list.
- `ResourcePackageFiles` defines separately distributed resource packages. Put implementation
  binaries and support files in `zipContents`, and individual resource manifests or source bundles
  in `manifests`. Generated individual manifests are under `resource-manifests/`.
- A separately packaged compiled executable belongs in `ResourcePackageFiles.<platform>.<package>.zipContents`,
  **not** in the platform's `PackageFiles` list, unless the build guide explicitly documents a
  bundled exception such as `process`. Keep its distribution manifests/support files as required
  by the existing package layout.
- A binary shipped directly with DSC instead belongs in the relevant `PackageFiles` list.
  Follow the closest existing resource's distribution model rather than adding every binary to both.
- Implementation ZIPs must not contain DSC manifests. Keep manifests beside the ZIP through the
  `manifests` entries, and never include test resources in release packages.

## Testing and validation

Follow the [Pester conventions](../../instructions/powershell-pester-5.instructions.md). Put
end-to-end tests under the resource's test directory and use existing operation-based file names.
Use isolated fixtures, platform/cmdlet/elevation skip guards, and complete cleanup.

Use complementary test layers, not a blanket rule for all tests:

- `dsc resource` tests exercise discovery, manifest arguments, schema validation, and result wrapping.
- `dsc config` tests exercise configuration-engine behavior, including pretesting and what-if.
- Direct executable tests pin the resource CLI/protocol contract where needed; they do not
  substitute for engine integration coverage.
- JSON-RPC tests drive the launcher directly and run engine integration with reuse on and off, as
  described in the [JSON-RPC reference](./jsonrpc.md#tests).

For example:

```powershell
$errorPath = Join-Path $TestDrive 'error.log'
$out = $json | dsc resource get -r $resourceType -f - 2>$errorPath
$LASTEXITCODE | Should -Be 0 -Because (Get-Content -Raw $errorPath)
$actualState = ($out | ConvertFrom-Json).actualState
```

That wrapper applies to get output, not every operation. Set, test, export, and configuration
results have different shapes; assert the documented contract for the invoked command. Cover
no-match export and malformed input when relevant, including exit codes and diagnostics.

Build and run selected tests:

```powershell
./build.ps1 -Project <resource_name> -Clippy -Test
```

For a fresh build that also needs the DSC CLI, build the CLI and resource first, then select only
the resource for testing:

```powershell
./build.ps1 -Project tree-sitter-dscexpression,dsc,<resource_name>
./build.ps1 -Project <resource_name> -SkipBuild -Test
```

Including `dsc` in the test selection also runs the CLI suites, which need additional test resources
such as `dscecho` and `dsctest` that this targeted build does not produce.
Keep architecture and release/debug selection consistent across build and test invocations. See
the [build guide](../../instructions/instructions.md) for additional filters and packaging commands.

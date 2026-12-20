# DSC Build and Test Instructions

This document provides comprehensive instructions for building and testing the DSC (Desired State Configuration) v3 project. These instructions are intended for contributors and maintainers to validate changes before submitting pull requests.

## Table of Contents

- [Prerequisites](#prerequisites)
- [Quick Start](#quick-start)
- [Building the Project](#building-the-project)
- [Running Tests](#running-tests)
- [Linting](#linting)
- [Creating Packages](#creating-packages)
- [CI/CD Workflows](#cicd-workflows)
- [Troubleshooting](#troubleshooting)

## Prerequisites

The DSC project is built using Rust and PowerShell. The build system automatically installs most dependencies, but you need the following installed on your system:

### Required

1. **PowerShell**: Version 7.2 or later (cross-platform)
   - Download from: <https://github.com/PowerShell/PowerShell>
   - The build script is invoked with `pwsh`

2. **Rust**: Latest stable version
   - The build script can install/update Rust automatically
   - Manual installation: <https://rustup.rs/>

### Automatically Installed by Build Script

The `build.ps1` script automatically installs or verifies the following dependencies:

- **Clippy**: Rust linting tool (when using `-Clippy` flag)
- **Node.js**: Required for tree-sitter grammar generation
- **tree-sitter**: For parsing DSC expression grammars
- **Windows C++ Build Tools**: For Windows builds (when needed)

### Platform-Specific Requirements

#### Windows

- Visual Studio 2019 or later with C++ build tools (automatically checked)
- MakeAppx.exe (for creating MSIX packages)

#### Linux

- GCC or Clang
- Standard development tools (make, pkg-config)

#### macOS

- Xcode Command Line Tools

## Quick Start

For a quick build and test on your current platform:

```powershell
# Build the project in debug mode
./build.ps1

# Build with linting (recommended)
./build.ps1 -Clippy

# Build and run all tests
./build.ps1 -Clippy -Test

# Build in release mode (optimized)
./build.ps1 -Release
```

## Building the Project

The main build script is `build.ps1`, which orchestrates the entire build process. Always use
`./build.ps1` from the repository root to build or compile the project. Do not invoke Cargo
directly for build validation, including `cargo build` or `cargo check`. For targeted builds,
use `./build.ps1 -Project <project-name>`.

### Basic Build

```powershell
# Debug build (default)
./build.ps1

# Release build (optimized, slower compile time)
./build.ps1 -Release
```

### Build with Linting

It's recommended to lint before building to catch issues early:

```powershell
# Build with Clippy linting
./build.ps1 -Clippy

# Build release version with linting
./build.ps1 -Clippy -Release
```

### Cross-Platform Builds

Build for a specific architecture:

```powershell
# Windows on ARM
./build.ps1 -Architecture aarch64-pc-windows-msvc

# Windows on x64
./build.ps1 -Architecture x86_64-pc-windows-msvc

# macOS on ARM (Apple Silicon)
./build.ps1 -Architecture aarch64-apple-darwin

# macOS on x64 (Intel)
./build.ps1 -Architecture x86_64-apple-darwin

# Linux on ARM with glibc
./build.ps1 -Architecture aarch64-unknown-linux-gnu

# Linux on x64 with glibc
./build.ps1 -Architecture x86_64-unknown-linux-gnu

# Linux on x64 with musl (static linking)
./build.ps1 -Architecture x86_64-unknown-linux-musl
```

### Build Specific Projects

```powershell
# Build only specific projects
./build.ps1 -Project tree-sitter-dscexpression,dsc,y2j
```

Include `tree-sitter-dscexpression` for a fresh targeted CLI build so the build script generates
the grammar bindings before compiling `dsc`.

### Clean Build

```powershell
# Clean and rebuild
./build.ps1 -Clean
```

### Skip Build (Useful for Testing Only)

```powershell
# Skip building, only run tests
./build.ps1 -SkipBuild -Test
```

### Build Artifacts

After a successful build, artifacts are located in:

- `bin/`: Compiled binaries and executables
- `target/`: Rust build artifacts (debug or release)

Keep `-Release` and `-Architecture` consistent when building and then testing with `-SkipBuild`.
Without `-Release`, the test invocation uses debug artifacts instead of the release build.

## Running Tests

The DSC project includes two types of tests:

1. **Rust Tests**: Unit and integration tests written in Rust
2. **Pester Tests**: End-to-end tests written in PowerShell using Pester framework

### Run All Tests

```powershell
# Build and run all tests
./build.ps1 -Test

# Run all tests with linting
./build.ps1 -Clippy -Test
```

### Run Only Rust Tests

```powershell
# Build and run Rust tests only
./build.ps1 -Test -ExcludePesterTests

# Skip build, run Rust tests only
./build.ps1 -SkipBuild -Test -ExcludePesterTests
```

### Run Only Pester Tests

```powershell
# Build and run Pester tests only
./build.ps1 -Test -ExcludeRustTests

# Skip build, run Pester tests only
./build.ps1 -SkipBuild -Test -ExcludeRustTests
```

### Run Specific Pester Test Groups

Pester tests are organized into groups:
Selections containing no `*.tests.ps1` files skip Pester, including Rust-only projects and the
grammar group. Runs containing test files still require an overall passing Pester result;
discovery, setup, and teardown failures remain fatal.

```powershell
# Run tests for DSC CLI
./build.ps1 -SkipBuild -Test -ExcludeRustTests -PesterTestGroup dsc

# Run tests for adapters
./build.ps1 -SkipBuild -Test -ExcludeRustTests -PesterTestGroup adapters

# Run tests for extensions
./build.ps1 -SkipBuild -Test -ExcludeRustTests -PesterTestGroup extensions

# Run tests for resources
./build.ps1 -SkipBuild -Test -ExcludeRustTests -PesterTestGroup resources

# Run tests for grammars
./build.ps1 -SkipBuild -Test -ExcludeRustTests -PesterTestGroup grammars

# Run multiple test groups
./build.ps1 -SkipBuild -Test -ExcludeRustTests -PesterTestGroup dsc,resources

# Run build-helper and tooling tests
./build.ps1 -SkipBuild -Test -ExcludeRustTests -PesterTestGroup tests
```

Use `-Project <project-name>` with `-Test` to limit both Rust and Pester tests to selected projects.
For Rust tests, `-RustTestFilter <test-name>` further narrows the test selection.
Use `-PesterExcludePath <path-pattern>` to exclude unrelated Pester files.

### Check Repository Guidance

Instructions and skills have a lightweight check that does not compile DSC:

```powershell
pwsh -NoProfile -File ./.github/scripts/Test-RepositoryGuidance.ps1
```

The check requires the existing `YaYaml` module. It validates skill metadata, local
Markdown link targets outside code fences, and review-area routing. External URLs and fragments
are not checked. Keep review path patterns only in each area file's `applyTo` frontmatter.

The `guidance.yml` workflow runs this check and its focused Pester regression tests independently
of Rust builds. To run only those tooling tests locally with Pester 5:

```powershell
Invoke-Pester -Path ./tests/repository_guidance.tests.ps1
```

### Test Documentation

```powershell
# Generate and test Rust documentation
./build.ps1 -RustDocs
./build.ps1 -SkipBuild -RustDocs -Test -ExcludeRustTests -ExcludePesterTests
```

## Linting

### Clippy (Rust Linter)

Clippy is the recommended linter for Rust code:

```powershell
# Lint and build
./build.ps1 -Clippy
```

Do not use `-SkipBuild -Clippy` as lint validation: it installs prerequisites but skips the
compilation block that invokes Clippy. Use `-Project <project-name>` to narrow linting and building.

Clippy checks are enforced in CI and must pass before merging pull requests.

### Security Audit

The build script's `-Audit` switch runs `cargo audit fix` before building. It is a **mutating
repair operation**, not a read-only vulnerability check, and can update dependency files:

```powershell
./build.ps1 -Audit
```

Run it only when dependency remediation is intended, inspect the resulting diff, and rerun
validation for any updated dependencies. Do not include it in routine read-only validation.

## Creating Packages

The build script can create distribution packages for different platforms.

### Prerequisites for Packaging

For distribution packages (`-PackageType`), you must specify a specific architecture (not `current`).
Individual resource packages (`-CreateResourcePackages`) also support `current`.

### Package Types

#### Windows Packages

```powershell
# Create MSIX package (Windows only)
./build.ps1 -PackageType msix -Architecture x86_64-pc-windows-msvc -Release

# Create MSIX private package
./build.ps1 -PackageType msix-private -Architecture x86_64-pc-windows-msvc -Release

# Create MSIX bundle (builds both x64 and ARM64)
./build.ps1 -PackageType msixbundle -Release

# Create ZIP package
./build.ps1 -PackageType zip -Architecture x86_64-pc-windows-msvc -Release
```

> Debug builds will package unsigned and so can be installed in developer mode.

#### Linux/macOS Packages

```powershell
# Create tar.gz package for Linux
./build.ps1 -PackageType tgz -Architecture x86_64-unknown-linux-gnu -Release

# Create tar.gz package for macOS
./build.ps1 -PackageType tgz -Architecture aarch64-apple-darwin -Release
```

### Get Package Version

```powershell
# Get the current version from Cargo.toml
./build.ps1 -GetPackageVersion
```

### Resource ZIP Packages

After building the resources, create individual resource ZIPs from the existing artifacts:

```powershell
./build.ps1 -CreateResourcePackages
./build.ps1 -CreateResourcePackages -Architecture x86_64-pc-windows-msvc -Release
```

Like `-PackageType`, `-CreateResourcePackages` skips compilation. Build release artifacts for the
same architecture first. Packages are written to `resource-packages/<package-name>/` under the
release output directory (for example, `bin/release/resource-packages/` for `current`).
Each package folder contains its ZIP and the corresponding individual resource manifests.

`ResourcePackageFiles` in `data.build.json` lists each package's files relative to the build output.
Each package has `zipContents` and `manifests` arrays. Only `zipContents` files are included in ZIPs;
files listed in `manifests` are required and copied beside the ZIP, not inside it.
JSON manifest bundles are decomposed into individual resource and adapted-resource manifests;
actions and extensions are excluded. Standalone JSON and YAML manifests are copied unchanged,
with source directory prefixes removed. Source files and distribution bundles are preserved.
Ordinary manifest exports validate DSC's Unicode word-character type grammar, including dotted
namespace segments. OCI filename restrictions apply during publication preflight, not ordinary builds.
Generated names that collide across resource types or versions receive a deterministic SHA-256
identity suffix; repeated identities fail before generated files are written.
An incremental version change for a single exported type refreshes its stable basename, so
package definitions select the current manifest. Intentional multi-version bundles retain distinct files.
The `All` section is combined with the target's `Linux`, `macOS`, or `Windows` section. Entries with
the same package name are merged into one ZIP, and nested file paths are preserved. Extensionless
executable names receive `.exe` for Windows targets; configured `.exe` suffixes are removed for Unix targets.
Unix ZIP entries record the source read/write/execute mode bits. When creating a Unix-target ZIP
on Windows, extensionless binaries and files in `PackageFiles.Executable` receive mode `0755`,
and other files receive `0644`. Unix-target ZIPs use the Unix creator ID so ZIP readers honor
these modes regardless of the packaging host.
Package names use the resource type
with `/` replaced by `.`, and become the ZIP filenames. Related resources can share a package:
Registry and RegistryList use `Microsoft.Windows.Registry.zip`, and the three DISM resources use
`Microsoft.Windows.DISM.zip`. Test resources must not be included. Missing files fail packaging.
The complete ZIP and manifest set is staged on the output filesystem before replacing a package
directory. Failed replacement restores the previous package; failed rollback retains and reports
its backup location instead of deleting recovery data.

Separately packaged compiled executables are excluded from the platform's `PackageFiles` list.
The `process` executable is also bundled with DSC alongside `process.dsc.manifests.json`.
Resource manifests, scripts, and support files remain in the distribution lists.

To publish a resource package to the OCI registry, install Azure CLI and ORAS, sign in with
`az login`, then run:

```powershell
Import-Module .\packaging\oci\DSCOras.psm1
Publish-Artifact -PackageName Microsoft.Windows.Registry
Publish-Artifact -PackageName Microsoft.Windows.Registry -Platforms windows-amd64, windows-arm64

# Publish previously prepared packages without build metadata or rebuilding.
Publish-Artifact -Path .\bin\release\resource-packages -Platform windows-arm64
# Or publish just one package.
Publish-Artifact -Path .\bin\release\resource-packages\Microsoft.Windows.Registry -Platform windows-arm64
# Combine prepared platforms into one resource-version index.
Publish-Artifact -Path .\windows-packages, .\linux-packages -Platform windows-arm64, linux-amd64
```

The default uses current host release artifacts. Explicit platforms use their architecture-specific
release build directories. The module obtains an ACR token with `az acr login --expose-token` and passes it
to `oras login --password-stdin`. Each resource is published with a separate JSON manifest, a shared implementation
ZIP, and a `resourceName-version` OCI index. Normal builds preserve distribution bundles and also
generate individual JSON files under `bin/<target>/<configuration>/resource-manifests` (or
`bin/<configuration>/resource-manifests` for the current target). `ResourcePackageFiles.manifests`
selects these individual files or source JSON bundles. Resource packaging copies or decomposes
them into the package folder, keeping File Content separate from Windows-only ACL publication.
Adapted resources retain the `.dsc.adaptedResource.json` suffix through generation, publication,
and acquisition so DSC selects the adapted-resource loader instead of the command-resource loader.
Build publication accepts platforms from different operating systems and combines `All` with each
target OS's own definitions. Every requested OS is checked before any package preparation.
The `Path` parameter set pairs `Path` and `Platform` arrays positionally, with equal counts;
each platform applies to all packages in its corresponding directory. Single-path calls are unchanged.
Both modes can assemble the complete cross-OS platform set in one invocation before replacing an index.
Each package subfolder must contain exactly one ZIP, whose filename determines the package
repository, and its individual manifests. The module does not import build helpers or read
`data.build.json` in this parameter set. Both parameter sets publish each manifest separately
with its package's shared ZIP, retaining discovery annotations and platform indexes.
Platform input is normalized to lowercase before tags, identity keys, and OCI descriptors are built.
Prepared inputs are never modified: child-manifest exports and index documents use owned staging directories.
Index tags use `<slug>-<version>`, while child tags use `<slug>-<version>_<platform>`.
The underscore keeps platform children distinct from valid semantic-version prerelease indexes.
Version and tag keys are case-sensitive, including prereleases such as `1.0.0-RC` and `1.0.0-rc`.
Prepared publication inputs must already be decomposed. Invalid semantic versions, duplicate
resource identities, unsupported generated manifest filenames, and incomplete packages fail before
authenticating or uploading. Preflight opens each ZIP, reads its entries, and rejects DSC manifest files
using the same restrictions as acquisition.
Both operations limit archives to 4,096 entries, 256 MiB expanded per entry, and 1 GiB expanded
in total. All declared sizes are checked before decompressing any entry. Bounded streaming
also verifies actual sizes and rejects lengths that disagree with ZIP metadata before extraction.
Entry CRC32 checks are verified explicitly, including on runtimes that silently truncate entry reads.
YAML inputs must describe a single resource and require `ConvertFrom-Yaml`. Existing packages are not deleted.
After authentication and before any upload, publication reads the repository catalog, tags, and
matching indexes across resource-package repositories. An existing target tag must be a DSC resource
index with the same full resource type and exact version before replacement. Catalog, tag, and manifest read permissions are required;
read failures are not treated as absent tags. Concurrent publishers still require external coordination.
Publication rejects a resource/version/platform already advertised in another package, while
allowing same-package updates and non-overlapping platforms.

Use `Find-Artifact` to discover a resource by its full type, including resources in shared packages:

```powershell
Find-Artifact -ResourceType Microsoft.Windows/RegistryList
Find-Artifact -ResourceType Microsoft.Windows/RegistryList -Version 1.0.0 -Platform windows-arm64
```

Discovery uses existing ORAS registry credentials and returns metadata for each matching version
and platform, including digest-pinned references. It does not download resource files. Omit `Version`
or `Platform` to return all available matches. Registry failures terminate discovery.
Tag deduplication and exact version filtering preserve case-distinct prereleases.
Resource-list table fields (`ResourceType`, `Kind`, `Version`, `Capabilities`, `RequireAdapter`,
and `Description`) come from OCI annotations, with platform descriptor annotations overriding
index defaults. Capabilities are encoded as a JSON array inside the string-valued
`com.microsoft.dsc.capabilities` annotation; `com.microsoft.dsc.require-adapter` identifies the
required adapter and `org.opencontainers.image.description` carries the description.
Discovery does not fetch child manifests or file layers to obtain these fields.

Use `Get-Artifact` to download and expand a resource package:

```powershell
Get-Artifact -ResourceType Microsoft.Windows/RegistryList
Get-Artifact -ResourceType Microsoft.Windows/RegistryList -Version 1.0.0 -Platform windows-arm64
```

By default, downloads the latest stable semantic version for the current host platform; an explicit
version can select a prerelease. Returns metadata with the cache directory `Path` and `ManifestPath`.
The cache root is `$env:LOCALAPPDATA\dsc\resourceCache` on Windows and `$HOME/.dsc/resourceCache`
on non-Windows systems. ZIPs are expanded into `<package-name>/<package-version>`, with the package
name taken from the ZIP without its extension, such as `Microsoft.Windows.Registry/1.0.0`.
The ZIP stem must match the repository's package name case-insensitively before any cache access.
Implementation ZIPs must not contain resource, adapted-resource, config-resource, bundle, action,
or extension manifests in JSON or YAML, including nested files; such files are rejected before extraction or cache reuse.
The individual resource manifest is placed in that same version folder, and multiple versions coexist.
Its filename must use the requested resource's lowercase slug. The suffix must match the JSON
manifest's `requireAdapter` status: adapted resources use `.dsc.adaptedResource.json`; others use
`.dsc.resource.json`. Full type, exact version, and filename are validated before both cache reuse
and installation, preventing a resource from overwriting a sibling manifest.
Each resource manifest layer is limited to 1 MiB, and each compressed ZIP layer to 256 MiB.
Oversized descriptors fail before any cache access or blob download. Transfers use ORAS binary stdout
and a bounded file writer; a transfer exceeding its declared size is terminated before excess bytes
reach disk. Digest and exact size verification still apply after a successful transfer.
Publication checks those layer limits before authentication or upload.
Downloads are digest-verified and staged before installation. Matching packages are reused, including
shared ZIPs; switching platform or ZIP replaces only the selected version's contents. `-WhatIf` skips
downloads and cache changes. A per-package/version cross-process lock covers cache validation,
installation, and rollback. Even reused packages are copied to staging before manifest and metadata
updates, so a failed update preserves the previous live installation.
Locks use a global named mutex on every platform to coordinate separate shell sessions.
Cache path identities are case-folded on every platform to cover case-insensitive volumes and
conservatively serialize case-distinct paths on Unix.
If case-distinct versions address the same directory, acquisition rejects the conflicting exact
version under the lock without replacing the existing installation.
Unix acquisition restores the ZIP's read/write/execute modes in staging and records them in
`UnixFileModes` cache metadata. Missing mode metadata or changed permissions triggers repair.
Set-user-ID, set-group-ID, and sticky bits are not restored.
Repairing missing implementation files for the same ZIP, version, and platform retains
hash-validated sibling manifests and their digest entries; missing or corrupted siblings are
reported and discarded. Platform or ZIP changes do not preserve the previous manifests.

## CI/CD Workflows

The project uses GitHub Actions for continuous integration. Workflows are defined in `.github/workflows/`.

### Main Workflow: rust.yml

The `rust.yml` workflow runs on every push and pull request to `main` and `release/*` branches.

#### Workflow Jobs

1. **docs**: Generates and tests Rust documentation on all platforms (Ubuntu, macOS, Windows)
   - Installs prerequisites with Clippy
   - Generates Rust documentation
   - Tests documentation examples

2. **linux-build**: Builds on Ubuntu
   - Installs prerequisites
   - Builds with Clippy linting
   - Runs Rust tests
   - Uploads build artifacts

3. **linux-pester**: Runs Pester tests on Ubuntu (depends on linux-build)
   - Matrix strategy for test groups: dsc, adapters, extensions, resources, tests
   - Downloads build artifacts
   - Runs specific test groups

4. **macos-build**: Builds on macOS
   - Same steps as linux-build

5. **macos-pester**: Runs Pester tests on macOS (depends on macos-build)
   - Same matrix strategy as linux-pester

6. **windows-build**: Builds on Windows
   - Same steps as linux-build

7. **windows-pester**: Runs Pester tests on Windows (depends on windows-build)
   - Same matrix strategy as linux-pester

#### Simulating CI Locally

To simulate the CI workflow locally:

```powershell
# Install prerequisites and build with Clippy (matches CI)
./build.ps1 -Clippy -Verbose

# Run Rust tests (matches CI)
./build.ps1 -SkipBuild -Test -ExcludePesterTests -Verbose

# Run Pester tests for a specific group (matches CI)
./build.ps1 -SkipBuild -Test -ExcludeRustTests -PesterTestGroup dsc -Verbose

# Test documentation (matches CI docs job)
./build.ps1 -RustDocs -Verbose
./build.ps1 -SkipBuild -RustDocs -Test -ExcludeRustTests -ExcludePesterTests -Verbose
```

### Winget Workflow: winget.yml

The `winget.yml` workflow publishes releases to Windows Package Manager (WinGet):

- Triggered on release publication or manual workflow dispatch
- Only processes stable releases (not pre-releases)
- Creates WinGet package submission

## Troubleshooting

### Common Issues

#### Rust Not Found

If Rust is not installed:

```powershell
# The build script will attempt to install Rust automatically
# Or manually install from: https://rustup.rs/
```

#### Build Fails on Windows

Ensure Visual Studio C++ build tools are installed:

```powershell
# The build script checks and provides guidance
./build.ps1 -Verbose
```

#### Tests Fail

Check that the build completed successfully:

```powershell
# Ensure clean build before testing
./build.ps1 -Clean
./build.ps1 -Clippy -Test
```

#### Node.js or tree-sitter Missing

The build script automatically installs these. If issues persist:

```powershell
# Re-run with verbose output
./build.ps1 -Verbose
```

### Build Script Parameters Reference

| Parameter | Type | Description |
|-----------|------|-------------|
| `-Release` | Switch | Build with release optimizations (slower compile, faster runtime) |
| `-Architecture` | String | Target architecture (current, aarch64-pc-windows-msvc, x86_64-pc-windows-msvc, aarch64-apple-darwin, x86_64-apple-darwin, aarch64-unknown-linux-gnu, aarch64-unknown-linux-musl, x86_64-unknown-linux-gnu, x86_64-unknown-linux-musl) |
| `-Clippy` | Switch | Lint Rust code with Clippy before building |
| `-SkipBuild` | Switch | Skip building (useful for testing only) |
| `-Test` | Switch | Run tests after building |
| `-GetPackageVersion` | Switch | Output current package version |
| `-PackageType` | String | Create package (deb, msix, msix-private, msixbundle, rpm, tgz, zip) |
| `-CreateResourcePackages` | Switch | Create resource package folders with implementation ZIPs and individual manifests from existing release artifacts |
| `-Project` | String[] | Build specific projects only |
| `-ExcludeRustTests` | Switch | Skip Rust tests (use with -Test) |
| `-RustTestFilter` | String | Run Rust tests matching a test-name filter |
| `-ExcludePesterTests` | Switch | Skip Pester tests (use with -Test) |
| `-PesterTestGroup` | String[] | Run specific Pester test groups (dsc, adapters, extensions, grammars, resources, tests) |
| `-PesterExcludePath` | String[] | Exclude matching Pester test paths |
| `-SkipLinkCheck` | Switch | Skip Windows C++ link tools check |
| `-UseX64MakeAppx` | Switch | Use x64 version of MakeAppx.exe |
| `-UseCFS` | Switch | Use Component Framework Service |
| `-UpdateLockFile` | Switch | Update Cargo.lock file |
| `-Audit` | Switch | Run `cargo audit fix` before building; may modify dependency files |
| `-Clean` | Switch | Clean build artifacts before building |
| `-CacheRustBuild` | Switch | Cache Rust build artifacts |
| `-RustDocs` | Switch | Generate Rust documentation |
| `-Quiet` | Switch | Suppress verbose output |

### Verbose Output

For detailed build information:

```powershell
./build.ps1 -Verbose
```

### Getting Help

- Review error messages from the build script
- Check GitHub Issues: <https://github.com/PowerShell/DSC/issues>
- See CONTRIBUTING.md for contribution guidelines

## Validating Changes

Before submitting a pull request, run the smallest build and test selection that covers the
change. Use `-Project`, `-RustTestFilter`, and Pester selections where applicable. Documentation-only
changes do not require a Rust build; instruction and skill changes use the guidance check above.
For broad release validation, keep the same build profile throughout:

```powershell
# 1. Clean build with linting
./build.ps1 -Clean -Clippy -Release

# 2. Run all tests
./build.ps1 -SkipBuild -Test -Release

# 3. Generate and test Rust documentation when relevant
./build.ps1 -RustDocs -Release
./build.ps1 -SkipBuild -RustDocs -Test -ExcludeRustTests -ExcludePesterTests -Release
```

This ensures your changes:

- Build successfully with optimizations
- Pass all linting checks
- Pass all tests
- Have valid documentation

## Additional Resources

- **Main README**: [README.md](../../README.md)
- **Contributing Guide**: [CONTRIBUTING.md](../../CONTRIBUTING.md)
- **Documentation**: [docs/](../../docs/)
- **Build Helper Module**: [helpers.build.psm1](../../helpers.build.psm1)
- **Build Script**: [build.ps1](../../build.ps1), including `rpm` and `deb` packaging.

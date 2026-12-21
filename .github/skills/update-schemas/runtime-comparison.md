# Compare a schema with a DSC runtime

Start with the [behavioral verdict][01]. This probe asks one question: does DSC discover this
document as a configuration resource, and does each selected schema accept the same document?
Discovery does not run the resource or prove its operations work.

## Select and confirm the executable

If the user supplies a binary, generate a receipt for **that file**. Do not execute it, guess its
revision from a nearby checkout, or silently use `dsc` from `PATH`. If no suitable binary is
available, offer these routes and wait for the user to select and authorize one:

- **Current checkout:** identify the worktree and commit. Disclose local changes that would go
  into the build. Use the root build script (`.\build.ps1 -Project dsc` on Windows). Identify it
  as a working-tree build if its inputs differ from the commit.
- **Latest upstream main:** check the live remote and link the exact commit before acquiring
  anything. Prefer an official build artifact for that commit if available. Otherwise offer to
  build the pinned revision in an isolated checkout.
- **Specific revision:** resolve the requested tag or revision to a full commit and show its
  link. Obtain a matching official artifact or build from an isolated checkout at that commit.

Explain the proposed fetch, download, extraction, build, and any prerequisite installations before
acting. Do not change branches in the user's working tree. For an artifact, verify its repository
and source revision and check the archive digest against trusted release or CI metadata **before**
extracting the executable. The [release fixture downloader][02] is for archive inspection; its
receipt does not pin an extracted executable.

From the skill's tools directory, run [New-DscSchemaRuntimeReceipt.ps1][03]. For example:

```powershell
$receiptParams = @{
    Executable = 'C:\review\dsc.exe'
    Destination = 'C:\review\runtime.json'
}
& '.\New-DscSchemaRuntimeReceipt.ps1' @receiptParams
```

For a known origin, supply `-Source` and `-Revision`; for a verified archive also supply
`-ArchiveSha256`. These record evidence you supply, not a certification by the helper. An unknown
origin is fine for a binary-pinned comparison; do not describe it as a particular upstream build.
Show the user the executable path and SHA-256, source details, receipt path and receipt SHA-256.
Ask them to confirm this receipt **for the proposed discovery comparison**. Supplying a path or
approving a download is not that confirmation. If the receipt or executable changes, stop and
confirm a new receipt. Do not read a fresh digest into the command in place of the confirmed one.

## Run a discovery comparison

Use reviewed, non-sensitive fixtures. Each case has an ID and either `instance` (the complete
document) or `instancePath` (a JSON or YAML file relative to the case file):

```yaml
cases:
  - id: shipped-greeting
    instancePath: greeting.dsc.configResource.yaml
```

Pass the confirmed receipt digest and one or more local schema sets to
[Compare-DscSchemaRuntime.ps1][04]. Use `Source`, `Canonical`, `Bundle`, or `EditorBundle` to
select the configuration-resource schema in that set, as for the [offline case evaluator][05].
The [starter cases][06] exercise matching types, a runtime-only mismatch, and missing public state.

```powershell
$comparisonParams = @{
    ReceiptFile = 'C:\review\runtime.json'
    ConfirmedReceiptSha256 = $confirmedDigest
    CaseFile = '.\cases\runtime-config-resource.yaml'
    SchemaSet = @{Name='candidate'; Root='C:\review\schemas\src'; Form='Source'}
}
& '.\Compare-DscSchemaRuntime.ps1' @comparisonParams
```

The helper freezes each instance as JSON and uses the same bytes on both sides. It launches only
the confirmed executable, with a restricted discovery path containing the fixture and a known-good
control. It never requests `get`, `set`, or a command from a case. Use a trusted test environment:
a temporary directory is not a security sandbox. The helper does not download tools, install
dependencies, or change terminal permissions.

`Agree` and `Disagree` compare observed acceptance, not correctness. A missing control, timeout,
unusable listing, or missing fixture-specific diagnostic is `NotTested` / `NoComparison`. Rejection
requires a loader warning following the trace for this fixture. Unsupported versions, localized
messages, or settings that suppress that evidence may leave the result inconclusive. An invalid
receipt or an evaluator failure is an error, not a negative instance. Report automated permission
decisions separately from human approvals when measuring the command.

[01]: contracts.md#report-the-behavioral-verdict
[02]: tools/Save-DscSchemaFixture.ps1
[03]: tools/New-DscSchemaRuntimeReceipt.ps1
[04]: tools/Compare-DscSchemaRuntime.ps1
[05]: tools/Test-DscSchemaCase.ps1
[06]: tools/cases/runtime-config-resource.yaml

# Validate and publish one release

The [publisher][01] reads YAML, replaces placeholders such as `<VERSION>`, and writes the outputs
listed in its [configuration][02]. A **canonical** file can refer to other documents. An ordinary
**bundle** embeds its dependencies. The **VS Code bundle** also carries editor annotations and
rewrites references for the editor. Validating only one form, or only checking that the files parse
as JSON, misses real failures.

## Plan a backport

A backport is a new stable patch for a maintained minor line. A backfill supplies schemas for a
release that already shipped. If a backport publication was missed, apply both workflows.

1. **Reconstruct the inputs.** Pin the target tag and the preceding stable tag on that minor line.
   Start from the predecessor's reviewed schema sources and bundle inventory in an isolated
   worktree or snapshot. Compare the tagged implementations to identify what was backported.
   Restore, move, or omit source files and references as needed to match the target. Leave the
   newer line's tracked sources and publisher configuration untouched.
2. **Verify the preview.** Set the isolated pin to the exact patch version. Record the input and
   publisher revisions, validate the full inventory, and test a fixture from the target tag. Where
   the lines diverge, check that a later-minor feature is absent unless the target implements it.
   Use the same reviewed inputs for eligible aliases, changing only the isolated version pin.
3. **Choose the destinations.** Use stable DSC CLI versions, ordered numerically, not the order
   of release dates or the list of schema folders. Exclude prereleases.

   - **Exact patch:** Always generate `schemas/vM.m.p`, even if validation did not change.
     If the exact folder already exists, stop rather than overwrite it.
   - **Minor alias:** Regenerate the existing `schemas/vM.m` only if `p` is the highest stable
     patch of `M.m`. Otherwise leave it untouched.
   - **Major alias:** Regenerate `schemas/vM` only if `M.m.p` is the highest stable version in
     major `M`. A higher stable minor in `M` rules it out; a higher major by itself does not.

Report the planned and skipped destinations and the versions that justify them. Recheck alias
eligibility before each write. If eligibility is unclear or an expected alias is missing, raise
that decision separately. Keep the usual approval stops for the folders being published.

For example, suppose `v3.3.0` is the highest stable v3 release and both aliases already exist.
If a new `v3.2.4` is the highest stable `3.2` patch, publish `v3.2.4` and regenerate `v3.2`;
leave `v3` untouched. If backfilling `v3.2.4` after `v3.2.5` has shipped, publish only `v3.2.4`.

## Publication commit sequence

Strongly prefer a regular merge, not a squash merge, for PRs that prepare schema release sources
or generate or regenerate version folders. If squash merging is customary, request a regular
merge explicitly in the PR description. A squash preserves the final files, but can leave earlier
releases' authored sources, configuration, and publisher revisions out of the target branch's
history. Those are the inputs a maintainer needs to reproduce a release or prepare a backport.

Use this sequence for each stable release, not for routine source maintenance between releases.
Review and validate each step before committing it. Use the [release commit message templates][03]
for subjects and bodies:

1. **Release sources and configuration.**

   Commit the authored schemas, release-specific selectors, and changes to
   `schemas/schemas.config.yaml` together. The exact version pin and bundle inventory define what to
   publish. Keep publisher code and generated files out of this commit.

1. **Publisher code, if needed.**

   Commit changes to how `schemas/build.ps1` produces the outputs after the release inputs are in
   place. Build an isolated preview from those committed inputs and publisher before committing
   generated files. Do not create empty commits.

1. **Patch folder.**

   Commit only newly generated files under `schemas/v<major>.<minor>.<patch>/`.

1. **Minor alias.**

   Commit only changes under `schemas/v<major>.<minor>/` required to match the verified minor alias
   inventory.

1. **Major alias.**

   Commit only changes under `schemas/v<major>/` required to match the verified major alias
   inventory.

1. **Release notes.**

   Commit only `schemas/updates/v<major>.<minor>.<patch>.md`. Draft and review the notes before the
   preview; keep their commit separate from the generated folders.

Before each commit, inspect `git diff --cached --name-status` without a path filter. For a generated
commit, every staged path must be in the one intended folder; for a new patch folder, every entry
must be an addition. Do not include release notes or tooling edits in generated commits. A backfill
repeats this sequence per missing stable release, not once for the whole batch.

For a backfill, check the entire source inventory, parent properties and references, and bundle
configuration against the tagged implementation. An earlier backfill is comparison evidence, not the
specification. For each later feature temporarily removed, cite the tagged evidence, verify its
absence in the earlier release, and check its restoration in the form supported by the first release
that implements it. Compare a clean build's complete inventory and contents with the expected
publication; checking only files that exist on both sides misses stale outputs. If an alias file
must be deleted, identify its path, explain why the release excludes it, and obtain approval for
that deletion in the alias commit. Do not remove historical patch files or roll back an alias that
belongs to a newer stable release.

## Build a preview without touching published files

Before building, run [Test-DscSchemaInventory.ps1][04] against the directory containing `src` and
`schemas.config.yaml`. From the repository root, compare the v3.2.1 source inventory with v3.2.0:

```powershell
$inventoryParams = @{
    SchemaRoot        = '.\schemas'
    Revision          = '9f2ca978'
    ReferenceRevision = '9f2ca978^'
    ExpectedVersion   = 'v3.2.1'
}
& '.\.github\skills\update-schemas\tools\Test-DscSchemaInventory.ps1' @inventoryParams
```

`-ReferenceRevision` checks source **paths** against a local commit; it does not compare the
contents of either the config or the sources. Add `-ExpectedVersion` to assert the pin. The check
requires each configured release root to exist exactly once, with `Json` and `JsonVSCode` in that
order. It reports collisions and the expected canonical and bundle file counts.

After building, pass the **version folder itself** as `-VersionDirectory` to check for missing or
extra files. Use `-Revision` to derive the config and source inventory from a historical commit
rather than today's working tree. This also works for a minor or major alias: supply the inputs for
the intended release and the actual alias folder. `Outcome` is `Passed` or `Failed`; `Findings`
names offending paths. A missing input throws. Matching paths do not establish that IDs, references,
examples, or file contents are correct; run the checks below separately.

For the build itself, run [New-DscSchemaPreview.ps1][05] against the reviewed working inputs. Pass
`-SessionDirectory` to keep the preview with the session; omit it to use the temporary directory.
Each run creates a new child and leaves earlier previews intact.

```powershell
$previewParams = @{
    SchemaRoot = 'C:\code\dsc\dsc-schema-replay\schemas'
    ExpectedVersion = 'v3.3.0'
}
$preview = & '.\.github\skills\update-schemas\tools\New-DscSchemaPreview.ps1' @previewParams
```

The command checks the copied pin and bundle configuration, runs the **copied publisher** in a fresh
PowerShell process, and checks its output inventory. A mismatch throws with the preview's location.
Use `InputDirectory` for the frozen inputs and `VersionDirectory` for checks on generated files; a
successful build does not replace content or compatibility checks.

Run [Test-DscSchemaPreview.ps1][06] with `-PreviewDirectory` and `-ExpectedVersion` for the offline
content check. Add `-ComparisonDirectory` (another build's version folder) to compare bytes. To test
behavior, pass a `-CasePlan` with `expectationSet`, `expectedEvaluations`, and `caseFiles` relative
to the plan. It uses the original authored instance cases, projecting each `Source` root onto the
canonical and both configured bundle paths. Do not use a previous preview's transformed cases or
result reports as inputs.

For example, a plan for one original case with one schema check, evaluated in all three forms:

```yaml
expectationSet: replay
expectedEvaluations: 3
caseFiles:
  - manifest.cases.yaml
```

For the portable-package comparison, run [Save-DscSchemaFixture.ps1][07] separately with
`-RepositoryRoot`, `-Version`, and a fresh `-Destination`. This is the network step: it archives the
local tag, downloads the six official portable assets, and verifies their SHA-256 digests and sizes.
Pass that directory as `-FixtureDirectory` and the prior version folder as `-BaselineDirectory` to
the offline preview checker. The checker reads manifests from archive streams, never executes them,
and reports regressions, inherited failures and bundle diagnostic disagreements separately. This
comparison requires both releases to provide the same selected manifest bundle paths. It does not
cover installers or prove that a CLI binary accepts a URI.

For a cold rehearsal, create two new previews and acquire fresh fixtures; check one preview against
the other, supplying the original case plan. Inspect `Outcome`, `Findings`, and all requested
sections; a null section means it was not run. Count actual human approval decisions on these
invocations separately from setup, troubleshooting and the measurement itself. Do not assume one
prompt per command or change approval settings to obtain a lower count.

## Repository schema tests

For current-checkout regression checks, run the
[repository schema-test command](../../../CONTRIBUTING.md#running-schema-tests).
It covers publisher regressions and meta-schema validity for freshly generated source bundles
and every published stable version folder. The
[Schemas workflow](../../workflows/schemas.yml) runs the same command.

When adding or reviewing tests, follow the
[schema-testing guidance](../../instructions/powershell-pester-5.instructions.md#testing-schemas).

This suite does not replace target-release fixture checks or the contract and reference
checks below.

## What constitutes a pass?

1. **Inventory and identities.**

   Derive expected paths from the current source tree and the configured bundles, not a past
   release's file count. Flag missing, extra or colliding paths and stale files. Check each
   published `$id` against the intended URI, not necessarily its filename: an editor bundle can
   identify the canonical document. Look for leftover placeholders.

2. **Schema language.**

   Parse every output. Validate each against the **meta-schema** named by its `$schema` (the rules
   for a schema, not for a resource instance). Compile patterns with an ECMAScript regex engine.
   Python and Rust differ from ECMAScript, for example on named groups or `\w`. If a test library
   needs a translated pattern, use a test-only copy; independently validate the unmodified published
   pattern. Record any limits of the validator.

3. **References and examples.**

   Resolve canonical `$ref`s offline using a registry keyed by `$id`. Test **each bundle alone**,
   with only standard dialects available; loading sibling canonical files hides missing
   dependencies. Keep embedded editor-bundle schemas directly under `$defs`, using escaped
   full-path keys rather than arbitrary grouping objects. References through unrecognized
   structures have [undefined behavior][reference-targets]. Include native `Test-Json` checks of
   recursive editor references; the historical-bundle evaluator's caching workaround is not
   sufficient evidence of portability. Respect nested `$id` when resolving local fragments. For
   `other.json#/properties/author`, bundle `other.json` once and preserve the complete reference.
   Verify editor rebasing for both recursive and cross-document references. Test root and nested
   `examples` against the subschema *and reference scope* where each appears. A literal `$ref`
   inside example or enum data is not a dependency.

4. **Behavior.**

   For every changed rule run positive and negative controls across available forms. Check
   omission/null/empty, wrong type, unknown properties, old aliases, unsupported future URIs,
   mutually exclusive branches and multiplicity. For output changes, test the actual serialized
   shape (nested objects too) and the authored counterpart that must *still fail*. Verify snippets,
   enum alignment, banner placement, local link targets and hover openings on changed annotations.

5. **Compatibility evidence.**

   Gather tagged fixtures from `dsc`, `schemas/examples`, `tools`, `extensions`, `resources`,
   `adapters`, configurations and documentation. Choose the correct schema for each: a resource
   instance schema is not an instance of a resource. Include manifest lists and identify which entry
   failed. Read the manifests in official release packages too; binaries need not be executed to
   inspect archive members. Report platforms/package formats tested and distinguish unique manifests
   from occurrences.

   If a shipped manifest fails, report the file or list entry, the failing property and rule, and
   whether the same input failed against the previous publication. If the manifest needs repair
   outside the approved scope, record it for follow-up before the next release. Validate the
   approved fix in the packaged release candidate, not just in the source copy.

6. **Baseline and tests.**

   Run the *same target-tag inputs* against the previous publication and the candidate. Distinguish
   pass/pass, newly passing, newly failing, failing both, and no predecessor. Compare the instance
   path and failing keyword even for files that fail both. Read test comments for intentional
   negative fixtures. Run applicable publisher and tagged runtime tests using repository
   instructions; use the root build script for Rust builds, not Cargo directly. Record tool
   versions, what ran, what was only inspected and why. A newer worktree test may correctly require
   a feature absent from the historical release.

As a first smoke test, read the emitted schema from the version folder returned by the preview.
The first instance should pass. Changing only `resources` to a string should fail the `type`
rule at `/resources`.

```powershell
$bundle = Get-Content -LiteralPath (
    Join-Path $preview.VersionDirectory 'bundled/config/document.json'
) -Raw
$instance = @{
    '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
    resources = @()
}
$instance | ConvertTo-Json | Test-Json -Schema $bundle
$instance.resources = 'not an array'
$instance | ConvertTo-Json |
    Test-Json -Schema $bundle -ErrorAction SilentlyContinue -ErrorVariable failure
$failure.Exception.Message
```

This tests two instances, not the schema language or the whole inventory. For repeatable instance
checks use [Test-DscSchemaCase.ps1][08] with a data-only case file. Give each named set its own
source root or published version folder. Use `Canonical` to resolve IDs from the version's canonical
documents; use `Bundle` and `EditorBundle` to test individual artifacts without their siblings. A
negative case may require an instance pointer and failing keyword, not just an invalid verdict. The
worker uses PowerShell's bundled JsonSchema.Net. Check the original patterns with an ECMAScript
engine separately. Never allow a network lookup to turn an incomplete standalone bundle green.

If a new regression appears, stop. Isolate a minimal failing case; determine whether the cause is
the YAML, the publisher, the fixture, or the test harness. For publisher fixes, demonstrate failure
before and success after on the same inputs; list which forms changed. Do not weaken the contract to
make an intentionally invalid fixture pass. Record inherited discrepancies separately and ask the
maintainer before changing historical policy. A valid meta-schema is not proof of CLI parity.

## Run a source review plan

Use the [review runner][09] when a decision depends on both behavioral cases and source comparisons.
From the root of a checkout containing this branch's history, run the
[resource path argument plan](tools/cases/resource-path-quotes-review.yaml):

```powershell
$reviewParams = @{
    RepositoryRoot = (Get-Location).Path
    PlanFile = '.\.github\skills\update-schemas\tools\cases\resource-path-quotes-review.yaml'
}
$report = & '.\.github\skills\update-schemas\tools\Test-DscSchemaReview.ps1' @reviewParams
$report.Outcome
$report.Summary
```

Expect `Passed`, 12 matched evaluations (four cases across three schema sets), and one passing
source comparison. The v3.2.0 and v3.2.1 publications and the working source all accept omission.
Only v3.2.1 and the working source accept an explicit boolean. All reject the string `"true"`:
the property is unknown in v3.2.0 and has the wrong type in the other two sets.

The comparison checks the whole working argument definition against the v3.2.1 source update
(`git show 9f2ca978`). Only `/description` and `/markdownDescription` may differ. The release
commit is a reference for this check, not an independent approval. These cases test what the
schemas accept, not how the CLI quotes a path.

`caseFile` is relative to the plan file; each schema set's `root` is relative to `-RepositoryRoot`.
`expectedEvaluations` detects a shortened case matrix. A source comparison requires parsed equality
unless it names allowed annotation pointers for that file or specifies a move. A move requires both
expected root IDs and equality of every other parsed keyword, including hovers and examples.

`Outcome` is `Passed` or `Failed`; `Failures` identifies mismatched cases, counts, or files and
pointers. `Behavior` and `Comparisons` retain the underlying reports. Operational failures throw
rather than counting as expected invalid instances. Plans cannot request remote fetches, run shell
commands, publish schemas, or grant terminal approvals.

### Historical example: the v3.3.0 semantic-version migration

The [historical plan][10] records a different question: did moving the definition preserve the
old contract, and did the replay match separately reviewed sources? It needs the v3.2.3
publication (`git show 92613b94`), the independent approval commit
`a65633f119999b9a9c763f42fe9312a390bccb16`, and the migration-stage working sources **before**
the later hover edit. A clone of this branch alone does not supply the last two inputs.

With the approval available, the completed v3.3.0 sources match all 99 behavioral expectations
but fail one of five source comparisons: the move reports `/markdownDescription`. That check
permits the expected identity change, not a later editorial change. Do not substitute the replay
for its own approval or relax the check to make the completed release pass.

## Publish only the approved folder

Pass the parent directory to the [publisher][01] with `-OutputDirectory`: for example, pass
`schemas`, not `schemas/v3.3.0`. The publisher appends the configured version and creates its folder
if missing. Do not pre-create the version folder with `New-Item`.

- **Patch:**

  Use the exact version already pinned during release preparation. Before publishing a new patch,
  use `Test-Path -LiteralPath` to check the destination. If it already exists, stop rather than
  overwrite it. Otherwise, run the publisher and compare the inventory and bytes against the
  preview. If source changes later, rebuild, revalidate and compare again. Never hand-edit the
  generated forms.

- **Minor, then major (separate approvals):**

  Use an isolated copy of the publisher, source and config for each run. Set only the copy's pin to
  the alias; use the workspace `schemas` folder as output parent. Leave the workspace config at the
  patch. Ensure the alias belongs to this release and has no conflicting local edits before writing.
  Leave all other folders alone.

- **Alias comparison:**

  Inventory and behavior should match the patch. Compare parsed content: allow only publication
  namespace differences in identifiers, references, bundle keys and editor rebasing. Do not globally
  replace version strings: an explicit patch URI in a selector enum is *data* and must remain
  selectable. Repeat offline and fixture checks on the actual alias output. Report results and stop
  for review.

## Verify a new publication folder after staging

After staging a **new** patch or alias folder, run [Test-DscSchemaStagedPublication.ps1][11] to
check the entire index against the inventory from the committed release inputs:

```powershell
$publicationParams = @{
    RepositoryRoot = 'C:\code\dsc\dsc-schema-replay'
    Version = 'v3.3.0'
}
& '.\.github\skills\update-schemas\tools\Test-DscSchemaStagedPublication.ps1' @publicationParams
```

`Outcome` must be `Passed`: every expected path must be staged as an addition, with no other staged
changes. Inspect `Findings` on failure. This does not replace the preview byte comparison. Do not
apply the additions-only check when regenerating an existing alias.

## Verify a staged source commit

For a source-only reconciliation, use [Test-DscSchemaStagedSource.ps1][12] instead of the
generated-folder check. Supply the intended checkout, its approved parent commit (full ID), and
the **complete frozen source directory** used for the successful tests:

```powershell
$sourceParams = @{
    RepositoryRoot = $prWorktree
    ExpectedParent = $approvedParent
    TestedSourceRoot = $testedSource
}
& '.\.github\skills\update-schemas\tools\Test-DscSchemaStagedSource.ps1' @sourceParams
```

For a preview, `$testedSource` is its `inputs\src` directory, not its generated version folder.
The verifier checks the entire index for scope and every resulting source blob against the tested
snapshot. A mixed commit of additions and edits can pass. A missing file, stale staged contents,
mode change, deletion, or unrelated staged path fails. An unstaged edit is not part of the commit.
Only ordinary text line-ending normalization is allowed; the check does not apply custom filters.
A pass does not stage or commit anything and is not evidence that the source snapshot passed tests.

[01]: ../../../schemas/build.ps1
[02]: ../../../schemas/schemas.config.yaml
[03]: templates.md#release-commit-messages
[04]: tools/Test-DscSchemaInventory.ps1
[05]: tools/New-DscSchemaPreview.ps1
[06]: tools/Test-DscSchemaPreview.ps1
[07]: tools/Save-DscSchemaFixture.ps1
[08]: tools/Test-DscSchemaCase.ps1
[09]: tools/Test-DscSchemaReview.ps1
[10]: tools/cases/v330-semver-review.yaml
[11]: tools/Test-DscSchemaStagedPublication.ps1
[12]: tools/Test-DscSchemaStagedSource.ps1
[reference-targets]: https://json-schema.org/draft/2020-12/json-schema-core#section-9.4.2

---
name: update-schemas
description: >-
  Use when comparing DSC releases, updating schema sources or editor hovers, validating published
  contracts, or regenerating versioned schemas and their aliases.
---

# Update DSC's published JSON Schemas

A JSON Schema describes which JSON values are valid. DSC uses schemas for several different things:
what a person writes in a manifest, what an executable writes to stdout, and what the CLI returns to
a caller. These can look similar without being interchangeable.

When referring to a branch or worktree, give it a stable, descriptive name such as "stable-release
replay" or "PR worktree." On first use, pair that name with the actual branch or checkout path.
When discussing a revision, say what it represents and include its short hash in link text that
points to the full commit or to the relevant lines at that commit. Do not use a bare hash or a
moving branch link as the reference. For an unpublished commit, use a local commit link if
available; otherwise identify it as local and give the named checkout and `git show <hash>`.

## Choose the workflow

- **Between releases:**

  Update `schemas/src` in the same PR as the code that changes the contract. Follow the inventory,
  validation and documentation review steps below against that revision. Use an isolated preview if
  needed to validate the change. Stop after the approved source and documentation work; do not
  change the release pin, write a stable-release summary, or regenerate tracked version folders.

- **Reviewing a proposed schema change:**

  Start with the diff and the [affected contracts][03]. Check the changed rules and their
  consumers, then use the [behavioral verdict][19] to decide whether the change is ready to merge.
  For a review-only request, report findings and checks that could not run; stop without editing
  or publishing.

- **Preparing a stable release:**

  Compare the target tag with the previous stable tag (for example, `v3.3.0` with `v3.2.3`). Check
  the existing sources against the implementation; even a release with no new fields may need new
  selectable schema URIs. Commit the release pin and bundle inventory with the authored schemas;
  keep publisher code fixes separate. Follow the review stops below and the
  [publication commit sequence][01] and its [commit message templates][02].

- **Publishing a backport to a maintained release line:**

  Compare the target with the preceding stable release on the same minor line. Follow the
  [backport decision flow](publication.md#plan-a-backport) to reconstruct its inputs and identify
  which folders to publish. Skip ineligible alias steps and their commits.

- **Backfilling missed releases:**

  Repeat the stable workflow in chronological order, finishing one release before starting the next.
  Reconstruct the complete publication inputs from the tagged contract, not today's `main` or an old
  generated folder. Verify both the removal of later features and their restoration at the first
  supporting release. Keep subsequent source reconciliation for unreleased code separate.

- **Reconciling reviewed sources after a backfill:**

  1. Name the inputs and destination before editing: the common authored source baseline, the
     completed replay tip, the reviewed post-release sources, the live upstream commit, and the
     intended PR head and base. If reviewed edits are uncommitted, identify the worktree and
     snapshot its contents; a branch name alone does not identify those edits.
  2. Compare the replay and the reviewed sources separately against the common baseline. Do not
     assume the Git merge base is the authored baseline. Keep replay-only corrections, transfer
     post-release-only changes, and carry identical changes once. Where both sides changed the
     same rule differently, show the competing behavior and check it against the target runtime.
  3. Report Git mergeability separately from schema correctness. Test the combined candidate with
     cases from both sides. A clean merge does not prove that reviewed changes made it across;
     a missing transfer is not a newly discovered defect. Leave published version folders alone.
  4. After staging is approved, check the index against the frozen inputs before requesting a
     commit. Use the [staged source verifier](publication.md#verify-a-staged-source-commit).

## Where to start

Paths below are relative to the repository root.

| Task and guide               | Where to start                                                   |
|------------------------------|------------------------------------------------------------------|
| [CLI inputs and outputs][03] | `dsc/src`, `lib/dsc-lib/src`, tagged tests and manifests         |
| [Schema identity][04]        | `schemas/src`, the tagged Rust type, the prior version folder    |
| [YAML and editor help][05]   | The affected `schemas/src/**/*.yaml` file                        |
| [Publication][06]            | `schemas`: `build.ps1`, `schemas.config.yaml`, `build.tests.ps1` |
| [Reports and decisions][07]  | `schemas/updates` and the evidence for the decision              |

## Workflow and review stops

Use named PowerShell commands and data-only inputs for preview generation, validation, and report
summaries. Do not start a Python interpreter, configure `PYTHONPATH`, or reuse a previous session's
validator as a fallback. If PowerShell cannot perform a check, report the limitation and discuss
alternatives before using Python. Use Node for the actual ECMAScript regex check. Keep release
downloads explicit and separate from offline validation; do not broaden terminal approval rules to
make a workflow pass.

Use [Compare-DscSchemaSource.ps1][08] to compare authored YAML from a working tree, snapshot, Git
revision, or explicitly fetched remote branch. Roots point to the source directories themselves. Use
`-Pointer` for a single-file report; for a documentation gate, use `-AllowedAnnotationPointer`
without `-Mode` to check the **whole file**. Inspect `Outcome` for `Failed`; unreadable inputs
throw. See the [worked example](templates.md#example-1-compare-one-default) for a command and its
YAML output, or use `Get-Help` for parameters. Structural equality does not prove instance validity
or byte-for-byte equality of publications.

For a three-way source review, run [Compare-DscSchemaReconciliation.ps1][09] with the common
authored baseline, completed replay, and reviewed source directories. Each can optionally select a
local Git revision. The report separates independent edits, identical edits on both sides, and
differing edits to the same value. Arrays are compared as units; a reorder is not proof of a
behavior change. Inspect byte-only pairs separately. The command reports, but never merges.

For checks between **different** files or pointers in one working tree, use
[Test-DscSchemaAssertion.ps1][10] instead of inline shell code. Pass `-Root` and a data-only
`-CheckFile`, such as the [export hover checks][11]. Each check selects a value by literal relative
path and JSON Pointer, then compares it to `equals` (a literal value) or `equalsFrom` (another
location). Check `Outcome`; a missing target throws rather than comparing equal to `null`. This tool
does not write files or confer host permissions.

Run [Test-DscSchemaCase.ps1][12] for instance checks. Pass a declarative case file and named schema
sets; see the [listless adapter cases][13] for an example that expects different results for CLI
output and executable stdout. For a new or changed default, [trace the omitted field into a
complete output record][19] before repeating the checks across generated forms.
Each case selects its schema explicitly, not from the instance's
`$schema`. Inspect `Outcome` and the per-evaluation diagnostics. An unresolved reference throws,
even when the expected result is invalid. A clean PowerShell worker evaluates ordinary and editor
bundles without canonical siblings; this tests schema behavior, not CLI execution or ECMAScript
regex equivalence.

For a comparison with actual configuration-resource discovery, follow the
[pinned runtime workflow](runtime-comparison.md). Offer a current-checkout build, pinned upstream
build, or specific revision when no executable is available. Generate a receipt for the selected
binary and confirm it with the user before running the probe.

For a review that needs both source comparisons and behavior checks, use
[Test-DscSchemaReview.ps1][14] with a data-only plan rather than an inline reporting script. See the
[resource path argument plan][15] and [review command][16] for a worked example using only this
branch's history and files.

1. **Inventory before editing.**

   Identify changed behavior, its tagged evidence, affected YAML and consumers. Separate a
   validation change from a description-only change, an unchanged contract, or an unresolved
   discrepancy. Show the first coherent set of changes as numbered diff hunks, with file paths,
   line numbers, and enough unchanged context to locate each edit. Explain why each hunk is needed.
   **Stop for approval before editing** unless the user has already authorized that specific batch.
   Approval of one batch does not cover newly discovered changes.

   Inspect related code, translations, tests, and manifests as evidence. In a source-only pass,
   edit only the approved paths under `schemas/src`. Record needed changes elsewhere as follow-ups:
   identify the affected path and the evidence. Do not make those changes or file an issue without
   separate authorization.

2. **Update validation in `schemas/src`.**

   Add a YAML line comment above each changed rule stating why and where to verify it (release tag,
   Rust path, line numbers). Before expanding to generated forms, test an unchanged, complete
   example from the target revision or a record captured from its executable. Run the same instance
   against the baseline and candidate schemas; say if there is no predecessor. Keep the original
   result even if both reject it. If no independent example is available, label the case as
   constructed and cite the evidence for its expected behavior.

   From a passing case, change only what is needed to exercise the rule. Verify that the failing
   case is rejected at the intended instance path and by the intended keyword. Report the
   [behavioral verdict][19] before moving on. **Stop for review.**

3. **Propose the documentation separately.**

   Always check the target revision's translation files and Rust type definition first (see
   [documentation sources][17]). Show the actual wording for descriptions, hovers, diagnostics and
   examples affected by the rule. For [VS Code authoring snippets][18], show the proposed YAML and
   where the completion appears. Apply approved edits and verify that the documentation pass changed
   no validation keywords. Run the automated JSON and YAML snippet checks first, report the
   findings, and explicitly ask whether the user wants interactive review. Only if they opt in,
   guide them through the cases and open the workspace at their selected first file and cursor.
   Before handoff, [rehearse the suite](snippet-review.md#rehearse-from-a-clean-checkout).
   **Stop for review.**

4. **Write `schemas/updates/v<major>.<minor>.<patch>.md`.**

   Explain what changes for authors or consumers, compatibility, and relevant known differences.
   **Stop for review.**

5. **Preview in isolation.**

   Build from the reviewed inputs and run the [checks](publication.md). Report failures, including
   inherited ones; do not call an unrun test a pass. **Stop for review.**

6. **Publish the exact release.**

   For example, publish `schemas/v3.3.0`. Compare it byte-for-byte with the approved preview. **Stop
   for review.**

7. **Generate the minor alias if eligible.**

   For example, `schemas/v3.3` is the moving name for the latest patch of that minor. Validate it.
   **Stop for review.**

8. **Generate the major alias if eligible.**

   For example, `schemas/v3` is the moving name for the latest release of that major. Validate it.
   **Stop for final review.** Never roll a newer alias back during a backport or backfill.

## Ask for one review decision at a time

At each stop, distinguish what was proposed, what changed, and what was tested. Identify the
target and affected paths. For source edits, including hover-only edits, number the proposed diff
hunks and give file and line numbers. For each change, explain both the reason and the effect:

- For validation, show what will now pass or fail and what should still work. If the rule only
  tightens or only relaxes validation, say so; do not imply a change in both directions.
- If the candidate rejects a previously accepted input, show one complete example that passes the
  baseline schema and fails the candidate. State what the previous and target DSC revisions do
  with that input, distinguishing observed behavior from inference or an unrun check.
  If the old schema admitted it by mistake, cite the established rule it violated. If it was a
  supported input, cite the decision authorizing its retirement. A target runtime rejection is
  not that authorization. If support or authority is unclear, identify who can decide, hold the
  affected hunk, and say which independent hunks can advance.
- For authoring, show what the author will see or insert. If accepted data is unchanged, say so.
- When the reason relies on written guidance, link to the specific rule and explain why it applies.
  Distinguish expected effects from verified results. Do not assume the reader knows the skill.

End with one sentence stating what the next approval authorizes and where the work will stop.
An "agreed" approves the pending proposal, not a later stage. After a status report with no
pending proposal, it is an acknowledgment. If asked to continue from that point, present the next
proposal. If several alternatives are open, ask which one to use. Do not ask again for an action
already approved unless its scope or inputs change.

For example, "stage these files and propose a commit message" ends with the files staged and the
message shown; it does not authorize a commit or push. A tool permission prompt is not a review
decision. Honor an explicitly requested batch of related source changes without turning it into
one approval per file. Keep the separate release-folder gates and never hand-edit generated JSON.
Keep unrelated improvements and unanswered policy questions in a follow-up.

[01]: publication.md#publication-commit-sequence
[02]: templates.md#release-commit-messages
[03]: contracts.md
[04]: contracts.md#identity-and-compatibility
[05]: formatting.md
[06]: publication.md
[07]: templates.md
[08]: tools/Compare-DscSchemaSource.ps1
[09]: tools/Compare-DscSchemaReconciliation.ps1
[10]: tools/Test-DscSchemaAssertion.ps1
[11]: tools/cases/export-hovers.yaml
[12]: tools/Test-DscSchemaCase.ps1
[13]: tools/cases/listless-adapter.yaml
[14]: tools/Test-DscSchemaReview.ps1
[15]: tools/cases/resource-path-quotes-review.yaml
[16]: publication.md#run-a-source-review-plan
[17]: contracts.md#documentation-sources
[18]: formatting.md#design-vs-code-authoring-snippets
[19]: contracts.md#report-the-behavioral-verdict

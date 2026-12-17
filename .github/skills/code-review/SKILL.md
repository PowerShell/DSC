---
applyTo: '**/*.rs,**/*.ps1,**/*.psm1,**/*.tests.ps1,**/*.json,**/*.yaml,**/*.yml'
description: 'DSC code review guidance for Rust, PowerShell/Pester, JSON, YAML, and schemas.'
---

# Code Review Instructions for DSC Repository

These instructions guide Copilot when performing code reviews on pull requests in this repository.
Focus on high-confidence, actionable findings. Do not comment on style, formatting, or trivial issues.

Detailed review guidance is split by contribution area in `.github/skills/code-review/`.
Use the path-based mapping below to determine which area instructions apply to the files under review.

## Area Routing

Paths in this table are relative to the root of the repo, not this SKILL.md file.

| Area | Paths | Instruction File |
|------|-------|------------------|
| Engine | `lib/dsc-lib/src/configure/`, `lib/dsc-lib/src/discovery/`, `lib/dsc-lib/src/dscresources/`, `lib/dsc-lib/src/functions/`, `lib/dsc-lib/src/settings/` | `skills/code-review/engine.instructions.md` |
| Settings | `lib/dsc-lib/src/settings/`, `lib/dsc-lib/src/tests/settings/`, `schemas/src/settings/`, `lib/dsc-lib/locales/schemas.settings*.yaml`, `dsc/tests/other/dsc_settings*.tests.ps1`; settings behavior changes in the CLI or other consumers | [Settings review](settings.instructions.md) |
| Resources | `resources/` | `skills/code-review/resource.instructions.md` |
| Adapters | `adapters/` | `skills/code-review/adapter.instructions.md` |
| Extensions | `extensions/`, `lib/dsc-lib/src/extensions/` | `skills/code-review/extension.instructions.md` |
| CLI | `dsc/src/` | `skills/code-review/cli.instructions.md` |
| Tests | `**/*.tests.ps1`, `**/tests/`, `**/test/`, `**/Tests/` | `skills/code-review/tests.instructions.md` |
| Libraries | `lib/` | `skills/code-review/library.instructions.md` |
| Security | `lib/dsc-lib/src/util.rs`, `lib/dsc-lib-security_context/`, `lib/dsc-lib-registry/`, `resources/registry/`, `resources/windows_firewall/`, `resources/windows_service/`, `resources/dism_dsc/` | `skills/code-review/security.instructions.md` |
| Performance | Any `*.rs` file in hot paths | `skills/code-review/performance.instructions.md` |
| Windows | `resources/windows_*`, `resources/dism_dsc/`, `resources/registry/`, `lib/dsc-lib-registry/`, `lib/dsc-lib-pal/` | `skills/code-review/windows.instructions.md` |
| Linux/macOS | `resources/apt/`, `resources/sshdconfig/`, `resources/brew/`, `lib/dsc-lib-pal/` | `skills/code-review/linux.instructions.md` |

Multiple areas may apply to a single file. For example, `resources/windows_firewall/` triggers
both the Resource, Windows, and Security instructions.

Apply the [shared schema contract checks](#schema-contract-checks-all-areas) when a PR changes a
DSC document, a schema source or publication, or a type DSC reads from user or system input or
emits to a user. Also check code that changes those inputs or outputs without changing a type.
An absent schema is a reason to check coverage, not a reason to skip review.

## General Principles (False-Positive Avoidance)

These apply to ALL areas:

- **Do not claim code will not compile unless you can cite a specific rule violation**: Avoid speculative "this won't compile" claims about Rust ownership/borrowing. Only flag compile errors when you can point to a concrete language rule being violated.
- **Test resources are not production code**: Code in `tools/dsctest/` is for testing only and is never user-facing. Do not require production-grade error handling in test harnesses unless panics would hide regressions.
- **Automatically-generated files**: Files like `lib/dsc-lib-jsonschema/.versions.json` are updated by build automation. Do not flag version bumps as unintentional.
- **Do not demand large abstractions in small PRs**: Suggest extracting a helper function. Do not block a focused PR by requesting trait/framework redesigns -- that is follow-up work.
- **Table output is not a stable API**: JSON/YAML are canonical machine-readable outputs. Table layout changes are not breaking.
- **Separate input/output structs can be intentional**: Resources often distinguish desired state from observed state. Do not assume duplicate structs are accidental.
- **Intentional design decisions**: When maintainers explicitly label behavior as "intentional", do not re-flag.
- **Extract repetitive code into helper functions**: When the same logic appears in multiple places, flag it and suggest extracting a shared helper function to reduce duplication and improve maintainability.

## Documentation and Logging (All Areas)

- **Accurate comments**: If code behavior changes, update comments to match.
- **Log level appropriateness**: Full `PATH` contents at `trace!`, not `debug!`. Never log secrets.
- **Doc comments matching implementation**: Update when described behavior doesn't match reality.
- **Remove debug print statements**: Do not use `println!` for debugging -- use `debug!`/`trace!` macros. Note that `println!` is acceptable for intentional CLI user-facing output.
- **Prefer scan-friendly wording**: Log/error strings should be concise for readability in diagnostics.

## Schema contract checks (all areas)

- **Validate changed DSC documents.** Check each new or modified manifest or configuration
  document in full, including JSON or YAML examples, fixtures, manifest lists, and reusable
  configuration resources. Select the schema by document kind and target version; validate the
  document's `$schema` selector as data. For a list, identify the failing entry. For an
  intentionally invalid fixture, verify the expected instance path and rule.
  Before reporting an unexpected rejection as new, check the base document against its intended
  base schema when both exist.
- **Trace the contract in both directions.** Every type at these input and output boundaries must
  be represented in the source of a publishable schema, not necessarily in its own file. Identify
  the owning root and the property, variant, array item, or `$ref` that covers the type, or show
  that it is the root itself. For a code change, follow parsing, serialization, macros, and
  manual implementations, not just changed derives. For a schema change, identify the reader,
  producer, or established authoring policy that supports it. Distinguish authored input,
  executable stdout, and CLI output. If a refactor preserves the wire behavior and the schema
  still describes it, no schema edit is needed.
- **Show what changed for a consumer.** For a changed rule, start with a shipped example or
  captured record when available; label a constructed case. Vary only the disputed field and
  check the same instances against the PR base and head schemas when both exist. Report the
  failing path and keyword. Say what ran, what was inferred from code, and what was not tested.
  A build or generated diff alone is not proof of agreement. For a newly rejected input, use the
  [behavioral verdict](../update-schemas/contracts.md#report-the-behavioral-verdict);
  runtime rejection alone does not authorize withdrawing support.

Use the [schema update workflow](../update-schemas/SKILL.md#choose-the-workflow) for the applicable
scope. Between releases, request needed changes to [authored schemas](../../../schemas/src) in
the same PR as the code, not a new release pin or regenerated version folders. In a review-only
request, report findings; do not edit or publish.

## Serde and JSON Schema (All Rust Code)

Use the [transform guide](../update-schemas/contracts.md#choose-a-rust-schema-transform) to check
whether a Schemars transform belongs on the field, its owning type, or the completed export.

- **Check the directions DSC uses.** For a schema-backed wire type, look for `Deserialize` on
  input and `Serialize` on output; require both only when the type serves both roles. Count manual
  and macro-generated implementations as well as derives. Trace custom parsing, `from`/`try_from`,
  and `into` before inferring the wire shape from Rust members. For example, the settings scope
  parser accepts `CLI`, but the resolved report writes `cli`.
- **Declare the naming rule on the type.** Recommend `#[serde(rename_all = "camelCase")]` for DSC
  structs and enums with that naming convention, even when every field or variant has its own
  rename. This makes the default for future members explicit. Use the appropriate type-level rule
  when the contract calls for another convention, such as environment variable names.
- **Remove only redundant renames.** With the type-level rule in place, `foo_bar` needs no rename
  to produce `fooBar`. Keep `#[serde(rename = "type")]` on `target_type`. Keep `initializeTimeoutMS`
  explicit: camelCase alone produces `initializeTimeoutMs`. Preserve input aliases and other field
  attributes. Check accepted spellings and emitted names separately before calling the change a
  refactor. Do not mask a wire-name mismatch with a Schemars-only field or variant rename.
- **Check enum payloads separately.** On an enum, `rename_all` names the variants, not the fields
  inside struct variants. Use `rename_all_fields` on the enum for a common field rule, or
  `rename_all` on an individual struct variant. Preserve explicit exceptions and the enum's tagged
  or untagged representation.

### When a naming exception merits a finding

Distinguish a deliberate exception from a misdefined type. Do not request a comment that repeats
an obvious rule such as `SCREAMING_SNAKE_CASE` on a report keyed by environment variable names.
Recommend a short comment when the reason is not apparent, such as which compatibility promise
requires an unusual spelling. Do not explain an unverified mismatch as intentional.

If the PR changes the type or relies on its representation, consider a focused correction in
that PR. Show the mismatch, the old and intended wire forms, and the compatibility impact;
fixing a misdefinition can still change a public contract. If intent is unclear, surface the
decision. Leave unrelated corrections out of the PR.

## Internationalization (All Rust Code)

- **Runtime messages:** use `rust-i18n` and `t!()` for user-facing messages; define their fallback
  text in the crate's `en-us.toml`, not inline in Rust.
- **Schema documentation:** use the implementing crate's schema locale catalog. Check the
  [translation keys and YAML layout](../update-schemas/contracts.md#transform_schema_docs)
  before requesting new strings or flagging a missing translation.
- **Locale key accuracy**: Verify key names match the keyword/function they describe.
- **No dead locale strings**: Do not add i18n keys that are never referenced in code.

## CI/CD (All Areas)

- **Fork permission limitations**: Steps posting PR comments should gate on same-repo PRs or use `continue-on-error: true`.
- **Conditional tool installation**: Install expensive tools only after determining the PR needs them.
- **Check control flow, not just syntax**: Verify `if: always()`, `continue-on-error`, and `needs`/stage dependencies match stated failure behavior.
- **Preserve downstream artifact contracts**: Flag changes to artifact names/paths when downstream jobs expect the old layout.
- **PowerShell conventions**: Singular function names (`Test-RustProject`). Build failures should throw.

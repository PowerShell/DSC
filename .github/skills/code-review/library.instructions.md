---
applyTo: 'lib/**'
description: 'Code review guidance for DSC libraries (dsc-lib, jsonschema, osinfo, pal, registry, security_context)'
---

# Library Code Review

Libraries under `lib/` provide shared functionality consumed by the engine, CLI, and resources.
They define the public API surface of the DSC codebase.

## API Surface and Visibility

- **Default to private/`pub(crate)`**: New modules, helpers, globals, and cache types should be private or `pub(crate)`. Require a clear external use case before `pub`.
- **Breaking changes**: Adding required parameters to public functions is breaking. Consider wrappers or new function names.
- **Remove dead code immediately**: Unused imports, variables, and enums should be deleted -- Rust warnings become CI failures.
- **Extract shared logic into helpers**: Deduplicate common patterns, but don't demand full trait redesigns in focused PRs.

## Error Handling

- **Prefer `Result` over panics for user input**: Return clear `Result` or stable exit codes.
- **Return `Option` for fallible lookups**: Rather than empty strings that resolve to `.`.
- **`unwrap_or_default()` on serialization is a bug**: Surface the error and exit non-zero.

## Serde and Schema

- **Check the wire contract.** Apply the
  [shared Serde rules](SKILL.md#serde-and-json-schema-all-rust-code). Check `deny_unknown_fields`,
  omission, explicit `null`, and defaults for the direction under review.
- **Names must match semantics**: Singular/plural, stale doc comments, misleading function names.
- **Recognized versions.** The generated `.versions.json` supplies version information, not an
  inventory of schema types or published files. A generated bump is not by itself a defect or
  evidence of publication.
- **Inline or standalone.** Account for each input or output type in its owning schema. Prefer
  inline definitions for simple members; Schemars inlining does not retire a published `$id`.
  For a new file, follow the [placement guide](../update-schemas/contracts.md#choose-a-schema-path).
- **Repository identities.** For a Rust type intended to have a standalone DSC identity, check
  the derived or manual `DscRepoSchema` folder and base name against the authored path and `$id`.
  If the Rust exporter should emit it, check its explicit type list too; a derive does not
  register the type there or create a release artifact.
- **Bundle roots.** Recommend `should_bundle = true` for independently consumed roots intended
  for offline validation or editor use. Check Rust's advertised forms separately from the release
  publisher's `bundle_schemas` configuration and the files present for that release. Validate
  each bundle without its canonical siblings to catch unresolved references.
- **String enums.** Prefer `idiomaticize_string_enum` when the wire values are distinct string
  literals and each generated `oneOf` branch describes one value. The helper leaves an existing
  top-level `enum` unchanged. Test every wire value and one unlisted spelling before and after.
  Match per-value descriptions to the emitted `enum` order. Do not lose a value from a grouped
  branch or discard a per-value deprecation just to flatten the schema.
- **Externally tagged payloads.** Prefer `idiomaticize_externally_tagged_enum` when each variant
  is an object containing exactly one distinct tag with its payload. Check the real tag names and
  payload schemas: one valid tag must pass, while no tag, two tags, an unknown tag, or a wrong
  payload must fail. A Serde enum can also emit bare strings, untagged values, or a tag inside
  the object. Do not apply the object transform to those shapes merely because the type is an
  enum. If a changed type falls outside a helper's assumptions, show the distinguishing value
  and propose a representation that preserves the contract.


## Performance

- **Reduce allocations only when semantics stay intact**: Good: repeated `to_lowercase()`, cloning data that can be borrowed. Bad: clone removal that changes ownership semantics.
- **Avoid serialize/parse roundtrips**: If you have a `Value`, don't stringify and re-parse.
- **Short-circuit redundant work**: Use entry APIs instead of `contains_key` + `insert`.

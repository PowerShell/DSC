---
name: code-review
description: 'Repository-specific code review guidance for DSC (Rust, PowerShell/Pester, JSON)'
---

# Code Review Instructions for DSC Repository

These instructions guide Copilot when performing code reviews on pull requests in this repository.
Focus on high-confidence, actionable findings. Do not comment on style, formatting, or trivial issues.

Detailed review guidance is split by contribution area in `.github/skills/code-review/`.
Read the `applyTo` frontmatter in the area references below and load every reference whose patterns
match the files under review. Patterns are relative to the repository root. The area files are
the single source of truth for routing; do not duplicate their path patterns here.

## Area Routing

Links are relative to this skill directory.

| Area | Instruction file |
|------|------------------|
| Engine | [Engine review](./engine.instructions.md) |
| Resources | [Resource review](./resource.instructions.md) |
| Adapters | [Adapter review](./adapter.instructions.md) |
| Extensions | [Extension review](./extension.instructions.md) |
| CLI | [CLI review](./cli.instructions.md) |
| Tests | [Test review](./tests.instructions.md) |
| Libraries | [Library review](./library.instructions.md) |
| Security | [Security review](./security.instructions.md) |
| Performance | [Performance review](./performance.instructions.md) |
| Windows | [Windows review](./windows.instructions.md) |
| Linux/macOS | [Linux/macOS review](./linux.instructions.md) |

Multiple areas may apply to a single file. For example, `resources/windows_firewall/` triggers
both the Resource, Windows, and Security instructions.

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
  Report duplication only when it causes a concrete correctness or maintenance risk, not merely
  because two similar blocks exist.

## Documentation and Logging (All Areas)

- **Accurate comments**: If code behavior changes, update comments to match.
- **Log level appropriateness**: Full `PATH` contents at `trace!`, not `debug!`. Never log secrets.
- **Doc comments matching implementation**: Update when described behavior doesn't match reality.
- **Remove debug print statements**: Do not use `println!` for debugging -- use `debug!`/`trace!` macros. Note that `println!` is acceptable for intentional CLI user-facing output.
- **Prefer scan-friendly wording**: Log/error strings should be concise for readability in diagnostics.

## Internationalization (All Rust Code)

- **Use `rust-i18n` with the `t!` macro**: All user-facing strings in Rust code must use the `t!` macro from the `rust-i18n` crate. Do not hard-code English strings in source files.
- **Strings go in `en-us.toml`**: Localized text must be defined in the `en-us.toml` locale file, not inline in Rust source.
- **Locale key accuracy**: Verify key names match the keyword/function they describe.
- **No dead locale strings**: Do not add i18n keys that are never referenced in code.

## CI/CD (All Areas)

- **Fork permission limitations**: Steps posting PR comments should gate on same-repo PRs or use `continue-on-error: true`.
- **Conditional tool installation**: Install expensive tools only after determining the PR needs them.
- **Check control flow, not just syntax**: Verify `if: always()`, `continue-on-error`, and `needs`/stage dependencies match stated failure behavior.
- **Preserve downstream artifact contracts**: Flag changes to artifact names/paths when downstream jobs expect the old layout.
- **PowerShell conventions**: Singular function names (`Test-RustProject`). Build failures should throw.

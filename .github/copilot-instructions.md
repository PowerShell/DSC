# Repository instructions

## Building

- Always use `./build.ps1` from the repository root to build or compile the project.
- Do not invoke Cargo directly for build validation, including `cargo build` or `cargo check`.
- For targeted builds, use `./build.ps1 -Project <project-name>` instead of a package-scoped Cargo command.
- Use the relevant `build.ps1` switches for linting, testing, release builds, documentation, auditing, and other supported validation.

## Guidance map

- Read the [build and test guide](./instructions/instructions.md) for prerequisites, targeted
  validation commands, packaging, and the mutating behavior of `-Audit`.
- Follow the [PowerShell conventions](./instructions/powershell.instructions.md) for scripts and
  modules, and the [Pester conventions](./instructions/powershell-pester-5.instructions.md) for tests.
- Use the [code review skill](./skills/code-review/SKILL.md) when reviewing changes. Its area
  references contain repository-specific Rust, schema, localization, and platform guidance.
- Use the [resource creation skill](./skills/create-dsc-resource/SKILL.md) when adding or extending
  resources, and the [resource documentation skill](./skills/create-resource-doc/SKILL.md) when
  documenting them.
- After editing instructions or skills, run the [guidance consistency check](./scripts/Test-RepositoryGuidance.ps1)
  from the repository root with `pwsh -NoProfile -File ./.github/scripts/Test-RepositoryGuidance.ps1`.

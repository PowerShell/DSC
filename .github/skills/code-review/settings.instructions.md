---
applyTo: 'lib/dsc-lib/src/settings/**,lib/dsc-lib/src/tests/settings/**,schemas/src/settings/**,lib/dsc-lib/locales/schemas.settings*.yaml,dsc/tests/other/dsc_settings*.tests.ps1'
description: 'Review DSC settings sources, precedence, resolved reports, schemas, translations, and tests.'
---

# Settings code review

- **Trace the changed setting from source to consumer.** Use the
  [scope and source definitions](../../../lib/dsc-lib/src/settings/mod.rs). From highest to lowest:
  **Policy > CommandLine > Environment > Workspace > User > Machine > Default**. Identify which
  sources can supply this particular field; do not require every setting in every source.
  Check interactions that change which sources are loaded, such as a policy that forbids
  ignoring preference files. An environment variable or CLI flag must not bypass policy.
- **Test the winning value and scope per leaf.** Exercise conflicting applicable sources and
  fallback when the higher source omits the field. For a container, verify that overriding one
  leaf does not replace a sibling from another scope. Include an explicit value equal to the
  code default: the report must name the source that supplied it, not `default`.
  If the consumer uses the scope, check the effect there too. For
  [JSON-RPC timeouts](../../../lib/dsc-lib/src/dscresources/jsonrpc.rs), a resolved request timeout
  of `0` with `default` scope lets the manifest supply the timeout. An explicit `0` disables the
  request deadline even if the manifest sets one. See the
  [timeout tests](../../../dsc/tests/config/dsc_jsonrpc.tests.ps1).
- **Distinguish omission from a supplied value.** A code default is not a value inserted into
  a preference or policy file. Where valid, test `false`, `0`, or an empty list rather than
  treating it as missing. Check the actual serialized keys: omission and explicit `null` are
  different contracts. Review file input and report output separately.
  In the [all-sources report](../../../schemas/src/settings/all.yaml), an unloaded preference
  source is `null`; a loaded file containing `{}` supplies no overrides and is reported as `{}`.
  Neither means the source key is omitted.
- **Check the wire contract end to end.** Compare Rust fields (including macro-generated
  fields), Serde names, the [authored settings schemas](../../../schemas/src/settings), and
  [localized schema text](../../../lib/dsc-lib/locales/schemas.settings.yaml). Preserve explicit
  spellings such as `initializeTimeoutMS`. Test the affected source and resolved output, and
  apply the [shared schema contract checks](SKILL.md#schema-contract-checks-all-areas).

## Define the field and its representations

Use the [field implementation guidance](../../../lib/dsc-lib/src/settings/fields/mod.rs) when
reviewing new fields. These conventions are not wire requirements. Do not require an unrelated
change to retrofit an existing type solely to match a naming or macro convention.

- In [`settings/fields`](../../../lib/dsc-lib/src/settings/fields), give each new top-level
  setting a private module named for the field and re-export its public items. Prefer
  `define_boolean_field!`, `define_string_enum_field!`, or `define_container_field!` when the
  generated types model the intended contract.
- When no field macro fits, compare the proposed leaf with existing manually defined leaves.
  If two or more fields share the same contract, consider defining a macro to keep their
  definitions consistent. For example, a `define_unique_set_field!` macro could model ordered
  unique values if the fields agree on how to handle duplicates. This is a possible abstraction,
  not an existing macro or a requirement.
- If a manual implementation is still appropriate, define `<FieldName>Field` and
  `CODE_DEFAULT_<FIELD_NAME>`. Provide `Clone`, `Debug`, `PartialEq`, `Eq`, `Serialize`,
  `Deserialize`, `JsonSchema`, and `DscRepoSchema`. For a primitive wrapper, also provide
  `AsRef`, `Deref`, and conversions and equality with the wrapped type in both directions.
- Check the three container representations, including nested containers:
  - **File input:** use `<Container>FileData` when preference and policy have the same shape;
    otherwise use `<Container>PreferenceFileData` and `<Container>PolicyFileData`. Policy
    must cover every preference. Individual settings are optional (`Option<T>`); an empty
    file-data object supplies no overrides. This is about settings, not document selectors.
  - **Code defaults:** for a new container, prefer `<Container>CodeDefaults` with plain leaf
    values and initialize `CODE_DEFAULT_<CONTAINER>` from the field constants. Check the actual
    values in `DSC_SETTINGS_CODE_DEFAULTS`, not just the storage type. For example,
    [the timeout defaults](../../../lib/dsc-lib/src/settings/sources/code_defaults.rs) reuse the
    file-data type with explicit values.
  - **Resolved output:** use `<Container>ResolvedSettings` and `DscSettingsResolvedField<T>`
    for each leaf. Initialize `DscSettingsResolved` and nested defaults with each leaf's code
    default and `DscSettingsScope::Default`. File and resolved types need `Default` with these
    different meanings. Check the generated container types for cloning, debugging, equality,
    Serde, and schema support. Prefix nested type names with their container for clarity.

## Wire each supported source

- **Source presence:** supply the changed setting as the only value in each applicable source,
  without competing overrides. Where the source uses `any_defined()`, verify that it counts
  presence, not truthiness, and that resolution records the supplied value and scope. A source
  that already counts a present container need not count each nested leaf separately.
- **Policy and preferences:** add every resolved setting to `PolicyFileData`. Also expose it
  in `PreferenceFileData` unless inapplicable there (a preference cannot decide whether DSC
  should load preferences). Reuse the field or container file-data type. Ordinary settings
  deserialize through the existing `from_file()` methods; do not add a separate parser per field.
- **Environment:** consider session and per-invocation overrides. The field guidance calls for
  environment support for top-level leaves; check policy-only controls separately so they do not
  become user overrides. Name variables `DSC_<SCREAMING_SNAKE_CASE>`, following the long CLI
  name if present or the meaningful field path otherwise. Use a matching snake-case `Option<T>`
  member in `EnvironmentData`; implement `FromStr` for new types parsed from text.
  `get_env_<name>()` returns `Option<T>` for infallible parsing or
  `Result<Option<T>, DscSettingsError>` for fallible parsing. Wire **both** readers:
  `from_env()` warns and ignores an invalid value; `try_from_env()` collects errors. Test
  absent, valid, and invalid input without treating a parse failure as an absent variable.
- **Command line:** reserve root arguments for critical or common settings where discoverability
  warrants a flag. Map the long option to a snake-case `Option<T>` in `CommandLineData`; use the
  field type in Clap or provide a `From` conversion. Pass it through CLI settings initialization.
  For booleans use `num_args = 0..=1`, `default_missing_value = "true"`, and `require_equals = true`.
  Test omission, `--flag`, and `--flag=false`: an absent argument must not overwrite an environment
  value with `false`.
- **Resolution:** ordinary fields should need changes to the private source resolvers, not the
  `DscSettings` API. Register each policy and applicable preference leaf with `resolve_field!`;
  use `resolve_field!(container => [first_leaf, second_leaf])` for a container. Update
  `resolve_environment()` and `resolve_command_line()` for applicable sources. Only replace a
  leaf when supplied and allowed by its current scope; stamp the winning source on that leaf.

## Report settings errors

- Represent each settings failure with a named-field variant of `DscSettingsError`, even for
  one field. Use `t!("settings.errors.<camelCasedVariant>", ...)` in the `error` attribute.
  Pass context as named translation arguments rather than appending untranslated text.
- For case-insensitive string-enum parse failures, use `Invalid<Type>` (drop the `Field`
  suffix). Pass the rejected `text` and the enum's `VARIANT_LIST` and `VARIANT_LAST` as
  `variant_list` and `variant_last` so the translated diagnostic can list the valid choices.
- Where several failures can be reported together, use a contextual `*MultipleErrors` variant
  with `#[related] errors: Vec<DscSettingsError>`. Pass `err` from
  `DscSettingsError::collect_errors_for_message(&errors)` and any additional named context
  to the translation. Preserve the individual errors rather than stopping at the first one.

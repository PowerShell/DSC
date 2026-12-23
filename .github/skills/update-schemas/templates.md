# Reusable prompts, reports, and commit messages

Replace angle-bracket fields before use. Each prompt grants one stage, not the next one.

## Release commit messages

Follow the [publication commit sequence][01]. Use the release tag **including its `v` prefix** for
`<release>` (for example, `v3.3.0`). Use the folder name, also including its `v`, for `<minor>`
(`v3.3`) and `<major>` (`v3`). Keep the prefixes, verbs, capitalization, and singular `source` as
shown.

| Commit                            | Subject                                                 |
|-----------------------------------|---------------------------------------------------------|
| Sources and release configuration | `(SCHEMAS) Update schema source for <release>`          |
| Publisher, only when changed      | `(MAINT) Update schema generation script`               |
| Exact release folder              | `(SCHEMAS) Generate schemas for <release> patch folder` |
| New minor alias                   | `(SCHEMAS) Generate <minor> schemas for <release>`      |
| Existing minor alias              | `(SCHEMAS) Regenerate <minor> schemas for <release>`    |
| New major alias                   | `(SCHEMAS) Generate <major> schemas for <release>`      |
| Existing major alias              | `(SCHEMAS) Regenerate <major> schemas for <release>`    |
| Release notes                     | `Record DSC <release> schema updates`                   |

For an alias, choose the verb by whether the **alias folder** existed before this release, not by
whether individual files are new. For example, the v3.3.0 release creates the v3.3 alias but updates
the v3 alias: `(SCHEMAS) Generate v3.3 schemas for v3.3.0` and
`(SCHEMAS) Regenerate v3 schemas for v3.3.0`.

For the **sources and configuration** or **publisher** commit, use this body below the subject:

```text
Prior to this change, <previous state and its consequence>.

This change:
- <What changes and why it matters.>
- <Another distinct change, if needed.>

Verified <what was actually checked and the result>.
```

For sources, name the previous pin and focus on what authors or consumers can now rely on. For a
publisher change, explain the previous failure, how generation now behaves, and which outputs
changed or stayed the same. Report preview evidence as preview evidence, not as verification of a
tracked release folder that has not been generated yet.

Generated-folder and release-note commits normally use only the subject. When a co-author trailer
applies, put it last, after a blank line, whether or not the message has a body. These templates
apply to future commits; they do not call for rewording existing history.

## Start a comparison

> Compare stable DSC tags `<previous>` and `<target>`. Work read-only. For each changed contract,
> give the producer and consumer, the target tag's file and lines, the matching YAML path, and a
> JSON example that distinguishes old and new behavior. Include commits, relevant issues/PRs, tests
> and packaged manifests. Separate validation changes, documentation-only changes, intentional
> authoring restrictions, and follow-ups. Propose the first change and stop.

| Report field      | Example: adapter `list`                                               |
|-------------------|-----------------------------------------------------------------------|
| YAML paths        | `resource/manifest.adapter.yaml` and `outputs/resource/list.yaml`     |
| Previous behavior | One object schema described both author input and CLI output.         |
| Target behavior   | An author omits `list`; the CLI can serialize it as `null`.           |
| Tagged evidence   | `v3.3.0`, `lib/dsc-lib/src/dscresources/resource_manifest.rs:443-448` |
| Presence check    | Reject authored `list: null`; accept it in the serialized record.     |
| Command check     | Reject a list command missing its executable.                         |

### Example 1: Compare one default

From the repository root, compare the v3.2.1 source update (`git show 9f2ca978`) with its parent,
the reviewed v3.2.0 schema baseline. This example requires those replay commits locally; the CLI
release tags identify different inputs.

```powershell
$params = @{
    # Read both revisions relative to the authored source root.
    ReferenceRoot      = '.\schemas\src'
    # Compare the reviewed predecessor with the v3.2.1 source update.
    ReferenceRevision  = '9f2ca978^'
    DifferenceRevision = '9f2ca978'
    # A pointer report takes exactly one file.
    Path               = 'definitions\commandArgs\resourcePathArg.yaml'
    Pointer            = '/properties/includeQuotes/default'
}
$report = & '.\.github\skills\update-schemas\tools\Compare-DscSchemaSource.ps1' @params
$report | ConvertTo-Yaml -Depth 99
```

The report contains this entry under `Files[0].Changes`:

```yaml
- Pointer: /properties/includeQuotes/default
  Category: Annotation
  Change: Added
  Reference:
    Present: false
  Difference:
    Present: true
    Value: false
    Source:
      StartLine: 46
      EndLine: 46
  HunkIds:
  - 1
```

The earlier schema had no `default` at this pointer; the later one declares the boolean `false`.
`HunkIds` links the change to the numbered diff in the same file's `SourceHunks`. Here is
`($report.Files[0].SourceHunks | Where-Object Id -eq 1).Display`:

```text
Ref  New  |
  30   30 |        The name of the command-line argument that accepts the resource path, for example
  31   31 |        `--resource-path`.
  32   32 |      type: string
       33 | +  # v3.2.1: both ResourcePath variants default includeQuotes to false
       34 | +  # (lib/dsc-lib/src/dscresources/resource_manifest.rs:117-122,146-151).
       35 | +  includeQuotes:
       36 | +    title: Include quotes around the resource path
       37 | +    description: >-
       38 | +      Whether DSC wraps the resource path in literal double quotes before passing it to the command.
       39 | +    markdownDescription: |-
       40 | +      `includeQuotes` controls whether DSC includes literal double quotes around the resource path
       41 | +      it passes to the command. The path is one argument either way, even when it contains spaces.
       42 | +
       43 | +      Set `includeQuotes` to `true` only when the command expects the quote characters as part of
       44 | +      the path argument. Omit the field or set it to `false` to pass the path unchanged.
       45 | +    type: boolean
       46 | +    default: false
       47 | +    enum:
       48 | +      - true
       49 | +      - false
       50 | +    markdownEnumDescriptions:
       51 | +      - |- # true
       52 | +          <!-- force a line break -->
       53 | +
       54 | +          DSC wraps the path in literal double quotes. Use `true` when the command expects the
       55 | +          quote characters to be part of the argument value.
       56 | +      - |- # false
       57 | +          <!-- force a line break -->
       58 | +
       59 | +          DSC passes the path unchanged. A path containing spaces is still one argument. This is
       60 | +          the default when `includeQuotes` is omitted.
```

Line 46 is the selected value. The hunk shows the surrounding edit, not just that pointer.
`Outcome: Reported` is not a validation verdict or evidence that DSC applies the default.

To compare a frozen preview's inputs with working edits instead, set `ReferenceRoot` to
`Join-Path $preview.InputDirectory 'src'`, set `DifferenceRoot` to `'.\schemas\src'`, and omit
both revision parameters. Do not point either root at generated JSON.

## Request an implementation or editorial pass

> Implement only `<approved validation decision>` in source. Put the reason and tagged file/line
> citation above the change. Test `<positive>`, `<negative>`, and `<unchanged case>`. Report the
> result and stop before editing hovers or generating a version folder.

> Propose the full plain and Markdown descriptions for `<fields>`. Preserve existing banners, use
> the full plain description as the opening prose, and show one example that explains the
> distinction. After approval, verify that only documentation keywords or their link labels changed.

## Release summary

Create `schemas/updates/v<major>.<minor>.<patch>.md`; the [existing summaries][02] show scale and
style. Use numbered reference links in first-use order at the end. Use relative paths for local
files. Wrap prose and list items to 100 characters including indentation, fitting the next word or
complete link when possible. Keep URLs, inline code and reference links intact. Omit headings
without content. For a pin-only release, say which selectors and literal references changed and that
the accepted data shapes did not.

If an inline code span cannot fit intact on its own line, review it before accepting the overflow.
Prefer a fenced code block with the appropriate language tag when a command or expression is easier
to read or copy on its own. Keep a literal such as a schema URI inline when the sentence explains
that exact value. Do not split or change the value to make it fit.

For PowerShell examples, use a `powershell` fence and follow the [PowerShell-Docs style guide][03].
Splat named parameters or use natural line breaks, such as after a pipe or an opening parenthesis.
Avoid backticks for line continuation.

Check the mechanical conventions separately from the wording:

- Count indentation in the 100-character limit for prose and list items. Allow a URL, code span,
  or reference link to exceed the limit only when that token cannot fit intact on its own line.
  Do not treat fenced code as prose. Flag trailing whitespace except for Markdown hard breaks.
- Use numbered reference links. The first distinct reference is `[01]`, the next is `[02]`, and
  so on; repeated uses keep their number. Each needs exactly one definition in the closing block,
  in first-use order, with no gaps or unused definitions. Ignore link-like text inside code.
- Resolve relative file targets from the note's directory, not the shell's working directory.
  Report a missing target at its definition and a missing definition at its first use.
  Do not fetch external URLs.

```markdown
# DSC v<version> schema updates

The [<contract>][01] now accepts <value or shape>. Previously, <specific behavior>. For example,
<what the author writes or the CLI emits>. <Compatibility or migration note>.

The [<selector>][02] also accepts <new release URIs>. <What still works or is deprecated>.

[01]: ../src/<source>.yaml
[02]: ../src/<selector>.yaml
```

### Check a release note

From the repository root, run the checker against the note under review:

```powershell
$checker = '.\.github\skills\update-schemas\tools\Test-DscSchemaReleaseNote.ps1'
$report = & $checker -Path '.\schemas\updates\v3.2.1.md'
$report | Select-Object Outcome, FilesChecked
$report.Findings | Format-Table Path, Line, Rule, Reason -Wrap
```

If `Outcome` is `Failed`, use each finding's line and reason to locate the problem. A missing
or unreadable input note throws instead. `Passed` covers the mechanical checks only; review
the release claims and compatibility wording separately.

## Request validation or a publication gate

> Build `<target>` in isolation. Check inventory, declared dialects, references with bundles
> isolated, examples and behavioral controls. Compare tagged fixtures and packaged manifests to
> `<previous>`. Report what failed, including baseline failures and tests not run. Do not publish.

> Generate only `<exact release or approved alias>`. Verify it against
> `<reviewed preview or exact release>` and run the checks on the actual files. Report changed
> paths, which version differences were allowed, and which folders and pins were left untouched.
> Stop for review.

Suggested report:

| Check            | Evidence to report                                                           |
|------------------|------------------------------------------------------------------------------|
| Inputs and scope | Tags, publisher/config pin, changed sources, destination, platforms tested   |
| Generated forms  | Expected vs. actual counts, meta-schema errors, unresolved references        |
| URI availability | [Recognition, publication, and editor evidence][04] for changed entry points |
| Bundles          | Results for each form in isolation                                           |
| Schema behavior  | Which cases each form accepted or rejected, with the expected diagnostic     |
| DSC behavior     | Operation and revision; observed result, inspected evidence, or not tested   |
| Disagreements    | [Behavioral verdict][05], new or inherited, and recommended action           |
| Remaining risks  | Path, failing keyword, evidence, recommended owner or action                 |
| Test limits      | Tests inspected but not run                                                  |
| Next decision    | One proposed action; what has **not** been generated or committed            |

[01]: publication.md#publication-commit-sequence
[02]: ../../../schemas/updates
[03]: https://learn.microsoft.com/en-us/powershell/scripting/community/contributing/powershell-style-guide?view=powershell-7.6#avoid-line-continuation-in-code-samples
[04]: contracts.md#verify-what-a-schema-uri-provides
[05]: contracts.md#report-the-behavioral-verdict

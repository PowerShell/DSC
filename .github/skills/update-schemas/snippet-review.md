# Review a DSC snippet in JSON and YAML

Start with the [authoring guidance][01]. Use PowerShell for inventory, workspace creation, data
comparison, and schema validation. Use the installed VS Code editor for completion and tab stops.
The [development host][02] contributes no suggestions of its own. Run automation first, present the
results, and ask whether the user wants an interactive review. The automated test window is not
consent to open another window for a human review.

Run the retained cases with the [clean-checkout rehearsal](#rehearse-from-a-clean-checkout).

## Find the declaration and choose the document

From the schema skill's `tools` directory, use [Get-DscSchemaSnippet.ps1][03] to inventory the
authored YAML, or pass `-Path` to inspect a particular source or generated editor bundle:

```powershell
.\Get-DscSchemaSnippet.ps1 -Root 'C:\code\DSC\schemas\src' -Path 'config\document.resource.yaml'
```

`SchemaPointer` locates the schema object, not the instance. The empty pointer denotes the file
root. `Index` distinguishes entries in the same list. The inventory excludes example data and does
not follow `$ref` or predict menu order. A missing insertion body is an error for an authoring test;
duplicate labels at a location or competing `body` and `bodyText` are advisories. Check the actual
bundle too: distinct declarations can compete at a single insertion point.

Build an isolated candidate using the reviewed publisher. Its temporary configuration must include
the complete root document as an enhanced bundle. Do not test a fragment alone, publish a version
folder, or assume a proposed settings schema already exists at a released URI.

## Define a paired case

See the [preference][04], [dependency][05], and [policy][06] cases. Each specifies a bundle, its
`schemaPointer`, the snippet label, and an `instancePointer` in the expected completed document.
Keep expected data independent of the actual insertion. Use a short, lowercase, hyphen-separated
task name as the case ID, such as `choose-trace-level`. If filename expansion needs a DSC suffix,
include it in the ID (for example, `define-service.dsc.resource`). Place both samples directly in
the workspace root: `<case-id>.json` and `<case-id>.yaml`. Only the extension differs.

Give each language a `sample` with one `@@cursor@@` marker and a separate `readiness` document whose
`readyLabel` comes from the schema, not from the snippet under test. An empty JSON file is a valid
starting point for root completion. YAML can start with just a local schema modeline and a blank
editing line. Write `# yaml-language-server: $schema=@@schema@@` in the YAML template; the generator
substitutes the path to the copied schema. A modeline is a comment, not a `$schema` data property.
When a document needs a real `$schema` selector, preserve it: `selector` maps its identity to the
same local schema for JSON.

Each run lists the expected selected text at successive tab stops and any text to type in its place.
Give a literal-only insertion an empty `tabs` list. Use `choice` to assert that the provider returns
the expected choice expression; include a run for each value. Include existing sibling content in
nested cases. Declare the menu values as strings, including `'false'` and `'true'` for a boolean
picker. In `expected`, write the inserted value with its actual type, such as `false`, not the
string `"false"`. The test covers insertions, not replacement of selected non-whitespace text or
completions that run commands.

## Run the automated check

Pass a trusted VS Code application executable and the directory of a trusted installed Red Hat YAML
extension to [Test-DscSchemaSnippet.ps1][07]. The test starts a separate editor window and profile.
It does not install extensions. Pass multiple files to `-CaseFile` to exercise all the cases with
the same workspace associations. For example, to run just the preference case:

```powershell
$snippetParams = @{
    VersionDirectory = $version
    CaseFile = '.\cases\snippet-preference.yaml'
    CodeExecutable = $code
    YamlExtensionDirectory = $yamlExtension
}
& '.\Test-DscSchemaSnippet.ps1' @snippetParams
```

The host waits for the independent readiness control and requests the named completion at the actual
cursor. It checks the documentation, edit range, selected placeholders, and any declared choice
expression. It applies the provider's `SnippetString` with the native editor, types the case values
into the selected stops, and advances through them. It does not drive the visible choice menu or
simulate ranking. PowerShell parses the final JSON or YAML, compares the complete data with the
expectation, and uses the [offline case evaluator][08] to validate it against the same standalone
bundle.

Both languages must pass. `Failed` means an observed result disagreed with the case; `NotTested`
means a provider, its schema, or a supported insertion was unavailable. Never count that as parity.
Record editor and extension versions with the results. An extension being installed on disk does not
prove that it is enabled in the reviewer's profile.

## Report findings and offer interactive review

After running the automated cases, present results for **both** languages. Name the cases, editor
and provider versions, passes, failures, and anything not tested. Explain differences that matter to
the reviewer. Ask explicitly: **Would you like to review these snippets interactively?** If yes,
establish which case and language to open first. If the user declines or has not answered, stop
without opening a human review window. A previous interactive review is not consent for a new one.

## Guide the user through the selected case

The test host does not insert snippets that mention the `CLIPBOARD` variable. Even an isolated
profile shares the system clipboard, and the expanded document is saved in the result. Use synthetic
text for an explicitly requested clipboard review. Filename-based snippets can use a predictable
case basename instead.

After the user opts in, reuse the tested workspace if its samples are still at their starting
positions. Otherwise, use [New-DscSnippetReviewWorkspace.ps1][09] to prepare the selected cases in
one fresh folder. Only the sample pairs belong at the root. The full editor bundles go under
`.vscode/schemas/`, preserving their relative paths so two schemas named `manifest.vscode.json`
cannot collide. Cases using the same bundle share one copy. Case metadata and test artifacts go
under `.vscode/snippet-review/<case-id>/`.

Give the reviewer these steps, tailored to the first case, rather than just a folder link:

1. Say which task and label to look for, where the cursor will start, and what should already be in
   the document. Open **both the workspace and the selected first sample** at the cursor with one
   `code --new-window ... --goto ...` invocation. Use the returned `JsonCursor` or `YamlCursor` for
   that case; don't just print a command for the user to run.
2. Ask the reviewer to invoke **Trigger Suggest** (`Ctrl+Space` on Windows), find the label among
   competing suggestions, read its description, and accept it. Mention any case-specific concern
   from automation, including a missing provider or the need for the local YAML modeline.
3. Give a concrete edit or choice and describe what Tab should select next. State the expected final
   data and what must remain untouched. For the dependency case, keep the old dependency and YAML
   comment; for tracing, choose `debug` without adding `format`.
4. Undo, open the matching sample in the other language, and repeat. Ask what was hard to find or
   understand. Record the human observations separately from the automated results.

For example, if the user chose the dependency case in YAML first and also wants to review tracing:

```powershell
$cases = '.\cases\snippet-dependency.yaml', '.\cases\snippet-preference.yaml'
$reviews = @(& '.\New-DscSnippetReviewWorkspace.ps1' -VersionDirectory $version -CaseFile $cases)
$first = $reviews[0]
code --new-window $first.Directory --goto $first.YamlCursor
```

## Rehearse from a clean checkout

Use a checkout containing both the candidate skill and the schema sources it tests. Prerequisites
are PowerShell 7.5 or later, `yayaml`, Git, Pester (v5-style tests), the VS Code application, and
the Red Hat YAML extension. The automated editor host uses VS Code's built-in JSON provider. Set
`$code` to the installed application executable and `$yamlExtension` to the installed extension
directory, not the `code` command-line wrapper or a VSIX archive.

From the checkout root, run the skill tests and then the [retained snippet suite][10]:

```powershell
Invoke-Pester -Path '.\.github\skills\update-schemas\tools'
$suiteParams = @{
    RepositoryRoot = (Get-Location).Path
    CodeExecutable = $code
    YamlExtensionDirectory = $yamlExtension
}
& '.\.github\skills\update-schemas\tools\Test-DscSchemaSnippetSuite.ps1' @suiteParams
```

The suite builds five complete editor bundles with the checkout's publisher and a separate
[test-only configuration][11]. It doesn't use previous previews, change the stable release pin,
or demonstrate that a public URI serves the bundle. Alongside preference, policy, and dependency
cases, it checks four regressions:

- [Exit codes][12]: numeric-looking keys, including a negative code, remain strings in YAML.
- [Export filter][13]: both picker choices insert booleans rather than quoted strings.
- [Bounded integer][14]: the default and both bounds remain numbers, including after signed edits.
- [Reusable configuration][15]: renaming the public parameter and child updates the linked DSC
  expressions; the expressions remain strings in YAML.

Expect seven case reports and 16 successful insertions **per language**. Check `Outcome` as well
as the counts: `Failed` indicates a mismatch, `Incomplete` means a provider was not tested. See
`Cases` for each case ID, provider versions, diagnostics, and sample locations. These are
representative checks, not a test of every snippet or a substitute for testing a new one.

When handing off the skill, keep the runner, test configuration, cases, and guidance together.
Land them as a tooling change on a base that includes the snippets they exercise. Rehearse with
fresh outputs, confirm that the checkout stays clean, and identify any prerequisites that were
unavailable. Keep unrelated fixture repairs and working-group decisions out of that change.

[01]: formatting.md#design-vs-code-authoring-snippets
[02]: tools/private/snippet-host/run.cjs
[03]: tools/Get-DscSchemaSnippet.ps1
[04]: tools/cases/snippet-preference.yaml
[05]: tools/cases/snippet-dependency.yaml
[06]: tools/cases/snippet-policy.yaml
[07]: tools/Test-DscSchemaSnippet.ps1
[08]: tools/Test-DscSchemaCase.ps1
[09]: tools/New-DscSnippetReviewWorkspace.ps1
[10]: tools/Test-DscSchemaSnippetSuite.ps1
[11]: tools/cases/schemas.config.snippet-test.yaml
[12]: tools/cases/snippet-exit-codes.yaml
[13]: tools/cases/snippet-export-filter.yaml
[14]: tools/cases/snippet-bounded-integer.yaml
[15]: tools/cases/snippet-expose-child.yaml

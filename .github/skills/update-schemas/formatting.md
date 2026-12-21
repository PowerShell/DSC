# Format the schema without changing its meaning

These are source and editor conventions, not rules about the order of keys users must write in JSON.
For a formatting-only edit, compare the **parsed YAML values** before and after. Wrapping a literal
string can change the hover even when the diff looks like whitespace.

## Keyword order

At the **root of each YAML schema**, use the following blocks in order. Skip missing keywords.
Separate blocks with one blank line. Keep each explanatory line comment with the keyword it
explains. Do not apply the root blank-line rules recursively.

| Root block               | Order within the block                                         |
|--------------------------|----------------------------------------------------------------|
| Identity                 | `$schema`, `$id`                                               |
| Optional root comment    | `$comment`                                                     |
| Documentation            | `title`, `description`, `markdownDescription`                  |
| Examples                 | `examples`                                                     |
| Type and validation      | `readOnly` or `writeOnly`, `type`, `default`, then constraints |
| Composition              | `oneOf`, `anyOf`, or `allOf` as applicable                     |
| Definitions and snippets | `$defs`, then `defaultSnippets`                                |

Use a literal `|-` block for a root `$comment`, even for one line. Leave a blank line on each side,
including before a forwarding `$ref`. Do not put a blank line between descriptions. Use YAML block
style for all examples, including nested mappings and sequences; never use flow syntax in YAML
examples. Separate composition from validation even when a comment introduces the composition block.
Leave one blank line before `defaultSnippets`, which is always last.

- Objects: `required`, `unevaluatedProperties`, then `uniqueProperties` (if already used),
  `minProperties`, `maxProperties`, `properties`. `uniqueProperties` is not a standard Draft 2020-12
  assertion. For **new** object contracts make openness explicit: `false` for a closed record,
  `true` for free-form data, or a subschema for a map of constrained values. Do not change an
  existing contract, including one extracted from an inline definition, as a formatting edit.
- Arrays: `uniqueItems`, `minItems`, `maxItems`, `items`; remaining constraints follow.
- At **every** level: put access keywords immediately before `type`, `default` immediately after
  `type`, and string length constraints before `pattern`. Put `patternErrorMessage` immediately
  after `pattern`. Exception: when `not` forbids a match, put the actionable diagnostic beside
  `not`; matching the inner pattern is not the error.
- At the root and in every nested subschema, put `defaultSnippets` last. It must never precede a
  validation or documentation keyword in the same schema object. If `$defs` is present, put it last
  unless followed by `defaultSnippets`.
- Under `properties`, list a `$schema` property first if present. In a command subschema put
  `executable` first, then `args`, then other properties.
- For a new nullable value, use a `$ref` directly if it already describes the intended contract.
  Otherwise use `oneOf` with a non-null schema (inline or referenced) and a `type: 'null'` branch,
  rather than including `'null'` in a `type` array. Verify that the non-null branch rejects
  `null`: if both branches match, `oneOf` rejects the value. Do not apply stricter authored-input
  rules to reported output or rewrite an existing union merely to match this convention.

## When to use `$defs`

Define the schema's primary type directly with `type`, `properties`, `required`, and other
applicable keywords. Do not move it into `$defs` merely to reference it from the root. For recursion
back to the same contract, prefer `$ref: '#'`. Use a named definition when it represents a distinct
reusable type or when recursion must target a different contract from the root. Name it after the
modeled type where possible, and explain any non-obvious distinction at the reference.

Define a property inline when its contract is a primitive value or a simple collection. Repeated
syntax alone is not a reason to extract a definition. For example, declare `hadErrors` as a boolean
and `messages` as an array; put the `$ref` on `items` because the resource message is the shared
type. Keep operation-specific descriptions on the property. Reference the whole property instead
when it represents a distinct shared contract or must retain a canonical schema identity. Inlining
one use does not retire an existing published URI.

## Property aliases

The parent object's `properties` lists canonical names only. Define the value contract and its enum
descriptions on the canonical property (or reference a shared definition there). Never add an alias
to that list. Accept the alias in a subschema of the parent's `allOf` instead. Inside that
subschema, use `properties` to give the alias its own naming guidance. If both spellings accept
the same values, use a `$ref` to the canonical property or the same shared definition rather than
copying its constraints.

For a backfill, check the reviewed publication as well as the tagged deserializer. In the
[v3.2.1 adapter schema](../../../schemas/v3.2.1/resource/manifest.adapter.json), `config` and
`inputKind` both accept `full` and `sequence`, but only `inputKind` accepts `single`. Test a value
that distinguishes the two rules in otherwise identical documents, changing only the property
name. Preserve the difference unless a change to the published contract is approved.

Forbid supplying both names, even with identical values. Use a presence-only check with a diagnostic
that names both keys and recommends the canonical spelling. If the field is required, require at
least one spelling in `allOf`, not the canonical spelling in the parent's `required`. If optional,
allow neither. Test each spelling alone, both, neither, and an invalid value under each name. For
example, see the optional `apiVersion` alias in [configuration resource instances][01] and the
required input mode in [resource adapters][02].

## Deprecation messages

Before proposing a deprecation, compare the code, schemas, and examples at the relevant releases.
Trace the change through commits. Read the related issues, discussions, pull requests, and their
comments, including review threads. A replacement appearing in code or an example does not by
itself establish that the older form was deprecated.

Give the contributor a short history: what changed and why, whether deprecation was adopted, when
it took effect, and whether removal was agreed. Link to the code, examples, and specific decisions
or comments supporting those conclusions. For a backfill, distinguish the policy in effect at the
target release from later decisions. If sources conflict or do not establish deprecation, explain
what is unresolved and leave the annotations unchanged. The contributor can supply missing evidence
or defer the decision for discussion with the DSC working group. If deprecation is confirmed but
removal timing is not, propose a warning without an unconfirmed deadline.

During documentation review, propose `deprecated: true` and `deprecationMessage` together on the
specific form being deprecated. Deprecating one method, for example, does not deprecate its parent
manifest. Explain the reason when known and what the author should do instead. If the evidence
does not establish a migration or removal plan, ask the maintainer to clarify it; do not invent
one. A deprecation warning is not approval to reject previously valid input.

### Deprecating a former canonical name

If `foo` stays canonical and `bar` is added as an alternate spelling, do not propose deprecating
`bar` on that basis. If `foo` was renamed to `bar` and remains accepted for compatibility, propose
`deprecated: true` and `deprecationMessage` on the `foo` property subschema in the alias branch.
Keep the canonical property and shared value schema unmarked. Deprecation does not reject `foo`.

For a rename, trace both spellings. Distinguish when the new name shipped from when the old name
was deprecated; neither date establishes when the alias will stop validating.

During documentation review, show the exact proposed message. Explain what changed, why the old
name is deprecated when the reason is known, and how to migrate. For example, if deprecation
took effect in DSC 3.5.0:

```yaml
deprecated: true
deprecationMessage: >-
  Starting in DSC 3.5.0, 'foo' is deprecated. It remains valid for compatibility with existing
  manifests. Use 'bar' in new manifests and rename 'foo' to 'bar' in existing ones.
```

If an approved plan identifies the first schema release that will reject the alias, name it. For
example, if that release is DSC 4.0.0, add: "The DSC 4.0.0 manifest schema will reject 'foo'."
If removal is planned but undated, say so without inventing a version. Say "no removal is planned"
only if that is confirmed. If intent or timing is unclear, leave the unverified claim out of the
message and ask the maintainer to clarify it when reviewing the proposed wording.

## YAML and prose

Keep simple validation keywords such as `uniqueItems`, `minProperties`, and `pattern` directly on
the schema they constrain. Put other constraints, such as a forbidden combination of properties or
an `if`/`then` dependency, in an `allOf` block on the affected schema, even for a single rule. Use
one entry per constraint. Start **each** entry with a `$comment` explaining the DSC behavior that
requires it. Include a string `errorMessage` that tells the author why the data is invalid and how
to fix it. For a `not` constraint, put `errorMessage` beside `not`, not inside it.

In schema translation files, apply the scalar style to the **language value**. Put a `title` on the
same line as the language key (`en-us: Tracing level`). For `description`, use `en-us: >-`; for
`markdownDescription`, use `en-us: |-`. Put the prose on the following indented lines even when it
is only one sentence. Apply this to fields and variants as well as the root.

Limit prose in schema translation files to **100 characters per source line**, counting YAML
indentation. Reflow within paragraphs; preserve paragraph breaks, list items and inline markup.

Use `>-` for folded prose and `|-` for literal text such as Markdown. The minus sign prevents an
unintended final newline *inside* the value. Always write `$comment` as a literal `|-` block, even
for a single line and at every nesting level. Distinguish `#` (maintainer evidence, not published)
from `$comment` (an annotation in the schema explaining what DSC expects). End the **file** with one
newline and no trailing blank line. Wrap editable prose at 100 characters including indentation; do
not split a URI, regex, code span, link, or snippet token merely to hit the limit.

Write each `description`, including each translation, as a complete, punctuated sentence that states
the purpose. For a boolean, write "Specifies whether DSC may reuse the process." rather than the
fragment "Whether DSC may reuse the process."

For new wording, keep the body of the folded scalar (`>-`) to at most two YAML source lines. Do
not count the header. Use the available width up to 100 characters per line, including indentation.
Put examples, usage guidance, and nonessential caveats in `markdownDescription`. If a translation
at the target revision needs more than two lines, preserve its wording and flag it for editorial
review rather than shortening it in the schema alone.

When both descriptions exist, begin the Markdown **prose** with the entire plain description, in the
same words and order. Markup can differ, visible wording cannot. Then add examples and distinctions
a user needs. Do not assume the editor shows both. If there is already an Online Documentation
banner, it must come **first**, exactly as below, followed by one blank line. Reserve `[00]` for its
link. Renumber uses and definitions together within this hover without changing their targets. Do
**not** add banners to hovers without one.

```yaml
description: >-
  Defines how DSC calls the extension to discover resource manifests.
markdownDescription: |-
  ***
  [_Online Documentation_][00]
  ***

  Defines how DSC calls the extension to discover resource manifests.

  Pass each literal command argument as a separate string.

  [00]: <DOCS_BASE_URL>/reference/schemas/extension/manifest/discover?<DOCS_VERSION_PIN>
```

Write every `enum` as a YAML block sequence, even for one value or inside a subschema. Put each
value on its own line with a `-` prefix; never use flow syntax such as `enum: [foo, bar]`. Use
serialized enum values, not Rust names or table headings. Keep `markdownEnumDescriptions` one-to-one
with `enum`, in the same order. Label each literal block with a YAML comment and start its content
with the HTML comment and blank line below. A boolean is not the string `"false"`.

For a new boolean field that accepts both values, declare `type: boolean` and list `true` and
`false` explicitly in `enum` during validation review. This preserves the accepted values and
lets the editor associate help with each choice. During documentation review, propose one
`markdownEnumDescriptions` entry per value explaining what that choice means for the author.
Do not add a value the contract forbids or infer a default from the order of the choices.

```yaml
type: boolean
default: false
enum:
  - true
  - false
markdownEnumDescriptions:
  - |- # true
      <!-- force a line break -->

      DSC includes the quote characters in the argument.
  - |- # false
      <!-- force a line break -->

      DSC passes the argument without adding quotes.
```

## Design VS Code authoring snippets

Use [`defaultSnippets`][03] to help someone write a DSC document without already knowing its shape
or vocabulary. A completion inserts editable content when the author selects it. It is not a JSON
Schema validation rule, a `default`, or a DSC runtime setting. Keep real examples in `examples`; a
snippet should save the author a decision about structure or syntax, not just repeat an example.

### Choose the task and insertion point

Offer one completion per meaningful task. Start with the fields the task requires, then consider
what a newcomer would otherwise have to look up or would be likely to get wrong. Include an
optional field when it teaches a useful practice for this task and has a realistic, editable
starting value. Leave it out if it would advertise a capability the implementation must earn or
choose a transport, privilege, or policy on the author's behalf.

For example, a command action starter can use `author` and `tags` to show how to credit and find
the action, and `exitCodes` to show how to explain a failure. Make the example code and message
editable: they must describe a failure the command actually reports. If the task is to return a
result, show useful data such as the number of entries refreshed, not a success flag that repeats
the exit code. This does not mean every action must produce output.

Offer a second starter when the task changes the document's shape, such as a command that accepts
input rather than one that takes none. Use a choice within one starter for alternatives that
change only a value. When proposing the snippet, explain one field worth including and one
plausible field deliberately left out.

- **A whole document or reusable object.**

  Put a starter on that schema's root. The root of a source file is not necessarily the root of the
  author's document: a resource method schema can supply the command object inside a manifest.

- **A property value or array item.**

  Put the completion on the property's subschema or on `items`. Insert just the value or one
  element. For example, a dependency item supplies one `resourceId()` expression, not a `dependsOn`
  array and not a second resource declaration. The enclosing [resource instance][01] has its own
  starter for creating a resource with a dependency.

- **A map or one of its values.**

  For a starter that supplies a name and a value, put the snippet on the map schema. If the author
  already supplied the key, put it on the subschema for that key's value and omit the outer name.
  The [embedded resource schema][04] illustrates both: `properties` gets a map with a named entry;
  its `unevaluatedProperties` gets a property definition. A map starter is not a promise to merge
  entries into an existing object.

Check what the editor already offers at that location, including enum completions and snippets from
a referenced schema. Put shared tasks on the reusable schema when all callers need them; keep
caller-specific guidance at the property. Do not add a snippet for an output record just because its
input counterpart has one. Keep `defaultSnippets` last on the schema object it annotates.

### Guide the author through the choices

Give each snippet a `label` that names the outcome in plain language. For example, "Pass instance
data as a JSON argument" tells a newcomer more than "Define with arguments." Use
`markdownDescription` to say when to choose it and explain a non-obvious consequence. Keep any
illustrated keys and values consistent with the body.

Use a [choice placeholder][05] when the author needs to choose from a bounded set. Use canonical
wire values, not display names or compatibility aliases. For a general-purpose picker, offer all
applicable values; put a useful starting choice first. For example, this preference-file starter
sets the trace level without setting the trace format:

```yaml
defaultSnippets:
  - label: ' Choose how much diagnostic output DSC writes'
    markdownDescription: |-
      Choose the least severe messages to include. For example, `warn` includes warnings and errors.
    body:
      tracing:
        level: '${1|warn,error,info,debug,trace|}'
```

Use a literal when the task determines the value: "Prevent skipping preference files" should insert
`forbidIgnoreSettingsFile: true`, not ask whether to set it to `false`. Use a placeholder with a
valid, editable starting value for an author-supplied name, path, or number. For an exit-code map,
offer a key such as `${1:2}` rather than `${1:first exit code number}`. Start tab stops at `1`,
visit the author's decisions in order, and reuse a tab stop only for values that must stay in sync.

Prefer a structured `body` for objects, arrays, and scalar values. VS Code quotes strings; use its
`^` raw-insertion convention only when the inserted JSON must not be a string. For example,
`'^${1:1}'` inserts an editable integer, while `${1:1}` in a string body inserts a string. Use
`bodyText` when literal syntax matters, such as a quoted DSC expression, and check its escaping.

### Verify the authoring experience

Expand the first choices and placeholder values, then validate the resulting data, not the snippet
template. Exercise every choice for a bounded field. For a nested snippet, insert the result in a
minimal valid parent and validate the complete document: this catches double wrappers, invalid map
keys, quoted booleans or numbers, and conflicts with other fields. Confirm that a snippets-only edit
changes no validation keywords. In a publication preview, check that the enhanced authoring bundle
retains the snippets and that the canonical schema and ordinary bundle omit them.

Use [paired JSON and YAML reviews][06] for automated tests and human review. Use the same complete
enhanced bundle, label, and expected data, with a separate document and cursor for each language.
Check the edit each provider actually returns; different quoting or indentation can produce the same
correct data. Validate the whole insertion using the native snippet engine, not a regular expression
that approximates it. If a provider is missing or its schema is not ready, report that language as
not tested. A passing JSON check cannot stand in for YAML.

Run the automated checks first. Present the findings and explicitly offer interactive review; wait
for the user's answer. If accepted, explain the steps and case-specific concerns, then open the
workspace with the selected first sample at its insertion point. Try both files in VS Code. Trigger
completion where the author will type, find the label among competing suggestions, accept it, choose
an alternative, and Tab out. Check that the intended value is inserted without duplicating a key or
replacing existing content, including YAML comments. Report automated and human results separately:
neither parsing nor automation alone demonstrates that someone unfamiliar with DSC can find and
understand the suggestion.

## Ordering published URI choices

For a document's `$schema` **property** selecting a DSC publication, put numbered raw GitHub URIs
first, then numbered `aka.ms` URIs. For each host: major alias first, minors in descending numeric
order, each minor alias followed by its patches in descending order. Within a version: canonical,
bundled, enhanced authoring (VS Code). Keep the six `vNext` choices together last, in host and form
order. Preserve supported legacy spellings, deprecation branches and aligned hovers. Do not apply
this ordering to a `$schema` keyword identifying the JSON Schema language itself.

[01]: ../../../schemas/src/config/document.resource.yaml
[02]: ../../../schemas/src/resource/manifest.adapter.yaml
[03]: https://code.visualstudio.com/docs/languages/json#_define-snippets-in-json-schemas
[04]: ../../../schemas/src/resource/manifest.schema.embedded.yaml
[05]: https://code.visualstudio.com/docs/editing/userdefinedsnippets#_choice
[06]: snippet-review.md

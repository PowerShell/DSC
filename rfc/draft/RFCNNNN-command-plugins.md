---
RFC:          RFCNNNN
Author:       @Gijsreyn
Sponsor:      @Gijsreyn
Status:       Draft
SupercededBy: null
Version:      1.0
Area:         CLI
CommentsDue:  2026-12-14
---

# Command plugins for `dsc`

This RFC proposes command plugins: executables that add a top-level command to `dsc` without
being compiled into it. A plugin is described by a plugin manifest, a `*.dsc.plugin.json` file
that DSC finds the same way it finds resource and extension manifests. When the first argument to
`dsc` isn't a built-in command, DSC looks for a plugin that provides that command, runs the
plugin's executable with the remaining arguments, and exits with the plugin's exit code.

Dispatch works the way external commands work in `git`, `dotnet`, `cargo`, and `kubectl`.
Discovery uses a manifest instead of a file name convention, as discussed in [#461][01]. The first
plugin is the linter from [#1768][02], which ships as the `dsclint` executable and becomes
available as `dsc lint`.

## Motivation

> As a configuration author,
> I want tools that work with DSC, such as the linter, to be commands of `dsc`,
> so that I find them in `dsc --help` and in shell completion instead of having to know that a
> separate executable exists.

> As an operator who installs `dsc` on servers or embeds it in a higher-order tool,
> I want author-time tooling to stay out of the `dsc` executable,
> so that the engine I deploy stays small and I decide per machine which commands exist.

> As a tool developer,
> I want to add a command to `dsc` without contributing it to the DSC repository,
> so that I can ship and version my tool on my own schedule, in the language I prefer.

Everything `dsc` can do today is compiled into one executable. [#461][01] has asked for plugins
since 2024, and the discussion there makes the case for a small core: `dsc` runs on clients and
servers and inside higher-order tools, so features that only matter while authoring, such as a
linter, a documentation viewer, or a manifest scaffolder, shouldn't add dependencies and attack
surface to every installation.

The linter made the need concrete. The RFC in [#1766][03] proposed `dsc lint` as a built-in
command. The implementation in [#1768][02] ships it as a separate `dsclint` executable instead,
and the working group suggested a plugin system to make it reachable from `dsc` again. A separate
executable keeps the engine small, but the user pays for it:

- `dsc --help` doesn't list `dsclint`, and the script from `dsc completer` doesn't complete it.
- `dsclint` has to redefine the options that `dsc` accepts before the command, such as
  `--trace-level` and `--trace-format`.
- Every further tool adds another executable name to remember.

Plugins aren't extensions. An extension gives the engine a capability (`discover`, `import`,
`secret`) that DSC calls with a fixed contract while it processes an operation. A plugin adds a
command that a person or a script calls, with arguments and output that the plugin defines.

## Proposed experience

### Run a plugin command

A DSC release that includes `dsclint` and its plugin manifest has a `lint` command:

```sh
dsc lint --file ./demo.dsc.yaml
```

The output and the exit code are those of `dsclint --file ./demo.dsc.yaml`. Options before the
command belong to `dsc` and are handed to the plugin. Options after the command belong to the
plugin:

```sh
dsc --trace-level debug lint --file ./demo.dsc.yaml --fail-on warning
```

### Find plugin commands

`dsc --help` lists plugin commands after the built-in commands:

```text
Apply configuration or invoke specific DSC resources

Usage: dsc [OPTIONS] <COMMAND>

Commands:
  completer  Generate a shell completion script
  config     Apply a configuration document
  action     Operations on DSC actions
  extension  Operations on DSC extensions
  function   Operations on DSC functions
  plugin     Operations on DSC plugins
  server     Use DSC as a server over JSON-RPC (useful as MCP server)
  resource   Invoke a specific DSC resource
  schema     Get the JSON schema for a DSC type
  help       Print this message or the help of the given subcommand(s)

Plugin commands:
  lint       Check configuration documents for problems without applying them

Options:
  ...
```

`dsc plugin list` shows which plugin provides each command:

```text
Command  Type                Version  Description
-----------------------------------------------------------------------------------------------
lint     Microsoft.DSC/Lint  3.4.0    Check configuration documents for problems without applying them
```

A command that is neither built in nor provided by a plugin fails as it does today, and the
suggestion covers plugin commands:

```text
error: unrecognized subcommand 'lnt'

  tip: a similar subcommand exists: 'lint'

Usage: dsc [OPTIONS] <COMMAND>

For more information, try '--help'.
```

### Choose between plugins with the same command

When two plugins define the same command, the one DSC finds first provides it. DSC warns about
the other, and either plugin can be run by its type name:

```sh
dsc lint --file ./demo.dsc.yaml
```

```text
WARN Command 'lint' is provided by plugin 'Microsoft.DSC/Lint'. Plugin 'OpenDSC/Lint' defines
the same command and is shadowed. To run it, use 'dsc OpenDSC/Lint'.
```

```sh
dsc OpenDSC/Lint --file ./demo.dsc.yaml
```

### Get help for a plugin command

`dsc lint --help` and `dsc help lint` both show the help that the plugin prints.

### Complete plugin commands

The script from `dsc completer` completes plugin commands and, when the plugin ships a
completion definition, their options and values:

```powershell
dsc completer powershell | Out-String | Invoke-Expression

dsc l<Tab>                  # lint
dsc lint --f<Tab>           # --fail-on  --file
dsc lint --fail-on <Tab>    # error  warning  info
```

Users of [carapace][04] generate one spec for `dsc` and every installed plugin:

```powershell
dsc completer carapace > "$env:AppData/carapace/specs/dsc.yaml"
```

### Author a plugin

A plugin is an executable or a script, plus a manifest in a directory that DSC searches. The
following manifest adds `dsc graph`, implemented as a PowerShell script that sits next to the
manifest:

```json
{
  "$schema": "https://aka.ms/dsc/schemas/v3/bundled/plugin/manifest.json",
  "type": "Contoso.DSC/Graph",
  "version": "0.1.0",
  "description": "Show the dependency graph of a configuration document",
  "condition": "[not(equals(tryWhich('pwsh'), null()))]",
  "command": {
    "name": "graph",
    "executable": "pwsh",
    "args": [
      "-NoLogo",
      "-NoProfile",
      "-NonInteractive",
      "-File",
      { "manifestRelativePath": "graph.ps1" }
    ]
  }
}
```

```sh
dsc config get --file ./app.dsc.yaml | dsc graph
```

## Specification

### Terms

- A **built-in command** is a command compiled into `dsc`: `action`, `completer`, `config`,
  `extension`, `function`, `help`, `resource`, `schema`, `server` with its alias `mcp`, and the
  `plugin` command this RFC adds.
- A **plugin** is a plugin manifest together with the executable it names.
- A **plugin command** is the top-level command that a plugin adds to `dsc`.

### Plugin manifest

A plugin manifest is a JSON or YAML file whose name ends with `.dsc.plugin.json`,
`.dsc.plugin.yaml`, or `.dsc.plugin.yml`. A manifest list (`.dsc.manifests.json` and its YAML
forms) gains a `plugins` array next to `resources`, `extensions`, and `actions`, so one file can
describe several plugins.

The manifest reuses the properties that resource and extension manifests already share:

| Property             | Required | Description                                                                                            |
| :------------------- | :------: | :----------------------------------------------------------------------------------------------------- |
| `$schema`            |   Yes    | The URI of the plugin manifest schema, `https://aka.ms/dsc/schemas/v3/bundled/plugin/manifest.json`.   |
| `type`               |   Yes    | The fully qualified type name that identifies the plugin, in the format resources and extensions use.  |
| `version`            |   Yes    | The semantic version of the plugin.                                                                    |
| `description`        |    No    | One line that `dsc --help` and `dsc plugin list` show for the command.                                 |
| `tags`               |    No    | Tags for the plugin.                                                                                   |
| `author`             |    No    | The person or organization that maintains the plugin.                                                  |
| `condition`          |    No    | An expression. When it evaluates to `false`, DSC treats the plugin as not installed.                   |
| `deprecationMessage` |    No    | A message DSC writes as a warning each time the command is invoked.                                    |
| `command`            |   Yes    | The command the plugin adds and how DSC runs it.                                                       |
| `completion`         |    No    | The options and values to complete for the command. See [Shell completion](#shell-completion).         |
| `metadata`           |    No    | Arbitrary data, as in other manifests.                                                                 |

The `command` object has these properties:

| Property     | Required | Description                                                                                            |
| :----------- | :------: | :----------------------------------------------------------------------------------------------------- |
| `name`       |   Yes    | The command name the user types after `dsc`. See [Command names](#command-names).                      |
| `executable` |   Yes    | The executable to run, resolved the way DSC resolves executables for resource and extension manifests. |
| `args`       |    No    | Arguments DSC passes before the arguments the user typed.                                              |

An item of `args` is one of the following:

- A string, which DSC passes as written.
- An object with the single property `manifestRelativePath`. DSC replaces it with the absolute
  path of that file, resolved against the directory that contains the manifest. A plugin runs in
  the caller's working directory, not in the manifest directory, so this is how a manifest names a
  script that ships next to it. The `./` prefix that resource and extension manifests use for
  such a script doesn't work here: it relies on DSC running those commands in the manifest
  directory, and in a plugin manifest `./graph.ps1` would resolve against the caller's directory.

A manifest describes exactly one command. Commands nested under it, such as `dsc package build`,
are parsed by the plugin. The plugin advertises them to DSC in its
[completion definition](#completion-definition).

The manifest for `dsclint`:

```json
{
  "$schema": "https://aka.ms/dsc/schemas/v3/bundled/plugin/manifest.json",
  "type": "Microsoft.DSC/Lint",
  "version": "3.4.0",
  "description": "Check configuration documents for problems without applying them",
  "command": {
    "name": "lint",
    "executable": "dsclint"
  },
  "completion": {
    "spec": "dsclint.completion.yaml"
  }
}
```

`dsc schema --type plugin-manifest` returns the schema.

### Command names

- A command name matches `^[a-z][a-z0-9]*([_-][a-z0-9]+)*$`: lowercase ASCII letters and digits,
  starting with a letter, with single hyphens or underscores between them. DSC matches it
  case-sensitively, as it does for built-in commands. Uppercase letters aren't allowed, so two
  commands can't differ only in case. The rule applies to `command.name`. The executable can have
  any name.
- A plugin can't use the name or the alias of a built-in command. Built-in commands are matched
  first, so such a plugin could never run. DSC skips the manifest during discovery with a
  warning, and `dsc plugin list` doesn't list it.
- A built-in command added in a later release takes precedence over a plugin that already uses
  the name. The changelog calls out the new command as a breaking change for that name, and the
  plugin stays usable through its own executable.

### Discovery

DSC searches for plugin manifests in the directories it already searches for resource and
extension manifests: the directories from the `resourcePath` settings and `DSC_RESOURCE_PATH`,
the directory that contains `dsc`, and the directories in `PATH`. When `resourcePath.restricted`
is `true`, DSC searches only the directories in `resourcePath.directories`, which leaves out the
directory that contains `dsc` unless it is listed there. Plugin discovery adds no search location
and no setting of its own for locations.

Discovery reads manifests and evaluates `condition`. It never runs a plugin. It only happens
when the result is needed:

| Invocation                                            | Plugin discovery  |
| :---------------------------------------------------- | :---------------: |
| A built-in command, such as `dsc config get`          |         No        |
| `dsc <name>` where `<name>` isn't a built-in command  |        Yes        |
| `dsc --help`, `dsc -h`, and `dsc help` without a name |        Yes        |
| `dsc plugin list`                                     |        Yes        |
| `dsc completer <SHELL>`                               |        Yes        |

Existing automation that calls built-in commands therefore pays no cost and sees no change in
behavior. Discovery extensions aren't asked for plugin manifests.

DSC applies these rules to what it finds:

1. A manifest that fails to load or validate is skipped with a warning, as other manifests are.
1. When the same `type` is found more than once, DSC keeps the highest version by semantic version
   precedence, as it does for extensions. A prerelease counts: `2.0.0-preview.1` is kept over
   `1.9.0`.
1. When plugins of different types use the same command name, the one found first in the search
   order provides the command. Within one directory the type name that sorts first wins. The
   others are shadowed: `dsc plugin list` marks them, and they can only be run by their type
   name, as described in [Dispatch](#dispatch).

### Dispatch

1. DSC parses its own options and the first positional argument. Built-in commands and their
   aliases match first.
1. Any other first positional argument names a plugin, in one of two ways. DSC keeps every
   argument after it as written, including `--help`, `--version`, and `--`, and doesn't interpret
   them.
   - A command name, like `lint`, runs the plugin that provides the command. When other plugins
     are shadowed for that command, DSC writes a warning that names the plugin it runs and the
     shadowed plugins, and shows how to run each one by its type name.
   - A fully qualified type name, like `OpenDSC/Lint`, runs that plugin, whether it is shadowed
     or not, and writes no warning. A type name always contains a `/` and a command name never
     does, so the two forms can't be confused with each other or with a built-in command. Type
     names are compared case-insensitively, as everywhere in DSC.
1. When no plugin matches the name, or plugins are disabled, DSC reports the unrecognized
   subcommand error and exits with code `2`, as it does today. The suggestion in the error covers
   built-in commands and plugin commands.
1. DSC resolves `command.executable`. When it can't be found or started, DSC reports the error
   and exits with code `2`.
1. DSC starts the executable with these properties:
   - The arguments are the items of `command.args` followed by the arguments the user typed after
     the command name.
   - The working directory is the caller's working directory.
   - Standard input, output, and error are inherited. DSC doesn't read, buffer, or reformat what
     the plugin writes.
   - The environment is the environment of `dsc` plus the variables in
     [Environment](#environment).
1. DSC waits for the plugin and exits with the plugin's exit code. When the plugin is ended by
   a signal, DSC exits with `128` plus the signal number.

Pressing Ctrl+C ends the plugin together with `dsc`, which exits with code `6` as it does for
every command.

### Environment

DSC sets these variables for the plugin:

| Variable                   | Value                                                                               |
| :------------------------- | :---------------------------------------------------------------------------------- |
| `DSC_EXE`                  | The absolute path of the `dsc` executable that started the plugin.                  |
| `DSC_VERSION`              | The semantic version of that `dsc`.                                                 |
| `DSC_PLUGIN_COMMAND`       | The name the plugin was invoked as: its command name or its type name.              |
| `DSC_PLUGIN_DIR`           | The directory that contains the plugin manifest.                                    |
| `DSC_TRACE_LEVEL`          | The resolved trace level. DSC already sets it for every child process.              |
| `DSC_TRACE_FORMAT`         | The resolved trace format.                                                          |
| `DSC_PROGRESS_FORMAT`      | The value of `--progress-format`, when the user specified it. This variable is new. |
| `DSC_IGNORE_SETTINGS_FILE` | Set as it is today when the user specified `--ignore-settings-file`.                |

These variables are how the options before the command reach the plugin. DSC doesn't add them to
the plugin's arguments, so a plugin never has to accept options it didn't define. `DSC_EXE` lets
a plugin call back into the same engine, for example `dsc resource list` or `dsc schema`, which
is how a plugin that doesn't link `dsc-lib` uses DSC functionality. `DSC_VERSION` lets a plugin
refuse to run with a `dsc` that is too old for it.

`PATH` is the value DSC already prepares for child processes. It includes the directory that
contains `dsc`, unless `resourcePath.restricted` is `true` and `resourcePath.directories` doesn't
list that directory. New variables can be added in later releases. A variable is never removed or
given a different meaning without a new RFC.

### Help

- `dsc --help` lists the plugin commands with their descriptions under a separate **Plugin
  commands** heading, sorted by name.
- Type names aren't listed in the help or in completion scripts. `dsc plugin list` shows the type
  name of every plugin.
- `dsc <command> --help` reaches the plugin unchanged, like every other argument. A type name
  works wherever a command name does, including after `dsc help`.
- `dsc help <command> [<subcommand>...]` runs the plugin with the subcommands followed by
  `--help`.

A plugin must print its help and exit with code `0` when it receives `--help`.

### The `dsc plugin list` command

```text
dsc plugin list [<PLUGIN_NAME>] [--output-format <FORMAT>]
```

The command follows `dsc extension list`. `PLUGIN_NAME` filters on the type name and accepts
wildcards. The output formats and their defaults are those of the other `list` commands: a table
on a terminal and one JSON object per line otherwise.

```json
{
  "type": "Microsoft.DSC/Lint",
  "version": "3.4.0",
  "command": "lint",
  "description": "Check configuration documents for problems without applying them",
  "deprecationMessage": null,
  "path": "/opt/dsc/dsclint.dsc.plugin.json",
  "directory": "/opt/dsc",
  "shadowedBy": null,
  "shadowing": [],
  "manifest": {}
}
```

`shadowedBy` and `shadowing` describe both sides of a command that several plugins define, so a
tool that reads the list doesn't have to compare the entries with each other:

- `shadowedBy` is `null` for a plugin that provides its command. For a shadowed plugin, it holds
  the `type` and `version` of the plugin that provides the command instead.
- `shadowing` holds the `type` and `version` of every plugin that this plugin shadows. It is empty
  when the plugin shadows none.

```json
{
  "type": "OpenDSC/Lint",
  "command": "lint",
  "shadowedBy": { "type": "Microsoft.DSC/Lint", "version": "3.4.0" },
  "shadowing": []
}
```

A shadowed plugin still runs when it is invoked by its `type`, like `dsc OpenDSC/Lint`.
`manifest` holds the manifest as DSC read it. The object is published as a schema under
`outputs/plugin/list.json`.

### Settings

A `plugins` section is added to the DSC settings:

```json
{
  "plugins": {
    "enabled": true
  }
}
```

`plugins.enabled` defaults to `true`. When it is `false`, DSC doesn't discover plugins, an
unknown command fails with the unrecognized subcommand error, `dsc --help` has no **Plugin
commands** section, and `dsc plugin list` returns nothing. The setting follows the existing
precedence of settings files, so a value in the policy file `dsc.policy.json` can't be
overridden. This gives an administrator one switch to keep a server to the built-in commands.

`resourcePath.restricted` and `resourcePath.directories` already limit where manifests are found,
and they limit plugins in the same way.

### Shell completion

`dsc completer <SHELL>` generates a static script from the command tree. This RFC extends it in
three steps.

#### Plugin command names

Before it generates the script, DSC adds every discovered plugin command with its description to
the command tree. Every shell `dsc completer` supports (Bash, Elvish, fish, PowerShell, and Zsh)
then completes plugin command names. The script is static: after a plugin is installed or
removed, it has to be generated again. Generating it when the shell starts, as the PowerShell
example in [Complete plugin commands](#complete-plugin-commands) does, keeps it current.

#### Completion definition

To get its options and values completed, a plugin describes them in the `completion` property of
its manifest. The property takes one of two forms, and a manifest that defines both isn't valid:

- An inline definition in a format that DSC owns, described in
  [Inline definition](#inline-definition).
- `completion.spec`, the path of a [carapace command spec][05] file relative to the manifest,
  described in [Carapace spec file](#carapace-spec-file).

Both forms describe the same things, and DSC uses them the same way: it reads the definition only
in `dsc completer`, to complete the plugin command like a built-in command. The definition plays
no part in dispatch, and DSC never validates the arguments of a plugin against it.

The two examples that follow describe the same `lint` command.

##### Inline definition

The inline definition is JSON or YAML inside the manifest. It is part of the plugin manifest
schema, so it is validated, versioned, and documented with the manifest, and an editor that knows
the schema completes it.

```json
{
  "$schema": "https://aka.ms/dsc/schemas/v3/bundled/plugin/manifest.json",
  "type": "Microsoft.DSC/Lint",
  "version": "3.4.0",
  "description": "Check configuration documents for problems without applying them",
  "command": {
    "name": "lint",
    "executable": "dsclint"
  },
  "completion": {
    "options": [
      {
        "names": ["-f", "--file"],
        "description": "A document to lint",
        "repeatable": true,
        "value": { "kind": "file", "extensions": [".json", ".yaml", ".yml"] }
      },
      {
        "names": ["-i", "--input"],
        "description": "The document as a string",
        "value": { "kind": "string" }
      },
      {
        "names": ["--no-discovery"],
        "description": "Skip resource discovery and the rules that need it"
      },
      {
        "names": ["--fail-on"],
        "description": "The lowest level that makes the command exit with code 5",
        "value": { "values": ["error", "warning", "info"] }
      },
      {
        "names": ["-o", "--output-format"],
        "description": "The output format to use",
        "value": {
          "values": [
            { "value": "json", "description": "One line of JSON" },
            { "value": "pretty-json", "description": "Indented JSON" },
            { "value": "yaml", "description": "YAML" }
          ]
        }
      }
    ],
    "commands": [
      {
        "name": "rules",
        "description": "List the rules",
        "options": [
          {
            "names": ["--category"],
            "description": "Only list the rules of a category",
            "value": { "values": ["document", "expression", "parameter", "dependency"] }
          }
        ]
      }
    ]
  }
}
```

A definition, and each entry of `commands`, has these properties:

| Property    | Description                                                                                                                                                         |
| :---------- | :------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `options`   | The options of the command. Each has `names`, and optionally `description`, `value`, `repeatable`, `required`, and `hidden`. An option without `value` is a switch. |
| `arguments` | The positional arguments of the command, in order. Each has `name`, and optionally `description`, `value`, `required`, and `repeatable`.                            |
| `commands`  | The nested commands. Each has `name`, optionally `aliases`, `description`, and `hidden`, and its own `options`, `arguments`, and `commands`.                        |

A `value` says what to complete. `kind` is `string` (nothing to suggest), `file`, `directory`, or
`command`. `extensions` narrows `file` to files with those extensions. `values` lists the accepted
values, each as a string or as an object with `value` and `description`.

The inline definition is deliberately static. It has no way to run a command for suggestions, so
a completion script never runs anything on behalf of a plugin.

##### Carapace spec file

The plugin ships a separate YAML file in the [carapace command spec][05] format and names it in
the manifest:

```json
{
  "$schema": "https://aka.ms/dsc/schemas/v3/bundled/plugin/manifest.json",
  "type": "Microsoft.DSC/Lint",
  "version": "3.4.0",
  "description": "Check configuration documents for problems without applying them",
  "command": {
    "name": "lint",
    "executable": "dsclint"
  },
  "completion": {
    "spec": "dsclint.completion.yaml"
  }
}
```

```yaml
# yaml-language-server: $schema=https://carapace.sh/schemas/command.json
name: lint
description: Check configuration documents for problems without applying them
flags:
  -f, --file=*: A document to lint
  -i, --input=: The document as a string
  --no-discovery: Skip resource discovery and the rules that need it
  --fail-on=: The lowest level that makes the command exit with code 5
  -o, --output-format=: The output format to use
exclusiveflags:
  - [file, input]
completion:
  flag:
    file: ["$files([.json, .yaml, .yml])"]
    fail-on: [error, warning, info]
    output-format: ["json\tOne line of JSON", "pretty-json\tIndented JSON", "yaml\tYAML"]
commands:
  - name: rules
    description: List the rules
    flags:
      --category=: Only list the rules of a category
    completion:
      flag:
        category: [document, expression, parameter, dependency]
```

DSC replaces the `name` at the root of the spec with the command name from the manifest.

##### How the two forms compare

|                                     | Inline definition                               | Carapace spec file                                           |
|:------------------------------------|:------------------------------------------------|:-------------------------------------------------------------|
| Where it lives                      | In the manifest, as JSON or YAML                | A separate YAML file next to the manifest                    |
| Schema and versioning               | The plugin manifest schema, versioned with DSC  | A [JSON schema][06] published by carapace, without a version |
| Option syntax                       | Objects with named properties                   | A compact string, like `-f, --file=*`                        |
| Named positional arguments          | Yes                                             | No, positions only                                           |
| Values with descriptions            | Yes                                             | Yes, separated by a tab                                      |
| Values from running a command       | No                                              | Yes, through carapace only                                   |
| Generated from argument parsers     | No generators exist yet                         | Generators for clap, cobra, kong, urfave/cli, click, oclif   |
| Completes in `dsc completer` shells | Fully                                           | The static part, see [Native scripts](#native-scripts)       |
| Completes through carapace          | Yes, DSC converts it                            | Yes, passed through with its macros                          |
| Depends on a third-party format     | No                                              | Yes, see [Risks](#risks-of-the-carapace-spec-format)         |

The inline definition is the form to use when the plugin is described by hand or the author
wants one file. The carapace spec file is the form to use when a generator can produce it from
the plugin's argument parser, for example [carapace-spec-clap][07] for `dsclint`, or when the
plugin wants suggestions that carapace computes while the user types.

#### Native scripts

For the shells it supports itself, DSC adds the completion definition of each plugin to the
command tree before it generates the script. It uses every part of an inline definition. For a
carapace spec file it uses the static part:

| Spec element                                                      | Used for native scripts                                      |
| :---------------------------------------------------------------- | :----------------------------------------------------------- |
| `name`, `aliases`, `description`, `hidden`                        | Yes                                                          |
| `commands` (nested, recursive)                                    | Yes                                                          |
| `flags`, `persistentflags` with the modifiers `=` `*` `?` `&` `!` | Yes, for flags in the `-s`, `--long`, and `-s, --long` forms |
| Literal values in `completion.flag`, with descriptions            | Yes                                                          |
| `$files`, `$directories`, and `$executables` in `completion.flag` | Yes, as file, directory, and command completion              |
| Other macros, such as `$(...)` and `$carapace.*`                  | No. The shell falls back to its default completion.          |
| `completion.positional`, `positionalany`, `dash`, `dashany`       | Literal values only                                          |
| `exclusiveflags`, `run`, `parsing`, `documentation`, `examples`   | No                                                           |

Spec elements DSC doesn't recognize are ignored, so a spec that uses more of the format still
works.

#### `dsc completer carapace`

`carapace` is added as a value of the `SHELL` argument. The command writes one carapace spec for
`dsc`: the built-in command tree, plus one entry under `commands` per plugin.

- For a plugin with a carapace spec file, the entry is that spec, complete with its macros.
- For a plugin with an inline definition, DSC converts the definition into the entry.
- For a plugin without a completion definition, the entry delegates to a completer named
  `dsc-<command>` and falls back to file completion. This is [the convention carapace uses][08] for the plugins of `git`,
  `gh`, and `cargo`, so a user can still add a spec of their own for that plugin.

The user saves the output as `dsc.yaml` in the carapace user spec directory. Carapace then
completes `dsc` in every shell it supports, which adds Nushell, Xonsh, Oil, and others to the
shells above, and it evaluates the dynamic macros that the native scripts skip.

DSC has no runtime dependency on carapace. A user who doesn't install it loses nothing they have
today.

### Security

- **Built-in commands can't be replaced.** They are matched before any plugin, and a manifest
  that claims a built-in name is skipped. Automation that calls `dsc config` or `dsc resource`
  can't be redirected by installing a plugin.
- **No new trust boundary.** A plugin runs with the caller's privileges, like any executable.
  DSC runs only what a manifest in the resource path names, which is the boundary resources and
  extensions have today. The difference favors plugins: an extension with the `discover`
  capability runs during every resource operation, and a plugin runs only when its command is
  typed.
- **No search in the working directory.** DSC searches the resource path. The working directory
  is only searched when the user put it on `PATH`.
- **Listing doesn't execute anything.** `dsc --help`, `dsc plugin list`, and `dsc completer` read
  manifests and spec files. They never start a plugin.
- **Administrators keep control.** `plugins.enabled` and `resourcePath.restricted` in the policy
  file remove plugins, or limit them to chosen directories.
- **Trust for artifacts applies.** The trust RFC in [#1687][09] covers manifests and the
  executables they name. When it is implemented, plugin manifests fall under the same policy,
  and `dsc plugin list` reports the trust property that RFC adds to `dsc resource list`.
- **Carapace spec files can name commands.** An inline completion definition can't run anything.
  A carapace spec can contain macros that run a command
  when the user presses the Tab key. DSC's native scripts never run them. The output of
  `dsc completer carapace` carries them into the user's carapace configuration, so the existing
  advice to review the output of `dsc completer` before using it applies.

### `dsclint` as the first plugin

- The DSC packages add `dsclint.dsc.plugin.json` and `dsclint.completion.yaml` next to the
  `dsclint` executable that [#1768][02] already ships.
- `dsc lint <arguments>` is equivalent to `dsclint <arguments>`. The `dsclint` executable stays
  directly usable.
- `dsclint` keeps its own `--trace-level`, `--trace-format`, `--progress-format`, and
  `--ignore-settings-file` options for standalone use. When it is started through `dsc`, the
  environment variables provide the defaults, and an option given after `lint` takes precedence.
- The reference documentation presents `dsc lint` as the command and `dsclint` as its executable.

### Guidelines for plugin authors

These aren't enforced, but a plugin that follows them feels like a part of `dsc`:

- Name the executable `dsc-<command>`, like `dsc-graph` for `dsc graph`. That is the convention of
  `git`, `cargo`, `dotnet`, and `kubectl`, and it shows which executables belong to `dsc`. DSC
  doesn't use the name to find a plugin. It always needs a manifest.
- Use the option style of `dsc`: `--long-option` and `-s`, with `--help` for help. Don't use
  forms like `/option` or `/?`.
- When `DSC_PLUGIN_COMMAND` is set, show the usage in help as `dsc <command>`.
- Write results to standard output and messages to standard error. Honor `DSC_TRACE_LEVEL` and
  `DSC_TRACE_FORMAT` for the messages.
- Offer `--output-format` with the values `json`, `pretty-json`, and `yaml` when the result is
  structured.
- Use the DSC exit codes where their meaning fits: `0` for success, `1` for invalid arguments,
  `2` for a failure, and `4` for invalid input.
- Use `DSC_EXE` to call DSC instead of searching `PATH` for `dsc`.

### Implementation phases

1. The manifest and its schema, discovery, dispatch, the environment contract, help,
   `dsc plugin list`, the `plugins.enabled` setting, plugin command names in `dsc completer`,
   and the manifest for `dsclint`.
1. Completion definitions: the inline definition, `completion.spec`, their use in native scripts,
   and `dsc completer carapace`.

The first phase stands on its own. The second can change in response to the open question about
the completion definition without affecting plugins that already exist.

## Alternate proposals and considerations

### Prior art

Every command-line tool surveyed dispatches an unknown first argument to something outside its
own executable, and none lets a plugin replace a built-in command. They differ in how they find
plugins, what they know about one before running it, and how the arguments of a plugin get
completed:

| Tool             | Finds plugins by                                           | Metadata before running          | Completion of plugin arguments                                |
| :--------------- | :--------------------------------------------------------- | :------------------------------- | :------------------------------------------------------------ |
| [git][10]        | `git-<name>` in its exec path, then `PATH`                 | None                             | A shell function `_git_<name>` that the plugin installs       |
| [dotnet][11]     | `dotnet-<name>` through a local tool manifest, then `PATH` | None for a tool found on `PATH`  | A separate tool, `dotnet-suggest`                             |
| [cargo][12]      | `cargo-<name>` in `$CARGO_HOME/bin`, then `PATH`           | None                             | A Zsh function `_cargo-<name>`; names only in other shells    |
| [kubectl][13]    | `kubectl-<name>` on `PATH`                                 | None                             | A second executable, `kubectl_complete-<name>`                |
| [GitHub CLI][14] | `gh-<name>` in its own extensions directory                | None from the author             | None                                                          |
| [Docker CLI][15] | `docker-<name>` in fixed `cli-plugins` directories         | JSON the plugin prints when run  | The plugin answers the host's completion request              |
| [Helm][16]       | A `plugin.yaml` manifest in its plugin directories         | The manifest                     | A static `completion.yaml`, or a `plugin.complete` executable |

The [Azure CLI][17] is the exception to both statements: its extensions are Python packages
loaded in process, and they may replace a core command, with a warning.

This RFC takes the following from them:

- Built-in commands always win, as in every tool in the table.
- Arguments, the standard streams, and the exit code pass through unchanged, as in git, cargo,
  and dotnet.
- Options the host parsed reach the plugin as environment variables, as in git and Helm.
- The plugin learns the path of its host (`CARGO`, `GH_PATH`, `HELM_BIN`) and its own directory
  and name (`HELM_PLUGIN_DIR`, `HELM_PLUGIN_NAME`).
- Help has a separate group for plugin commands, as in kubectl and the GitHub CLI, and
  `help <command>` runs the plugin with `--help`, as in cargo and Docker.
- A second plugin with the same name is reported as shadowed, as `kubectl plugin list` does,
  and stays reachable by an unambiguous name, as `gh extension exec` allows.
- A manifest carries the metadata and a static file next to it carries the completions, read only
  when completions are generated, as in Helm.

### Alternatives

- **A file name convention instead of a manifest.** Git, dotnet, cargo, and kubectl run any
  `<tool>-<name>` executable on `PATH`, which needs no file besides the executable. It was
  considered and not chosen as the mechanism for DSC for these reasons:
  - DSC already ships `dsc-bicep-ext`, a gRPC server, which would become the command
    `dsc bicep-ext`. Every future helper executable would need a name that avoids the prefix.
  - A name carries no description, so `dsc --help` could list names only, or would have to run
    every candidate to ask, as Docker does.
  - On Windows a script isn't directly executable. A manifest names the interpreter, which matters
    for a community that writes much of its tooling in PowerShell.
  - DSC already discovers by manifest, and the resource path settings, the policy file, and the
    planned trust model apply to manifests without new rules.
  - `dsclint` keeps its name.

  DSC doesn't fall back to the convention when no manifest provides a command. The convention is
  only the recommended name for the executable of a plugin, as described in
  [Guidelines for plugin authors](#guidelines-for-plugin-authors).
- **A command capability in the extension manifest.** An earlier comment in [#461][01] suggested
  another kind of extension, and the latest suggests a separate `.dsc.plugin.json`. This RFC
  follows the latest. DSC discovers extensions during resource operations and may call them
  without the user asking, while a plugin is looked up only when its command is typed. Keeping
  the kinds apart keeps plugin definitions out of every resource operation and keeps the two
  contracts simple.
- **Declaring arguments in the manifest.** [#461][01] sketched `args` and `argSets`, or JSON
  schemas for input and output, from which DSC would build the command line. That gives uniform
  help and validation, but it turns DSC into a command-line framework and limits a plugin to what
  the manifest can express. Plugins parse their own arguments, and the completion definition covers
  discoverability.
- **Several commands per manifest.** A map of commands would let one manifest add `dsc package`
  and `dsc manifest`. One command per manifest keeps the identity, version, and shadowing rules
  simple, and a manifest list covers a bundle.
- **Hooks into existing commands.** [#461][01] also describes cache and resolver hooks that DSC
  calls during `dsc config`. Those are extension capabilities, in the same family as `discover`
  and `import`, and aren't part of this RFC.
- **An installer, such as `dsc plugin install`.** The GitHub CLI, Helm, dotnet, and the Azure CLI
  have one. DSC has no installer for resources or extensions either. Plugins are distributed the
  way those are, and a future package story should cover all three.
- **Dynamic completion.** kubectl, Docker, and Helm can ask a plugin for completions while the
  user types. For `dsc` that needs clap's dynamic completion engine, which is still behind the
  `unstable-dynamic` feature ([clap#3166][18]), and it runs plugins on every press of the Tab
  key. The static approach can be replaced when that engine is stable. The manifest doesn't
  change. The engine also has a use that doesn't run a plugin: `dsc` itself can supply values it
  knows, such as resource type names, for built-in and plugin commands. The feature builds with
  stable Rust, so `dsc` can enable it behind a crate feature to evaluate it while releases keep
  the static scripts.
- **Another completion format.** These formats were compared with the carapace spec and the
  inline definition. Whichever format a plugin uses, DSC can only use its static part for the
  scripts from `dsc completer`, which are the only completions that need no other tool and work
  in Windows PowerShell 5.1. A format therefore has to be readable by DSC, and its own engine can
  only be an optional extra.
  - **The [`usage`][23] spec.** It is the most expressive of the formats: named positional
    arguments with a count, groups of exclusive options, and a `mount` node for commands that
    plugins provide. A spec can only be written in KDL, not in JSON or YAML, and it has no
    published schema. The completion scripts aren't static: they call the `usage` tool on every
    press of the Tab key, so every user needs it installed. Values computed by a command run
    through `sh`, with a fallback to `cmd` on Windows that only handles a plain command. Support
    for Windows PowerShell 5.1 isn't stated. The project had five major versions in 2026 and
    depends largely on one maintainer.
  - **The Fig completion spec.** A spec is a JavaScript or TypeScript module, not a data file,
    and every tool that reads one runs it as code. No parser exists outside JavaScript. The
    [repository of specs][24] hasn't merged a change since May 2025, the product it was made for
    is discontinued, and its successor [removed autocomplete][25]. The tools that still read the
    format are Microsoft's: [`inshellisense`][26] and the terminal suggestions in Visual Studio
    Code, for which `azd` generates a Fig spec. `inshellisense` runs in Windows PowerShell, but
    it isn't Tab completion: it wraps the shell and draws its own list, and it needs its own
    runtime. Fig could become an export of `dsc completer` for Visual Studio Code. It doesn't fit
    in a manifest.
  - **[OpenCLI][27].** A JSON or YAML description of a command line with a JSON schema, from the
    Spectre.Console community. It is a draft at version 0.1. It describes options and named
    arguments, but has no place to say that a value is a file or a directory, and no tool
    generates completions from it yet.
  - **Helm's `completion.yaml`.** It is specific to Helm.

  The carapace spec is the only one of these that is a data file with a schema, that DSC can read
  without running another tool, and that has generators for common argument parsers. That is why
  it is the external format this RFC accepts next to the inline definition.
- **Only one of the two forms.** Accepting only the inline definition would keep a third-party
  format out of the manifest, and authors would lose the generators and the suggestions that
  carapace computes. Accepting only the carapace spec file would leave DSC without a format it
  controls, with the risks described in
  [Risks of the carapace spec format](#risks-of-the-carapace-spec-format). This RFC proposes
  both, and the choice is an open question.
- **Requiring carapace.** Carapace could replace `dsc completer` entirely. It needs a separate
  binary, [it requires PowerShell 7][19] while DSC users also run Windows PowerShell 5.1, and it
  has [no machine-wide directory for specs][20] that an installer could write to. It stays
  optional.
- **Moving built-in commands out.** `completer`, `server`, and `schema` could become plugins to
  shrink the engine further. This RFC doesn't propose it.
- **Further ideas left out of the first version.** Each of these can be added later without
  breaking a plugin that already exists:
  - A property that states the `dsc` versions a plugin requires, like the minimum version of the
    Azure CLI extensions.
  - Settings beyond `plugins.enabled`: allow and block lists of plugin types, a preferred plugin
    for a command that several plugins define, and settings that a plugin defines for itself.
    These belong in a design that covers resources, extensions, and plugins together.
  - Plugins found through discovery extensions. DSC would ask the extensions only for a command
    that is neither built in nor found in a manifest on disk, and would cache the result. That
    needs a way to ask an extension for one kind of manifest, which the `discover` capability
    doesn't have today.
  - Plugins that add a subcommand to a built-in command, like `dsc config graph`. The `command`
    object can gain a property that names the parent command.
  - A context argument, like `{ "contextArg": "--dsc-context" }` in `command.args`, that passes
    the values of the environment variables as one JSON object with a published schema.
  - Letting DSC process what a plugin writes: trace messages on standard error in the format that
    resources use, progress as asked for in [#46][28], and the formatting of structured output. A
    plugin would opt in through its manifest. Inherited streams stay the default.
  - A DSC server that DSC starts for the plugin, so that a plugin that calls back into DSC doesn't
    pay the startup cost on every call.
  - Plugin commands as tools of the MCP server.

### Risks of the carapace spec format

- The format has no version field and its schema URL isn't versioned. It has changed
  incompatibly before, for example when its macro prefix was renamed.
- The schema doesn't allow additional properties, so DSC can't add keys of its own to a spec.
- A spec describes flags and nested commands well. It doesn't describe named positional arguments
  or the types of values.
- The project appears to depend largely on a single maintainer.

DSC limits the exposure by reading a small, documented subset, by ignoring what it doesn't
recognize, and by keeping the spec out of dispatch. The inline definition doesn't have these
risks, and a plugin can move to it without changing anything else in its manifest.

### Open questions

1. What should the completion definition become? The review of this RFC raised three linked
   proposals for the working group:
   - Rename the property to `spec` and accept either an inline definition or the path of a spec
     file. The same definition can then feed help, reference documentation, and input validation
     later, not only completion.
   - Define the spec as a DSC dialect of [OpenCLI][27] instead of a new format. The OpenCLI schema
     doesn't forbid additional properties, so DSC can add what it lacks, such as the kind of a
     value, a description for a value, and a default value. DSC can't rename what OpenCLI defines.
   - Leave the carapace spec file and `dsc completer carapace` out of this RFC, and support other
     formats later through an extension.
1. Should DSC skip plugin manifests in directories that non-administrators can write to when it
   runs elevated, using the path permission check from [#1760][21]? The same question exists for
   resource and extension manifests, so the answer should be the same for all three.

## Related work items

- [#461][01] - Asks for plugins for `dsc`. This RFC specifies the command plugins from that
  discussion and leaves the cache and resolver hooks to extensions.
- [#1768][02] - Adds the `dsclint` executable, the first plugin.
- [#1766][03] - The RFC for linting. Its command becomes the plugin command `dsc lint`.
- [#591][22] - The original request for `dsc lint`, where the question of extension or core was
  first raised.
- [#1687][09] - The RFC for trust in DSC artifacts, which covers plugin manifests and
  executables.
- [#1760][21] - The path permission check that the open question about elevated runs refers to.
- [#46][28] - Asks for child processes to take part in progress reporting, which is how a plugin
  could report progress through DSC later.

[01]: https://github.com/PowerShell/DSC/issues/461
[02]: https://github.com/PowerShell/DSC/pull/1768
[03]: https://github.com/PowerShell/DSC/pull/1766
[04]: https://carapace.sh/
[05]: https://carapace-sh.github.io/carapace-spec/
[06]: https://carapace.sh/schemas/command.json
[07]: https://github.com/carapace-sh/carapace-spec-clap
[08]: https://github.com/carapace-sh/carapace-bin/blob/master/docs/src/spec/embed.md
[09]: https://github.com/PowerShell/DSC/pull/1687
[10]: https://git-scm.com/docs/git
[11]: https://learn.microsoft.com/dotnet/core/tools/global-tools
[12]: https://doc.rust-lang.org/cargo/reference/external-tools.html
[13]: https://kubernetes.io/docs/tasks/extend-kubectl/kubectl-plugins/
[14]: https://cli.github.com/manual/gh_extension
[15]: https://github.com/docker/cli/tree/master/cli-plugins
[16]: https://helm.sh/docs/topics/plugins/
[17]: https://learn.microsoft.com/cli/azure/azure-cli-extensions-overview
[18]: https://github.com/clap-rs/clap/issues/3166
[19]: https://github.com/carapace-sh/carapace-bin/issues/2112
[20]: https://github.com/carapace-sh/carapace-bin/issues/1336
[21]: https://github.com/PowerShell/DSC/issues/1760
[22]: https://github.com/PowerShell/DSC/issues/591
[23]: https://usage.jdx.dev/
[24]: https://github.com/withfig/autocomplete
[25]: https://kiro.dev/docs/cli/autocomplete/
[26]: https://github.com/microsoft/inshellisense
[27]: https://opencli.org/
[28]: https://github.com/PowerShell/DSC/issues/46

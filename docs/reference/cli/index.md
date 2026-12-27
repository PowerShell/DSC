---
description: Command line reference for the 'dsc' command
ms.date:     05/05/2026
ms.topic:    reference
title:       dsc
---

# dsc

## Synopsis

Apply configuration or invoke specific resources to manage software components.

## Syntax

```sh
dsc [Options] <COMMAND>
```

## Commands

### completer

The `completer` command returns a shell script that, when executed, registers completions for the
given shell. For more information, see [dsc completer][01].

### config

The `config` command manages a DSC Configuration document. You can use it to:

- Get the current state of the configuration.
- Test whether a configuration is in the desired state.
- Set a configuration to the desired state.

For more information, see [dsc config][02].

### discovery

Use `dsc discovery invalidate` to clear DSC's discovery metadata cache, or pass
`--path <PATH>` to clear entries for one manifest or directory. DSC rebuilds those entries on the
next discovery. This does not remove installed resources or clear caches owned by extensions.
For a running DSC MCP server, use `invalidate_dsc_discovery_cache` with the optional `path`
argument to refresh its in-memory discovery results without waiting for in-flight Discover
commands. Results from those commands aren't published to the invalidated cache.
New standalone JSON-RPC resource invocations refresh Secret extension definitions without running
Discover providers or action schema commands. An invocation already in flight keeps the definitions
it started with.
Inline schemas supplied by adapters aren't shared across resource lookups.

DSC caches parsed file manifests from the resource search path and from local Discover extensions
when they return file paths. A discovery scan still checks the current search paths, files, and
manifest conditions. The per-user store is limited to 8 MiB and expires entries unused for 30
days. When the cache fills, it keeps manifests already used that day rather than rewriting the
snapshot for each new miss. It lives under `%LOCALAPPDATA%\dsc\discovery-cache` on Windows and
`~/.dsc/discovery-cache` on Linux and macOS, separate from DSC settings and installed resources.
Discovery runs without this cache if its directory or files fail permission checks, in restricted
resource-path mode, or when DSC is elevated. On Windows, snapshot and lock files don't inherit
directory permissions and grant access only to the current user and trusted system principals.
Configuration resource definitions, adapted manifests with inline `content`, manifest lists
containing them, and network discovery results aren't persisted. In-memory network results can be
reused only by lookups that overlapped the original provider discovery, even if an intervening
lookup did not visit that provider.

### function

The `function` command manages DSC functions. You can use it to:

- List the available functions with their descriptions and argument requirements.

For more information, see [dsc function][03]

### mcp

The `mcp` command starts DSC as a Model Context Protocol (MCP) server. For more information, see
[dsc mcp][04].

### resource

The `resource` command manages a DSC Resource. You can use it to:

- List the available resources.
- Get the JSON schema for a resource's instances.
- Get the current state of a resource instance.
- Test whether a resource instance is in the desired state.
- Set a resource instance to the desired state.

For more information, see [dsc resource][05].

### schema

The `schema` command returns the JSON schema for a specific DSC type. For more information, see
[dsc schema][06].

### help

The `help` command returns help information for dsc, a command, or a subcommand.

To get the help for a command or subcommand, use the syntax:

```sh
dsc help <COMMAND> [<SUBCOMMAND>]
```

For example, `dsc help config` gets the help for the `config` subcommand. `dsc help config set`
gets the help for the `config set` subcommand.

You can also use the [--help](#--help) option on a command to display the help information. For
example, `dsc config --help` or `dsc config set --help`.

## Options

### -l, --trace-level

<a id="-l"></a>
<a id="--trace-level"></a>

Defines the minimum message level DSC should emit during an operation. Messages in DSC are
categorized by their level.

The following list shows the valid message levels from highest to lowest level. When this option is
set to any value in the list, DSC emits messages at that level and above.

- `error`
- `warn` (default)
- `info`
- `debug`
- `trace`

> [!WARNING]
> The `trace` level output emits all JSON input/output that DSC processes during execution. DSC
> doesn't sanitize the JSON before emitting it. This trace level is only intended for developer
> use. Never redirect `trace` level output to storage as it might contain sensitive information.

For example, when the log level is `debug`, DSC emits messages for every log level except `trace`.
When the log level is `error`, DSC only emits error messages. DSC ignores every message with a
lower log level.

You can also set the trace level with the [`DSC_TRACE_LEVEL`](#dsc_trace_level) environment
variable. When you specify this option and define the environment variable the option takes
precedence over the level defined by the environment variable.

```yaml
Type         : string
Mandatory    : false
DefaultValue : warn
ValidValues  : [error, warn, info, debug, trace]
LongSyntax   : --trace-level <TRACE_LEVEL>
ShortSyntax  : -l <TRACE_LEVEL>
```

### -f, --trace-format

<a id="-f"></a>
<a id="--trace-format"></a>

Defines the output format to use when emitting trace messages on stderr. DSC supports the following
formats:

- `default` - Emits the message with ANSI console coloring for the timestamp, message level, and
  line number.
- `plaintext` - As `default` but without any console colors.
- `json` - Emits each message as a compressed JSON object with the timestamp, level, message, and
  line number as properties.

```yaml
Type         : string
Mandatory    : false
DefaultValue : default
ValidValues  : [default, plaintext, json]
LongSyntax   : --trace-format <TRACE_FORMAT>
ShortSyntax  : -f <TRACE_FORMAT>
```

### -p, --progress-format

<a id="-p"></a>
<a id="--progress-format"></a>

Defines the progress format to use when emitting progress messages on stderr. DSC supports the
following formats:

- `default` - Shows a progress bar if DSC detects that `stderr` is an interactive terminal; otherwise,
  DSC doesn't show any progress. When `stderr` is interactive and the terminal is recognized or
  advertises progress support (such as `TERM_FEATURES` progress support, `WT_SESSION`,
  `ConEmuANSI=ON`, `WezTerm`, `ghostty`, `herdr`, `tmux >= 3.7`, `PTYXIS_VERSION >= 48`, or
  `KONSOLE_VERSION >= 260400`, unless `TERM=dumb`), DSC also emits OSC 9;4 terminal progress escape
  sequences.
- `none` - Doesn't show any progress.
- `json` - Emits progress as compressed JSON objects with the timestamp, level, message, and line
  number as properties.

```yaml
Type         : string
Mandatory    : false
DefaultValue : default
ValidValues  : [default, none, json]
LongSyntax   : --progress-format <PROGRESS_FORMAT>
ShortSyntax  : -p <PROGRESS_FORMAT>
```

### -V, --version

<a id="-v"></a>
<a id="--version"></a>

Displays the version of the application. When you specify this option, the application ignores all
options and arguments except for [--help](#--help), which overrides this option.

```yaml
Type        : boolean
Mandatory   : false
LongSyntax  : --version
ShortSyntax : -V
```

### -h, --help

<a id="-h"></a>
<a id="--help"></a>

Displays the help for the current command or subcommand. When you specify this option, the
application ignores all other options and arguments.

```yaml
Type        : boolean
Mandatory   : false
LongSyntax  : --help
ShortSyntax : -h
```

## Environment Variables

### DSC_RESOURCE_PATH

By default, the `dsc` command searches for DSC resource manifests in the folders defined by the
`PATH` environment variable. If the `DSC_RESOURCE_PATH` environment variable is defined, `dsc`
searches the folders in `DSC_RESOURCE_PATH` instead of `PATH`.

The `DSC_RESOURCE_PATH` environment must be an environment variable that follows the same
conventions as the `PATH` environment variable for the operating system. Separate folder paths with
a semicolon (`;`) on Windows and a colon (`:`) on other platforms.

### DSC_TRACE_LEVEL

By default, the `dsc` command uses the `warning` trace level. If the `DSC_TRACE_LEVEL` environment
variable is defined, `dsc` uses the defined value as the default trace level instead. When you
specify the [`--trace-level`](#--trace-level) option it _always_ overrides the default value and
the environment variable.

When defining the `DSC_TRACE_LEVEL` environment variable, always use the uppercase format for the
trace level:

- `ERROR`
- `WARNING`
- `INFO`
- `DEBUG`
- `TRACE`

## Exit Codes

The `dsc` command uses semantic exit codes. Each exit code represents a different result for the
execution of the command.

| Exit Code |                                                 Meaning                                                 |
| :-------: | :------------------------------------------------------------------------------------------------------ |
|    `0`    | The command executed successfully without any errors.                                                   |
|    `1`    | The command failed because it received invalid arguments.                                               |
|    `2`    | The command failed because a resource raised an error.                                                  |
|    `3`    | The command failed because a value couldn't be serialized to or deserialized from JSON.                 |
|    `4`    | The command failed because input for the command wasn't valid YAML or JSON.                             |
|    `5`    | The command failed because a resource definition or instance value was invalid against its JSON schema. |
|    `6`    | The command was cancelled by a <kbd>Ctrl</kbd>+<kbd>C</kbd> interruption.                               |

## Notes

DSC expects input strings to use UTF-8 encoding. When you pass input from stdin or the path to a
file, ensure that the input is encoded as UTF-8.

<!-- Link reference definitions -->
[01]: completer/index.md
[02]: config/index.md
[03]: function/index.md
[04]: server/index.md
[05]: resource/index.md
[06]: schema/index.md

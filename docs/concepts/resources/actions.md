---
description: >-
  This article explains DSC action resources, outlines their distinctions from state-managing
  resources, and provides guidance for authoring an action resource.
ms.date:     01/02/2027
ms.topic:    conceptual
title:       DSC action resources
---

# DSC action resources

Many DSC resources focus on maintaining a specific state. You define the desired state, and DSC
changes the target system to match.

Some actions don't involve maintaining a state. Examples include restarting a service or
terminating a process.

Actions are resources used to perform such tasks. To use an action, add it to your
configuration document just like any other resource. DSC runs the action's command on the target
system.

DSC provides several built-in actions:

- [Microsoft.System.Action/TerminateProcess][01] terminates processes on Windows, Linux and macOS.
- `Microsoft.Windows.Action/RestartService` restarts a Windows service.

## How an action differs from other resources

| Behavior                    | Resource that manages state                                                            | Action                                          |
|:----------------------------|:---------------------------------------------------------------------------------------|:------------------------------------------------|
| Test before **Set**         | DSC tests the instance and skips the **Set** operation when it's in the desired state. | DSC always runs the action.                     |
| Result of **Set**           | The state before and after, and the changed properties.                                | The output of the action as both states.        |
| `_exist` defined as `false` | DSC can invoke the **Delete** operation.                                               | DSC runs the action.                            |
| What-if mode                | DSC can simulate the change from a test.                                               | The action supports it, or DSC raises an error. |
| `dsc resource` commands     | Supported.                                                                             | Not supported.                                  |
| Manifest                    | A resource manifest.                                                                   | An action manifest.                             |

Unlike other DSC resources, actions are not idempotent. This means running `dsc config set`
multiple times will run the action multiple times.

## Using an action in a configuration

You define actions as resource instances, as in the following example configuration.

```yaml
$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
resources:
  - name: Terminate selected process
    type: Microsoft.System.Action/TerminateProcess
    properties:
      pid: 1234
```

```powershell
dsc config set --file terminate.config.dsc.yaml
```

DSC processes configuration instances sequentially and honors the `dependsOn` property. Use
`dependsOn` to specify action sequence. For example, if you change a configuration file of a
service, you would use dependsOn to first change the file, then restart the service.

The results for actions are similar to standard DSC resources. For **Set** operations, the action
command is ran and its output is returned in both `beforeState` and `afterState`. DSC will not
display any changed properties.

### Supported operations

Most actions only support the **Set** operation.

This affects configuration documents containing actions:

- `dsc config set` executes the action command.
- Running `dsc config get` or `dsc config test` on actions will fail. DSC raises an error
  similar to:

  ```text
  Not supported: Unsupported operation 'Get' for action 'Microsoft.System.Action/TerminateProcess'
  ```

If you have actions in your configuration, it's best to separate them out into a different
configuration document when you need to run `dsc config get` or `dsc config test` for other
instances.

If actions have the **Test** capability, they will always report that the instance is in the desired
state. DSC will run the command anyway and return the results as state of the resource.

### What-if mode

Actions have no state to compare so DSC can not perform simulated runs on them. When running
`dsc config set` with the `--what-if` option:

- If the action supports what-if, DSC runs the command passing the what-if argument specified in
  the action manifest. The action displays any changes it would make, without making the changes.
- If what-if is not supported DSC displays an error and stops.

  ```text
  Operation: The action 'Microsoft.System.Action/TerminateProcess' does not support WhatIf execution
  ```

### Finding actions

To list actions on a computer use `dsc action list`. This command will also list the actions
requirements to run, what permissions are required to run the action, and the output the action
will produce.

```powershell
dsc action list
dsc action list 'Microsoft.Windows.Action/*'
```

Actions cannot be called by `dsc resource` commands. To call an action with `dsc resource set`
would result in an error. To run an action you have to create a configuration document with that
action as the only instance in the document.

The [DSC MCP server][02] can list, display, and run actions.

## When to write an action

Author an action resource when all the following conditions are met:

- The task does not provide a state that can be obtained by a **Get** operation, or tested by a
  **Test** operation.
- This task should run each time, not only when the state of the target system is different than
  desired.
- The task may be ran several times, or at any time.

If you have a task that can represent a state, even a very simple state, implement it as a
resource with a **Set** operation. For example “The service is running” represents a state, while
“The service was restarted” doesn't.

To avoid writing a **Test** operation, do not use an Action resource. If the **Get** operation of
a resource provides the required state properties, DSC can test it for you. See
[DSC resource capabilities][03] for more information.

## Authoring an action

Each action must have its own manifest file. DSC looks for action manifest files in the same
locations as resource manifests. Valid file extensions for action manifests include:

- `.dsc.action.json`
- `.dsc.action.yaml`
- `.dsc.action.yml`

Actions may also be defined in the `actions` array in a `.dsc.manifests.json` file, next to the
`resources` array.

The following example manifest defines an action for restarting a service:

```json
{
    "$schema": "https://aka.ms/dsc/schemas/v3/bundled/action/manifest.json",
    "type": "Example.Action/RestartService",
    "version": "0.1.0",
    "description": "Restarts a service.",
    "tags": ["Service"],
    "supportedOperations": ["set"],
    "invoke": {
        "executable": "example-service",
        "args": [
            "restart",
            { "jsonInputArg": "--input", "mandatory": true },
            { "whatIfArg": "--what-if" }
        ],
        "requireSecurityContext": "elevated",
        "inputSchema": {
            "embedded": {
                "type": "object",
                "required": ["name"],
                "additionalProperties": false,
                "properties": {
                    "name": { "type": "string", "minLength": 1 }
                }
            }
        }
    },
    "exitCodes": {
        "0": "Success",
        "1": "The service doesn't exist"
    }
}
```

### Manifest properties

Action manifests include the following properties:

- `$schema` (required): URI of action manifest schema.
- `type` (required): Fully qualified type name of the action. Actions built into DSC use a
  namespace ending with `.Action`.
- `version` (required): Version of the action using semantic versioning.
- `invoke` (required): Command line DSC runs. See [The invoke command](#the-invoke-command).
- `supportedOperations`: Operations the action can perform such as `get`, `set`, `test`,
  `export`. If omitted, only `set` is supported.
- `description`, `author`, `tags`: Explanatory text that `dsc action list` shows.
- `condition`: Expression DSC evaluates to determine if the action is discoverable. If the
  expression returns `false`, DSC doesn't discover the action.
- `deprecationMessage`: Message that DSC shows when this action is used.
- `exitCodes`: Meanings of action exit codes. DSC always treats `0` as success.

### The invoke command

Actions represent a single command that DSC executes to perform any of the operations the action
supports.

The `invoke` property contains these fields:

- `executable` (required): The executable command to run.
- `args`: Command arguments. Can be strings, JSON input arguments, expressions or what-if
  arguments.
- `inputSchema`: JSON Schema that describes the instance properties. Specify as `embedded` with
  the schema, or as `command` referencing a command that returns the schema.
- `outputSchema`: JSON Schema to describe the action's output.
- `requireSecurityContext`: For actions requiring special privileges, such as 'elevated'.

Actions can not declare a JSON-RPC process to start. DSC always launches the specified executable.

### Input

DSC validates instance properties against `inputSchema` before executing the command.

- If the arguments include a JSON input argument, DSC passes the properties as a JSON string to
  that argument.
- Otherwise DSC writes properties as JSON to the process's standard input.
- If properties are not specified for an action DSC does not supply any input. Unlike state
  resources actions are not supplied with an empty object as input. Since DSC validates null
  against the input schema, actions are only allowed with no properties if the schema explicitly
  allows null.

If an action does not define an inputSchema, it does not accept input. DSC will fail to execute an
instance of such an action if properties are defined in the instance.

### Output

The action may write up to one JSON value to stdout.

- If no output is written, DSC returns 'null'.
- If the action does write output, DSC validates that output against `outputSchema`. If
  `outputSchema` is not defined, DSC validates the output against `inputSchema`.

Define `outputSchema` if the output structure differs from the input. For example,
`Microsoft.System.Action/TerminateProcess` accepts a `pid` or `name` and returns a `terminated`
array listing processes that were ended.

### Supporting what-if mode

To enable what-if mode, include a what-if argument in `args`:

```json
{ "whatIfArg": "--what-if" }
```

DSC only includes this argument during what-if runs. If this argument is present, the action
should output what it would normally change without actually making any changes to the system.

Actions should support the what-if parameter to enable use of `--what-if` with `dsc config set` to
preview actions changes. If what-if is not supported, configuration documents containing the
action will fail with `dsc config set --what-if`.

## See also

- [DSC resource kinds][04]
- [DSC resource operations][05]
- [DSC resource capabilities][06]
- [Microsoft.System.Action/TerminateProcess][01]

<!-- Link reference definitions -->
[01]: ../../reference/resources/Microsoft/System/Action/TerminateProcess/index.md
[02]: ../dsc-mcp-server.md
[03]: ./capabilities.md#test
[04]: ./kinds.md
[05]: ./operations.md
[06]: ./capabilities.md

---
description: >-
  Describes the operations available for DSC resources, what DSC sends to a resource for each
  operation, and what the resource returns.
ms.date:     01/02/2027
ms.topic:    conceptual
title:       DSC resource operations
---

# DSC resource operations

DSC defines a set of operations that resources can implement. DSC invokes the operations to use
resources for different tasks. Not every resource implements every operation.

The general operations for managing system state are [Get](#get-operation),
[Test](#test-operation), and [Set](#set-operation). A resource can also implement
[Delete](#delete-operation) and [Export](#export-operation). DSC uses the
[List](#list-operation), [Validate](#validate-operation), and [Resolve](#resolve-operation)
operations for adapter and importer resources.

This article describes each operation, the data DSC sends to the resource, and the data the
resource returns. It doesn't describe how the data travels. A resource receives its input and
returns its output in one of two ways:

- DSC starts an executable for each operation. For more information, see
  [Anatomy of a command-based DSC Resource][01].
- DSC keeps one process running and sends every operation to it as a JSON-RPC request. For more
  information, see [Authoring a JSON-RPC resource][02].

## Operations and commands

The following table shows which operation DSC invokes for each command.

| Command               | Operations DSC invokes for each instance               |
| :-------------------- | :----------------------------------------------------- |
| `dsc resource get`    | **Get**, or **Export** when you use the `--all` option |
| `dsc resource test`   | **Test**                                               |
| `dsc resource set`    | **Get**, then **Set**                                  |
| `dsc resource delete` | **Delete**                                             |
| `dsc resource export` | **Export**                                             |
| `dsc config get`      | **Get**                                                |
| `dsc config test`     | **Test**                                               |
| `dsc config set`      | **Test**, **Get**, then **Set** or **Delete**          |
| `dsc config export`   | **Export**                                             |

The `dsc config set` and `dsc resource set` commands don't behave the same way. For more
information, see [Set operation](#set-operation).

## Input and output

For every operation that takes input, DSC sends one JSON object. The object contains the
properties of one resource instance. Before DSC invokes the resource, it validates the object
against the [resource instance schema][03]. If the object isn't valid, DSC raises an error and
doesn't invoke the resource.

An instance in a configuration document doesn't have to define the `properties` field. When it
doesn't:

- For the **Test** and **Set** operations, DSC sends an empty object (`{}`). A resource can always
  parse the input for these operations as JSON.
- For the **Get** and **Export** operations, DSC doesn't send any input.

The resource returns the state of an instance as one JSON object. DSC validates the object
against the resource instance schema. If the object isn't valid, the operation fails.

A resource reports a failure with a nonzero exit code or, for a JSON-RPC resource, an error
response. When an operation fails during a configuration operation, DSC stops and doesn't process
the remaining instances.

## Get operation

The **Get** operation returns the actual state of a specific resource instance on the system.

This operation is only available for resources that have the [get capability][04].

DSC invokes the **Get** operation when you use the following commands:

- `dsc resource get` to return the actual state for a resource instance.
- `dsc config get` to return the actual state for every instance in a configuration document.

DSC also invokes the **Get** operation as part of other operations:

- Before a **Set** operation, to record the state of the instance before the change.
- After a **Set** operation, when the resource doesn't return the state itself.
- Before and after a **Delete** operation in a configuration.
- For a synthetic test, when the resource doesn't implement the **Test** operation.

| Direction | Data                                                                     |
| :-------- | :----------------------------------------------------------------------- |
| Input     | The properties that identify the instance. The input can include others. |
| Output    | The actual state of the instance as one JSON object.                     |

When the instance doesn't exist, a resource that has the [_exist][05] canonical property returns
the identifying properties with `_exist` set to `false`. The resource doesn't report an error.

## Test operation

The **Test** operation compares the actual state of a specific resource instance on the system to a
specified desired state. The result indicates not only whether the instance is in the desired state
but also _how_ the actual state differs from the desired state.

If a resource doesn't have the [test capability][06], DSC synthetically tests the resource. For a
synthetic test, DSC invokes the **Get** operation and compares each property in the desired state
with the actual state.

DSC invokes the **Test** operation when you use the following commands:

- `dsc resource test` to test the desired state of a specific resource instance.
- `dsc config test` to test the desired state of every instance in a configuration document.
- `dsc config set` to decide whether an instance needs the **Set** operation.

| Direction | Data                                                                 |
| :-------- | :------------------------------------------------------------------- |
| Input     | The desired state of the instance.                                   |
| Output    | The actual state of the instance. The shape depends on the manifest. |

The [test.return][07] property in the resource manifest defines the output:

- `state` - The resource returns the actual state as one JSON object. The object can include the
  [_inDesiredState][08] canonical property. When it does, DSC uses that value as the result. When
  it doesn't, DSC compares the desired state with the returned state.
- `stateAndDiff` - The resource returns the actual state and an array with the names of the
  properties that aren't in the desired state.

When the manifest doesn't define `test.return`, DSC ignores the output. It invokes the **Get**
operation and compares the result with the desired state.

## Set operation

The **Set** operation enforces the desired state of a resource instance on a system. The result
indicates how the resource modified the system.

This operation is only available for resources with the [set capability][09].

DSC invokes the **Set** operation when you use the following commands:

- `dsc resource set` to enforce the desired state of a specific resource instance.
- `dsc config set` to enforce the desired state defined by a configuration document.

| Direction | Data                                                    |
| :-------- | :------------------------------------------------------ |
| Input     | The desired state of the instance.                      |
| Output    | Nothing, or the state of the instance after the change. |

The [set.return][10] property in the resource manifest defines the output:

- `state` - The resource returns the state of the instance after the change as one JSON object.
  DSC compares it with the state before the change to find the changed properties.
- `stateAndDiff` - The resource returns the state after the change and an array with the names of
  the properties it changed.

When the manifest doesn't define `set.return`, the resource returns no output. DSC invokes the
**Get** operation again to retrieve the state after the change.

### How DSC processes a Set operation

For each instance in a `dsc config set` command, DSC takes the following steps:

1. DSC validates the desired state against the resource instance schema.
1. DSC invokes the **Test** operation. If the instance is in the desired state, DSC reports the
   instance as unchanged and doesn't invoke the resource again for this instance.

   DSC skips this step when the manifest defines [set.implementsPretest][11] as `true`. That
   setting indicates that the resource tests the instance itself.
1. DSC invokes the **Get** operation to record the state before the change.
1. DSC invokes the **Set** operation.
1. DSC reads the state after the change from the output of the resource, or invokes the **Get**
   operation when the resource returns no output.

The `dsc resource set` command always skips the second step. It invokes the **Set** operation even
when the instance is already in the desired state. Use `dsc resource test` first when you need to
know whether a change is required.

> [!NOTE]
> The steps are different for an instance that defines `_exist` as `false`. For more information,
> see [Set or Delete in a configuration](#set-or-delete-in-a-configuration).

## Delete operation

The **Delete** operation removes a resource instance from a system. The operation returns no output.

This operation is only available for resources with the [delete capability][12].

DSC invokes the **Delete** operation when you use the following commands:

- `dsc resource delete` to remove a specific resource instance.
- `dsc config set` for an instance that defines `_exist` as `false`, when the resource doesn't
  handle that property in the **Set** operation.

| Direction | Data                                       |
| :-------- | :----------------------------------------- |
| Input     | The properties that identify the instance. |
| Output    | Nothing.                                   |

A resource shouldn't report an error when the instance to remove doesn't exist.

### Set or Delete in a configuration

A configuration document has no separate way to ask for a deletion. You define the [_exist][05]
canonical property as `false` for the instance, and you run `dsc config set`. DSC then decides
which operation to invoke:

| The resource has                                   | DSC invokes                       |
| :------------------------------------------------- | :-------------------------------- |
| The [setHandlesExist][13] capability               | **Set**                           |
| The `delete` capability, but not `setHandlesExist` | **Get**, **Delete**, then **Get** |
| Neither capability                                 | Nothing. DSC raises an error.     |

When `_exist` is `true` or isn't defined, DSC always invokes the **Set** operation.

When DSC invokes the **Delete** operation in a configuration, it invokes the **Get** operation
before and after. It reports the two results as the `beforeState` and `afterState` of the
instance, and it reports the properties that differ between them as the changed properties. DSC
doesn't invoke the **Test** operation first, so a resource must accept a **Delete** operation for an
instance that is already gone.

An [action resource][14] is an exception. DSC always invokes the **Set** operation for an action,
whatever the value of `_exist`.

## What-if mode

With the `--what-if` option, the `dsc config set`, `dsc resource set`, and `dsc resource delete`
commands report the changes they would make. They don't change the system.

What-if isn't a separate operation. DSC invokes the **Set** or **Delete** operation and tells the
resource not to change anything. A resource that supports this has the [whatIf capability][15].
How DSC tells the resource depends on how DSC invokes it:

- For an executable, DSC adds the argument that the manifest defines as `whatIfArg`.
- For a JSON-RPC resource, DSC sets `executionType` to `whatIf` in the request. The manifest must
  define `supportsWhatIf` as `true` for the operation.

| Operation  | Output in what-if mode                                                     |
| :--------- | :------------------------------------------------------------------------- |
| **Set**    | The state the instance would have after the change.                        |
| **Delete** | A JSON object. It can contain messages in the `_metadata.whatIf` property. |

For the **Set** operation, the manifest can define `set.whatIfReturns` when the output in what-if
mode has a different shape than `set.return`. The returned state can also include messages in
`_metadata.whatIf`. DSC shows the messages with the result for the instance.

For the **Delete** operation in a configuration, DSC still invokes the **Get** operation before
and after. Nothing changed, so both results are the same.

### Synthetic what-if

When a resource doesn't support what-if mode, DSC doesn't invoke the **Set** or **Delete**
operation at all. In a configuration, it invokes the **Test** operation and builds the result
from it. DSC reports the actual state as the state before the change and the desired state as the
state after the change. The properties that aren't in the desired state become the changed
properties.

A synthetic what-if can only report what the **Test** operation can see. It can't report a change
that would fail, or a side effect such as a service restart.

DSC can't simulate the **Set** operation in two cases, and raises an error:

- The manifest defines `set.implementsPretest` as `true`. DSC can't tell whether the resource
  would change the instance.
- You use the `dsc resource set` command, which never invokes the **Test** operation.

> [!NOTE]
> Older resources define a separate `whatIf` command in the manifest. DSC still invokes that
> command and writes a warning. Define `whatIfArg` or `supportsWhatIf` for the **Set** operation
> in new resources.

## Export operation

The **Export** operation retrieves the actual state for every instance of the resource on a system.
The result is a configuration document that includes the exported instances.

If a resource doesn't have the [export capability][16], DSC synthetically exports the resource.
For more information, see [Synthetic export][17].

DSC invokes the **Export** operation when you use the following commands:

- `dsc resource export` to return a configuration document that enumerates the actual state for
  every instance of a specific resource.
- `dsc config export` to return a configuration document that enumerates the actual state for every
  instance in a configuration document.
- `dsc resource get` with the `--all` option to return the actual state for every instance of a
  specific resource as an array of **Get** operation results.

| Direction | Data                                                                  |
| :-------- | :-------------------------------------------------------------------- |
| Input     | Nothing, or an object with the properties to filter the instances by. |
| Output    | The actual state of every matching instance.                          |

An executable writes each instance as a separate line of JSON. A JSON-RPC resource returns one
array that contains the instances.

A resource only receives a filter when it supports one. When the manifest defines
[export.supportsFiltering][18] as `false`, DSC raises an error for an **Export** operation with
input.

## List operation

The **List** operation retrieves the available adapted resources for a specific DSC adapter
resource.

This operation is only available for [adapter resources][19].

## Validate operation

The **Validate** operation indicates whether an instance of the resource is validly defined.
Command resources use their resource instance schema for validation. Adapter resources implement
the **Validate** operation to enable DSC to validate adapted resources, which might not have a
defined JSON Schema.

DSC invokes the **Validate** operation on adapter resources when validating adapted resource
instances in a configuration document or when you use the `dsc resource` commands to directly
invoke an adapted resource.

## Resolve operation

The **Resolve** operation processes an importer resource instance to return a configuration
document.

This operation is only available for resources with the [resolve capability][20]. This operation
is primarily useful for [importer resources][21].

## See also

- [DSC resource capabilities][22]
- [DSC resource kinds][23]
- [DSC resource properties][24]
- [DSC action resources][14]
- [Authoring a JSON-RPC resource][02]
- [DSC command reference][25]

<!-- Link reference definitions -->
[01]: ./anatomy.md#dsc-resource-executables
[02]: ./jsonrpc-resources.md
[03]: ./anatomy.md
[04]: ./capabilities.md#get
[05]: ../../reference/schemas/resource/properties/exist.md
[06]: ./capabilities.md#test
[07]: ../../reference/schemas/resource/manifest/test.md#return
[08]: ../../reference/schemas/resource/properties/inDesiredState.md
[09]: ./capabilities.md#set
[10]: ../../reference/schemas/resource/manifest/set.md#return
[11]: ../../reference/schemas/resource/manifest/set.md#implementspretest
[12]: ./capabilities.md#delete
[13]: ./capabilities.md#sethandlesexist
[14]: ./actions.md
[15]: ./capabilities.md#whatif
[16]: ./capabilities.md#export
[17]: ./capabilities.md#synthetic-export
[18]: ../../reference/schemas/resource/manifest/export.md#supportsfiltering
[19]: ./kinds.md#adapter-resources
[20]: ./capabilities.md#resolve
[21]: ./kinds.md#importer-resources
[22]: ./capabilities.md
[23]: ./kinds.md
[24]: ./properties.md
[25]: ../../reference/cli/index.md

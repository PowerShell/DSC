---
description: JSON schema reference for the 'discover' operation output in a DSC extension
ms.date:     11/22/2026
ms.topic:    reference
title:       DSC extension discover operation stdout schema reference
---

# DSC extension discover operation stdout schema reference

## Synopsis

Represents a discovered manifest or listing metadata for an uninstalled remote resource.

## Metadata

```yaml
SchemaDialect: https://json-schema.org/draft/2020-12/schema
SchemaID:      https://raw.githubusercontent.com/PowerShell/DSC/main/schemas/v3/extension/stdout/discover.json
Type:          object
```

## Description

Represents a DSC manifest that the extension discovered, either as the absolute path to the
manifest file on the system or as the content of the manifest. Extensions can also return
metadata-only listings for remote resources. DSC expects every JSON Line emitted to stdout
for the **Discover** operation to adhere to this schema.

The output must be a JSON object. The object must define exactly one of the [manifestPath][01],
[manifestContent][02], or [resourceMetadata][04] properties. If an extension returns JSON that is invalid against this schema,
DSC warns and skips that record, preserving other valid results.

The [registry][03] property identifies the source registry for discovered resources. It's required
with `resourceMetadata` and optional with either manifest payload. These requirements don't allow
combining payload fields, even when `registry` is omitted.

Each discovered manifest must be emitted as a separate JSON Line to stdout. If the extension
doesn't discover any manifests, it must return nothing to stdout and exit with code `0`. An empty
output with a zero exit code indicates no resources were found. A non-zero exit code indicates an
error, even if stdout is empty.

DSC uses the discovered manifests to find resources, including adapted resources and resources
defined in manifest lists. Extensions can't currently discover other extensions. If a discovered
manifest defines an extension, DSC ignores it.

## Required properties

The output for the `discover` operation must include exactly one of these properties:

- [manifestPath](#manifestpath)
- [manifestContent](#manifestcontent)
- [resourceMetadata](#resourcemetadata)

## Properties

### manifestPath

The value for this property must be the absolute path to a manifest file on the system. DSC
determines how to load the manifest from the file name, so the file name must follow one of the
manifest naming conventions, like `<name>.dsc.resource.json`, `<name>.dsc.adaptedresource.json`,
or `<name>.dsc.manifests.json`.

If the returned path isn't absolute, DSC raises an error. If DSC can't load the manifest at the
returned path, it writes an informational message and skips that manifest.

```yaml
Type:     string
Required: true (when neither manifestContent nor resourceMetadata is defined)
```

### manifestContent

The value for this property must be the content of a manifest as a JSON object. Unless `registry`
identifies a remote registry, DSC processes the value the same way it processes a manifest file,
including evaluating the
`condition` property of the manifest. The value can be a resource manifest, an adapted resource
manifest, or a manifest list. If the value isn't a valid manifest, DSC warns and skips that record. This
property was added in DSC version 3.3.0.

```yaml
Type:     object
Required: true (when neither manifestPath nor resourceMetadata is defined)
```

### resourceMetadata

Listing metadata for an uninstalled remote resource. This object requires `type`, `version`,
`kind`, and `capabilities`. It can also include `requireAdapter`, `description`, and `author`.
`capabilities` is an array of DSC capability names. Use `null` or omit `requireAdapter` when no
adapter is required. Other properties are rejected.

This form requires a nonempty `registry` other than `local`. DSC includes the metadata in resource
list results without treating it as an executable manifest or an installed resource. It does not
provide a schema. OCI discovery uses this form to list resources solely from index annotations,
without downloading resource manifests or blobs.

Description filters apply to this metadata. Tag filters require a manifest and exclude metadata-only
results. The list output uses `null` for unavailable implementation, manifest, and property information.

```json
{
  "resourceMetadata": {
    "type": "Microsoft.DSC.Transitional/PowerShellScript",
    "version": "0.2.0",
    "kind": "resource",
    "capabilities": ["get", "set", "test"],
    "description": "Enable running PowerShell 7 scripts inline",
    "author": "Microsoft Corporation"
  },
  "registry": "example"
}
```

### installContext

Optional opaque string for the installer. DSC forwards it unchanged when it installs the selected
remote resource. Do not include credentials. DSC does not include this field in
`dsc resource list` output.

### registry

The friendly name of the registry containing a discovered resource. DSC includes this value in
`dsc resource list` results. Locally discovered resources use `local`.

Returning manifest content does not install its implementation. DSC rejects operations on an
uninstalled remote resource, but can return a schema embedded in its manifest.
If remote metadata has no embedded schema, schema lookup continues to other network providers
and then installed adapters rather than executing a remote schema command. This fallback applies
to both network and non-network Discover extensions without changing invocation precedence.
The MCP `show_dsc_resource` tool uses the same schema lookup. If no schema candidate is available,
the tool still returns the discovered resource's details without a schema.

When `registry` is neither omitted nor `local`, manifest content must be an ordinary or adapted
DSC resource manifest using a recognized schema. DSC imports it as metadata without evaluating
conditions, executing schema commands, or resolving executable or adapted-resource paths.
Adapted metadata preserves its capabilities, required adapter, content, and schema, but remote
paths never establish local installation. Embedded schemas can be read without invoking an
adapter. Remote `manifestPath` results, action manifests, and manifest lists are not supported.
Invalid records produce warnings and are skipped without discarding other discovery results.
Warnings identify the extension or registry without echoing invalid remote content.
OCI discovery redacts configured credentials reflected in repository or tag names in warnings.
It rejects otherwise valid metadata containing a resolved registry credential before publishing
resource-list or MCP results.
Overlapping discovery requests wait until filesystem and non-network extension results have
been published before using the local resource cache.
Only an unfiltered local scan marks that cache complete. New network discovery operations
refresh their results, while overlapping callers share completed results and retain their own
snapshots. Registry additions and removals are therefore reflected without restarting DSC.
Installed adapter candidates are kept per discovery instance, so overlapping during-deployment
lookups cannot clear another caller's adapter results.
Rescanning non-network extensions replaces their earlier results, preserving filesystem
precedence and candidates from distinct providers without accumulating duplicate records.
Directory enumeration errors are reported without poisoning discovery synchronization; a later
request can retry after directory access is repaired.

```yaml
Type:     [string, 'null']
Required: false
```

## Exit codes

The extension must return one of the following exit codes:

- `0` - Success. The extension completed discovery. If no manifests were found, stdout is empty.
- Non-zero - Error. DSC treats any non-zero exit code as a failure and surfaces the extension's
  stderr output as an error message.

<!-- Link reference definitions -->
[01]: #manifestpath
[02]: #manifestcontent
[03]: #registry
[04]: #resourcemetadata

---
description: Microsoft.DSC.Cache/Settings resource reference documentation
ms.date: 12/10/2026
ms.topic: reference
title: Microsoft.DSC.Cache/Settings
---

# Microsoft.DSC.Cache/Settings

## Synopsis

Manages per-user cleanup settings for DSC's resource cache.

## Metadata

```yaml
Version    : 0.1.0
Kind       : resource
Author     : Microsoft Corporation
```

## Instance definition syntax

```yaml
resources:
  - name: Configure cache cleanup
    type: Microsoft.DSC.Cache/Settings
    properties:
      # Optional instance properties
      removeAfterDaysLastUsed: 30
      maxCacheSizeMB: 50
```

## Description

This singleton resource configures [`Microsoft.DSC.Cache/Discover`][01]. **Get** returns effective
settings, including defaults for missing properties. **Set** persists only the specified
properties and preserves previously configured values for omitted properties. A null value is
treated as omitted.

Settings are stored in `%APPDATA%\dsc\Microsoft.DSC.Cache.settings.json` on Windows and
`$HOME/.config/dsc/Microsoft.DSC.Cache.settings.json` on Linux and macOS, outside the cache itself.
Missing settings don't create a file. Invalid persisted settings are reported rather than silently
replaced with defaults.

Cleanup is performed by the discovery extension, not by **Set**. New values apply to subsequent
discovery operations. Normal DSC resource discovery can clean the cache using the current settings
before a settings resource operation runs.

DSC invokes the resource over a reusable JSON-RPC process by default. When resource reuse is
disabled, DSC uses the existing `dsc_cache get`, `set`, `test`, and `schema` commands instead.

> [!NOTE]
> This resource is installed with DSC itself on all platforms.
>
> You can update this resource by updating DSC.

## Capabilities

The resource has the following capabilities:

- `get` - Retrieves the effective cache cleanup settings.
- `set` - Updates the cache cleanup settings.
- `test` - Compares specified, non-null settings with the effective values.

Omitted and null properties don't affect compliance. For more information, see
[DSC resource capabilities][02].

## Examples

1. [Configure resource cache cleanup][03]

## Properties

This resource doesn't have any required properties or key properties. Its optional instance
properties are:

- [removeAfterDaysLastUsed](#removeafterdayslastused) - Maximum unused age in days.
- [maxCacheSizeMB](#maxcachesizemb) - Maximum resource cache size in MiB.

### removeAfterDaysLastUsed

<details><summary>Expand for <code>removeAfterDaysLastUsed</code> property metadata</summary>

```yaml
Type         : integer
IsRequired   : false
IsKey        : false
IsReadOnly   : false
IsWriteOnly  : false
DefaultValue : 30
Minimum      : 0
Maximum      : 4294967295
```

</details>

Removes resource versions unused for at least the specified number of 24-hour days.
The default is `30` if no value has been configured. Zero disables age-based cleanup.
Discovery alone doesn't update a resource's last-used timestamp.

### maxCacheSizeMB

<details><summary>Expand for <code>maxCacheSizeMB</code> property metadata</summary>

```yaml
Type         : integer
IsRequired   : false
IsKey        : false
IsReadOnly   : false
IsWriteOnly  : false
DefaultValue : 50
Minimum      : 0
Maximum      : 4294967295
```

</details>

Limits the combined size of complete resource versions, including their manifests and
implementation files. One unit is 1 MiB (1,048,576 bytes). The default is `50` if no value has been
configured. Zero disables size-based cleanup.

After expired versions are removed, the discovery extension removes the least-recently-used
versions until the total size is at or below this limit. Active cache leases defer cleanup.

## Instance validating schema

The following schema validates an instance of the resource:

```json
{
  "type": "object",
  "properties": {
    "removeAfterDaysLastUsed": {
      "type": ["integer", "null"],
      "format": "uint32",
      "minimum": 0,
      "maximum": 4294967295,
      "default": 30
    },
    "maxCacheSizeMB": {
      "type": ["integer", "null"],
      "format": "uint32",
      "minimum": 0,
      "maximum": 4294967295,
      "default": 50
    }
  },
  "additionalProperties": false
}
```

## Exit codes

The resource returns the following exit codes:

- [0](#exit-code-0) - Success.
- [1](#exit-code-1) - Invalid arguments.
- [2](#exit-code-2) - Invalid settings input.
- [3](#exit-code-3) - Cache or settings operation failed.

### Exit code 0

The operation completed without errors.

### Exit code 1

The command arguments are invalid. The executable reports argument diagnostics.

### Exit code 2

The input JSON doesn't match the settings schema. The resource writes an error to stderr.

### Exit code 3

Settings couldn't be read or saved, or a cache operation failed. The resource writes an error
to stderr. Check the reported path, permissions, and settings file contents.

## See also

- [Microsoft.DSC.Cache/Discover][01]

<!-- Link definitions -->
[01]: ../../../../../extensions/Microsoft/DSC/Cache/Discover/index.md
[02]: ../../../../../../concepts/resources/capabilities.md
[03]: ./examples/configure-cleanup.md

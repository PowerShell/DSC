---
description: Microsoft.Registry.OpenContainerInitiative/Registry resource reference documentation
ms.date:     12/25/2026
ms.topic:    reference
title:       Microsoft.Registry.OpenContainerInitiative/Registry
---

# Microsoft.Registry.OpenContainerInitiative/Registry

## Synopsis

Manages the registries used by `Microsoft.Registry.OpenContainerInitiative/Discover` and
`Microsoft.Registry.OpenContainerInitiative/Installer`.

## Metadata

```yaml
Version    : 0.6.0
Kind       : resource
Tags       : [OCI]
Author     : Microsoft Corporation
```

## Instance definition syntax

```yaml
resources:
  - name: Configure registry discovery
    type: Microsoft.Registry.OpenContainerInitiative/Registry
    properties:
      # Required for set; replaces the entire selected list.
      registries:
        public:
          location: registry.example.com
        private:
          location: private.example.com
          authentication:
            secretName: registry-access-token
            secretVault: registry-vault
          # Optional; HTTP 429 retries for this registry. Defaults to 5.
          retries: 3
      # Optional; shared time budget for all Discover retries. Defaults to 300 seconds.
      discoverTotalRetryTimeoutSeconds: 60
      # Optional selectors.
      scope: currentUser
      policy: false
```

## Description

The resource reads, tests, replaces, and exports one registry settings file. `scope` defaults to
`currentUser`; `policy` defaults to `false`. Get and export return the selected file's settings,
not the merged effective discovery configuration. When the current-user preference file is
missing, the list defaults to `Microsoft` with location `orasdscartifacts.azurecr.io` and anonymous
authentication. Discover and Installer use this same default without requiring a settings file
to be written. Missing all-users preference and policy files return empty lists. Invalid
JSON, invalid entries, and inaccessible files are errors. Set replaces the selected list
atomically, and an empty `registries` map (`{}`) clears it. Set also replaces the selected file's
Discover retry timeout; omitting the property removes a previously configured value from that file.
An existing current-user file replaces the default list, including when its map is empty.
Deleting that file restores the default.
Set requires a non-null `registries` map even when the selected file is already compliant.
It validates its input before comparing the complete list and avoids rewriting an unchanged file.
Configuration what-if uses the resource's native preview, validating the same complete
`registries` map, scope selectors, administrator privileges, and machine-path permissions as set.
It returns the proposed list and changed properties
without writing settings.

DSC invokes the resource over a reusable JSON-RPC process (`oci_registry jsonrpc`) by default for
get, set, what-if, test, export, and schema operations. When resource reuse is disabled, DSC uses
the existing executable commands instead. You can also continue to invoke the `oci_registry`
`get`, `set`, `test`, and `export` commands directly.

Version `0.2.0` replaces the `0.1.0` array format with a friendly-name-keyed map.
Convert existing configurations and settings files to the map format before using this version.

When `registries` is supplied, test compares the entire selected registry map, including optional
authentication fields but ignoring key order. Removing `authentication` or `secretVault` from the
desired map is a change that set must apply. Supplying `registries` without
`discoverTotalRetryTimeoutSeconds` tests that no timeout override is stored, matching set's
replacement behavior. To test only the timeout, supply `discoverTotalRetryTimeoutSeconds` and omit
`registries`. Omitting both properties checks neither value.
Set reports `registries` in `changedProperties` for any map change, including removing entries
or clearing the map, and returns an empty changed-properties array when already compliant.

Export adds the top-level, read-only `_name` property with the value `OCI Registries`.
DSC uses this value as the exported configuration instance's name and removes it from the
instance properties. Get and set don't return `_name`, and it isn't persisted in settings files.

Preference files are named `Microsoft.Registry.OpenContainerInitaitive.settings.json`.
The spelling `Initaitive` in the filename is intentional. Policy files are named
`Microsoft.Registry.OpenContainerInitaitive.policy.json`. Both files contain `registries` and can
include `discoverTotalRetryTimeoutSeconds`. They don't store the `scope` or `policy` selectors.

Current-user files reside in `%LOCALAPPDATA%\dsc` on Windows and `~/.dsc` elsewhere.
All-users files reside in `%ProgramData%\dsc` on Windows,
`/Library/Application Support/dsc` on macOS, and `/etc/dsc` on Linux.
Policy is supported only with `scope: allUsers`. Writing either all-users file requires
administrator privileges. Machine policy files must remain protected by administrator-controlled
filesystem permissions.
On Unix, newly created all-users settings directories permit traversal and reading by other
users, while settings files remain writable only by their owner. Existing directory permissions
are preserved.
Before reading machine preferences or policy, DSC validates administrator-controlled ownership
and write permissions on the file and its directory chain, including redirected `ProgramData`
paths. Each machine file is opened once, and its opened handle is validated before parsing from
that same handle. A missing file remains absent for that read, even if a file appears afterward.
Insecure machine sources are errors and are rejected before credentials are requested.
New Windows all-users directories and files use protected ACLs granting write access only to
Administrators and SYSTEM, with read access for users. Unix machine paths must be root-owned
and must not permit group or other writes.
Unix directories are created without group or other write access, including with a permissive
umask, before their final traversal permissions are applied.

The Discover extension enumerates every distinct friendly name across all three files.
For an identical, case-sensitive friendly name, precedence is:

1. All-users policy.
2. Current-user preference.
3. All-users preference.

A policy entry cannot be overridden by user or machine preferences. Policy does not prevent
adding other friendly names. Current-user preferences can override machine preferences or add
additional registries.

Each registry's `retries` value applies to every Discover and Installer request sent to that
registry and defaults to `5`. Because entries are merged by friendly name, `retries` comes from the
winning entry. Only HTTP `429 Too Many Requests` responses are retried; other failures
are reported immediately. The first retry waits a random delay from 500 ms to 1 second, and each
additional retry doubles the previous delay. Each retry emits a debug message with the delay and
the number of retries remaining. When the registry still returns HTTP 429 after all retries, the
request fails with a rate-limit error. A value of `0` disables retries, and the maximum is `10`.
Retries can stop sooner when the operation runs out of time for another attempt. Discover shares
one retry deadline across all configured registries. Installer has a separate fixed retry deadline
shared across artifact lookup and downloads. Both leave time below the extensions' 300-second
request timeout for the response. These retry deadlines don't limit initial HTTP attempts or
other work in the operation.

The OCI Discover manifest sets `discover.network` to `true`. Resource lookups call it only after
local manifests, non-network Discover extensions, and installed adapters fail to satisfy the
requested type, version, and adapter requirements. `dsc resource list` still enumerates the
registries, after local discovery, to include available remote metadata.

When called, the extension enumerates
registry repositories under `dsc/resource/`, paginates tags, and reads the resource indexes
defined by the OCI resource distribution RFC. It lists all published versions, including
prereleases, that have a descriptor for the host operating system and architecture.
Listing metadata comes exclusively from the index's top-level annotations:

- `com.microsoft.dsc.resource.id`, `com.microsoft.dsc.version`, and `com.microsoft.dsc.kind`
  provide the resource type, version, and kind.
- `com.microsoft.dsc.capabilities` is a JSON-encoded array of capability names.
- `com.microsoft.dsc.require-adapter` identifies the required adapter; an empty or omitted value
  means no adapter is required.
- `org.opencontainers.image.description` provides the description, and
  `com.microsoft.dsc.publisher` provides the author.

The extension does **not** retrieve platform manifests, JSON DSC resource manifests, schemas, or
implementation ZIPs. It does not install packages or modify resource search paths. When invocation
selects an uninstalled resource, DSC calls `Microsoft.Registry.OpenContainerInitiative/Installer`
to acquire and load its manifest and implementation in the per-user cache. Schema-only lookups
don't trigger installation.

Index downloads enforce an 8 MiB limit while streaming, including responses without a declared
size. Malformed metadata and oversized
documents produce sanitized warnings identifying the registry, repository, and tag.
Metadata containing the resolved registry credential is rejected before publishing resource-list
or MCP results. Discovery continues with later tags and preserves valid resources already
collected from that registry.
Catalog pagination failures retain repositories already enumerated; repository and tag pagination
failures do not discard collected tags or prevent other repositories from being processed.

Completed discovery results are cached per user, registry URL, credential, and host platform for
five minutes. Fresh results require no registry requests. Tags and indexes are revalidated every
five minutes when discovery runs, and repository catalog membership every fifteen minutes.
Discovery uses `ETag` validators when available and can reuse unchanged indexes by comparing the
registry's manifest digest. Optional `HEAD` probes share a four-second budget per registry refresh.
When a probe fails or the budget runs out, discovery uses `GET` for the remaining tags.
Metadata requests ask intermediary caches to revalidate. Discovery
stores only the catalog and tag fields needed for reuse. Failed or partial scans don't make a
snapshot fresh. Discovery skips caching when `Cache-Control` or `Vary: *` prohibits reuse, or when
`Cache-Control` or `Expires` would
require revalidation sooner than the discovery interval. A `304 Not Modified` response retains the
previous policy for headers it omits. Credentials aren't stored in the cache.
Discovery also skips caching when an anonymous catalog requires a negotiated bearer grant,
so a later scan cannot combine cached catalog pages with metadata it cannot check against that grant.

Each registry URL and host platform has one anonymous snapshot slot and up to sixteen
credential-bound slots. A successful refresh replaces any prior snapshot in its slot under
the same lock. A different credential can't read that prior snapshot through the cache, even
if both credentials map to the same slot. Each snapshot is limited to 32 MiB.
On Windows, discovery uses a private cache subtree and doesn't reuse entries readable by
untrusted users.

Set `DSC_OCI_DISCOVERY_REFRESH=1` before starting DSC to revalidate discovery metadata immediately.
When a registry needs a refresh, discovery waits up to two seconds for its cache lock,
independently of the registry retry budget. If it can't acquire the lock, DSC warns and skips
that registry.
Refreshing doesn't reinstall or update already installed resources.

Annotation metadata is returned through the Discover operation's `resourceMetadata` property.
DSC imports it without executable commands, resource content, schemas, or local paths. Adapted
resources retain their required adapter and advertised capabilities, but remain uninstalled.

Remote list results include `registry` set to the friendly name. Locally discovered resources
include `registry: local`. An installed local resource takes precedence over a remote resource
with the same type and version, consistently for listing and invocation.
Before accepting remote adapted metadata for invocation, DSC searches eligible installed adapters
for a matching resource, checking the advertised adapter first when installed. An explicit
`requireAdapter` restricts this search; otherwise another installed adapter can provide the resource.
With `resourceDiscovery: duringDeployment`, adapted candidates are refreshed for each lookup so
changes made by earlier configuration steps are reflected in subsequent resource resolution.
Adapter-filtered lists also include matching remote adapted metadata, retaining
installed adapter-list results over remote duplicates without executing uninstalled remote adapters.
Registries must permit repository catalog enumeration. An unavailable registry or failed
credential lookup produces a warning identifying that registry; discovery continues with the
remaining registries and retains earlier results. Invalid remote manifests are also reported as
warnings without discarding valid results. Invalid overall settings remain an extension error,
which DSC reports while preserving local discovery.

When an entry specifies `authentication`, the extension requests its token through the host's
reverse JSON-RPC `secret.get` service. The provider must return a nonempty `secureString`.
The token is sent as a bearer credential to the registry. Tokens are never written to the settings
file or emitted in diagnostic output. Without configured authentication, DSC negotiates an anonymous
bearer token when a public registry requires one. A registry can allow anonymous access to `/v2/`
and still require a repository-scoped token for tag listings, manifests, or blobs. DSC reuses that
token for the repository's remaining discovery and installation requests.
Registry locations use HTTPS by default; explicit HTTP is permitted only for loopback registries.

> [!NOTE]
> This resource and the discovery extension are installed with DSC on all platforms.
> Updating DSC updates both components.

## Requirements

- Administrator privileges to write all-users preferences or policy.
- A loaded Secret extension for authenticated registries.
- Registry repository-listing permissions and the resource distribution RFC artifact layout.

## Capabilities

The resource has the following capabilities:

- `get` - Retrieve the selected settings list.
- `set` - Replace the selected settings list.
- `setWhatIf` - Validate and preview the selected settings list without writing it.
- `test` - Compare the complete selected settings list with the desired list.
- `export` - Export the selected settings list as one resource instance.

For more information, see [DSC resource capabilities][01].

## Examples

1. [Configure registry preferences and policy][02].

## Properties

The resource has no key properties. `registries` is required for set and optional for get, test,
and export.
The optional instance properties are `scope`, `policy`, `registries`, and
`discoverTotalRetryTimeoutSeconds`.
The read-only `_name` property is returned only by export.

### _name

<details><summary>Expand for <code>_name</code> property metadata</summary>

```yaml
Type        : [string, 'null']
IsRequired  : false
IsKey       : false
IsReadOnly  : true
IsWriteOnly : false
```

</details>

Export returns `OCI Registries` as the suggested configuration instance name.

### scope

<details><summary>Expand for <code>scope</code> property metadata</summary>

```yaml
Type         : string
IsRequired   : false
IsKey        : false
IsReadOnly   : false
IsWriteOnly  : false
DefaultValue : currentUser
ValidValues  : [currentUser, allUsers]
```

</details>

Selects the current user's list or the machine-wide list.

### policy

<details><summary>Expand for <code>policy</code> property metadata</summary>

```yaml
Type         : boolean
IsRequired   : false
IsKey        : false
IsReadOnly   : false
IsWriteOnly  : false
DefaultValue : false
```

</details>

Selects machine policy instead of preferences. `true` requires `scope: allUsers`.

### discoverTotalRetryTimeoutSeconds

<details><summary>Expand for <code>discoverTotalRetryTimeoutSeconds</code> property metadata</summary>

```yaml
Type         : [integer, 'null']
IsRequired   : false
IsKey        : false
IsReadOnly   : false
IsWriteOnly  : false
Minimum      : 0
Maximum      : 300
DefaultValue : 300
```

</details>

The elapsed-time limit, in seconds from the start of a Discover call, for retries across all
registries. Discover uses the first configured value in this order: all-users policy, current-user
preference, all-users preference. If no scope specifies a value, Discover uses `300`. The extension
may stop retrying earlier to leave time to respond to DSC. `0` disables all Discover retries but
still allows initial requests, even if a registry has a nonzero `retries` setting. This property
doesn't affect Installer and isn't returned by get or export when it isn't set in the selected file.

### registries

<details><summary>Expand for <code>registries</code> property metadata</summary>

```yaml
Type        : object
IsRequired  : false
IsKey       : false
IsReadOnly  : false
IsWriteOnly : false
```

</details>

Required for set. A map keyed by registry friendly name, with each value containing a
registry object. Keys are case-sensitive and unique, and friendly names must be nonempty;
`local` is reserved, regardless of letter casing, because DSC uses it for locally discovered
resources. Using it as a registry friendly name returns a reserved-name error.

#### location

<details><summary>Expand for <code>location</code> property metadata</summary>

```yaml
Type        : string
IsRequired  : true
IsKey       : false
IsReadOnly  : false
IsWriteOnly : false
```

</details>

A registry hostname with optional port and `https://` prefix. Paths, user information, queries,
and fragments are not permitted.

#### retries

<details><summary>Expand for <code>retries</code> property metadata</summary>

```yaml
Type         : [integer, 'null']
IsRequired   : false
IsKey        : false
IsReadOnly   : false
IsWriteOnly  : false
Minimum      : 0
Maximum      : 10
DefaultValue : 5
```

</details>

The maximum number of times Discover and Installer retry a request to this registry that returns
HTTP `429 Too Many Requests`. `0` disables retries, and values above `10` are rejected.
The operation can retry fewer times if it reaches its shared retry deadline. Other HTTP errors
are never retried. When
omitted, the registry uses 5 retries, and get doesn't return the property. Test compares
`retries` as part of the registry entry, so adding, changing, or removing it is a `registries`
change.

#### authentication

<details><summary>Expand for <code>authentication</code> property metadata</summary>

```yaml
Type        : object
IsRequired  : false
IsKey       : false
IsReadOnly  : false
IsWriteOnly : false
```

</details>

An optional secret reference. Omit the object for anonymous access.

#### secretName

<details><summary>Expand for <code>secretName</code> property metadata</summary>

```yaml
Type        : string
IsRequired  : true
IsKey       : false
IsReadOnly  : false
IsWriteOnly : false
```

</details>

The nonempty name of the secret in `authentication`.

#### secretVault

<details><summary>Expand for <code>secretVault</code> property metadata</summary>

```yaml
Type        : string
IsRequired  : false
IsKey       : false
IsReadOnly  : false
IsWriteOnly : false
```

</details>

The optional nonempty vault name. If omitted, the host resolves the secret without a vault filter.

## Instance validating schema

The resource provides its schema through its manifest's schema command. Retrieve the full schema
with `dsc resource schema -r Microsoft.Registry.OpenContainerInitiative/Registry`.
The following equivalent structure omits descriptive schema metadata:

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "_name": {"type": ["string", "null"], "readOnly": true},
    "scope": {"type": "string", "enum": ["currentUser", "allUsers"], "default": "currentUser"},
    "policy": {"type": "boolean", "default": false},
    "discoverTotalRetryTimeoutSeconds": {"type": ["integer", "null"], "format": "uint32", "minimum": 0, "maximum": 300},
    "registries": {
      "type": ["object", "null"],
      "additionalProperties": {
        "type": "object",
        "additionalProperties": false,
        "required": ["location"],
        "properties": {
          "location": {"type": "string"},
          "retries": {"type": ["integer", "null"], "format": "uint32", "minimum": 0, "maximum": 10},
          "authentication": {
            "type": ["object", "null"],
            "additionalProperties": false,
            "required": ["secretName"],
            "properties": {
              "secretName": {"type": "string"},
              "secretVault": {"type": ["string", "null"]}
            }
          }
        }
      }
    }
  }
}
```

The operation also validates nonempty and reserved friendly names, the `retries` maximum,
registry locations, nonempty secret references, and the policy/scope combination.

## Exit codes

The resource returns the following exit codes:

- [0](#exit-code-0) - Success.
- [1](#exit-code-1) - Invalid arguments.
- [2](#exit-code-2) - Invalid input.
- [3](#exit-code-3) - Settings or registry operation failed.

### Exit code 0

The operation completed successfully.

### Exit code 1

Invalid command-line arguments. The executable writes an argument error to stderr.

### Exit code 2

Invalid JSON input or registry settings. The executable writes a JSON error to stderr.

### Exit code 3

An operation failed, such as accessing a settings file, insufficient privileges, fetching a secret,
or contacting a registry. The executable writes a JSON error to stderr. Discovery invocation
failures are returned to DSC as JSON-RPC errors.

## See also

- [Discover extension operation][03].
- [RFC: Resource packages and OCI resource distribution][04].

<!-- Link definitions -->
[01]: ../../../../../../concepts/resources/capabilities.md
[02]: ./examples/configure-registries.md
[03]: ../../../../../schemas/extension/manifest/discover.md
[04]: https://github.com/PowerShell/DSC/pull/1826

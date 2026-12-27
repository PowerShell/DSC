---
description: Microsoft.Registry.OpenContainerInitiative/Installer extension reference
ms.date: 12/24/2026
ms.topic: reference
title: Microsoft.Registry.OpenContainerInitiative/Installer
---

# Microsoft.Registry.OpenContainerInitiative/Installer

The Installer extension installs resources advertised by
`Microsoft.Registry.OpenContainerInitiative/Discover`. Both extensions use the `oci_registry`
binary and the registries configured with
[`Microsoft.Registry.OpenContainerInitiative/Registry`][01].
Its version is `0.6.0`.
When no current-user registry preference file exists, both extensions use the built-in
`Microsoft` registry at `orasdscartifacts.azurecr.io` anonymously, without writing settings.

## Deployment

Resource invocation first searches local resources, cached installations, and installed adapters.
When only remote metadata satisfies the requested type, version, and adapter requirements,
DSC invokes the associated Installer extension before loading and invoking the resource.
Listing resources remains metadata-only and never installs them. Schema-only lookups and MCP
action inspection don't install resources. MCP action invocation also validates the advertised kind
without installing resources, including when a non-action is supplied to a what-if request.

The install request identifies the resource's full `type`, exact `version`, and registry friendly
name. Only registered registries are accepted. Private registries use the same `secret.get`
callback and secret references as discovery; credentials aren't stored in the cache.
Parsed metadata, including JSON keys and cache-path components, is checked for supplied and
exchanged bearer tokens before publication.
The installer reuses the repository and platform manifest digest for the requested type and
version from the fresh snapshot available at install time, avoiding a second catalog and tag walk.
The install request doesn't pin a discovery snapshot, so a concurrent refresh can change the
package selected for a mutable tag. If no matching fresh entry exists, the installer locates the
package through OCI discovery rather than inferring a package name from the resource type.
Multiple packages advertising the same requested identity are an error. The installer still
requires registry access to fetch a package; cached discovery metadata doesn't grant access.
If a cached platform manifest is no longer available, the installer discards that snapshot
and tries discovery once. If it can't invalidate the stale entry, the install fails without
using a new discovery result.

The installer selects the host platform's child descriptor, downloads the child manifest by
digest, and verifies SHA-256 digests and exact sizes for the child manifest, resource manifest,
and implementation ZIP. Before publication it verifies that the manifest's required adapter matches
the advertised metadata. It rejects mismatched identities, unsafe filenames, archive traversal,
links, embedded DSC manifests in implementation ZIPs, reserved cache metadata paths, and oversized
downloads or expanded archives. On Unix, extracted files retain their executable bits but not
group or other write permissions.
Managed Unix cache directories are created privately. Ownership and write permissions are
checked throughout each version's files and nested directories before reuse or publication.
On Windows, the same checks require trusted ownership and DACLs that prevent other users from
modifying managed entries or replacing them through ancestor directories.
Downloads and extraction complete in staging before the installation becomes visible. Existing
versions aren't overwritten.
Before publication, DSC's shared manifest loader validates the complete resource or adapted-resource
definition without evaluating conditions or resolving executable paths. Invalid definitions aren't
published and don't prevent a later installation of a corrected artifact.
An adapter definition must include its `adapter` configuration.
Registry requests that return HTTP `429 Too Many Requests` are retried according to the
registry's `retries` setting in the Registry resource, which defaults to `5`. Artifact lookup
and downloads share a fixed retry deadline below the extension's 300-second request timeout.
The deadline also applies to blob redirects reached by a retry. If a retry can't complete within
that deadline, the installer reports a rate-limit error.
The Discover retry timeout setting doesn't affect Installer. Other HTTP errors aren't retried.

## Cache

The cache follows the registry extension RFC:

- Windows: `%APPDATA%\dsc\cache`
- Linux and macOS: `$HOME/.config/dsc/cache`

Resources use the layout:

```text
resource/<package>-<registry-url-sha256>-<os>-<architecture>/<namespace>/<resource-name>/<version>/
```

The package comes from the OCI repository and ZIP filename. A registry URL hash makes the package
directory unique across registries. Host operating system and architecture isolate platform-specific
payloads, and installation metadata lets discovery reject incompatible entries. The namespace and
resource name are separate directory components for types such as `Microsoft.Windows/Registry`.
Each installation contains the resource manifest alongside its implementation files.

The built-in [`Microsoft.DSC.Cache/Discover`][02] extension discovers cached resources on
subsequent invocations, including when the registry is unavailable. It also performs configurable
age- and size-based cleanup using per-version last-used timestamps recorded by DSC.
Automatic installation and implicit cache discovery are disabled when `resourcePath.restricted`
is `true`. Installation of extensions or configurations isn't implemented by this resource installer.
Inherited restrictions remain effective when policy controls only the resource directories;
policy-controlled directory lists aren't replaced by the inherited paths.
Relative restrictions are resolved against the parent working directory before being inherited
by commands that run from a manifest directory.
Empty entries in inherited restricted paths are ignored.
Policy-controlled directory lists retain policy precedence. Use absolute paths in policy
settings so parent and child processes resolve them consistently across working directories.
What-if requests, including Bicep previews and nested groups, don't install missing resources; cache the required
implementation before previewing it.

## Protocol

The extension uses a private JSON-RPC connection started with `oci_registry install`.
DSC sends:

```json
{
  "operation": "install",
  "input": {
    "type": "Microsoft.Windows/Registry",
    "version": "1.0.0",
    "registry": "production"
  },
  "cache": "C:\\Users\\example\\AppData\\Roaming\\dsc\\cache"
}
```

The result is an object containing `manifestPath`, the absolute path to the installed resource
manifest. DSC validates its cache location and identity before using it. Failures are JSON-RPC
errors, not successful empty results.

[01]: ../../../../../resources/Microsoft/Registry/OpenContainerInitiative/Registry/index.md
[02]: ../../../DSC/Cache/Discover/index.md

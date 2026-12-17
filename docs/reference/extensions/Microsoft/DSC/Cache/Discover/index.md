---
description: Microsoft.DSC.Cache/Discover extension reference
ms.date: 12/10/2026
ms.topic: reference
title: Microsoft.DSC.Cache/Discover
---

# Microsoft.DSC.Cache/Discover

The `Microsoft.DSC.Cache/Discover` extension discovers installed resource versions in the per-user
DSC cache and removes expired and least-recently-used versions. Version `0.1.0` ships with DSC on
all platforms and uses the `dsc_cache` executable.

## Discovery

The cache root is `%APPDATA%\dsc\cache` on Windows and `$HOME/.config/dsc/cache` on Linux and
macOS. The extension searches exactly this resource layout:

```text
resource/<package>/<namespace>/<resource-name>/<version>/
```

For example, `resource/example/Test.Cache/Example/1.0.0/` contains the manifest and implementation
for `Test.Cache/Example` version `1.0.0`. The extension returns local manifest paths and validates
the manifest's identity against its directory. It supports resource, adapted-resource, and
configuration-resource manifests, including cached adapters.

Cached resources are discovered before network registry discovery and don't require a working
registry connection. Resource listing doesn't download implementations. Cache discovery and
cleanup are skipped when DSC's resource search paths are restricted.
If cleanup removes a selected version before DSC acquires protection, DSC retries discovery once
and can reacquire the implementation from its registry.

## Cleanup

Cleanup runs whenever the extension performs discovery, including resource listing. Configure it
with [`Microsoft.DSC.Cache/Settings`][01]:

- `removeAfterDaysLastUsed` defaults to `30`. Versions unused for at least that many days are removed.
- `maxCacheSizeMB` defaults to `50`. If the resource cache exceeds this size, complete versions are
  removed in least-recently-used order until the total is at or below the limit.

Zero disables the corresponding limit. Age-based removal runs before enforcing the size limit.
Sizes use MiB (1,048,576 bytes), including all files within complete resource-version directories.
A single version larger than the limit can be evicted. Settings, lock files, staging directories,
and unrelated files aren't included in the size calculation.

The extension never traverses symbolic links or Windows reparse points within the managed cache.
On Unix, newly created cache directories are private to the current user. Existing managed
directories, including every nested directory and payload file, must be owned by that user and
not writable by other users; their ancestors must also prevent other users from replacing the
cache. Symbolic links above the managed cache must have trusted owners, and the linked paths
and their backing ancestors must meet the same protections.
Unix cache and settings lockfiles must be owned by the current user with no group or other
permissions. New lockfiles use mode `0600`; insecure existing files are rejected before waiting
for a lock. To replace an insecure legacy lockfile, stop DSC processes, remove the lockfile,
and let DSC recreate it privately. Changing permissions alone doesn't revoke existing open handles.
On Windows, managed entries must be owned by the current user, SYSTEM, Administrators,
or TrustedInstaller, and their DACLs must prevent other users from modifying them. Ancestor
directories must prevent other users from replacing cache entries. DSC rechecks payload permissions
before selecting and invoking a cached resource.
If an installed resource's adapter requirement differs from its discovery metadata, DSC
quarantines that version with a `.dsc-rejected` marker. The version cannot be rediscovered,
selected, or invoked. After correcting the registry metadata or installer, remove that rejected
version directory before retrying.
Invalid entries are left untouched with a warning instead of being deleted. Cleanup atomically
detaches a version before deleting its files. Per-version cleanup failures produce warnings without
preventing discovery of other valid versions. OCI entries for another operating system or
architecture are not returned, but still count toward cache size and are eligible for cleanup.

## Last-used tracking

DSC creates a zero-length `.dsc-last-used` file in each installed resource-version directory.
The file's last-write time in UTC records the most recent use, independently for each version.
DSC refreshes it when installing or invoking a cached resource, including schema retrieval and
cached-adapter execution. Merely discovering or listing a cached resource doesn't refresh it.

For older installations without this marker, cleanup uses the version directory's last-write
time until the resource is next used. It doesn't make an old version new merely by discovering it.

Installations, selected cached resources, and invocations hold shared leases on the cache's
`.dsc-cache.lock` file. Selection protects resources until configuration completion without
refreshing their last-used timestamps.
Selected adapted resources also retain protection for their cached adapter until configuration
completion, including while they wait for dependencies.
If any lease is active, discovery still returns cached resources but defers cleanup until a later
discovery. Pooled JSON-RPC processes retain their host or cached-target lease until shutdown.
This prevents cleanup from removing implementations while they're being used.

## See also

- [Microsoft.DSC.Cache/Settings][01]
- [Microsoft.Registry.OpenContainerInitiative/Installer][02]

<!-- Link definitions -->
[01]: ../../../../../resources/Microsoft/DSC/Cache/Settings/index.md
[02]: ../../../Registry/OpenContainerInitiative/Installer/index.md

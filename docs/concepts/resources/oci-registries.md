---
description: >-
  Learn how to discover DSC resources in OCI registries, add public and private registries, install
  resources on demand, handle registry throttling, and manage the per-user resource cache.
ms.date:     12/25/2026
ms.topic:    how-to
title:       Use DSC resources from OCI registries
---

# Use DSC resources from OCI registries

Microsoft's Desired State Configuration (DSC) platform can discover and install resources from
Open Container Initiative (OCI) registries. You don't need to install every resource on a machine
before you use it. DSC lists the resources that your registries publish, downloads a resource the
first time a configuration invokes it, and keeps the downloaded files in a per-user cache.

This article shows you how to:

- List the resources that a registry publishes.
- Add public and private registries.
- Enforce a registry for every user with machine policy.
- Use a registry resource in a configuration document.
- Handle registry throttling.
- Manage the resource cache.

## Prerequisites

- [Install DSC][01] version `3.4.0` or later.
- Network access to the registries you want to use.
- A DSC extension with the `secret` capability, if you use a private registry. For more
  information, see [DSC extensions overview][02].
- An elevated session, if you manage registries for all users of a machine.

## How DSC works with registries

Four components that ship with DSC work together:

- The `Microsoft.Registry.OpenContainerInitiative/Registry` resource stores the list of registries
  that DSC searches.
- The `Microsoft.Registry.OpenContainerInitiative/Discover` extension reads resource metadata from
  each registry.
- The `Microsoft.Registry.OpenContainerInitiative/Installer` extension downloads, verifies, and
  caches a resource.
- The `Microsoft.DSC.Cache/Discover` extension finds cached resources and removes unused versions.

When a configuration invokes a resource, DSC looks for it on the machine first. DSC contacts a
registry only when no local source satisfies the requested type, version, and adapter.

```mermaid
flowchart TD
    A[Configuration invokes a resource] --> B{Local manifest found?}
    B -- Yes --> I[Invoke the resource]
    B -- No --> C{Version found in the cache?}
    C -- Yes --> I
    C -- No --> D{Installed adapter provides it?}
    D -- Yes --> I
    D -- No --> E{Registry publishes it?}
    E -- No --> F[Error: resource not found]
    E -- Yes --> G[Installer downloads and verifies the package]
    G --> H[Installer publishes the version to the cache]
    H --> I
```

Listing resources never installs them. The `dsc resource list` command reads metadata from each
registry and leaves the implementation files in the registry.

## List the resources in a registry

DSC searches a built-in registry when you haven't configured your own. The registry has the
friendly name `Microsoft` and the location `orasdscartifacts.azurecr.io`. DSC connects to it
anonymously.

1. Review the registries that DSC searches for the current user.

   ```powershell
   dsc resource get --resource Microsoft.Registry.OpenContainerInitiative/Registry
   ```

   ```yaml
   actualState:
     scope: currentUser
     policy: false
     registries:
       Microsoft:
         location: orasdscartifacts.azurecr.io
   ```

1. List the available resources.

   ```powershell
   dsc resource list
   ```

   The **Registry** column shows where DSC found each resource. The value `local` means the
   resource exists on the machine. Any other value is the friendly name of a registry.

1. To filter the results by registry, convert the JSON output in PowerShell.

   ```powershell
   dsc resource list --output-format json |
       ConvertFrom-Json |
       Where-Object registry -ne 'local' |
       Select-Object type, version, registry
   ```

When the same type and version exists on the machine and in a registry, DSC lists and invokes the
local resource.

## Add a registry

The `registries` property is a map. Each key is a friendly name you choose, and each value
describes one registry. A registry must meet the following requirements:

- It allows clients to list its repository catalog.
- It stores resources in repositories under `dsc/resource/`.
- It serves HTTPS. DSC accepts HTTP only for a registry on the loopback address.

> [!IMPORTANT]
> The **Set** operation replaces the entire list for the selected scope. The built-in `Microsoft`
> registry applies only while the current user has no settings file. To keep it, include it in the
> list you set.

### Add a registry with a command

Send the full list to the resource.

```powershell
@{
    registries = @{
        Microsoft = @{ location = 'orasdscartifacts.azurecr.io' }
        contoso   = @{ location = 'registry.contoso.com' }
    }
} | ConvertTo-Json -Depth 5 |
    dsc resource set --resource Microsoft.Registry.OpenContainerInitiative/Registry --file -
```

Run `dsc resource list` again. Resources from the new registry show `contoso` in the **Registry**
column.

### Add a registry with a configuration document

Define the same list in a configuration document to apply it with your other settings.

```yaml
# registries.dsc.config.yaml
$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
resources:
  - name: OCI registries
    type: Microsoft.Registry.OpenContainerInitiative/Registry
    properties:
      registries:
        Microsoft:
          location: orasdscartifacts.azurecr.io
        contoso:
          location: registry.contoso.com
```

```powershell
dsc config set --file ./registries.dsc.config.yaml
```

### Remove your registries

Set an empty map to stop DSC from searching any registry for the current user.

```powershell
'{"registries":{}}' |
    dsc resource set --resource Microsoft.Registry.OpenContainerInitiative/Registry --file -
```

To restore the built-in `Microsoft` registry, delete the current-user settings file instead. For
the location of the file, see
[Where DSC stores registry settings](#where-dsc-stores-registry-settings).

## Authenticate to a private registry

DSC never stores a registry token. You store the token in a secret vault and give DSC the name of
the secret. When DSC contacts the registry, it asks a loaded secret extension for the token and
sends the token to the registry as a bearer credential.

1. Store an access token for the registry in a vault that your secret extension can read.
1. Add an `authentication` object to the registry entry.

   ```yaml
   # registries.dsc.config.yaml
   $schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
   resources:
     - name: OCI registries
       type: Microsoft.Registry.OpenContainerInitiative/Registry
       properties:
         registries:
           Microsoft:
             location: orasdscartifacts.azurecr.io
           contoso:
             location: registry.contoso.com
             authentication:
               secretName: contoso-registry-token
               secretVault: contoso-vault
   ```

1. Apply the configuration.

   ```powershell
   dsc config set --file ./registries.dsc.config.yaml
   ```

The `secretVault` property is optional. When you omit it, DSC looks up the secret by name without
filtering on a vault. DSC requests the token only when it contacts that registry, and it
keeps the token out of settings files, trace messages, and the cache.

## Enforce a registry with machine policy

DSC reads registries from three settings files and merges them by friendly name. When the same
friendly name appears in more than one file, DSC uses the entry from the file with the highest
precedence.

| Precedence | Settings file         | `scope`       | `policy` | Who can write it |
|:----------:|:----------------------|:--------------|:---------|:-----------------|
|     1      | All-users policy      | `allUsers`    | `true`   | Administrators   |
|     2      | Current-user settings | `currentUser` | `false`  | The current user |
|     3      | All-users settings    | `allUsers`    | `false`  | Administrators   |

A policy entry locks one friendly name. Users can't override that entry, but they can add
registries with other friendly names.

To enforce a registry, run the following command in an elevated session:

```powershell
@{
    scope      = 'allUsers'
    policy     = $true
    registries = @{
        corporate = @{ location = 'registry.contoso.com' }
    }
} | ConvertTo-Json -Depth 5 |
    dsc resource set --resource Microsoft.Registry.OpenContainerInitiative/Registry --file -
```

To set a default for every user that each user can override, use the same command with
`policy = $false`.

> [!NOTE]
> The **Get** operation returns the list from one settings file, not the merged list. To review
> every source, run **Get** once for each combination of `scope` and `policy`.

### Where DSC stores registry settings

DSC names the settings file `Microsoft.Registry.OpenContainerInitaitive.settings.json`.
It names the policy file `Microsoft.Registry.OpenContainerInitaitive.policy.json`. The
spelling `Initaitive` in both filenames is intentional.

| Scope        | Windows               | Linux      | macOS                              |
| :----------- | :-------------------- | :--------- | :--------------------------------- |
| Current user | `%LOCALAPPDATA%\dsc`  | `~/.dsc`   | `~/.dsc`                           |
| All users    | `%ProgramData%\dsc`   | `/etc/dsc` | `/Library/Application Support/dsc` |

DSC rejects an all-users file when a user without administrator rights can change the file or one
of its parent folders.

## Use a registry resource in a configuration

You reference a registry resource the same way you reference a local resource. Set the
[requireVersion][03] property to pin the version that DSC installs.

```yaml
# registry-resource.dsc.config.yaml
$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
resources:
  - name: Managed registry value
    type: Microsoft.Windows/Registry
    requireVersion: '=1.0.0'
    properties:
      keyPath: HKCU\Example\Key
      valueName: Enabled
      valueData:
        DWord: 1
```

```powershell
dsc config set --file ./registry-resource.dsc.config.yaml
```

When the machine doesn't have the resource, the Installer extension gets it from the registry
before DSC invokes it.

```mermaid
sequenceDiagram
    participant D as DSC
    participant I as Installer extension
    participant R as OCI registry
    participant C as Resource cache

    D->>I: Install type, version, and registry
    I->>R: Request the index for the version
    R-->>I: Index with a descriptor per platform
    I->>R: Request the platform manifest by digest
    R-->>I: Platform manifest
    I->>R: Download the resource manifest and package
    R-->>I: Resource manifest and ZIP file
    I->>I: Verify digests, sizes, and archive contents
    I->>C: Publish the version from a staging folder
    I-->>D: Path to the installed resource manifest
    D->>C: Invoke the resource
```

The Installer extension rejects a package when a digest or size doesn't match, when the resource
identity differs from the registry metadata, or when the archive contains unsafe paths. DSC never
overwrites a version that's already in the cache.

The next time you run the configuration, DSC finds the resource in the cache and doesn't contact
the registry. The cached resource also works when the registry is unreachable.

### When DSC doesn't install a resource

DSC skips automatic installation in the following cases:

- You list resources with `dsc resource list`.
- You retrieve a schema with `dsc resource schema`.
- You preview a change with the `--what-if` option. Run the configuration once without
  `--what-if`, or install the resource on the machine, before you preview it.
- The `resourcePath.restricted` setting is `true`. DSC also ignores the cache in this case.

## Handle registry throttling

A registry can throttle clients by returning HTTP status `429 Too Many Requests`. DSC retries a
throttled request with an increasing delay. The first retry waits between 500 milliseconds and
1 second. Each later retry doubles the previous delay.

DSC retries a request up to five times by default. Set the `retries` property on a registry entry
to change the limit for that registry.

```yaml
# registries.dsc.config.yaml
$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
resources:
  - name: OCI registries
    type: Microsoft.Registry.OpenContainerInitiative/Registry
    properties:
      registries:
        Microsoft:
          location: orasdscartifacts.azurecr.io
        contoso:
          location: registry.contoso.com
          retries: 8
```

| Value       | Behavior                                               |
| :---------- | :----------------------------------------------------- |
| `0`         | DSC doesn't retry throttled requests.                  |
| `1` to `10` | DSC retries a throttled request up to that many times. |
| Not defined | DSC retries a throttled request up to five times.      |

DSC retries only status `429`. Any other HTTP error fails the request immediately.

> [!CAUTION]
> The Discover and Installer extensions stop after 300 seconds. Because the delay doubles with
> each retry, a value greater than `8` can exceed that limit when a registry keeps throttling the
> same request. DSC then stops the entire operation, including the results from other registries.

To see each retry, run the command with debug tracing. Every retry writes a message with the delay
and the number of retries that remain.

```powershell
dsc --trace-level debug resource list
```

## Manage the resource cache

DSC installs registry resources into a cache for the current user. Each resource version has its
own folder, so several versions of a resource can exist side by side.

| Platform        | Cache location            |
| :-------------- | :------------------------ |
| Windows         | `%APPDATA%\dsc\cache`     |
| Linux and macOS | `$HOME/.config/dsc/cache` |

DSC cleans the cache whenever it discovers resources. Cleanup applies two limits in order:

1. DSC removes every version that it hasn't used for 30 days or longer.
1. If the cache is still larger than 50 MiB, DSC removes the least recently used versions until the
   cache fits the limit.

Listing a resource doesn't count as using it. DSC updates the last-used time when it installs or
invokes a resource, and when it retrieves the schema of a cached resource.

Use the `Microsoft.DSC.Cache/Settings` resource to change the limits. The following command keeps
unused versions for 90 days and increases the size limit to 500 MiB:

```powershell
'{"removeAfterDaysLastUsed": 90, "maxCacheSizeMB": 500}' |
    dsc resource set --resource Microsoft.DSC.Cache/Settings --file -
```

Set a property to `0` to turn off that limit. The **Set** operation keeps the current value of any
property you omit.

DSC postpones cleanup while a configuration is running, so it never removes a resource that's in
use.

## Troubleshooting

### A registry doesn't show any resources

DSC writes a warning that names the registry when it can't reach the registry or can't get the
registry's token. Discovery continues with the other registries. Check the following items:

- The location is a hostname with an optional port. Paths, queries, and user information aren't
  valid.
- The registry allows the client to list the repository catalog.
- The registry publishes resources for the operating system and architecture of the machine.
- DSC loads a secret extension that returns a token for the configured secret name.
- The resource isn't already installed on the machine. A local resource hides a registry resource
  with the same type and version.

### DSC reports a reserved name error

DSC reserves the name `local` for the resources on the machine. You can't use `local`
as a friendly name in any letter casing. Choose a different friendly name.

### DSC reports a rate-limit error

The registry returned status `429` for the original request and for every retry. Wait before you
run the command again, or increase the `retries` value for that registry. For more information, see
[Handle registry throttling](#handle-registry-throttling).

### DSC can't write the all-users settings

Writing the all-users settings file or the policy file requires an elevated session on Windows and
`root` on Linux and macOS. The `policy` property is valid only with `scope: allUsers`.

### DSC doesn't find a cached resource again

DSC marks a cached version with a `.dsc-rejected` file when the adapter requirement in the
installed manifest differs from the registry metadata. DSC doesn't discover or invoke a rejected
version. After the publisher corrects the registry metadata, delete the rejected version folder and
run the configuration again.

## Related content

- [Microsoft.Registry.OpenContainerInitiative/Registry][04]
- [Microsoft.Registry.OpenContainerInitiative/Installer][05]
- [Microsoft.DSC.Cache/Discover][06]
- [Microsoft.DSC.Cache/Settings][07]
- [dsc resource list][08]
- [RFC: Resource packages and OCI resource distribution][09]

<!-- Link definitions -->
[01]: ../../overview.md#installation
[02]: ../../reference/extensions/overview.md
[03]: ../../reference/schemas/config/resource.md#requireversion
[04]: ../../reference/resources/Microsoft/Registry/OpenContainerInitiative/Registry/index.md
[05]: ../../reference/extensions/Microsoft/Registry/OpenContainerInitiative/Installer/index.md
[06]: ../../reference/extensions/Microsoft/DSC/Cache/Discover/index.md
[07]: ../../reference/resources/Microsoft/DSC/Cache/Settings/index.md
[08]: ../../reference/cli/resource/list.md
[09]: https://github.com/PowerShell/DSC/pull/1826

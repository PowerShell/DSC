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
before you use it. DSC lists the resources that your registries publish, downloads a missing
resource when it discovers the resources that a configuration needs, and keeps the downloaded files
in a per-user cache.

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

When a configuration needs a resource, DSC looks for it on the machine first. DSC contacts a
registry only when no local source satisfies the requested type, version, and adapter.

```mermaid
flowchart TD
    A[Configuration needs a resource] --> B{Local or cached manifest matches?}
    B -- Yes --> C[Select the newest matching version]
    C --> I[Resource is ready to use]
    B -- No --> D{Installed adapter provides it?}
    D -- Yes --> I
    D -- No --> E{Registry publishes it?}
    E -- No --> F[Error: resource not found]
    E -- Yes --> G[Installer downloads and verifies the package]
    G --> H[Installer publishes the version to the cache]
    H --> I
```

DSC searches the manifests on the machine and in the cache together and selects the newest version
that satisfies the request. A cached version `2.0.0` is selected over a local version `1.0.0` unless
you set a version requirement. When both have the same version, DSC selects the local resource.

By default, DSC discovers every resource in a configuration document before it invokes the first
instance, and installs the missing resources at that point. This also applies to commands that
don't change the machine, such as `dsc config validate`, `dsc config get`, and `dsc config test`.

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

### Add a registry and use its resources in the same document

By default, DSC raises an error before it invokes any instance when the document uses a resource
that it can't find. A document that adds a registry and also uses a resource from that registry
fails for this reason, because DSC hasn't added the registry yet.

To use both in one document, set the [resourceDiscovery][10] directive to `duringDeployment`. DSC
then looks for each resource when it processes the instance. Add a [dependsOn][11] entry to every
instance that needs the new registry, so that DSC adds the registry first.

```yaml
# registry-and-resource.dsc.config.yaml
$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
directives:
  resourceDiscovery: duringDeployment
resources:
  - name: OCI registries
    type: Microsoft.Registry.OpenContainerInitiative/Registry
    properties:
      registries:
        Microsoft:
          location: orasdscartifacts.azurecr.io
        contoso:
          location: registry.contoso.com
  - name: Contoso settings
    type: Contoso/Settings
    dependsOn:
      - "[resourceId('Microsoft.Registry.OpenContainerInitiative/Registry', 'OCI registries')]"
    properties:
      enabled: true
```

Only the **Set** operation adds the registry. Until you apply the document once, `dsc config get`,
`dsc config validate`, and `dsc config set --what-if` can't find the `Contoso/Settings` resource.

### Remove your registries

Set an empty map to clear the registries of the current user. The empty list also stops DSC from
falling back to the built-in `Microsoft` registry.

```powershell
'{"registries":{}}' |
    dsc resource set --resource Microsoft.Registry.OpenContainerInitiative/Registry --file -
```

This command doesn't change the all-users settings or the machine policy. DSC continues to search
the registries that they define.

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

The following example runs only on Windows, because `Microsoft.Windows/Registry` is a Windows
resource. DSC for Windows already includes a newer version of this resource, so the example pins
version `1.0.0` to get that version from the registry.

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

When no local or cached copy satisfies the version requirement, the Installer extension gets the
resource from the registry before DSC invokes it.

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

While the version stays in the cache, DSC uses it without contacting the registry, so it also works
when the registry is unreachable. Cache cleanup can remove the version before the next run. For
example, DSC removes a single resource version that's larger than the default size limit of 50 MiB.
To keep resources available offline, change the cleanup limits. For more information, see
[Manage the resource cache](#manage-the-resource-cache).

### When DSC doesn't install a resource

DSC skips automatic installation in the following cases:

- You list resources with `dsc resource list`.
- You retrieve a schema with `dsc resource schema`. Registry metadata doesn't include the schema, so
  the command fails for a resource that exists only in a registry. Install or cache the resource
  first, unless a matching local resource or an installed adapter provides the schema.
- You preview a change with the `--what-if` option. The preview fails when a required resource isn't
  installed or cached. To cache the resources without applying the desired state, run
  `dsc config get` with the same document before you preview it.
- The `resourcePath.restricted` setting is `true`. DSC also ignores the cache in this case, and a
  configuration that needs a registry resource fails. Install the resource in one of the
  directories in the `resourcePath.directories` setting before you run the configuration.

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
> By default, a request to the Discover or Installer extension times out after 300 seconds. Because
> the delay doubles with each retry, a value greater than `8` can exceed that limit when a registry
> keeps throttling the same request.

The effect of a timeout depends on the extension:

- When the Discover extension times out, DSC writes a warning and discards the results from every OCI
  registry for that command. DSC continues with the local resources and the results from other
  extensions.
- When the Installer extension times out, DSC can't install the resource and the command fails.

To change the time limit, define `requestTimeoutMS` in the `resourceTimeouts` setting. This setting
overrides the default of every resource and extension that uses JSON-RPC. For more information, see
[JSON-RPC resources][12].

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
[10]: ../../reference/schemas/config/directives.md#resourcediscovery
[11]: ../../reference/schemas/config/resource.md#dependson
[12]: ./anatomy.md#json-rpc-resources

---
description: Configure age and size limits for DSC's per-user resource cache.
ms.date: 12/10/2026
ms.topic: reference
title: Configure resource cache cleanup
---

# Configure resource cache cleanup

The following configuration retains unused resource versions for seven days and limits the
resource cache to 100 MiB:

```yaml
$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
resources:
  - name: Configure resource cache cleanup
    type: Microsoft.DSC.Cache/Settings
    properties:
      removeAfterDaysLastUsed: 7
      maxCacheSizeMB: 100
```

Apply [this configuration][01] with `dsc config set --file <configuration-path>`.
Cleanup uses these settings the next time cache discovery runs.

To disable age-based removal while preserving the configured size limit:

```powershell
'{"removeAfterDaysLastUsed":0}' | dsc resource set -r Microsoft.DSC.Cache/Settings -f -
```

Retrieve the effective settings:

```powershell
'{}' | dsc resource get -r Microsoft.DSC.Cache/Settings -f -
```

The returned `actualState` contains:

```json
{
  "removeAfterDaysLastUsed": 0,
  "maxCacheSizeMB": 100
}
```

<!-- Link definitions -->
[01]: ./configure-cleanup.config.dsc.yaml

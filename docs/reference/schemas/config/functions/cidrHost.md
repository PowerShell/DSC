---
description: Reference for the 'cidrHost' DSC configuration document function
ms.date:     09/01/2026
ms.topic:    reference
title:       cidrHost
---

# cidrHost

## Synopsis

Calculates a host IP address within a CIDR network block.

## Syntax

```Syntax
cidrHost(<cidrNotation>, <hostNumber>)
```

## Description

The `cidrHost()` function calculates a specific host IP address within a given
[CIDR][01] network block by adding a host number offset to the first usable address.
This function is particularly useful for systematically assigning IP addresses
to hosts, generating gateway addresses, or allocating IP addresses for network
resources in infrastructure-as-code scenarios.

The host number is zero-indexed, where `0` represents the first usable IP
address in the network. This is the address after the network address, except in
IPv4 `/31` and IPv6 `/127` networks, where it is the network address itself.

## Examples

### Example 1 - Calculate gateway address

Network configurations commonly use the first usable IP address as the gateway.
This example calculates that address using host number `0`.

```yaml
# cidrHost.example.1.dsc.config.yaml
$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
resources:
  - name: Gateway address
    type: Microsoft.DSC.Debug/Echo
    properties:
      output: "[cidrHost('10.0.1.0/24', 0)]"
```

```bash
dsc config get --file cidrHost.example.1.dsc.config.yaml
```

```yaml
results:
- name: Gateway address
  type: Microsoft.DSC.Debug/Echo
  result:
    actualState:
      output: 10.0.1.1
messages: []
hadErrors: false
```

### Example 2 - Assign multiple host addresses

This configuration demonstrates calculating host addresses for a subnet created
with [`cidrSubnet()`][02], useful for assigning IP addresses to multiple servers
or network devices.

```yaml
# cidrHost.example.2.dsc.config.yaml
$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
parameters:
  baseNetwork:
    type: string
    defaultValue: 172.16.0.0/16
  subnetIndex:
    type: int
    defaultValue: 10
resources:
  - name: Web server IPs
    type: Microsoft.DSC.Debug/Echo
    properties:
      output:
        subnet: "[cidrSubnet(parameters('baseNetwork'), 24, parameters('subnetIndex'))]"
        webServer1: >-
          [cidrHost(cidrSubnet(parameters('baseNetwork'), 24,
          parameters('subnetIndex')), 10)]
        webServer2: >-
          [cidrHost(cidrSubnet(parameters('baseNetwork'), 24,
          parameters('subnetIndex')), 11)]
        webServer3: >-
          [cidrHost(cidrSubnet(parameters('baseNetwork'), 24,
          parameters('subnetIndex')), 12)]
```

```bash
dsc config get --file cidrHost.example.2.dsc.config.yaml
```

```yaml
results:
- name: Web server IPs
  type: Microsoft.DSC.Debug/Echo
  result:
    actualState:
      output:
        subnet: 172.16.10.0/24
        webServer1: 172.16.10.11
        webServer2: 172.16.10.12
        webServer3: 172.16.10.13
messages: []
hadErrors: false
```

### Example 3 - Allocate IPs for network infrastructure

This configuration shows allocating specific IP addresses for various network
infrastructure components within a subnet, demonstrating practical host number
offsets for different device types.

```yaml
# cidrHost.example.3.dsc.config.yaml
$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
parameters:
  networkCidr:
    type: string
    defaultValue: 192.168.100.0/24
resources:
  - name: Network infrastructure IPs
    type: Microsoft.DSC.Debug/Echo
    properties:
      output:
        network: "[parameters('networkCidr')]"
        gateway: "[cidrHost(parameters('networkCidr'), 0)]"
        primaryDNS: "[cidrHost(parameters('networkCidr'), 1)]"
        secondaryDNS: "[cidrHost(parameters('networkCidr'), 2)]"
        loadBalancer: "[cidrHost(parameters('networkCidr'), 9)]"
        webServer1: "[cidrHost(parameters('networkCidr'), 19)]"
        webServer2: "[cidrHost(parameters('networkCidr'), 20)]"
        dbServer: "[cidrHost(parameters('networkCidr'), 49)]"
```

```bash
dsc config get --file cidrHost.example.3.dsc.config.yaml
```

```yaml
results:
- name: Network infrastructure IPs
  type: Microsoft.DSC.Debug/Echo
  result:
    actualState:
      output:
        network: 192.168.100.0/24
        gateway: 192.168.100.1
        primaryDNS: 192.168.100.2
        secondaryDNS: 192.168.100.3
        loadBalancer: 192.168.100.10
        webServer1: 192.168.100.20
        webServer2: 192.168.100.21
        dbServer: 192.168.100.50
messages: []
hadErrors: false
```

### Example 4 - IPv6 host address allocation

This configuration demonstrates calculating host addresses within an IPv6
network, showing that the function supports both IPv4 and IPv6 address families.

```yaml
# cidrHost.example.4.dsc.config.yaml
$schema: https://aka.ms/dsc/schemas/v3/bundled/config/document.json
parameters:
  ipv6Network:
    type: string
    defaultValue: 2001:db8::/64
resources:
  - name: IPv6 host addresses
    type: Microsoft.DSC.Debug/Echo
    properties:
      output:
        network: "[parameters('ipv6Network')]"
        router: "[cidrHost(parameters('ipv6Network'), 0)]"
        server1: "[cidrHost(parameters('ipv6Network'), 9)]"
        server2: "[cidrHost(parameters('ipv6Network'), 10)]"
```

```bash
dsc config get --file cidrHost.example.4.dsc.config.yaml
```

```yaml
results:
- name: IPv6 host addresses
  type: Microsoft.DSC.Debug/Echo
  result:
    actualState:
      output:
        network: 2001:db8::/64
        router: 2001:db8::1
        server1: 2001:db8::a
        server2: 2001:db8::b
messages: []
hadErrors: false
```

## Parameters

### cidrNotation

The `cidrHost()` function expects the first parameter to be a string in valid
CIDR notation format, including both an IP address and prefix length (e.g.,
`10.0.0.0/16`).

```yaml
Type:         string
Required:     true
MinimumCount: 1
MaximumCount: 1
```

### hostNumber

The second parameter specifies the host number offset from the first usable
address.
The value must be a non-negative integer within the valid range of the network.

- For a `/24` network (254 usable hosts), valid values are `0` to `253`
- For a `/16` network (65,534 usable hosts), valid values are `0` to `65533`
- For an IPv4 `/31` or IPv6 `/127` network, both addresses are usable and valid
  values are `0` and `1`
- Value `0` returns the first usable host (often used for gateways)

The function raises an error if the host number is past the last usable address
in the network.

```yaml
Type:         integer
Required:     true
MinimumCount: 1
MaximumCount: 1
```

## Output

The `cidrHost()` function returns a string containing the calculated IP address
in standard notation (e.g., `10.0.1.15` for IPv4 or `2001:db8::a` for IPv6).

```yaml
Type: string
```

## Exceptions

The `cidrHost()` function raises errors for the following conditions:

- **Invalid CIDR notation**: When the CIDR string is malformed or missing the
  prefix length
- **Host number out of range**: When the host number is past the last usable
  address in the network
- **Invalid host number**: When the host number is negative
- **No usable addresses**: When the network contains a single address (IPv4 `/32`
  or IPv6 `/128`)

## Related functions

- [`cidrSubnet()`][02] - Creates a subnet from a larger CIDR block
- [`parseCidr()`][03] - Parses CIDR notation and returns network details
- [`add()`][04] - Adds two numbers together
- [`parameters()`][05] - Retrieves parameter values

<!-- Link reference definitions -->
[01]: https://en.wikipedia.org/wiki/Classless_Inter-Domain_Routing
[02]: ./cidrSubnet.md
[03]: ./parseCidr.md
[04]: ./add.md
[05]: ./parameters.md

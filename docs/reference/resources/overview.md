# Built-in DSC resource reference

Each release of DSC includes built-in resources that you can use immediately after you install DSC.
This document lists the available resources and links to the reference documentation for each.

## Compatibility for separately installed resource packages

The JSON-RPC resource packages listed below require DSC 3.4.0 or later. If you use DSC 3.2 or
3.3, keep using the previous version of the package that doesn't use JSON-RPC. Those DSC
versions don't discover resources whose manifests declare `jsonrpc`.

This requirement applies when you install a resource package separately. Resources bundled
with DSC ship with a compatible DSC version.

| Package | Resources that require DSC 3.4.0 or later |
| --- | --- |
| `Microsoft.Adapter.GroupPolicyTemplate` | `Microsoft.Adapter/GroupPolicyTemplate` |
| `Microsoft.DSC.Transitional.RunCommandOnSet` | `Microsoft.DSC.Transitional/RunCommandOnSet` |
| `Microsoft.FileSystem.File.Content` | `Microsoft.Filesystem.File/Content` |
| `Microsoft.OpenSSH.SSHD` | `Microsoft.OpenSSH.SSHD/sshd_config`, `Microsoft.OpenSSH.SSHD/Subsystem`, `Microsoft.OpenSSH.SSHD/SubsystemList`, `Microsoft.OpenSSH.SSHD/Windows` |
| `Microsoft.System.Process` | `Microsoft.System/Process` |
| `Microsoft.Windows.AuditPolicy` | `Microsoft.Windows/AuditPolicy`, `Microsoft.Windows/AuditPolicyList`, `Microsoft.Windows/AuditPolicyOption` |
| `Microsoft.Windows.DISM` | `Microsoft.Windows/FeatureOnDemandList`, `Microsoft.Windows/OptionalFeatureList`, `Microsoft.Windows/WindowsFeatureList` |
| `Microsoft.Windows.EnvironmentVariable` | `Microsoft.Windows/EnvironmentPathVariable`, `Microsoft.Windows/EnvironmentVariable`, `Microsoft.Windows/EnvironmentVariableList` |
| `Microsoft.Windows.Filesystem.AccessControlList` | `Microsoft.Windows.Filesystem/AccessControlList` |
| `Microsoft.Windows.Registry` | `Microsoft.Windows/Registry`, `Microsoft.Windows/RegistryList` |
| `Microsoft.Windows.Service` | `Microsoft.Windows/Service` |
| `Microsoft.Windows.UpdateList` | `Microsoft.Windows/UpdateList` |
| `Microsoft.Windows.UserRightsAssignment` | `Microsoft.Windows/UserRightsAssignment` |

## All built-in resources

- [DSC.PackageManagement/Apt](./DSC/PackageManagement/APT/index.md)
- [DSC.PackageManagement/Brew](./DSC/PackageManagement/Brew/index.md)
- [Microsoft/OSInfo](./Microsoft/OSInfo/index.md)
- [Microsoft.Adapter/PowerShell](./Microsoft/Adapter/PowerShell/index.md)
- [Microsoft.Adapter/WindowsPowerShell](./Microsoft/Adapter/WindowsPowerShell/index.md)
- [Microsoft.DSC/Assertion](./Microsoft/DSC/Assertion/index.md)
- [Microsoft.DSC/Group](./Microsoft/DSC/Group/index.md)
- [Microsoft.DSC/Include](./Microsoft/DSC/Include/index.md)
- [Microsoft.DSC/PowerShell](./Microsoft/DSC/PowerShell/index.md)
- [Microsoft.DSC.Debug/Echo](./Microsoft/DSC/Debug/echo/index.md)
- [Microsoft.DSC.Transitional/PowerShellScript](./Microsoft/DSC/Transitional/PowerShellScript/index.md)
- [Microsoft.DSC.Transitional/RunCommandOnSet](./Microsoft/DSC/Transitional/RunCommandOnSet/index.md)
- [Microsoft.DSC.Transitional/WindowsPowerShellScript](./Microsoft/DSC/Transitional/WindowsPowerShellScript/index.md)
- [Microsoft.Windows/AuditPolicy](./Microsoft/Windows/AuditPolicy/index.md)
- [Microsoft.Windows/AuditPolicyList](./Microsoft/Windows/AuditPolicyList/index.md)
- [Microsoft.Windows/AuditPolicyOption](./Microsoft/Windows/AuditPolicyOption/index.md)
- [Microsoft.Windows.Adapter/ConfigurationServiceProvider](./Microsoft/Windows/Adapter/ConfigurationServiceProvider/index.md)
- [Microsoft.Windows/FeatureOnDemandList](./Microsoft/Windows/FeatureOnDemandList/index.md)
- [Microsoft.Windows/FirewallRuleList](./Microsoft/Windows/FirewallRuleList/index.md)
- [Microsoft.Windows/OptionalFeatureList](./Microsoft/Windows/OptionalFeatureList/index.md)
- [Microsoft.Windows/RebootPending](./Microsoft/Windows/RebootPending/index.md)
- [Microsoft.Windows/Registry](./Microsoft/Windows/Registry/index.md)
- [Microsoft.Windows/Service](./Microsoft/Windows/Service/index.md)
- [Microsoft.Windows/UserRightsAssignment](./Microsoft/Windows/UserRightsAssignment/index.md)
- [Microsoft.Windows/WindowsPowerShell](./Microsoft/Windows/WindowsPowerShell/index.md)
- [Microsoft.Windows/WMI](./Microsoft/Windows/WMI/index.md)

## Built-in assertion resources

You can use the following built-in resources to query the current state of a machine but not to
change the state of the machine directly:

- [Microsoft/OSInfo](./Microsoft/OSInfo/index.md)
- [Microsoft.DSC/Assertion](./Microsoft/DSC/Assertion/index.md)
- [Microsoft.Windows/RebootPending](./Microsoft/Windows/RebootPending/index.md)

## Built-in adapter resources

You can use the following built-in resources to leverage resources that don't define a DSC Resource
Manifest:

- [Microsoft.Adapter/PowerShell](./Microsoft/Adapter/PowerShell/index.md)
- [Microsoft.Adapter/WindowsPowerShell](./Microsoft/Adapter/WindowsPowerShell/index.md)
- [Microsoft.DSC/PowerShell](./Microsoft/DSC/PowerShell/index.md)
- [Microsoft.Windows.Adapter/ConfigurationServiceProvider](./Microsoft/Windows/Adapter/ConfigurationServiceProvider/index.md)
- [Microsoft.Windows/WindowsPowerShell](./Microsoft/Windows/WindowsPowerShell/index.md)
- [Microsoft.Windows/WMI](./Microsoft/Windows/WMI/index.md)

> [!WARNING]
> `Microsoft.DSC/PowerShell` and `Microsoft.Windows/WindowsPowerShell` will be deprecated in a
> future release. Use `Microsoft.Adapter/PowerShell` and `Microsoft.Adapter/WindowsPowerShell`
> instead.

## Built-in configurable resources

The following built-in resources change the state of a machine directly:

- [DSC.PackageManagement/Apt](./DSC/PackageManagement/APT/index.md)
- [DSC.PackageManagement/Brew](./DSC/PackageManagement/Brew/index.md)
- [Microsoft.DSC.Transitional/PowerShellScript](./Microsoft/DSC/Transitional/PowerShellScript/index.md)
- [Microsoft.DSC.Transitional/RunCommandOnSet](./Microsoft/DSC/Transitional/RunCommandOnSet/index.md)
- [Microsoft.DSC.Transitional/WindowsPowerShellScript](./Microsoft/DSC/Transitional/WindowsPowerShellScript/index.md)
- [Microsoft.Windows/AuditPolicy](./Microsoft/Windows/AuditPolicy/index.md)
- [Microsoft.Windows/AuditPolicyList](./Microsoft/Windows/AuditPolicyList/index.md)
- [Microsoft.Windows/AuditPolicyOption](./Microsoft/Windows/AuditPolicyOption/index.md)
- [Microsoft.Windows/FeatureOnDemandList](./Microsoft/Windows/FeatureOnDemandList/index.md)
- [Microsoft.Windows/FirewallRuleList](./Microsoft/Windows/FirewallRuleList/index.md)
- [Microsoft.Windows/OptionalFeatureList](./Microsoft/Windows/OptionalFeatureList/index.md)
- [Microsoft.Windows/Registry](./Microsoft/Windows/Registry/index.md)
- [Microsoft.Windows/Service](./Microsoft/Windows/Service/index.md)
- [Microsoft.Windows/UserRightsAssignment](./Microsoft/Windows/UserRightsAssignment/index.md)

## Built-in debugging resources

You can use the following built-in resources when debugging or exploring DSC. They don't affect
the state of the machine.

- [Microsoft.DSC.Debug/Echo](./Microsoft/DSC/Debug/echo/index.md)

## Built-in group resources

You can use the following built-in resources to change how DSC processes a group of nested resource
instances:

- [Microsoft.DSC/Assertion](./Microsoft/DSC/Assertion/index.md)
- [Microsoft.DSC/Group](./Microsoft/DSC/Group/index.md)
- [Microsoft.DSC/Include](./Microsoft/DSC/Include/index.md)

## See also

- [Built-in DSC extension reference](../extensions/overview.md)

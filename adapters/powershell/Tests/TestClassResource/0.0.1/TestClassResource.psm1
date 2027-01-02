# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

using namespace System.Collections.Generic

enum EnumPropEnumeration {
    Unexpected
    Expected
}

enum Ensure {
    Present
    Absent
}

class BaseTestClass
{
    [DscProperty()]
    [string] $BaseProperty
}

[DscResource()]
class TestClassResource : BaseTestClass
{
    [DscProperty(Key)]
    [string] $Name

    [DscProperty()]
    [string] $Prop1

    [DscProperty()]
    [hashtable] $HashTableProp

    [DscProperty()]
    [string] $EnumProp

    [DscProperty()]
    [PSCredential] $Credential

    [DscProperty()]
    [Ensure] $Ensure

    [DscProperty()]
    [SecureString] $SecureStringProp

    [string] $NonDscProperty # This property shouldn't be in results data

    hidden
    [string] $HiddenNonDscProperty # This property shouldn't be in results data

    hidden
    [DscProperty()]
    [string] $HiddenDscProperty # This property should be in results data, but is an anti-pattern.

    [void] Set()
    {
    }

    [string] WhatIf()
    {
        return 'What if'
    }

    [bool] Test()
    {
        if (($this.Name -eq "TestClassResource1") -and ($this.Prop1 -eq "ValueForProp1"))
        {
            return $true
        }
        else
        {
            return $false
        }
    }

    [TestClassResource] Get()
    {
        if ($this.Name -eq "TestClassResource1")
        {
            $this.Prop1 = "ValueForProp1"
        }
        elseif ($this.Name -eq 'EchoBack')
        {
            # don't change the property, just echo it back
        }
        elseif ($this.Name -eq 'RpcCheckStdin')
        {
            if ($env:DSC_ADAPTER_RPC_TEST_ISOLATION -or
                $env:DSC_ADAPTER_RPC_TEST_CHANGE -cne 'original' -or
                $env:DSC_ADAPTER_RPC_TEST_REMOVE -cne 'original')
            {
                throw 'An earlier invocation changed the process environment.'
            }
            $env:DSC_ADAPTER_RPC_TEST_ISOLATION = '1'
            $env:DSC_ADAPTER_RPC_TEST_CHANGE = 'changed'
            Remove-Item Env:DSC_ADAPTER_RPC_TEST_REMOVE
            if ([Environment]::CurrentDirectory -ne $env:DSC_ADAPTER_RPC_TEST_DIRECTORY)
            {
                throw 'An earlier invocation changed the process working directory.'
            }
            [Environment]::CurrentDirectory = [IO.Path]::GetTempPath()
            & pwsh -NoProfile -NonInteractive -Command 'if ([Console]::Read() -ne -1) { exit 1 }'
            if ($LASTEXITCODE -ne 0)
            {
                throw 'The native subprocess did not receive EOF on stdin.'
            }
            [Console]::WriteLine('Adapter resource diagnostic')
        }
        elseif ($this.Name -eq 'RpcFailAfterPartialOutput')
        {
            [Console]::Write('Partial adapter resource output')
            throw 'Adapter resource failed after partial output.'
        }
        elseif ($this.Name -eq 'RpcCheckPipeInheritance')
        {
            $startInfo = [System.Diagnostics.ProcessStartInfo]::new()
            $startInfo.FileName = [System.Diagnostics.Process]::GetCurrentProcess().MainModule.FileName
            $startInfo.UseShellExecute = $false
            $startInfo.Arguments = '-NoProfile -NonInteractive -Command "Start-Sleep -Seconds 60"'
            $child = [System.Diagnostics.Process]::Start($startInfo)
            try {
                $this.Prop1 = [string]$child.Id
            } finally {
                $child.Dispose()
            }
        }
        else
        {
            $this.Prop1 = $env:DSC_CONFIG_ROOT
        }
        $this.EnumProp = ([EnumPropEnumeration]::Expected).ToString()
        return $this
    }

    static [TestClassResource[]] Export()
    {
        $resultList = [List[TestClassResource]]::new()
        $resultCount = 5
        if ($env:TestClassResourceResultCount) {
            $resultCount = $env:TestClassResourceResultCount
        }
        1..$resultCount | %{
            $obj = New-Object TestClassResource
            $obj.Name = "Object$_"
            $obj.Prop1 = "Property of object$_"
            $resultList.Add($obj)
        }

        return $resultList.ToArray()
    }

    static [TestClassResource[]] Export([bool]$UseExport)
    {
        if ($UseExport)
        {
            return [TestClassResource]::Export()
        }
        else
        {
            $resultList = [List[TestClassResource]]::new()
            $resultCount = 5
            if ($env:TestClassResourceResultCount) {
                $resultCount = $env:TestClassResourceResultCount
            }
            1..$resultCount | %{
                $obj = New-Object TestClassResource
                $obj.Name = "Object$_"
                $obj.Prop1 = "Property of object$_"
                $resultList.Add($obj)
            }
        }

        return $resultList.ToArray()
    }
}

[DscResource()]
class NoExport: BaseTestClass
{
    [DscProperty(Key)]
    [string] $Name

    [DscProperty()]
    [string] $Prop1

    [DscProperty()]
    [string] $EnumProp

    [void] Set()
    {
    }

    [bool] Test()
    {
        return $true
    }

    [NoExport] Get()
    {
        return $this
    }
}

[DscResource()]
class FilteredExport : BaseTestClass
{
    [DscProperty(Key)]
    [string] $Name

    [DscProperty()]
    [string] $Prop1

    [void] Set()
    {
    }

    [bool] Test()
    {
        return $true
    }

    [FilteredExport] Get()
    {
        return $this
    }

    static [FilteredExport[]] Export()
    {
        $resultList = [List[FilteredExport]]::new()
        $obj = New-Object FilteredExport
        $obj.Name = "DefaultObject"
        $obj.Prop1 = "Default Property"
        $resultList.Add($obj)

        return $resultList.ToArray()
    }

    static [FilteredExport[]] Export([FilteredExport]$Name)
    {
        $resultList = [List[FilteredExport]]::new()
        $obj = New-Object FilteredExport
        $obj.Name = $Name
        $obj.Prop1 = "Filtered Property for $Name"
        $resultList.Add($obj)

        return $resultList.ToArray()
    }
}

[DscResource()]
class StreamResource : BaseTestClass
{
    [DscProperty(Key)]
    [string] $Name

    [DscProperty()]
    [string] $Prop1

    [void] Set()
    {
        Write-Verbose -Verbose "This is a Verbose message"
        Write-Debug -Debug "This is a Debug message"
        $ErrorActionPreference = "Continue"
        Write-Error "This is an Error message"
    }

    [bool] Test()
    {
        Write-Host "This is a Host message"
        Write-Information "This is an Information message"
        return $true
    }

    [StreamResource] Get()
    {
        Write-Warning "This is a Warning message"
        return $this
    }
}

# Represents an instance as the file at InstancePath and logs the called methods next to it
[DscResource()]
class DeleteResource : BaseTestClass
{
    [DscProperty(Key)]
    [string] $Name

    [DscProperty(Mandatory)]
    [string] $InstancePath

    [DscProperty()]
    [hashtable] $HashTableProp

    [DscProperty()]
    [bool] $_exist = $true

    [void] Set()
    {
        Add-Content -LiteralPath "$($this.InstancePath).log" -Value 'Set'
        Set-Content -LiteralPath $this.InstancePath -Value $this.Name
    }

    [bool] Test()
    {
        Add-Content -LiteralPath "$($this.InstancePath).log" -Value 'Test'
        return $this._exist -eq (Test-Path -LiteralPath $this.InstancePath)
    }

    [DeleteResource] Get()
    {
        Add-Content -LiteralPath "$($this.InstancePath).log" -Value 'Get'
        $result = [DeleteResource]::new()
        $result.Name = $this.Name
        $result.InstancePath = $this.InstancePath
        $result._exist = Test-Path -LiteralPath $this.InstancePath
        return $result
    }

    static [void] Delete([DeleteResource] $instance)
    {
        Add-Content -LiteralPath "$($instance.InstancePath).log" -Value "Delete $($instance.Name) $($instance.HashTableProp.Key)".TrimEnd()
        if ($instance.Name -eq 'ThrowOnDelete')
        {
            throw 'Simulated Delete failure'
        }
        if ($instance.Name -eq 'WriteErrorOnDelete')
        {
            Write-Error 'Simulated Delete error'
        }
        Remove-Item -LiteralPath $instance.InstancePath -ErrorAction Ignore
    }
}

# Is always absent and requires a property that Get doesn't use
[DscResource()]
class MandatoryDeleteResource : BaseTestClass
{
    [DscProperty(Key)]
    [string] $Name

    [DscProperty(Mandatory)]
    [string] $Reason

    [DscProperty()]
    [bool] $_exist = $true

    [void] Set()
    {
    }

    [bool] Test()
    {
        return -not $this._exist
    }

    [MandatoryDeleteResource] Get()
    {
        $result = [MandatoryDeleteResource]::new()
        $result.Name = $this.Name
        $result.Reason = $this.Reason
        $result._exist = $false
        return $result
    }

    static [void] Delete([MandatoryDeleteResource] $instance)
    {
    }
}

# Has Delete methods, but none with the signature that the adapter calls
[DscResource()]
class NonStaticDelete : BaseTestClass
{
    [DscProperty(Key)]
    [string] $Name

    [DscProperty(Mandatory)]
    [string] $InstancePath

    [void] Set()
    {
    }

    [bool] Test()
    {
        return $true
    }

    [NonStaticDelete] Get()
    {
        return $this
    }

    [void] Delete()
    {
        Remove-Item -LiteralPath $this.InstancePath
    }

    static [void] Delete([string] $path)
    {
        Remove-Item -LiteralPath $path
    }
}

# Has a static Delete method that returns a value
[DscResource()]
class NonVoidDelete : BaseTestClass
{
    [DscProperty(Key)]
    [string] $Name

    [DscProperty(Mandatory)]
    [string] $InstancePath

    [void] Set()
    {
    }

    [bool] Test()
    {
        return $true
    }

    [NonVoidDelete] Get()
    {
        return $this
    }

    static [bool] Delete([NonVoidDelete] $instance)
    {
        Remove-Item -LiteralPath $instance.InstancePath
        return $true
    }
}

# Has a static Delete method that accepts any object
[DscResource()]
class UntypedDelete : BaseTestClass
{
    [DscProperty(Key)]
    [string] $Name

    [DscProperty(Mandatory)]
    [string] $InstancePath

    [void] Set()
    {
    }

    [bool] Test()
    {
        return $true
    }

    [UntypedDelete] Get()
    {
        return $this
    }

    static [void] Delete([object] $instance)
    {
        Remove-Item -LiteralPath $instance.InstancePath
    }
}

function Test-World()
{
    "Hello world from PSTestModule!"
}

# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

function New-DscPublicEchoManifest {
    <#
    .SYNOPSIS
    Writes an Echo test manifest with an embedded public schema.
    .DESCRIPTION
    Copies the installed Echo manifest and embeds the schema reported by dscecho.
    .PARAMETER Directory
    Directory in which to write the test manifest.
    .OUTPUTS
    None.
    #>
    [CmdletBinding(SupportsShouldProcess)]
    param(
        [Parameter(Mandatory)]
        [ValidateNotNullOrEmpty()]
        [string]$Directory
    )

    # Use a known schema so tests can assert detailed function errors for public inputs.
    $echo = Get-Command dscecho -ErrorAction Stop
    $manifestPath = Join-Path (Split-Path $echo.Source -Parent) 'echo.dsc.resource.json'
    $manifest = Get-Content -LiteralPath $manifestPath -Raw | ConvertFrom-Json -AsHashtable
    $schema = & $echo.Source | Out-String
    if ($LASTEXITCODE -ne 0) {
        throw 'Failed to read the Echo test resource schema.'
    }
    $manifest.schema = @{ embedded = ConvertFrom-Json -InputObject $schema -AsHashtable }
    $destination = Join-Path $Directory 'echo.dsc.resource.json'
    if ($PSCmdlet.ShouldProcess($destination, 'Write Echo test manifest')) {
        $manifest | ConvertTo-Json -Depth 100 | Set-Content -LiteralPath $destination
    }
}

Export-ModuleMember -Function New-DscPublicEchoManifest

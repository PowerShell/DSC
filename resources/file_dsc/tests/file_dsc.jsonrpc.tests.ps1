# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

Describe 'file_dsc JSON-RPC operations' {
    BeforeAll {
        function Invoke-FileRpc {
            param([hashtable[]]$Operation)

            $requests = @(
                @{
                    jsonrpc = '2.0'
                    id = 0
                    method = 'initialize'
                    params = @{ protocolVersions = @(1) }
                }
                for ($index = 0; $index -lt $Operation.Count; $index++) {
                    $parameters = @{
                        resourceType = 'Microsoft.Filesystem.File/Content'
                        executionType = 'actual'
                    }
                    foreach ($key in $Operation[$index].Keys) {
                        $parameters[$key] = $Operation[$index][$key]
                    }
                    @{
                        jsonrpc = '2.0'
                        id = $index + 1
                        method = 'dsc_invoke'
                        params = $parameters
                    }
                }
                @{ jsonrpc = '2.0'; id = $Operation.Count + 1; method = 'shutdown' }
                @{ jsonrpc = '2.0'; method = 'exit' }
            )
            $errorLog = Join-Path $TestDrive 'error.log'
            $messages = $requests | ForEach-Object { $_ | ConvertTo-Json -Depth 20 -Compress } |
                file_dsc jsonrpc 2>$errorLog | ConvertFrom-Json -Depth 30
            $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorLog -Raw)
            # dsc_trace notifications have no id; keep them for callers that assert on traces.
            $script:rpcNotifications = @($messages | Where-Object { $_.PSObject.Properties.Name -notcontains 'id' })
            $responses = @($messages | Where-Object { $_.PSObject.Properties.Name -contains 'id' })
            $responses | Should -HaveCount ($Operation.Count + 2)
            for ($index = 0; $index -lt $responses.Count; $index++) {
                $responses[$index].jsonrpc | Should -BeExactly '2.0'
                $responses[$index].id | Should -Be $index
            }
            $responses[0].result.protocolVersion | Should -Be 1
            $responses[-1].PSObject.Properties.Name | Should -Contain 'result'
            $responses[-1].result | Should -BeNullOrEmpty
            $responses | Select-Object -Skip 1 -First $Operation.Count
        }
    }

    BeforeEach {
        $filePath = Join-Path $TestDrive "rpc-$([guid]::NewGuid())" 'file.txt'
    }

    It 'sets, reads, tests, and removes a file in one process' {
        $responses = @(Invoke-FileRpc -Operation @(
            @{ operation = 'set'; properties = @{ path = $filePath; content = 'hello' } }
            @{ operation = 'get'; properties = @{ path = $filePath } }
            @{ operation = 'test'; properties = @{ path = $filePath; content = 'hello' } }
            @{ operation = 'test'; properties = @{ path = $filePath; content = 'other' } }
            @{ operation = 'set'; properties = @{ path = $filePath; _exist = $false } }
            @{ operation = 'get'; properties = @{ path = $filePath } }
        ))

        $responses | Where-Object error | Should -BeNullOrEmpty
        $responses[0].result.content | Should -BeExactly 'hello'
        $responses[1].result.sha256 | Should -BeExactly '2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824'
        $responses[2].result._inDesiredState | Should -BeTrue
        $responses[3].result._inDesiredState | Should -BeFalse
        $responses[3].result.content | Should -BeExactly 'hello'
        $responses[4].result._exist | Should -BeFalse
        $responses[5].result._exist | Should -BeFalse
        $script:rpcNotifications | Should -HaveCount 1
        $script:rpcNotifications[0].method | Should -BeExactly 'dsc_trace'
        $script:rpcNotifications[0].params.requestId | Should -Be 1
        $script:rpcNotifications[0].params.level | Should -BeExactly 'info'
        Test-Path -LiteralPath $filePath | Should -BeFalse
    }

    It 'returns operation errors without corrupting subsequent responses' {
        $responses = @(Invoke-FileRpc -Operation @(
            @{ operation = 'set'; properties = @{ path = $filePath } }
            @{ operation = 'set'; executionType = 'whatIf'; properties = @{ path = $filePath; content = 'x' } }
            @{ operation = 'get'; properties = @{ path = $filePath; unknown = $true } }
            @{ operation = 'get'; properties = @{ path = $filePath } }
        ))

        $responses[0].error.code | Should -Be -32000
        $responses[1].error.code | Should -Be -32602
        $responses[2].error.code | Should -Be -32602
        foreach ($index in 0..2) {
            $responses[$index].PSObject.Properties.Name | Should -Not -Contain 'result'
        }
        $responses[3].result._exist | Should -BeFalse
    }

    It 'reports the access control list resource as Windows-only' -Skip:$IsWindows {
        $responses = @(Invoke-FileRpc -Operation @(
            @{
                resourceType = 'Microsoft.Windows.Filesystem/AccessControlList'
                operation = 'get'
                properties = @{ path = $TestDrive }
            }
        ))

        $responses[0].error.code | Should -Be -32000
    }

    It 'previews access control list changes without applying them' -Skip:(!$IsWindows) {
        New-Item -ItemType File -Path $filePath -Force | Out-Null
        $properties = @{
            path = $filePath
            accessControlList = @{
                discretionary = @(
                    @{ principal = 'S-1-5-32-545'; type = 'deny'; accessMask = @('writeData') }
                )
                _purge = $false
            }
        }

        $responses = @(Invoke-FileRpc -Operation @(
            @{
                resourceType = 'Microsoft.Windows.Filesystem/AccessControlList'
                operation = 'set'
                executionType = 'whatIf'
                properties = $properties
            }
            @{
                resourceType = 'Microsoft.Windows.Filesystem/AccessControlList'
                operation = 'test'
                properties = $properties
            }
        ))

        $responses | Where-Object error | Should -BeNullOrEmpty
        $responses[0].result.accessControlList.discretionary.principal | Should -Contain 'S-1-5-32-545'
        $responses[1].result._inDesiredState | Should -BeFalse
    }
}

Describe 'file_dsc DSC transport integration with reuse <Reuse>' -ForEach @(
    @{ Reuse = 'true' }
    @{ Reuse = 'false' }
) {
    BeforeAll {
        $previousReuse = $env:DSC_RESOURCE_REUSE
        $previousResourcePath = $env:DSC_RESOURCE_PATH
        $previousRestrictedPath = $env:DSC_RESTRICTED_PATH
        # DSC_RESTRICTED_PATH takes precedence over DSC_RESOURCE_PATH during discovery.
        $env:DSC_RESTRICTED_PATH = $null
        $env:DSC_RESOURCE_REUSE = $Reuse
        $resourceDirectory = Join-Path $TestDrive 'resources'
        New-Item -Path $resourceDirectory -ItemType Directory | Out-Null
        $manifestPath = Join-Path $PSScriptRoot '..' 'file_dsc.dsc.manifests.json'
        $manifests = @((Get-Content -LiteralPath $manifestPath -Raw | ConvertFrom-Json -AsHashtable).resources)
        foreach ($manifest in $manifests) {
            # A unique version keeps DSC from resolving the manifest installed beside dsc.
            $manifest.version = '99.0.0'
        }
        if ($Reuse -eq 'true') {
            foreach ($manifest in $manifests) {
                # JSON-RPC-only manifests prove these tests can't use the executable fallbacks.
                foreach ($operation in 'get', 'set', 'test') {
                    $manifest[$operation].Remove('executable')
                    $manifest[$operation].Remove('args')
                }
            }
        }
        @{ resources = $manifests } | ConvertTo-Json -Depth 30 |
            Set-Content -LiteralPath (Join-Path $resourceDirectory 'file_dsc.dsc.manifests.json')
        $executable = (Get-Command file_dsc -CommandType Application | Select-Object -First 1).Source
        Copy-Item -LiteralPath $executable -Destination $resourceDirectory
        $env:DSC_RESOURCE_PATH = $resourceDirectory
    }

    AfterAll {
        $env:DSC_RESOURCE_REUSE = $previousReuse
        $env:DSC_RESOURCE_PATH = $previousResourcePath
        $env:DSC_RESTRICTED_PATH = $previousRestrictedPath
    }

    BeforeEach {
        $filePath = Join-Path $TestDrive "transport-$([guid]::NewGuid())" 'file.txt'
        $errorLog = Join-Path $TestDrive 'error.log'
    }

    It 'resolves the pinned test manifest' {
        $resources = @(dsc resource list Microsoft.Filesystem.File/Content -o json 2>$errorLog |
            ConvertFrom-Json -Depth 30 | Where-Object version -EQ '99.0.0')
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorLog -Raw)
        $resources | Should -HaveCount 1
        $resources[0].directory | Should -BeExactly $resourceDirectory
        $resources[0].manifest.jsonrpc.executable | Should -BeExactly 'file_dsc'
        foreach ($operation in 'get', 'set', 'test') {
            if ($Reuse -eq 'true') {
                $resources[0].manifest.$operation.executable | Should -BeNullOrEmpty
            } else {
                $resources[0].manifest.$operation.executable | Should -BeExactly 'file_dsc'
            }
        }
    }

    It 'supports standalone set, test, and get' {
        $json = @{ path = $filePath; content = 'desired' } | ConvertTo-Json -Compress

        $set = dsc resource set -r Microsoft.Filesystem.File/Content -v '=99.0.0' -i $json 2>$errorLog | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorLog -Raw)
        $set.afterState.content | Should -BeExactly 'desired'

        $test = dsc resource test -r Microsoft.Filesystem.File/Content -v '=99.0.0' -i $json 2>$errorLog | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorLog -Raw)
        $test.inDesiredState | Should -BeTrue

        $get = dsc resource get -r Microsoft.Filesystem.File/Content -v '=99.0.0' -i $json 2>$errorLog | ConvertFrom-Json
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorLog -Raw)
        $get.actualState.content | Should -BeExactly 'desired'
    }

    It 'supports configuration what-if and multiple instances' {
        $otherPath = Join-Path (Split-Path $filePath) 'other.txt'
        $configuration = @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
            resources = @(
                @{ name = 'first'; type = 'Microsoft.Filesystem.File/Content'; requireVersion = '=99.0.0'; properties = @{ path = $filePath; content = 'one' } }
                @{ name = 'second'; type = 'Microsoft.Filesystem.File/Content'; requireVersion = '=99.0.0'; properties = @{ path = $otherPath; content = 'two' } }
            )
        } | ConvertTo-Json -Depth 20 -Compress

        $preview = dsc config set --what-if -i $configuration 2>$errorLog | ConvertFrom-Json -Depth 30
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorLog -Raw)
        $preview.hadErrors | Should -BeFalse
        Test-Path -LiteralPath $filePath | Should -BeFalse

        $set = dsc config set -i $configuration 2>$errorLog | ConvertFrom-Json -Depth 30
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorLog -Raw)
        $set.hadErrors | Should -BeFalse
        $set.results | Should -HaveCount 2
        Get-Content -LiteralPath $filePath -Raw | Should -BeExactly 'one'
        Get-Content -LiteralPath $otherPath -Raw | Should -BeExactly 'two'
    }

    It 'previews access control list changes through configuration what-if' -Skip:(!$IsWindows) {
        New-Item -ItemType File -Path $filePath -Force | Out-Null
        $anonymousSid = 'S-1-5-7'
        # An explicit pre-existing entry distinguishes a native merge preview from a synthetic echo of the request.
        $existingSid = 'S-1-1-0'
        $acl = Get-Acl -LiteralPath $filePath
        $acl.AddAccessRule([System.Security.AccessControl.FileSystemAccessRule]::new(
            [System.Security.Principal.SecurityIdentifier]::new($existingSid), 'Read', 'Allow'))
        Set-Acl -LiteralPath $filePath -AclObject $acl
        $originalSddl = (Get-Acl -LiteralPath $filePath).Sddl
        $configuration = @{
            '$schema' = 'https://aka.ms/dsc/schemas/v3/bundled/config/document.json'
            resources = @(
                @{
                    name = 'acl'
                    type = 'Microsoft.Windows.Filesystem/AccessControlList'
                    requireVersion = '=99.0.0'
                    properties = @{
                        path = $filePath
                        accessControlList = @{
                            discretionary = @(
                                @{ principal = $anonymousSid; type = 'deny'; accessMask = @('read') }
                            )
                            _purge = $false
                        }
                    }
                }
            )
        } | ConvertTo-Json -Depth 20 -Compress

        $preview = dsc config set --what-if -i $configuration 2>$errorLog | ConvertFrom-Json -Depth 30
        $LASTEXITCODE | Should -Be 0 -Because (Get-Content -LiteralPath $errorLog -Raw)
        $preview.hadErrors | Should -BeFalse
        $preview.results | Should -HaveCount 1
        $result = $preview.results[0].result
        $existing = @($result.beforeState.accessControlList.discretionary.principal)
        $existing | Should -Contain $existingSid
        $projected = @($result.afterState.accessControlList.discretionary.principal)
        $projected | Should -Contain $anonymousSid
        foreach ($principal in $existing) {
            $projected | Should -Contain $principal
        }
        (Get-Acl -LiteralPath $filePath).Sddl | Should -BeExactly $originalSddl
    }
}

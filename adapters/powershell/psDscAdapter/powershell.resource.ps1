# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.
[CmdletBinding()]
[Diagnostics.CodeAnalysis.SuppressMessageAttribute(
    'PSUseProcessBlockForPipelineCommand',
    ''
)]
param(
    [Parameter(Mandatory = $true, Position = 0, HelpMessage = 'Operation to perform. Choose from List, Get, Set, Test, Export, ClearCache.')]
    [ValidateSet('List', 'Get', 'Set', 'Test', 'Export', 'ClearCache')]
    [string]$Operation,
    [Parameter(Mandatory = $false, Position = 1, ValueFromPipeline = $true, HelpMessage = 'Configuration or resource input in JSON format.')]
    [string]$jsonInput = '{}',
    [Parameter()]
    [string]$ResourceType,
    [Parameter()]
    [string]$ResourcePath,
    [Parameter(HelpMessage = 'Read the JSON input from stdin as UTF-8 instead of from the pipeline.')]
    [switch]$InputFromStdin
)

if ($InputFromStdin) {
    # PowerShell decodes `$Input` with the code page of the console, but DSC writes UTF-8. PowerShell
    # leaves stdin alone as long as the command line doesn't mention that variable.
    $jsonInput = [System.IO.StreamReader]::new([Console]::OpenStandardInput(), [System.Text.Encoding]::UTF8).ReadToEnd()
    if ([string]::IsNullOrWhiteSpace($jsonInput)) {
        $jsonInput = '{}'
    }
}

$traceQueue = [System.Collections.Concurrent.ConcurrentQueue[object]]::new()
$hadErrors = [System.Collections.Concurrent.ConcurrentQueue[bool]]::new()

function ConvertTo-AsciiJson {
    <#
    .SYNOPSIS
        Escapes the non-ASCII characters of a JSON document.

    .DESCRIPTION
        PowerShell encodes its output with the code page of the console, but DSC reads UTF-8. In JSON,
        non-ASCII characters only occur in strings, where an escape has the same meaning.

    .PARAMETER Json
        The JSON document.
    #>
    [CmdletBinding()]
    [OutputType([string])]
    param(
        [Parameter(Mandatory = $true, ValueFromPipeline = $true)]
        [string]$Json
    )

    process {
        [regex]::Replace($Json, '[^\x00-\x7F]', { param($match) '\u{0:x4}' -f [int][char]$match.Value })
    }
}

function Write-DscTrace {
    param(
        [Parameter(Mandatory = $true)]
        [ValidateSet('Error', 'Warn', 'Info', 'Debug', 'Trace')]
        [string]$Operation,
        [Parameter(Mandatory = $true, ValueFromPipeline = $true)]
        [string]$Message,
        [switch]$Now
    )

    process {
    $trace = @{$Operation.ToLower() = $Message }

    if ($Now) {
        $host.ui.WriteErrorLine(($trace | ConvertTo-Json -Compress -Depth 10 | ConvertTo-AsciiJson))
    } else {
        $traceQueue.Enqueue($trace)
    }
    }
}

trap {
    Write-DscTrace -Operation Error -Message ($_ | Format-List -Force | Out-String) -Now
}

function Write-TraceQueue() {
    $trace = $null
    while (!$traceQueue.IsEmpty) {
        if ($traceQueue.TryDequeue([ref] $trace)) {
            $host.ui.WriteErrorLine(($trace | ConvertTo-Json -Compress -Depth 10 | ConvertTo-AsciiJson))
        }
    }
}

function Clear-EventSubscribers {
    Get-EventSubscriber | Where-Object { $_.SourceIdentifier -like 'PSAdapter.*' } | ForEach-Object { Unregister-Event -SourceIdentifier $_.SourceIdentifier }
}

$ps = [PowerShell]::Create().AddScript({
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true, Position = 0, HelpMessage = 'Operation to perform. Choose from List, Get, Set, Test, Export, ClearCache.')]
        [ValidateSet('List', 'Get', 'Set', 'Test', 'Export', 'ClearCache')]
        [string]$Operation,
        [Parameter(Mandatory = $false, Position = 1, ValueFromPipeline = $true, HelpMessage = 'Configuration or resource input in JSON format.')]
        [string]$jsonInput = '{}',
        [Parameter()]
        [string]$ResourceType,
        [Parameter()]
        [string]$ResourcePath,
        [Parameter()]
        [string]$ScriptRoot
    )

    process {
        # NOTE:
        # The adapter explicitly suppresses Debug and Verbose output by default to avoid
        # excessively noisy logs from DSC resources that call Write-Debug / Write-Verbose.
        # As a result, plain:
        #   Write-Verbose -Message "message"
        #   Write-Debug   -Message "message"
        # will NOT emit any output when invoked through this adapter.
        #
        # Resource authors who need to guarantee that diagnostic output is emitted MUST
        # use the -Verbose / -Debug switches, for example:
        #   Write-Verbose -Verbose -Message "message"
        #   Write-Debug   -Debug   -Message "message"
        #
        # See the adapter's own usage below (e.g. Write-Debug -Debug 'PSVersion=...') for
        # an example of this pattern.
        $DebugPreference = 'SilentlyContinue'
        $VerbosePreference = 'SilentlyContinue'
        $ErrorActionPreference = 'Stop'
        $InformationPreference = 'Continue'
        $ProgressPreference = 'SilentlyContinue'

        if ($Operation -eq 'ClearCache') {
            $cacheFilePath = if ($IsWindows) {
                # PS 6+ on Windows
                Join-Path -Path $env:LocalAppData -ChildPath "dsc\PSAdapterCache.json"
            } else {
                # either WinPS or PS 6+ on Linux/Mac
                if ($PSVersionTable.PSVersion.Major -le 5) {
                    Join-Path -Path $env:LocalAppData -ChildPath "dsc\WindowsPSAdapterCache.json"
                } else {
                    Join-Path -Path $env:HOME -ChildPath ".dsc\PSAdapterCache.json"
                }
            }

            Remove-Item -Force -ErrorAction Ignore -Path $cacheFilePath
            return
        }

        # Adding some debug info to STDERR
        Write-Debug -Debug -Message "PSVersion=$($PSVersionTable.PSVersion.ToString())"
        Write-Debug -Debug -Message "PSHome=$PSHome"
        Write-Debug -Debug -Message "PSModulePath=$env:PSModulePath"

        if ($PSVersionTable.PSVersion.Major -le 5) {
            # For Windows PowerShell, we want to remove any PowerShell 7 paths from PSModulePath
            if ($pwshPath = Get-Command 'pwsh' -ErrorAction Ignore | Select-Object -ExpandProperty Source) {
                $pwshDefaultModulePaths = @(
                    "$HOME\Documents\PowerShell\Modules"                # CurrentUser
                    "$Env:ProgramFiles\PowerShell\Modules"              # AllUsers
                    Join-Path $(Split-Path $pwshPath -Parent) 'Modules' # Builtin
                )
                $env:PSModulePath = ($env:PSModulePath -split ';' | Where-Object { $_ -notin $pwshDefaultModulePaths }) -join ';'
            }
        }

        # load private functions of psDscAdapter stub module
        if ($PSVersionTable.PSVersion.Major -le 5) {
            $psDscAdapter = Import-Module "$ScriptRoot/win_psDscAdapter.psd1" -Force -PassThru
        }
        else {
            $psDscAdapter = Import-Module "$ScriptRoot/psDscAdapter.psd1" -Force -PassThru
        }

        # initialize OUTPUT as array
        $result = [System.Collections.Generic.List[Object]]::new()

        function ConvertTo-CanonicalPropertyName {
            param([string]$Name)

            if ($Name -cmatch '^[A-Za-z0-9]+$') {
                # Preserve acronym boundaries, for example IPAddress -> ipAddress.
                $prefix = [regex]::Match($Name, '^[A-Z]+(?=[A-Z][a-z]|[0-9]|$)|^[A-Z]').Value
                return $prefix.ToLowerInvariant() + $Name.Substring($prefix.Length)
            }
            return $Name
        }

        function Test-PropertyAllowsNull {
            param($Property)

            $typeName = $Property.PropertyType -replace '^\[(.*)\]$', '$1'
            return $Property.AllowNull -or ($Property.IsMandatory -and -not $typeName.EndsWith('[]') -and $typeName -match '^(?:System\.)?Nullable\[')
        }

        function Test-LcmResource {
            param($ResourceInfo)

            # JSON caches serialize ScriptBased and Binary enum members as 0 and 2.
            return $ResourceInfo.ImplementationDetail -in @('ScriptBased', 'Binary', 0, 2)
        }

        function Test-LcmProperty {
            param([string]$Name)

            return $Name -in @(
                'DependsOn', 'PsDscRunAsCredential', 'PSComputerName', 'PSShowComputerName',
                'RunspaceId', 'ModuleName', 'ModuleVersion', 'ResourceId', 'SourceInfo', 'ConfigurationName'
            )
        }

        function ConvertTo-ResourceState {
            param(
                $State,
                $Properties,
                [bool]$ExcludeLcmProperties,
                $KeyValues,
                [switch]$ForExport
            )

            $canonicalState = @{}
            $stateProperties = @(if ($State -is [System.Collections.IDictionary]) { $State.PSBase.Keys } else { $State.PSObject.Properties.Name })
            if ($ExcludeLcmProperties -and $null -ne $KeyValues) {
                $stateProperties += @($Properties | Where-Object {
                    ($_.IsKey -or ($null -eq $_.IsKey -and $_.IsMandatory)) -and $_.Name -notin $stateProperties
                } | Select-Object -ExpandProperty Name)
            }
            foreach ($name in $stateProperties) {
                if ($ExcludeLcmProperties -and (Test-LcmProperty -Name $name)) {
                    continue
                }
                if ($State -is [System.Collections.IDictionary]) {
                    $value = $State[$name]
                } else {
                    $value = $State.$name
                }
                $property = $Properties | Where-Object -Property Name -EQ $name | Select-Object -First 1
                if ($null -eq $value -and $ExcludeLcmProperties -and
                    ($property.IsKey -or ($null -eq $property.IsKey -and $property.IsMandatory))) {
                    $value = $KeyValues.$name
                }
                if ($null -eq $value -and -not $property.IsMandatory -and -not (Test-PropertyAllowsNull -Property $property)) {
                    continue
                }
                if ($ForExport -and $null -eq $value -and -not $property.IsMandatory -and
                    -not (Test-ConstraintAllowsNull -PropertyType $property.PropertyType -Values $property.Values -IsEnum ([bool]$property.IsEnum) -IgnoreCase ($null -eq $property.IgnoreCase -or $property.IgnoreCase) -HasValidateSet ([bool]$property.HasValidateSet) -Validation $property.Validation)) {
                    # The resource never set the property, and its desired-state schema rejects null.
                    continue
                }
                if ($ForExport -and $property.Validation -and -not $property.IsMandatory -and
                    $value -is [System.ValueType] -and $value -is [System.IConvertible] -and
                    $value -isnot [bool] -and $value -isnot [char] -and $value -isnot [datetime] -and $value -isnot [System.Enum] -and
                    $value -eq 0 -and
                    -not (Test-NullSatisfiesValidation -TypeName ($property.PropertyType -replace '^\[(.*)\]$', '$1') -Validation $property.Validation)) {
                    continue
                }
                if ($value -is [array]) {
                    $value = @($value | ForEach-Object {
                        if ($_ -is [System.Enum]) { $_.ToString() } else { ,$_ }
                    })
                } elseif ($value -is [System.Enum]) {
                    $value = $value.ToString()
                }
                $propertyName = if ($property) { $property.Name } else { $name }
                $canonicalState[(ConvertTo-CanonicalPropertyName -Name $propertyName)] = $value
            }
            return $canonicalState
        }

        function ConvertTo-SchemaPattern {
            <#
            .SYNOPSIS
                Translates the regular expression of a ValidatePattern attribute to a JSON Schema pattern.

            .DESCRIPTION
                PowerShell matches the pattern with .NET, on UTF-16 code units, and ignores case by
                default. DSC matches a schema pattern with ECMAScript rules, on Unicode code points. This
                function rewrites the constructs that differ so the schema never rejects a string that
                PowerShell accepts:

                - `\d`, `\w`, `\s` and `.` become explicit classes with the .NET character sets.
                - `$` and `\Z` also match before a final newline, as in .NET.
                - A case-insensitive pattern also matches the few characters that .NET treats as
                  case variants and a case fold doesn't, such as U+0130 for `i`.
                - When an element can match half of a surrogate pair, strings with characters outside
                  the Basic Multilingual Plane pass the schema and are left to PowerShell.

                The function returns nothing when the pattern uses a construct it can't translate, such
                as a backreference, a lookbehind, a negative lookahead, `\b`, an inline option or
                RegexOptions that change the meaning of the pattern. That includes a negated set with
                cased characters in a case-insensitive pattern: the case fold that DSC uses excludes
                more characters than .NET, such as U+017F for `[^s]`. PowerShell still validates the
                value.

            .PARAMETER Pattern
                The regular expression from the ValidatePattern attribute.

            .PARAMETER Options
                The RegexOptions from the attribute. PowerShell uses IgnoreCase when the attribute
                doesn't define any.
            #>
            [CmdletBinding()]
            [OutputType([string])]
            param(
                [string]$Pattern,
                [string]$Options
            )

            # Resources often share a pattern, so each one is translated once. The key is case
            # sensitive: `\d` and `\D` are different patterns.
            if ($null -eq $script:schemaPatterns) {
                $script:schemaPatterns = [System.Collections.Generic.Dictionary[string, string]]::new([System.StringComparer]::Ordinal)
            }
            $cacheKey = $Options + [char]0 + [cultureinfo]::CurrentCulture.Name + [char]0 + $Pattern
            if ($script:schemaPatterns.ContainsKey($cacheKey)) {
                return $script:schemaPatterns[$cacheKey]
            }
            $script:schemaPatterns[$cacheKey] = $null

            $regexOptions = [System.Text.RegularExpressions.RegexOptions]::IgnoreCase
            try {
                if ($Options) {
                    $regexOptions = [System.Text.RegularExpressions.RegexOptions]$Options
                }
                $null = [regex]::new($Pattern, $regexOptions)
            } catch {
                return
            }
            # IgnoreCase (1), ExplicitCapture (4), Compiled (8), CultureInvariant (512) and
            # NonBacktracking (1024) don't change which strings match the supported constructs.
            if (([int]$regexOptions -band (-bnot 1549)) -ne 0) {
                return
            }
            $ignoreCase = ([int]$regexOptions -band 1) -ne 0
            if ($ignoreCase -and ([int]$regexOptions -band 512) -eq 0 -and
                [cultureinfo]::CurrentCulture.TwoLetterISOLanguageName -in @('tr', 'az')) {
                return
            }

            $length = $Pattern.Length
            $formatCharacter = {
                param([int]$Code, [bool]$InClass)

                if (($Code -ge 48 -and $Code -le 57) -or ($Code -ge 65 -and $Code -le 90) -or ($Code -ge 97 -and $Code -le 122)) {
                    return [string][char]$Code
                }
                if ($Code -gt 255) {
                    return '\u{0:X4}' -f $Code
                }
                $character = [string][char]$Code
                # In a class, `&&` and `~~` are operators for the Rust regex engine that DSC uses.
                if ($Code -lt 32 -or $Code -gt 126 -or ($InClass -and '&~'.Contains($character))) {
                    return '\x{0:X2}' -f $Code
                }
                $special = if ($InClass) { '\]^[-' } else { '\^$.|?*+()[]{}' }
                if ($special.Contains($character)) {
                    return '\' + $character
                }
                return $character
            }
            $readEscape = {
                param([int]$Position, [bool]$InClass)

                if ($Position -ge $length) {
                    return
                }
                $escaped = [string]$Pattern[$Position]
                $next = $Position + 1
                $set = $null
                switch -CaseSensitive ($escaped) {
                    't' { return @{ Next = $next; Code = 9 } }
                    'n' { return @{ Next = $next; Code = 10 } }
                    'v' { return @{ Next = $next; Code = 11 } }
                    'f' { return @{ Next = $next; Code = 12 } }
                    'r' { return @{ Next = $next; Code = 13 } }
                    'e' { return @{ Next = $next; Code = 27 } }
                    'a' { return @{ Next = $next; Code = 7 } }
                    'b' { if ($InClass) { return @{ Next = $next; Code = 8 } } else { return } }
                    '0' {
                        # A digit after `\0` makes it an octal escape.
                        if ($next -lt $length -and [char]::IsDigit($Pattern[$next])) { return }
                        return @{ Next = $next; Code = 0 }
                    }
                    'A' { if ($InClass) { return } else { return @{ Next = $next; Anchor = '^' } } }
                    'z' { if ($InClass) { return } else { return @{ Next = $next; Anchor = '$' } } }
                    'Z' { if ($InClass) { return } else { return @{ Next = $next; Anchor = '(?=\n?$)' } } }
                    'd' { $set = @{ Items = '\p{Nd}'; Negated = $false; Cost = 10 } }
                    'D' { $set = @{ Items = '\p{Nd}'; Negated = $true; Cost = 400 } }
                    'w' { $set = @{ Items = '\p{L}\p{Mn}\p{Nd}\p{Pc}'; Negated = $false; Cost = 200 } }
                    'W' { $set = @{ Items = '\p{L}\p{Mn}\p{Nd}\p{Pc}'; Negated = $true; Cost = 400 } }
                    's' { $set = @{ Items = '\x09-\x0D\x85\p{Z}'; Negated = $false; Cost = 200 } }
                    'S' { $set = @{ Items = '\x09-\x0D\x85\p{Z}'; Negated = $true; Cost = 400 } }
                }
                if ($set) {
                    $set.Next = $next
                    return $set
                }
                $rest = $Pattern.Substring($next)
                if ($escaped -ceq 'x' -and $rest -match '^[0-9A-Fa-f]{2}') {
                    return @{ Next = $next + 2; Code = [Convert]::ToInt32($Matches[0], 16) }
                }
                if ($escaped -ceq 'u' -and $rest -match '^[0-9A-Fa-f]{4}') {
                    $code = [Convert]::ToInt32($Matches[0], 16)
                    if ($code -ge 0xD800 -and $code -le 0xDFFF) { return }
                    return @{ Next = $next + 4; Code = $code }
                }
                if ($escaped -ceq 'c' -and $rest -match '^[A-Za-z]') {
                    return @{ Next = $next + 1; Code = ([int][char]$Matches[0].ToUpperInvariant()) -band 31 }
                }
                # Only general categories that hold no surrogates, so .NET and DSC agree on them.
                if ($escaped -in @('p', 'P') -and $rest -cmatch '^\{(L[ultmo]?|M[nce]?|N[dlo]?|P[cdseifo]?|S[mcko]?|Z[slp]?)\}') {
                    $category = $Matches[1]
                    $next += $Matches[0].Length
                    $items = '\p{' + $category + '}'
                    $negated = $escaped -ceq 'P'
                    # Letters and marks have case variants in another category, such as U+0345 and U+03B9.
                    $isCased = $category -cmatch '^[LM]'
                    if ($ignoreCase -and $negated -and $isCased) { return }
                    if ($ignoreCase -and -not $negated -and $category -in @('Lu', 'Ll', 'Lt')) {
                        # .NET ignores the case of a cased letter category, which a case fold doesn't.
                        $items = '\p{Lu}\p{Ll}\p{Lt}'
                    }
                    $cost = if ($negated) { 400 } elseif ($category -ceq 'Nd') { 10 } else { 200 }
                    return @{ Next = $next; Items = $items; Negated = $negated; Cost = $cost; IsCased = $isCased }
                }
                $code = [int][char]$escaped
                if ($code -lt 128 -and -not [char]::IsLetterOrDigit($escaped, 0)) {
                    return @{ Next = $next; Code = $code }
                }
            }
            # .NET treats the three characters in each group as case variants of each other. The case
            # fold that DSC uses only pairs the first two, so a case-insensitive pattern that names
            # one side also names the other.
            $caseGroups = @(
                @(0x69, 0x49, 0x130), @(0x3C5, 0x3A5, 0x3D2), @(0x3CD, 0x38E, 0x3D3), @(0x3CB, 0x3AB, 0x3D4)
            )
            $formatLiteral = {
                param([int]$Code)

                foreach ($group in $caseGroups) {
                    if ($ignoreCase -and $group -contains $Code) {
                        $other = if ($Code -eq $group[2]) { $group[0] } else { $group[2] }
                        return '[' + (& $formatCharacter $Code $true) + (& $formatCharacter $other $true) + ']'
                    }
                }
                return & $formatCharacter $Code $false
            }

            $text = [System.Text.StringBuilder]::new()
            $groupCosts = [System.Collections.Generic.Stack[int]]::new()
            $cost = 0
            $atomCost = 0
            $canQuantify = $false
            $isWide = $false
            $index = 0
            while ($index -lt $length) {
                $current = $Pattern[$index]
                $character = [string]$current
                $atom = $null
                if ([char]::IsSurrogate($current)) {
                    return
                }
                $code = [int]$current
                if ((($code -ge 97 -and $code -le 122) -or ($code -ge 65 -and $code -le 90) -or ($code -ge 48 -and $code -le 57)) -and
                    -not ($ignoreCase -and ($code -eq 73 -or $code -eq 105))) {
                    [void]$text.Append($current)
                    $atomCost = 1
                    $cost++
                    $canQuantify = $true
                    $index++
                    continue
                }
                if ($character -eq '\') {
                    $escape = & $readEscape ($index + 1) $false
                    if ($null -eq $escape) {
                        return
                    }
                    $index = $escape.Next
                    if ($escape.Anchor) {
                        [void]$text.Append($escape.Anchor)
                        $canQuantify = $false
                        continue
                    }
                    if ($escape.ContainsKey('Items')) {
                        $isSingleCategory = $escape.Items -match '^\\p\{\w+\}$'
                        $atom = if ($isSingleCategory -and $escape.Negated) {
                            '\P' + $escape.Items.Substring(2)
                        } elseif ($isSingleCategory) {
                            $escape.Items
                        } elseif ($escape.Negated) {
                            '[^' + $escape.Items + ']'
                        } else {
                            '[' + $escape.Items + ']'
                        }
                        $atomCost = $escape.Cost
                        $isWide = $isWide -or $escape.Negated
                    } else {
                        $atom = & $formatLiteral $escape.Code
                        $atomCost = 1
                    }
                } elseif ($character -eq '.') {
                    $atom = '[^\n]'
                    $atomCost = 4
                    $isWide = $true
                    $index++
                } elseif ($character -eq '^') {
                    [void]$text.Append('^')
                    $canQuantify = $false
                    $index++
                    continue
                } elseif ($character -eq '$') {
                    # The anchor stays zero-width, so a pattern can still match the final newline after it.
                    [void]$text.Append('(?=\n?$)')
                    $canQuantify = $false
                    $index++
                    continue
                } elseif ($character -eq '|') {
                    [void]$text.Append('|')
                    $canQuantify = $false
                    $index++
                    continue
                } elseif ($character -eq '(') {
                    $rest = $Pattern.Substring($index)
                    # A negative lookahead isn't translated. The translation may accept more than .NET does,
                    # and inside a negative lookahead that rejects input that PowerShell accepts.
                    if ($rest -match "^\(\?(?:[:=]|<\w+>|'\w+')") {
                        # A group name plays no part without backreferences.
                        $prefix = if ($Matches[0].Length -eq 3) { $Matches[0] } else { '(?:' }
                        [void]$text.Append($prefix)
                        $index += $Matches[0].Length
                    } elseif ($rest.StartsWith('(?')) {
                        return
                    } else {
                        [void]$text.Append('(')
                        $index++
                    }
                    $groupCosts.Push($cost)
                    $cost = 0
                    $canQuantify = $false
                    continue
                } elseif ($character -eq ')') {
                    if ($groupCosts.Count -eq 0) {
                        return
                    }
                    [void]$text.Append(')')
                    $atomCost = $cost
                    $cost += $groupCosts.Pop()
                    $canQuantify = $true
                    $index++
                    continue
                } elseif ($character -in @('*', '+', '?') -or ($character -eq '{' -and $Pattern.Substring($index) -match '^\{(\d+)(?:,(\d*))?\}')) {
                    if (-not $canQuantify) {
                        return
                    }
                    $quantifier = $character
                    if ($character -eq '{') {
                        $quantifier = $Matches[0]
                        if ($Matches[1].Length -gt 5 -or ([string]$Matches[2]).Length -gt 5) {
                            return
                        }
                        $repeat = [Math]::Max([int]$Matches[1], [int]('0' + $Matches[2]))
                        if ($repeat -gt 1) {
                            # The atom is compiled once for each repetition.
                            $cost += $atomCost * ($repeat - 1)
                        }
                    }
                    $index += $quantifier.Length
                    if ($index -lt $length -and $Pattern[$index] -eq '?') {
                        $quantifier += '?'
                        $index++
                    }
                    [void]$text.Append($quantifier)
                    $canQuantify = $false
                    continue
                } elseif ($character -eq '[') {
                    $rest = $Pattern.Substring($index)
                    if ($rest -cmatch '^\[(?:\\s\\S|\\S\\s|\\d\\D|\\D\\d|\\w\\W|\\W\\w)\]') {
                        # The common way to write "any character, including a newline".
                        $atom = '[\s\S]'
                        $atomCost = 4
                        $isWide = $true
                        $index += $Matches[0].Length
                    } else {
                        $position = $index + 1
                        $negated = $position -lt $length -and $Pattern[$position] -eq '^'
                        if ($negated) {
                            $position++
                        }
                        # .NET reads a leading `]` as a literal, ECMAScript as the end of the class.
                        if ($position -ge $length -or $Pattern[$position] -eq ']') {
                            return
                        }
                        $items = [System.Text.StringBuilder]::new()
                        $ranges = [System.Collections.Generic.List[int[]]]::new()
                        $hasCategory = $false
                        $spansSurrogates = $false
                        $closed = $false
                        while ($position -lt $length) {
                            $member = $Pattern[$position]
                            if ($member -eq ']') {
                                $closed = $true
                                $position++
                                break
                            }
                            # Reads one end of a range, or a set such as `\d`.
                            $ends = @()
                            while ($ends.Count -lt 2) {
                                $member = $Pattern[$position]
                                if ([char]::IsSurrogate($member)) {
                                    return
                                }
                                if ($member -eq '\') {
                                    $escape = & $readEscape ($position + 1) $true
                                    if ($null -eq $escape -or ($escape.ContainsKey('Items') -and ($escape.Negated -or $ends.Count -gt 0))) {
                                        return
                                    }
                                    $position = $escape.Next
                                    if ($escape.ContainsKey('Items')) {
                                        if ($ignoreCase -and $negated -and $escape.IsCased) {
                                            return
                                        }
                                        [void]$items.Append($escape.Items)
                                        $hasCategory = $true
                                        break
                                    }
                                    $ends += $escape.Code
                                } else {
                                    $ends += [int]$member
                                    $position++
                                }
                                # A hyphen makes a range unless it is the last character of the class.
                                if ($ends.Count -eq 2 -or $position + 1 -ge $length -or $Pattern[$position] -ne '-' -or $Pattern[$position + 1] -eq ']') {
                                    break
                                }
                                # `[a-z-[aeiou]]` subtracts a class, which only .NET supports.
                                if ($Pattern[$position + 1] -eq '[') {
                                    return
                                }
                                $position++
                            }
                            if ($ends.Count -eq 0) {
                                continue
                            }
                            $low = $ends[0]
                            $high = $ends[-1]
                            if ($low -eq 45 -and $ends.Count -eq 1 -and $position -lt $length -and $Pattern[$position] -eq '[') {
                                return
                            }
                            # Only ASCII characters other than letters are certain to have no case variants.
                            if ($ignoreCase -and $negated -and
                                ($high -gt 127 -or ($low -le 90 -and $high -ge 65) -or ($low -le 122 -and $high -ge 97))) {
                                return
                            }
                            $spansSurrogates = $spansSurrogates -or ($low -le 0xDFFF -and $high -ge 0xD800)
                            $ranges.Add(@($low, $high))
                            [void]$items.Append((& $formatCharacter $low $true))
                            if ($ends.Count -eq 2) {
                                [void]$items.Append('-').Append((& $formatCharacter $high $true))
                            }
                        }
                        if (-not $closed) {
                            return
                        }
                        foreach ($group in $caseGroups) {
                            if (-not $ignoreCase -or $negated) {
                                break
                            }
                            $covered = @($group | Where-Object { $code = $_; $ranges | Where-Object { $code -ge $_[0] -and $code -le $_[1] } })
                            $hasPair = $covered -contains $group[0] -or $covered -contains $group[1]
                            if ($hasPair -and $covered -notcontains $group[2]) {
                                [void]$items.Append((& $formatCharacter $group[2] $true))
                            } elseif (-not $hasPair -and $covered -contains $group[2]) {
                                [void]$items.Append((& $formatCharacter $group[0] $true))
                            }
                        }
                        $atom = $(if ($negated) { '[^' } else { '[' }) + $items.ToString() + ']'
                        $atomCost = if ($hasCategory -and $negated) { 400 } elseif ($hasCategory) { 200 } elseif ($negated -or $spansSurrogates) { 4 } else { 1 }
                        $isWide = $isWide -or $negated -or $spansSurrogates
                        $index = $position
                    }
                } else {
                    $atom = & $formatLiteral ([int]$current)
                    $atomCost = 1
                    $index++
                }
                [void]$text.Append($atom)
                $cost += $atomCost
                $canQuantify = $true
            }
            # The regex engine that DSC uses rejects a pattern that compiles to a large program, and
            # DSC then rejects the whole resource schema. The costs are estimates with a wide margin.
            if ($groupCosts.Count -gt 0 -or $cost -gt 10000) {
                return
            }

            $translated = $text.ToString()
            if ($ignoreCase) {
                $translated = '(?i:' + $translated + ')'
            }
            if ($isWide) {
                # .NET can match the two halves of a surrogate pair with separate elements, which a
                # code point engine can't follow, so any string with such a character passes.
                if (-not $ignoreCase) {
                    $translated = '(?:' + $translated + ')'
                }
                $translated += '|[^\x00-\uFFFF]'
            }
            try {
                $null = [regex]::new($translated)
            } catch {
                return
            }
            $script:schemaPatterns[$cacheKey] = $translated
            return $translated
        }

        function Test-NullSatisfiesValidation {
            <#
            .SYNOPSIS
                Tests whether PowerShell accepts null for a scalar property with validation attributes.

            .DESCRIPTION
                PowerShell converts null to the default value of the property type before it validates
                it, so null is only valid when zero or the empty string satisfies every attribute.

            .PARAMETER TypeName
                The name of the property type, without brackets and without a Nullable wrapper.

            .PARAMETER Validation
                The validation attributes of the property.
            #>
            [CmdletBinding()]
            [OutputType([bool])]
            param(
                [string]$TypeName,
                $Validation
            )

            $name = ($TypeName -replace '^System\.', '').ToLowerInvariant()
            $isNumeric = $name -match '^(s?byte|u?short|u?int|u?long|u?int(16|32|64)|float|single|double|decimal)$'
            foreach ($item in $Validation) {
                $arguments = @($item.Arguments)
                if ($item.Kind -eq 'Range' -and $isNumeric) {
                    if ($arguments.Count -eq 1 -and $arguments[0] -in @('Positive', 'Negative')) {
                        return $false
                    }
                    # Only the sign of a bound matters, and a double holds the sign of every numeric bound.
                    for ($index = 0; $arguments.Count -eq 2 -and $index -lt 2; $index++) {
                        $bound = [double]0
                        if ([double]::TryParse($arguments[$index], [Globalization.NumberStyles]::Float, [cultureinfo]::InvariantCulture, [ref]$bound) -and
                            (($index -eq 0 -and $bound -gt 0) -or ($index -eq 1 -and $bound -lt 0))) {
                            return $false
                        }
                    }
                } elseif ($item.Kind -eq 'Length' -and $name -eq 'string') {
                    if ($arguments.Count -eq 2 -and ($arguments[0] -as [int]) -gt 0) {
                        return $false
                    }
                } elseif ($item.Kind -eq 'Pattern' -and $name -eq 'string' -and $arguments.Count -eq 1) {
                    try {
                        $regexOptions = [System.Text.RegularExpressions.RegexOptions]::IgnoreCase
                        if ($item.Options) {
                            $regexOptions = [System.Text.RegularExpressions.RegexOptions]$item.Options
                        }
                        if (-not [regex]::IsMatch('', $arguments[0], $regexOptions)) {
                            return $false
                        }
                    } catch {
                        # PowerShell reports an invalid pattern when it loads the resource.
                        continue
                    }
                }
            }
            return $true
        }

        function Test-ConstraintAllowsNull {
            <#
            .SYNOPSIS
                Tests whether the constraints of a property that allows null still accept null.

            .DESCRIPTION
                PowerShell applies ValidateSet and the validation attributes to the value that null
                converts to. The desired-state schema and the export operation both use this decision,
                so an exported instance never holds a null that its schema rejects.

            .PARAMETER PropertyType
                The name of the property type.

            .PARAMETER Values
                The valid values of the property.

            .PARAMETER IsEnum
                The property type is an enumeration.

            .PARAMETER IgnoreCase
                The valid values are compared without case.

            .PARAMETER HasValidateSet
                The valid values come from a ValidateSet attribute.

            .PARAMETER Validation
                The validation attributes of the property.
            #>
            [CmdletBinding()]
            [OutputType([bool])]
            param(
                [string]$PropertyType,
                [string[]]$Values,
                [bool]$IsEnum,
                [bool]$IgnoreCase = $true,
                [bool]$HasValidateSet = $true,
                $Validation
            )

            $typeName = $PropertyType -replace '^\[(.*)\]$', '$1'
            $isArray = $typeName.EndsWith('[]')
            $isNullable = -not $isArray -and $typeName -match '^(?:System\.)?Nullable\['
            if ($HasValidateSet -and $Values.Count -gt 0) {
                if ($isArray -or $isNullable) {
                    return $false
                }
                $nullType = [System.Management.Automation.PSTypeName]::new($typeName).Type
                if ($null -eq $nullType -and $IsEnum) {
                    Write-Warning -Message "Cannot resolve null conversion for enum '$PropertyType'. PowerShell will validate this constraint."
                } else {
                    if ($null -eq $nullType -or -not ($nullType.IsPrimitive -or $nullType.IsEnum -or
                        $nullType -in @([string], [decimal], [datetime], [datetimeoffset], [guid], [timespan]))) {
                        return $false
                    }
                    try {
                        $convertedNull = [System.Management.Automation.LanguagePrimitives]::ConvertTo($null, $nullType)
                    } catch [System.Management.Automation.PSInvalidCastException] {
                        # Some value types reject null before validation runs.
                        return $false
                    }
                    if ($null -eq $convertedNull) {
                        return $false
                    }
                    $isValidValue = if ($IgnoreCase) { $Values -contains [string]$convertedNull } else { $Values -ccontains [string]$convertedNull }
                    if (-not $isValidValue) {
                        return $false
                    }
                }
            }
            if (-not $Validation) {
                return $true
            }
            if ($isArray) {
                # ValidateCount treats null as an empty array. The other attributes reject a null array.
                foreach ($item in $Validation) {
                    $count = @($item.Arguments)
                    if ($item.Kind -ne 'Count' -or $count.Count -ne 2 -or ($count[0] -as [int]) -ne 0) {
                        return $false
                    }
                }
                return $true
            }
            # A nullable value with a validation attribute rejects null.
            return -not $isNullable -and (Test-NullSatisfiesValidation -TypeName $typeName -Validation $Validation)
        }

        function Add-ValidationKeyword {
            <#
            .SYNOPSIS
                Adds the JSON Schema keywords for the type bounds and validation attributes of a
                scalar property to its desired-state schema.

            .DESCRIPTION
                The keywords never reject a value that PowerShell accepts. A constraint that JSON
                Schema can't express exactly is widened or left out, and PowerShell validates it when
                DSC invokes the resource:

                - An integer type gets the bounds of its storage type, narrowed by ValidateRange.
                - A double gets the ValidateRange bounds. PowerShell rounds the value to an integer
                  before it compares it with integer bounds, so those are widened by a half.
                - Single and decimal get no bounds, because PowerShell rounds the value to the
                  property type before it validates it.
                - A string gets ValidateLength and ValidatePattern. PowerShell counts UTF-16 code
                  units and JSON Schema counts code points, so the minimum length isn't applied to a
                  string with characters outside the Basic Multilingual Plane.

            .PARAMETER Schema
                The schema of the property. The function adds the keywords to it.

            .PARAMETER TypeName
                The name of the property type, without brackets and without a Nullable wrapper.

            .PARAMETER Validation
                The validation attributes of the property.

            .PARAMETER HasValues
                The property has a list of valid values, which already limits its length.
            #>
            [CmdletBinding()]
            param(
                [hashtable]$Schema,
                [string]$TypeName,
                $Validation,
                [bool]$HasValues
            )

            if ($null -eq $script:integerTypeBounds) {
                $script:integerTypeBounds = @{
                    byte = @(0, 255); sbyte = @(-128, 127)
                    short = @(-32768, 32767); int16 = @(-32768, 32767)
                    ushort = @(0, 65535); uint16 = @(0, 65535)
                    int = @(-2147483648, 2147483647); int32 = @(-2147483648, 2147483647)
                    uint = @(0, 4294967295); uint32 = @(0, 4294967295)
                    long = @([long]::MinValue, [long]::MaxValue); int64 = @([long]::MinValue, [long]::MaxValue)
                    ulong = @(0, [uint64]::MaxValue); uint64 = @(0, [uint64]::MaxValue)
                }
            }
            $integerBounds = $script:integerTypeBounds
            $name = ($TypeName -replace '^System\.', '').ToLowerInvariant()
            if (-not $Validation -and $integerBounds.ContainsKey($name)) {
                # The common case: an integer without validation attributes.
                $Schema.minimum = $integerBounds[$name][0]
                $Schema.maximum = $integerBounds[$name][1]
                return
            }
            $invariant = [cultureinfo]::InvariantCulture
            $float = [Globalization.NumberStyles]::Float

            $rangeKind = $null
            $range = @()
            $rangeIsFloatingPoint = $false
            $length = @()
            $pattern = $null
            foreach ($item in $Validation) {
                $arguments = @($item.Arguments)
                $types = @($item.ArgumentTypes)
                if ($item.Kind -eq 'Range' -and $arguments.Count -eq 1) {
                    $rangeKind = @('Positive', 'NonNegative', 'Negative', 'NonPositive') | Where-Object { $_ -eq $arguments[0] }
                } elseif ($item.Kind -eq 'Range' -and $arguments.Count -eq 2 -and
                    @($types | Where-Object { $_ -notmatch '^(S?Byte|U?Int(16|32|64)|BigInteger|Double|Decimal)$' }).Count -eq 0) {
                    # PowerShell compares the value with decimal bounds as a decimal, which rounds a
                    # double, so only an integer property can use them.
                    if ($types -notcontains 'Decimal' -or $integerBounds.ContainsKey($name)) {
                        $range = $arguments
                        $rangeIsFloatingPoint = $types -contains 'Double'
                    }
                } elseif ($item.Kind -eq 'Length' -and $arguments.Count -eq 2 -and
                    $null -ne ($arguments[0] -as [int]) -and $null -ne ($arguments[1] -as [int])) {
                    $length = @([int]$arguments[0], [int]$arguments[1])
                } elseif ($item.Kind -eq 'Pattern' -and $arguments.Count -eq 1) {
                    $pattern = $item
                }
            }

            if ($integerBounds.ContainsKey($name)) {
                [decimal]$typeMinimum = $integerBounds[$name][0]
                [decimal]$typeMaximum = $integerBounds[$name][1]
                $minimum = $typeMinimum
                $maximum = $typeMaximum
                for ($index = 0; $index -lt $range.Count; $index++) {
                    $bound = [decimal]0
                    # A bound outside the decimal range is outside every integer type, and a double
                    # can't hold every 64-bit integer, so PowerShell rounds values near large bounds.
                    if (-not [decimal]::TryParse($range[$index], $float, $invariant, [ref]$bound) -or
                        ($rangeIsFloatingPoint -and [Math]::Abs($bound) -ge 9007199254740992)) {
                        continue
                    }
                    if ($index -eq 0) {
                        $minimum = [Math]::Max($minimum, [Math]::Ceiling($bound))
                    } else {
                        $maximum = [Math]::Min($maximum, [Math]::Floor($bound))
                    }
                }
                switch ($rangeKind) {
                    'Positive' { $minimum = [Math]::Max($minimum, [decimal]1) }
                    'NonNegative' { $minimum = [Math]::Max($minimum, [decimal]0) }
                    'Negative' { $maximum = [Math]::Min($maximum, [decimal]-1) }
                    'NonPositive' { $maximum = [Math]::Min($maximum, [decimal]0) }
                }
                # Integer types keep the bounds exact in JSON, where a decimal gets a fraction.
                $minimum = [Math]::Min($minimum, $typeMaximum)
                $maximum = [Math]::Max($maximum, $typeMinimum)
                $Schema.minimum = if ($minimum -gt [long]::MaxValue) { [uint64]$minimum } else { [long]$minimum }
                $Schema.maximum = if ($maximum -gt [long]::MaxValue) { [uint64]$maximum } else { [long]$maximum }
            } elseif ($name -eq 'double') {
                switch ($rangeKind) {
                    'Positive' { $Schema.exclusiveMinimum = 0 }
                    'NonNegative' { $Schema.minimum = 0 }
                    'Negative' { $Schema.exclusiveMaximum = 0 }
                    'NonPositive' { $Schema.maximum = 0 }
                }
                for ($index = 0; $index -lt $range.Count; $index++) {
                    $bound = [double]0
                    if (-not [double]::TryParse($range[$index], $float, $invariant, [ref]$bound)) {
                        continue
                    }
                    if (-not $rangeIsFloatingPoint) {
                        # PowerShell rounds the value to the type of the integer bounds first, so a
                        # value within a half of a bound can still be valid.
                        if ([Math]::Abs($bound) -ge 4503599627370496) {
                            continue
                        }
                        $bound += if ($index -eq 0) { -0.5 } else { 0.5 }
                    }
                    # The limits of the type exclude nothing, and many JSON readers can't hold them.
                    if ($bound -eq $(if ($index -eq 0) { [double]::MinValue } else { [double]::MaxValue })) {
                        continue
                    }
                    if ($index -eq 0) {
                        $Schema.minimum = $bound
                    } else {
                        $Schema.maximum = $bound
                    }
                }
            } elseif ($name -eq 'char') {
                $Schema.minLength = 1
                $Schema.maxLength = 1
            } elseif ($name -eq 'string') {
                if ($length.Count -eq 2) {
                    $Schema.maxLength = $length[1]
                    if ($length[0] -eq 1) {
                        $Schema.minLength = 1
                    } elseif ($length[0] -gt 1 -and -not $HasValues) {
                        $Schema.anyOf = @(@{ minLength = $length[0] }, @{ pattern = '[^\x00-\uFFFF]' })
                    }
                }
                if ($pattern) {
                    $schemaPattern = ConvertTo-SchemaPattern -Pattern $pattern.Arguments[0] -Options $pattern.Options
                    if ($schemaPattern) {
                        $Schema.pattern = $schemaPattern
                    }
                }
            }
        }

        function ConvertTo-PropertySchema {
            [CmdletBinding()]
            param(
                [string]$PropertyType,
                [string[]]$Values,
                [bool]$AllowNull,
                [bool]$IsClass,
                [bool]$IsEnum,
                [switch]$ForOutput,
                [bool]$IgnoreCase = $true,
                [bool]$HasValidateSet = $true,
                $Validation
            )

            # Windows PowerShell metadata can wrap type names in brackets.
            $typeName = $PropertyType -replace '^\[(.*)\]$', '$1'
            if ($AllowNull -and -not $ForOutput) {
                $AllowNull = Test-ConstraintAllowsNull -PropertyType $PropertyType -Values $Values -IsEnum $IsEnum -IgnoreCase $IgnoreCase -HasValidateSet $HasValidateSet -Validation $Validation
            }
            if ($typeName.EndsWith('[]')) {
                $elementType = $typeName.Substring(0, $typeName.Length - 2)
                # ValidateCount applies to the array. The other attributes apply to each element.
                $itemValidation = @($Validation | Where-Object { $_ -and $_.Kind -ne 'Count' })
                $itemSchema = ConvertTo-PropertySchema -PropertyType $elementType -Values $Values -IsClass $IsClass -IsEnum $IsEnum -ForOutput:$ForOutput -IgnoreCase $IgnoreCase -HasValidateSet $HasValidateSet -AllowNull ($elementType -match '^(?:System\.)?Nullable\[.*\]$') -Validation $itemValidation
                $arraySchema = @{
                    type = if ($AllowNull) { @('array', 'null') } else { 'array' }
                    items = $itemSchema
                }
                foreach ($item in $Validation) {
                    $count = @($item.Arguments)
                    if (-not $ForOutput -and $item.Kind -eq 'Count' -and $count.Count -eq 2 -and
                        $null -ne ($count[0] -as [int]) -and $null -ne ($count[1] -as [int])) {
                        $arraySchema.minItems = [int]$count[0]
                        $arraySchema.maxItems = [int]$count[1]
                    }
                }
                if ($itemSchema.writeOnly) { $arraySchema.writeOnly = $true }
                return $arraySchema
            }
            $typeName = $typeName -replace '^(?:System\.)?Nullable\[(.*)\]$', '$1'

            $schema = switch -Regex ($typeName -replace '^System\.', '') {
                '^(string|char|datetime|datetimeoffset|guid|uri)$' {
                    @{ type = 'string' }
                    break
                }
                '^(securestring|security\.securestring)$' {
                    @{ type = if ($ForOutput) { 'object' } else { 'string' }; writeOnly = $true }
                    break
                }
                '^(timespan|version)$' {
                    # These accept string input but serialize as objects in resource output.
                    @{ type = @('string', 'object') }
                    break
                }
                '^(bool|boolean)$' {
                    @{ type = 'boolean' }
                    break
                }
                '^(byte|sbyte|short|ushort|int|uint|long|ulong|int16|uint16|int32|uint32|int64|uint64)$' {
                    @{ type = 'integer' }
                    break
                }
                '^(float|single|double|decimal)$' {
                    @{ type = 'number' }
                    break
                }
                '^(hashtable|collections\.hashtable|pscredential|management\.automation\.pscredential|ciminstance|microsoft\.management\.infrastructure\.ciminstance)$' {
                    $objectSchema = @{ type = 'object' }
                    if ($typeName -match '(^|\.)pscredential$') { $objectSchema.writeOnly = $true }
                    $objectSchema
                    break
                }
                default {
                    # Custom and embedded types can have resource-specific JSON representations.
                    if ($IsEnum) { @{ type = 'string' } } elseif ($IsClass) { @{ type = 'object' } } else { @{} }
                }
            }

            if ($AllowNull -and $schema.ContainsKey('type')) {
                $schema.type = @($schema.type) + 'null'
            }

            # Returned state keeps the type only: a resource can report a value that it wouldn't accept
            # as desired state. Most properties have nothing to add, so they skip the call.
            if (-not $ForOutput -and ($Validation -or $typeName -match '^(?:System\.)?(?:s?byte|u?short|u?int|u?long|u?int(?:16|32|64)|char)$')) {
                Add-ValidationKeyword -Schema $schema -TypeName $typeName -Validation $Validation -HasValues ($Values.Count -gt 0)
            }

            if (-not $ForOutput -and $Values.Count -gt 0) {
                if ($schema.type -contains 'integer' -or $schema.type -contains 'number') {
                    $numericValues = [System.Collections.Generic.List[decimal]]::new()
                    foreach ($value in $Values) {
                        $parsed = [decimal]0
                        if (-not [decimal]::TryParse($value, [Globalization.NumberStyles]::Number, [Globalization.CultureInfo]::InvariantCulture, [ref]$parsed)) {
                            Write-Warning -Message "Ignoring nonnumeric value map for property type '$PropertyType': '$value'. Numeric type validation is retained."
                            return $schema
                        }
                        $numericValues.Add($parsed)
                    }
                    $schema.enum = @($numericValues)
                    if ($AllowNull) { $schema.enum += $null }
                } elseif ($schema.type -contains 'boolean') {
                    $booleanValues = @(
                        foreach ($value in @($true, $false)) {
                            if (($IgnoreCase -and $Values -contains $value.ToString()) -or
                                (-not $IgnoreCase -and $Values -ccontains $value.ToString())) {
                                $value
                            }
                        }
                    )
                    if ($AllowNull) { $booleanValues += $null }
                    if ($booleanValues.Count -gt 0) {
                        $schema.enum = $booleanValues
                    } else {
                        $schema.not = @{}
                    }
                } else {
                    # Enum values provide editor completions; the pattern accepts case variants.
                    $schema.anyOf = @(@{ enum = @($Values) })
                    if ($IgnoreCase) {
                        $schema.anyOf += @{ type = 'string'; pattern = '^(?i:' + (($Values | ForEach-Object { [regex]::Escape($_) }) -join '|') + ')$' }
                    }
                    if ($AllowNull) {
                        $schema.anyOf += @{ type = 'null' }
                    }
                }
            }
            return $schema
        }

        function ConvertTo-ResourceSchema {
            [CmdletBinding()]
            param($ResourceInfo, [string]$Type)

            try {
                $propertySchemas = @{
                    '_inDesiredState' = @{ type = 'boolean'; readOnly = $true }
                }
                $outputProperties = @{
                    '_inDesiredState' = @{ type = 'boolean'; readOnly = $true }
                }
                $requiredProperties = @()
                $keyProperties = @()
                $isLcmResource = Test-LcmResource -ResourceInfo $ResourceInfo
                $incompleteMofMetadata = $isLcmResource -and $ResourceInfo.OutputSchemaComplete -ne $true
                foreach ($prop in $ResourceInfo.Properties) {
                    if ($isLcmResource -and (Test-LcmProperty -Name $prop.Name)) {
                        continue
                    }
                    $propertyName = ConvertTo-CanonicalPropertyName -Name $prop.Name
                    $allowNull = Test-PropertyAllowsNull -Property $prop
                    $isKey = $prop.IsKey -or ($null -eq $prop.IsKey -and $prop.IsMandatory)
                    $propertySchemas[$propertyName] = ConvertTo-PropertySchema -PropertyType $prop.PropertyType -Values $prop.Values -AllowNull $allowNull -IsClass ([bool]$prop.IsClass) -IsEnum ([bool]$prop.IsEnum) -IgnoreCase ($null -eq $prop.IgnoreCase -or $prop.IgnoreCase) -HasValidateSet ([bool]$prop.HasValidateSet) -Validation $prop.Validation
                    $outputProperties[$propertyName] = ConvertTo-PropertySchema -PropertyType $prop.PropertyType -AllowNull (-not $isKey) -IsClass ([bool]$prop.IsClass) -IsEnum ([bool]$prop.IsEnum) -ForOutput
                    if ($prop.IsReadOnly) {
                        $propertySchemas[$propertyName].readOnly = $true
                        $outputProperties[$propertyName].readOnly = $true
                    }
                    if ($prop.IsMandatory -and $propertyName -notin $requiredProperties) {
                        $requiredProperties += $propertyName
                    }
                    if ($isKey -and $propertyName -notin $keyProperties) {
                        $keyProperties += $propertyName
                    }
                }
                $schema = @{
                    '$schema' = 'https://json-schema.org/draft/2020-12/schema'
                    type = 'object'
                    properties = $propertySchemas
                    additionalProperties = $false
                    writeOnly = $incompleteMofMetadata
                    'x-dsc-getRequired' = @($keyProperties)
                    'x-dsc-outputSchema' = @{
                        type = 'object'
                        properties = $outputProperties
                        required = @($keyProperties)
                        additionalProperties = $incompleteMofMetadata
                        writeOnly = $incompleteMofMetadata
                    }
                }
                if ($requiredProperties.Count -gt 0) {
                    $schema.required = @($requiredProperties)
                }
                return $schema
            } catch {
                Write-Warning -Message "Failed to generate schema for '$Type': $_"
                return @{
                    '$schema' = 'https://json-schema.org/draft/2020-12/schema'
                    type = 'object'
                    properties = @{ '_metadata' = $false }
                    writeOnly = $true
                }
            }
        }

        if ($jsonInput) {
            if ($jsonInput -ne '{}') {
                $inputobj_pscustomobj = $jsonInput | ConvertFrom-Json
            }
            $new_psmodulepath = $inputobj_pscustomobj.psmodulepath
            if ($new_psmodulepath)
            {
                $env:PSModulePath = $ExecutionContext.InvokeCommand.ExpandString($new_psmodulepath)
            }
        }

        # process the operation requested to the script
        switch ($Operation) {
            'List' {
                $dscResourceCache = Invoke-DscCacheRefresh

                # cache was refreshed on script load
                foreach ($dscResource in $dscResourceCache) {

                    # https://learn.microsoft.com/dotnet/api/system.management.automation.dscresourceinfo
                    $DscResourceInfo = $dscResource.DscResourceInfo

                    # Provide a way for existing resources to specify their capabilities, or default to Get, Set, Test
                    # TODO: for perf, it is better to take capabilities from psd1 in Invoke-DscCacheRefresh, not by extra call to Get-Module
                    if ($DscResourceInfo.ModuleName) {
                        $module = Get-Module -Name $DscResourceInfo.ModuleName -ListAvailable | Sort-Object -Property Version -Descending | Select-Object -First 1
                        # If the DscResourceInfo does have capabilities, use them or else use the module's capabilities
                        if ($DscResourceInfo.Capabilities) {
                            $capabilities = $DscResourceInfo.Capabilities
                        } elseif ($module.PrivateData.PSData.DscCapabilities) {

                            $capabilities = $module.PrivateData.PSData.DscCapabilities
                        } else {
                            $capabilities = @('get', 'set', 'test')
                        }
                    }

                    # this text comes directly from the resource manifest for v3 native resources
                    if ($DscResourceInfo.Description) {
                        $description = $DscResourceInfo.Description
                    }
                    elseif ($module.Description) {
                        # some modules have long multi-line descriptions. to avoid issue, use only the first line.
                        $description = ($module.Description -split '\r?\n')[0]
                    }
                    else {
                        $description = ''
                    }

                    # match adapter to version of powershell
                    if ($PSVersionTable.PSVersion.Major -le 5) {
                        if ($ResourceType) {
                            $requireAdapter = 'Microsoft.Adapter/WindowsPowerShell'
                        } else {
                            $requireAdapter = 'Microsoft.Windows/WindowsPowerShell'
                        }
                    }
                    else {
                        if ($ResourceType) {
                            $requireAdapter = 'Microsoft.Adapter/PowerShell'
                        } else {
                            $requireAdapter = 'Microsoft.DSC/PowerShell'
                        }
                    }

                    $properties = @()
                    foreach ($prop in $DscResourceInfo.Properties) {
                        if ((Test-LcmResource -ResourceInfo $DscResourceInfo) -and (Test-LcmProperty -Name $prop.Name)) {
                            continue
                        }
                        $properties += ConvertTo-CanonicalPropertyName -Name $prop.Name
                    }
                    $resourceSchema = ConvertTo-ResourceSchema -ResourceInfo $DscResourceInfo -Type $dscResource.Type

                    # OUTPUT dsc is expecting the following properties
                    [resourceOutput]@{
                        type           = $dscResource.Type
                        kind           = 'resource'
                        version        = [string]$DscResourceInfo.version
                        capabilities   = $capabilities
                        path           = $DscResourceInfo.Path
                        directory      = $DscResourceInfo.ParentPath
                        implementedAs  = $DscResourceInfo.ImplementationDetail
                        author         = $DscResourceInfo.CompanyName
                        properties     = $properties
                        requireAdapter = $requireAdapter
                        description    = $description
                        schema         = $resourceSchema
                    }
                }
            }
            { @('Get','Set','Test','Export') -contains $_ } {
                if ($ResourceType) {
                    Write-Debug -Debug -Message "Using resource type override: $ResourceType"
                    if ($ResourcePath) {
                        Write-Debug -Debug -Message "Using resource path override: $ResourcePath"
                        Import-Module -Name $ResourcePath -Global -Force -ErrorAction Stop
                    }

                    $dscResourceCache = Invoke-DscCacheRefresh -Module $ResourceType.Split('/')[0]
                    if ($null -eq $dscResourceCache) {
                        throw ("DSC resource '{0}' module not found." -f $ResourceType)
                    }
                    $resourceInfo = ($dscResourceCache | Where-Object -Property Type -EQ $ResourceType |
                        Select-Object -First 1).DscResourceInfo
                    $resourceProperties = $resourceInfo.Properties
                    $excludeLcmProperties = Test-LcmResource -ResourceInfo $resourceInfo

                    $desiredState = $psDscAdapter.invoke(   { param($jsonInput, $type) Get-DscResourceObject -jsonInput $jsonInput -type $type }, $jsonInput, $ResourceType )
                    if ($null -eq $desiredState) {
                        Write-Error 'Failed to create configuration object from provided input JSON.'
                        exit 1
                    }

                    $desiredState.Type = $ResourceType
                    $inDesiredState = $true
                    $actualState = $psDscAdapter.invoke( { param($op, $ds, $dscResourceCache) Invoke-DscOperation -Operation $op -DesiredState $ds -dscResourceCache $dscResourceCache }, $Operation, $desiredState, $dscResourceCache)
                    if ($null -eq $actualState) {
                        Write-Error -Message "Incomplete GET for resource $($desiredState.Name)"
                        exit 1
                    }
                    if ($actualState.Properties.InDesiredState -eq $false) {
                        $inDesiredState = $false
                    }

                    if ($Operation -in @('Set', 'Test')) {
                        $actualState = $psDscAdapter.Invoke( { param($ds, $dscResourceCache) Invoke-DscOperation -Operation 'Get' -DesiredState $ds -dscResourceCache $dscResourceCache }, $desiredState, $dscResourceCache)
                    }

                    if ($Operation -eq 'Export') {
                        foreach ($instance in $actualState) {
                            ConvertTo-ResourceState -State $instance -Properties $resourceProperties -ExcludeLcmProperties $excludeLcmProperties -ForExport
                        }
                        exit 0
                    }
                    $result = ConvertTo-ResourceState -State $actualState.Properties -Properties $resourceProperties -ExcludeLcmProperties $excludeLcmProperties -KeyValues $inputobj_pscustomobj
                    if ($Operation -eq 'Test') {
                        $result['_inDesiredState'] = $inDesiredState
                    }
                    return $result
                }

                $desiredState = $psDscAdapter.invoke(   { param($jsonInput) Get-DscResourceObject -jsonInput $jsonInput }, $jsonInput )
                if ($null -eq $desiredState) {
                    Write-Error 'Failed to create configuration object from provided input JSON.'
                    exit 1
                }

                # only need to cache the resources that are used
                $dscResourceModules = $desiredState | ForEach-Object { $_.Type.Split('/')[0] }
                if ($null -eq $dscResourceModules) {
                    Write-Error 'Could not get list of DSC resource types from provided JSON.'
                    exit 1
                }

                # get unique module names from the desiredState input
                $moduleInput = $desiredState | Select-Object -ExpandProperty Type | Sort-Object -Unique

                # refresh the cache with the modules that are available on the system
                $dscResourceCache = Invoke-DscCacheRefresh -module $dscResourceModules

                # check if all the desired modules are in the cache
                $moduleInput | ForEach-Object {
                    if ($dscResourceCache.type -notcontains $_) {
                        Write-Error ("DSC resource '{0}' module not found." -f $_)
                        exit 1
                    }
                }

                $inDesiredState = $true
                foreach ($ds in $desiredState) {
                    # process the INPUT (desiredState) for each resource as dscresourceInfo and return the OUTPUT as actualState
                    $actualState = $psDscAdapter.invoke( { param($op, $ds, $dscResourceCache) Invoke-DscOperation -Operation $op -DesiredState $ds -dscResourceCache $dscResourceCache }, $Operation, $ds, $dscResourceCache)
                    if ($null -eq $actualState) {
                        Write-Error ("Failed to invoke operation '{0}' for resource name '{1}'." -f $Operation, $ds.Name)
                        exit 1
                    }
                    if ($null -ne $actualState.Properties -and $actualState.Properties.InDesiredState -eq $false) {
                        $inDesiredState = $false
                    }
                    $result += $actualState
                }

                # OUTPUT json to stderr for debug, and to stdout
                if ($Operation -eq 'Test') {
                    $result = @{ result = $result; _inDesiredState = $inDesiredState }
                }
                else {
                    $result = @{ result = $result }
                }
                return $result
            }
            Default {
                Write-Error 'Unsupported operation. Please use one of the following: List, Get, Set, Test, Export, ClearCache'
            }
        }

        # output format for resource list
        class resourceOutput {
            [string] $type
            [string] $kind
            [string] $version
            [string[]] $capabilities
            [string] $path
            [string] $directory
            [string] $implementedAs
            [string] $author
            [string[]] $properties
            [string] $requireAdapter
            [string] $description
            [hashtable] $schema
        }
    }
}).AddParameter('Operation', $Operation).AddParameter('jsonInput', $jsonInput).AddParameter('ResourceType', $ResourceType).AddParameter('ResourcePath', $ResourcePath).AddParameter('ScriptRoot', $PSScriptRoot)

enum DscTraceLevel {
    Error
    Warn
    Info
    Debug
    Trace
}

$traceLevel = if ($env:DSC_TRACE_LEVEL) {
    try {
        [DscTraceLevel]$env:DSC_TRACE_LEVEL
    } catch {
        Write-DscTrace -Operation Warn -Message ("Invalid DSC_TRACE_LEVEL value '{0}'. Defaulting to 'Warn'." -f $env:DSC_TRACE_LEVEL) -Now
        [DscTraceLevel]::Warn
    }
} else {
    [DscTraceLevel]::Warn
}

$null = Register-ObjectEvent -SourceIdentifier 'PSAdapter.Error' -InputObject $ps.Streams.Error -EventName DataAdding -MessageData @{traceQueue=$traceQueue; hadErrors=$hadErrors} -Action {
    $traceQueue = $Event.MessageData.traceQueue
    # convert error to string since it's an ErrorRecord
    $traceQueue.Enqueue(@{ error = [string]$EventArgs.ItemAdded })
    $Event.MessageData.hadErrors.Enqueue($true)
}

if ($traceLevel -ge [DscTraceLevel]::Warn) {
    $null = Register-ObjectEvent -SourceIdentifier 'PSAdapter.Warning' -InputObject $ps.Streams.Warning -EventName DataAdding -MessageData @{traceQueue=$traceQueue} -Action {
        $traceQueue = $Event.MessageData.traceQueue
        $traceQueue.Enqueue(@{ warn = $EventArgs.ItemAdded.Message })
    }
}

if ($traceLevel -ge [DscTraceLevel]::Info) {
    $null = Register-ObjectEvent -SourceIdentifier 'PSAdapter.Information' -InputObject $ps.Streams.Information -EventName DataAdding -MessageData @{traceQueue=$traceQueue} -Action {
        $traceQueue = $Event.MessageData.traceQueue
        if ($null -ne $EventArgs.ItemAdded.MessageData) {
            $traceQueue.Enqueue(@{ info = [string]$EventArgs.ItemAdded.MessageData })
        }
    }
}

if ($traceLevel -ge [DscTraceLevel]::Debug) {
    $null = Register-ObjectEvent -SourceIdentifier 'PSAdapter.Debug' -InputObject $ps.Streams.Verbose -EventName DataAdding -MessageData @{traceQueue=$traceQueue} -Action {
        $traceQueue = $Event.MessageData.traceQueue
        # Verbose messages tend to be in large quantity and more useful to developers, so log as Debug
        $traceQueue.Enqueue(@{ debug = $EventArgs.ItemAdded.Message })
    }
}

if ($traceLevel -ge [DscTraceLevel]::Trace) {
    $null = Register-ObjectEvent -SourceIdentifier 'PSAdapter.Trace' -InputObject $ps.Streams.Debug -EventName DataAdding -MessageData @{traceQueue=$traceQueue} -Action {
        $traceQueue = $Event.MessageData.traceQueue
        # Debug messages may contain raw info, so log as Trace
        $traceQueue.Enqueue(@{ trace = $EventArgs.ItemAdded.Message })
    }
}

try {
    $asyncResult = $ps.BeginInvoke()
    while (-not $asyncResult.IsCompleted) {
        Write-TraceQueue
        Start-Sleep -Milliseconds 100
    }

    if ($ps.InvocationStateInfo.State -eq 'Failed') {
        $record  = $ps.InvocationStateInfo.Reason.ErrorRecord
        $recordException = if ($PSVersionTable.PSVersion.Major -ge 7) {
            (Get-Error $record | Out-String)
        } else {
            $record.Exception.ToString()
        }
        $message = if ($null -ne $record) {
            "Script failed with terminating error at line {0} for statement ``{1}`` - {2}" -f @(
                $record.InvocationInfo.ScriptLineNumber,
                $record.InvocationInfo.Line,
                $recordException
            )
        } else {
            "Script failed with terminating error: $($ps.InvocationStateInfo.Reason)"
        }
        Clear-EventSubscribers
        Write-TraceQueue
        Write-DscTrace -Now -Operation Error -Message $message
        exit 1
    }

    $outputCollection = $ps.EndInvoke($asyncResult)
}
catch {
    Clear-EventSubscribers
    Write-TraceQueue
    Write-DscTrace -Now -Operation Error -Message $_
    exit 1
}

if ($hadErrors.Count -gt 0) {
    Write-DscTrace -Now -Operation Debug -Message 'Errors were captured during script execution. Check previous error traces for details.'
}

Start-Sleep -Milliseconds 200  # wait a bit to ensure all events are processed before unregistering
Clear-EventSubscribers
Write-TraceQueue

$serializationDepth = if ($Operation -eq 'List') { 100 } else { 10 }
foreach ($obj in $outputCollection) {
    $obj | ConvertTo-Json -Depth $serializationDepth -Compress | ConvertTo-AsciiJson
}

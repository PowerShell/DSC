# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

function Test-SourceRelativePath {
    param([string]$Path)
    $relative = $Path.Replace('\', '/')
    return ($relative -ne '' -and $relative -notmatch '[:*?\[\]\x00-\x1f]|(?:^|/)(?:\.{1,2}|)(?:/|$)|[. ](?:/|$)')
}

function Invoke-SourceGit {
    param([string]$Directory, [string[]]$Arguments, [switch]$Fetching)

    $start = [Diagnostics.ProcessStartInfo]::new()
    $start.FileName = 'git'
    $start.WorkingDirectory = $Directory
    $start.UseShellExecute = $false
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    $start.Environment['GIT_TERMINAL_PROMPT'] = '0'
    $start.Environment['GIT_NO_LAZY_FETCH'] = '1'
    if ($Fetching) { $start.Environment['GIT_ALLOW_PROTOCOL'] = 'https:ssh:git:file' }
    foreach ($arg in @('--no-pager', '--no-optional-locks', '--literal-pathspecs') + $Arguments) {
        $start.ArgumentList.Add($arg)
    }

    $process = [Diagnostics.Process]::Start($start)
    $buffer = [IO.MemoryStream]::new()
    try {
        $stderr = $process.StandardError.ReadToEndAsync()
        $process.StandardOutput.BaseStream.CopyTo($buffer)
        $process.WaitForExit()
        $message = $stderr.GetAwaiter().GetResult()
        if ($process.ExitCode -ne 0) {
            # A fetch error can contain a credential-bearing URL.
            if ($Fetching) { throw "Remote fetch failed (Git exit $($process.ExitCode)); no cached fallback." }
            throw "Git failed in '$Directory' (exit $($process.ExitCode)): $($message.Trim())"
        }
        return ,$buffer.ToArray()
    } finally {
        $buffer.Dispose()
        $process.Dispose()
    }
}

function Get-GitText {
    param([string]$Directory, [string[]]$Arguments)
    [Text.Encoding]::UTF8.GetString((Invoke-SourceGit $Directory $Arguments)).TrimEnd("`r", "`n")
}

function Get-StagedGitChange ([string]$Directory, [string]$Commit) {
    # Keep paths literal and do not split tabs or newlines inside a Git filename.
    $diff = Get-GitText $Directory @('diff','--cached','--raw','--no-abbrev','-z','--no-renames',
        '--no-relative','--no-ext-diff','--no-textconv','--ignore-submodules=none','--ita-invisible-in-index',$Commit,'--')
    $fields = $diff.Split([char]0,[StringSplitOptions]::RemoveEmptyEntries)
    if ($fields.Length % 2) { throw 'Incomplete staged diff from Git.' }
    for ($i = 0; $i -lt $fields.Count; $i += 2) {
        if ($fields[$i] -cnotmatch '^:(?<oldMode>[0-7]{6}) (?<mode>[0-7]{6}) [0-9a-f]+ (?<blob>[0-9a-f]+) (?<status>[A-Z])\z') {
            throw "Unexpected staged diff record: '$($fields[$i])'."
        }
        [pscustomobject]@{
            Path=$fields[$i+1]; Status=$Matches.status; OldMode=$Matches.oldMode; Mode=$Matches.mode; Blob=$Matches.blob
        }
    }
}

function Get-PhysicalSourceDirectory ([string]$Path) {
    $item = Get-Item -LiteralPath $Path
    if ($item -isnot [IO.DirectoryInfo]) { throw "Expected a filesystem directory: '$Path'." }
    for ($parent = $item; $parent; $parent = $parent.Parent) {
        if ($parent.Attributes -band [IO.FileAttributes]::ReparsePoint) {
            throw "Use a physical directory instead of the link '$($parent.FullName)'."
        }
    }
    $item.FullName
}

function Resolve-SourceEndpoint {
    param([string]$Root, [string]$Revision, [string]$RemoteBranch)

    $directory = Get-Item -LiteralPath $Root -ErrorAction Stop
    if ($directory -isnot [IO.DirectoryInfo]) { throw "Not a filesystem directory: '$Root'." }
    $rootPath = $directory.FullName
    $info = [ordered]@{ Kind = 'FileSystem'; Root = $rootPath }
    $endpoint = @{ Info = $info; Directory = $rootPath; GitOptions = @(); Prefix = '' }
    if (!$Revision -and !$RemoteBranch) { return $endpoint }

    $endpoint.Prefix = Get-GitText $rootPath @('rev-parse', '--show-prefix')
    if ($Revision) {
        $info.Kind = 'Git'
        $info.Revision = $Revision
        $info.Commit = Get-GitText $rootPath @('rev-parse', '--verify', '--end-of-options', "${Revision}^{commit}")
    } else {
        $remote, $branch = $RemoteBranch.Split('/', 2)
        $null = Invoke-SourceGit $rootPath @('check-ref-format', "refs/heads/$branch")
        $url = Get-GitText $rootPath @('remote', 'get-url', '--', $remote)
        # Relative file remotes resolve from the repository root, not the temporary object store.
        if ($url -notmatch '^[\w+.-]+://' -and $url -notmatch '^[^/\\]+:' -and ![IO.Path]::IsPathRooted($url)) {
            $repoRoot = Get-GitText $rootPath @('rev-parse', '--show-toplevel')
            $url = [IO.Path]::GetFullPath($url, $repoRoot)
        }
        $store = [IO.Directory]::CreateTempSubdirectory('dsc-schema-fetch-')
        $temporaryStores.Add($store)
        $endpoint.Directory = $store.FullName
        $endpoint.GitOptions = @("--git-dir=$($store.FullName)")
        $null = Invoke-SourceGit $store.FullName @('init', '--bare', '--quiet', '--template=', '.')
        $null = Invoke-SourceGit $store.FullName ($endpoint.GitOptions + @(
            'fetch', '--quiet', '--no-tags', '--no-recurse-submodules', '--no-write-fetch-head',
            '--depth=1', '--', $url, "+refs/heads/${branch}:refs/compare/fetched"
        )) -Fetching
        $info.Kind = 'RemoteBranch'
        $info.Remote = $remote
        $info.Branch = $branch
        $info.Commit = Get-GitText $store.FullName ($endpoint.GitOptions + @('rev-parse', 'refs/compare/fetched^{commit}'))
    }
    return $endpoint
}

function Get-SourceTreePath {
    param($Endpoint, [string]$Pattern = '.', [switch]$ExcludeBundled, [switch]$SkipHidden)
    if ($Endpoint.Info.Kind -eq 'FileSystem') {
        $dirs = [Collections.Generic.Stack[IO.DirectoryInfo]]::new()
        $dirs.Push([IO.DirectoryInfo]::new($Endpoint.Directory))
        while ($dirs.Count) {
            foreach ($entry in $dirs.Pop().EnumerateFileSystemInfos()) {
                if ($SkipHidden -and ($entry.Attributes -band [IO.FileAttributes]::Hidden)) { continue }
                $path = [IO.Path]::GetRelativePath($Endpoint.Directory,$entry.FullName).Replace('\','/')
                if ($ExcludeBundled -and $path -ceq 'bundled') { continue }
                if ($entry.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Unexpected link in schema set: '$path'." }
                if ($entry -is [IO.DirectoryInfo]) { $dirs.Push($entry) }
                elseif ($path -match $Pattern) { $path }
            }
        }
    } else {
        $argsForGit = @('ls-tree','--full-tree','-r','-z',$Endpoint.Info.Commit)
        if ($Endpoint.Prefix) { $argsForGit += @('--',$Endpoint.Prefix.TrimEnd('/')) }
        $listing = Get-GitText $Endpoint.Directory ($Endpoint.GitOptions + $argsForGit)
        foreach ($entry in $listing.Split([char]0,[StringSplitOptions]::RemoveEmptyEntries)) {
            $header, $name = $entry -split "`t",2
            $path = $name.Substring($Endpoint.Prefix.Length)
            if ($ExcludeBundled -and $path.StartsWith('bundled/')) { continue }
            if ($SkipHidden -and !$IsWindows -and $path -match '(?:^|/)\.') { continue }
            if ($path -match $Pattern) {
                if ($header -notmatch '^100(?:644|755) blob ') { throw "Not a regular Git file: '$name'." }
                $path
            }
        }
    }
}

function Copy-SchemaSourceTree ([string]$SourceRoot, [string]$Destination) {
    $source = Resolve-SourceEndpoint (Get-PhysicalSourceDirectory $SourceRoot)
    foreach ($path in (Get-SourceTreePath $source)) {
        $target = Join-Path $Destination $path
        $null = [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($target))
        [IO.File]::Copy((Join-Path $source.Directory $path),$target)
    }
}

function Read-SourceFile {
    param($Endpoint, [string]$RelativePath)
    if ($Endpoint.Info.Kind -eq 'FileSystem') {
        $name = $Endpoint.Directory
        foreach ($segment in $RelativePath.Split('/')) {
            $name = [IO.Path]::Combine($name, $segment)
            try { $attributes = [IO.File]::GetAttributes($name) }
            catch [IO.FileNotFoundException] { return @{ Label = [IO.Path]::Combine($Endpoint.Directory, $RelativePath); Present = $false } }
            catch [IO.DirectoryNotFoundException] { return @{ Label = [IO.Path]::Combine($Endpoint.Directory, $RelativePath); Present = $false } }
            if ($attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Link below the selected root: '$name'." }
        }
        $bytes = [IO.File]::ReadAllBytes($name)
    } else {
        $relative = $Endpoint.Prefix + $RelativePath
        $name = "$($Endpoint.Info.Commit):$relative"
        $entry = Get-GitText $Endpoint.Directory ($Endpoint.GitOptions + @(
            'ls-tree', '--full-tree', '-z', $Endpoint.Info.Commit, '--', $relative
        ))
        if (!$entry) { return @{ Label = $name; Present = $false } }
        if ($entry -notmatch '^100(?:644|755) blob ([a-f0-9]+)\t') { throw "Not a regular Git file: '$name'." }
        $bytes = Invoke-SourceGit $Endpoint.Directory ($Endpoint.GitOptions + @('cat-file', 'blob', $Matches[1]))
    }
    $text = [Text.UTF8Encoding]::new($false, $true).GetString($bytes).TrimStart([char]0xfeff)
    return @{
        Present = $true; Label = $name; Text = $text
        Hash = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($bytes))
    }
}

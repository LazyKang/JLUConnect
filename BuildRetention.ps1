#requires -Version 7.0
# Guarded by the local updater's exclusive lock. No imported builds or user profiles are registered.
function Get-JluBundleFingerprint([string]$Directory) {
    $base = [IO.Path]::GetFullPath($Directory)
    $pending = [Collections.Generic.Queue[string]]::new()
    $pending.Enqueue($base)
    $entries = [Collections.Generic.List[string]]::new()
    while ($pending.Count -gt 0) {
        $folder = $pending.Dequeue()
        if ([IO.File]::GetAttributes($folder).HasFlag([IO.FileAttributes]::ReparsePoint)) { throw '版本目录是链接。' }
        foreach ($item in Get-ChildItem -LiteralPath $folder -Force -ErrorAction Stop) {
            if ($item.Attributes.HasFlag([IO.FileAttributes]::ReparsePoint)) { throw '版本内含链接。' }
            $relative = [IO.Path]::GetRelativePath($base, $item.FullName)
            if ($item.PSIsContainer) {
                if ($item.Name -in 'data','logs','backups') { throw '包含本地数据目录。' }
                $entries.Add("D $relative")
                $pending.Enqueue($item.FullName)
            } else {
                if ($item.Name -in 'portable.flag','settings.json' -or $item.Extension -in '.db','.sqlite','.log') {
                    throw '包含用户文件。'
                }
                $hash = (Get-FileHash -LiteralPath $item.FullName -Algorithm SHA256 -ErrorAction Stop).Hash
                $entries.Add("$hash $relative")
            }
        }
    }
    $entries.Sort([StringComparer]::Ordinal)
    $bytes = [Text.Encoding]::UTF8.GetBytes([string]::Join([char]10,$entries))
    return [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($bytes))
}

function Get-JluRetiredBuilds([string]$InstallRoot) {
    $root = [IO.Path]::GetFullPath($InstallRoot)
    $buildRoot = Join-Path $root 'builds'
    foreach ($target in $root, $buildRoot) {
        if ([IO.File]::GetAttributes($target).HasFlag([IO.FileAttributes]::ReparsePoint)) { return }
    }
    $pattern = '^\d+\.\d+\.\d+-\d{14}-[a-f0-9]{6}$'
    $keep = [Collections.Generic.List[string]]::new()
    foreach ($pointer in 'active.txt','previous.txt') {
        $file = Join-Path $root $pointer
        if (!(Test-Path -LiteralPath $file -PathType Leaf)) { return }
        $value = [IO.File]::ReadAllText($file).Trim()
        if ($value -notmatch $pattern) { return }
        $keep.Add($value)
    }
    if ($keep.Count -ne 2) { return }
    $running = Get-Process -Name 'JLUConnect.App','JLUConnect.Agent','JLUConnect.CLI' -ErrorAction SilentlyContinue
    $inUse = [Collections.Generic.List[string]]::new()
    foreach ($p in $running) {
        if (!$p.Path) { return }
        $inUse.Add([IO.Path]::GetDirectoryName($p.Path))
    }
    foreach ($dir in Get-ChildItem -LiteralPath $buildRoot -Directory) {
        if ($dir.Name -notmatch $pattern -or $dir.Name -in $keep -or $dir.FullName -in $inUse) { continue }
        if ($dir.Attributes.HasFlag([IO.FileAttributes]::ReparsePoint)) { continue }
        $receipt = Join-Path $buildRoot ($dir.Name + '.jlu.sha256')
        if (!(Test-Path -LiteralPath $receipt -PathType Leaf)) { continue }
        try {
            $meta = Get-Item -LiteralPath $receipt
            if ($meta.Length -ne 64 -or $meta.Attributes.HasFlag([IO.FileAttributes]::ReparsePoint)) { continue }
            if (!(Test-Path -LiteralPath (Join-Path $dir.FullName 'JLUConnect.Agent.exe') -PathType Leaf)) { continue }
            $digest = [IO.File]::ReadAllText($receipt)
            if ($digest -cne (Get-JluBundleFingerprint $dir.FullName)) { continue }
            $resolved = (Resolve-Path -LiteralPath $dir.FullName -ErrorAction Stop).ProviderPath
            if ([IO.Path]::GetDirectoryName($resolved) -ne $buildRoot -or $resolved -ne $dir.FullName) { continue }
            [PSCustomObject]@{ Path = $resolved; Receipt = $receipt }
        } catch { Write-Verbose '无法验证旧版本，已保留。' }
    }
}

function Move-JluRetiredBuildsToRecycleBin([string]$InstallRoot) {
    $buildRoot = [IO.Path]::GetFullPath((Join-Path $InstallRoot 'builds'))
    foreach ($old in @(Get-JluRetiredBuilds $InstallRoot)) {
        $dir = (Resolve-Path -LiteralPath $old.Path -ErrorAction Stop).ProviderPath
        if ([IO.Path]::GetDirectoryName($dir) -ne $buildRoot -or $dir -ne $old.Path -or
            [IO.File]::GetAttributes($dir).HasFlag([IO.FileAttributes]::ReparsePoint)) { continue }
        if ($old.Receipt -ne "$dir.jlu.sha256") { continue }
        [Microsoft.VisualBasic.FileIO.FileSystem]::DeleteDirectory($dir, 'OnlyErrorDialogs', 'SendToRecycleBin', 'ThrowException')
        if (![IO.Directory]::Exists($dir)) {
            [Microsoft.VisualBasic.FileIO.FileSystem]::DeleteFile($old.Receipt, 'OnlyErrorDialogs', 'SendToRecycleBin', 'ThrowException')
        }
    }
}

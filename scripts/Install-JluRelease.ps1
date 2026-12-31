# Stage and verify the complete release first. All paths are fixed names under the chosen destination.
function Install-JluRelease {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][string] $ReleaseDirectory,
        [Parameter(Mandatory)][string] $Destination,
        [Parameter(Mandatory)][string] $Instructions
    )
    $ErrorActionPreference = 'Stop'
    $dest = [IO.Path]::GetFullPath($Destination)
    $null = [IO.Directory]::CreateDirectory($dest)
    $files = [ordered]@{}
    if (Test-Path -LiteralPath (Join-Path $ReleaseDirectory 'WebView2Loader.dll') -PathType Leaf) {
        $files['WebView2Loader.dll'] = Join-Path $ReleaseDirectory 'WebView2Loader.dll'
    }
    $files['jlu-cli.exe'] = Join-Path $ReleaseDirectory 'jlu-cli.exe'
    $files['使用说明.txt'] = $Instructions
    $files['jlu-connect.exe'] = Join-Path $ReleaseDirectory 'jlu-connect.exe'
    $staging = Join-Path $dest ('.stage-' + [Guid]::NewGuid().ToString('N'))
    $previous = Join-Path $dest '.previous'
    $lockPath = Join-Path $dest '.jlu-update.lock'
    $guard = [IO.FileStream]::new($lockPath, [IO.FileMode]::OpenOrCreate, [IO.FileAccess]::ReadWrite, [IO.FileShare]::None, 1, [IO.FileOptions]::DeleteOnClose)
    $applied = [Collections.Stack]::new()
    $keepStage = $false
    try {
        $null = [IO.Directory]::CreateDirectory($staging)
        foreach ($name in $files.Keys) {
            $source = $files[$name]
            $copy = Join-Path $staging $name
            [IO.File]::Copy($source, $copy)
            if ((Get-FileHash -LiteralPath $source).Hash -ne (Get-FileHash -LiteralPath $copy).Hash) {
                throw "文件复制校验失败 $name"
            }
        }
        $running = Get-Process -Name 'jlu-connect','jlu-cli' -ErrorAction SilentlyContinue |
            Where-Object { $_.Path -and [IO.Path]::GetDirectoryName($_.Path) -eq $dest.TrimEnd('\') }
        if ($running) { throw '已编译完成。目标目录里的程序还在运行，请从托盘退出后重新部署。' }
        if (Test-Path -LiteralPath $previous) {
            if ((Get-Item -LiteralPath $previous -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) {
                throw '回退目录不能使用链接。'
            }
        }
        foreach ($name in $files.Keys) {
            $target = Join-Path $dest $name
            $copy = Join-Path $staging $name
            $old = Join-Path $previous $name
            $replacing = [IO.File]::Exists($target)
            if ($replacing) {
                $null = [IO.Directory]::CreateDirectory($previous)
                [IO.File]::Replace($copy, $target, $old, $true)
            } else {
                [IO.File]::Move($copy, $target)
            }
            $applied.Push([pscustomobject]@{Name=$name; Replacing=$replacing})
        }
    } catch {
        $reason = $_
        while ($applied.Count -gt 0) {
            $entry = $applied.Pop()
            $target = Join-Path $dest $entry.Name
            $copy = Join-Path $staging $entry.Name
            try {
                if ($entry.Replacing) {
                    [IO.File]::Replace((Join-Path $previous $entry.Name), $target, $copy, $true)
                } else {
                    [IO.File]::Move($target, $copy)
                }
            } catch {
                $keepStage = $true
                Write-Warning "还原 $($entry.Name) 失败。旧文件和临时文件保留在 $previous 与 $staging"
            }
        }
        throw $reason
    } finally {
        $guard.Dispose()
        if (!$keepStage -and [IO.Directory]::Exists($staging)) {
            foreach ($name in $files.Keys) {
                $pending = Join-Path $staging $name
                if ([IO.File]::Exists($pending)) { [IO.File]::Delete($pending) }
            }
            [IO.Directory]::Delete($staging, $false)
        }
    }
}

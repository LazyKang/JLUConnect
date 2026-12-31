#requires -Version 5.1
[CmdletBinding()]
param([switch] $CheckOnly, [switch] $Interactive)
$ErrorActionPreference = 'Stop'
try {
    . (Join-Path $PSScriptRoot 'scripts\Install-JluRelease.ps1')
    $dest = Join-Path $PSScriptRoot 'out'
    $next = Join-Path $dest 'next'
    $app = 'jlu-connect.exe'
    $manifest = Get-Content -LiteralPath (Join-Path $next 'release.json') -Raw -Encoding UTF8 | ConvertFrom-Json
    $files = @($app, 'jlu-cli.exe', '使用说明.txt')
    if ($manifest.hashes.'WebView2Loader.dll' -or (Test-Path -LiteralPath (Join-Path $next 'WebView2Loader.dll'))) {
        $files += 'WebView2Loader.dll'
    }
    foreach ($name in $files) {
        $file = Join-Path $next $name
        if ((Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash -ne $manifest.hashes.$name) {
            throw "新版文件校验失败，请重新构建。$name"
        }
    }
    $version = (Get-Item -LiteralPath (Join-Path $next $app)).VersionInfo.ProductVersion
    if (!$version -or $version -ne $manifest.version) { throw '待安装版本与构建记录不一致。' }
    $current = Join-Path $dest $app
    if (Test-Path -LiteralPath $current) {
        $oldVersion = (Get-Item -LiteralPath $current).VersionInfo.ProductVersion
        if ($oldVersion -and [version]$oldVersion -gt [version]$version) { throw "当前版本 $oldVersion 更新，已取消切换。" }
    }
    if ($CheckOnly) { Write-Output "待安装的 $version 文件校验通过。"; return }
    $changed = $false
    foreach ($name in $files) {
        $target = Join-Path $dest $name
        if (!(Test-Path -LiteralPath $target) -or (Get-FileHash -LiteralPath $target).Hash -ne $manifest.hashes.$name) {
            $changed = $true
            break
        }
    }
    if ($changed) {
        Install-JluRelease -ReleaseDirectory $next -Destination $dest -Instructions (Join-Path $next '使用说明.txt')
        Write-Output "已切换到吉连 $version，原程序已备份到 out\.previous。"
    } else {
        Write-Output "当前已是这次构建的吉连 $version。"
    }
    if ($Interactive) {
        Start-Process -FilePath $current -WorkingDirectory $dest
    }
} catch {
    if ($Interactive) {
        Write-Host $_.Exception.Message -ForegroundColor Yellow
        $null = Read-Host '按 Enter 关闭'
        exit 1
    }
    throw
}

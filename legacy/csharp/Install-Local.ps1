#requires -Version 7.0
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Destination,
    [string]$DotnetRoot,
    [string]$LocalSource,
    [string]$ArtifactsPath = (Join-Path $PSScriptRoot 'artifacts\local'),
    [switch]$RefreshLauncher,
    [switch]$Rollback
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'BuildRetention.ps1')
$dest = [IO.Path]::GetFullPath($Destination)
$active = Join-Path $dest 'active.txt'
$previous = Join-Path $dest 'previous.txt'
$launcher = Join-Path $dest '吉连.exe'
$builds = Join-Path $dest 'builds'
if (Test-Path -LiteralPath (Join-Path $dest 'portable.flag')) { throw '不能将固定入口写入便携版目录。' }
if ((Test-Path -LiteralPath $active) -and !(Test-Path -LiteralPath $launcher)) { throw '目标目录缺少吉连启动器，请检查目标位置。' }
if ($Rollback -and !(Test-Path -LiteralPath $previous)) { throw '还没有可用的上一版。' }
$null = [IO.Directory]::CreateDirectory($dest)
$lock = [IO.File]::Open((Join-Path $dest '.update.lock'), [IO.FileMode]::OpenOrCreate, [IO.FileAccess]::Write, [IO.FileShare]::None)
try {
    if ($Rollback) {
        $id = [IO.File]::ReadAllText($previous).Trim()
        if ($id -notmatch '^[0-9][A-Za-z0-9.-]{0,79}$') { throw '上一版本标记无效。' }
        $bundle = Join-Path $builds $id
    } else {
        if (!$DotnetRoot) { $DotnetRoot = Split-Path (Get-Command dotnet.exe -ErrorAction Stop).Source }
        $DotnetRoot = [IO.Path]::GetFullPath($DotnetRoot)
        $dotnet = Join-Path $DotnetRoot 'dotnet.exe'
        $build = [IO.Path]::GetFullPath($ArtifactsPath)
        $version = ([xml](Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot 'Directory.Build.props'))).Project.PropertyGroup.Version
        if ($version -notmatch '^\d+\.\d+\.\d+$') { throw '版本号不正确。' }
        $id = "$version-$(Get-Date -Format yyyyMMddHHmmss)-$([guid]::NewGuid().ToString('N').Substring(0,6))"
        $bundle = Join-Path $builds $id
        $extra = @()
        if ($LocalSource) {
            $LocalSource = [IO.Path]::GetFullPath($LocalSource)
            $extra = @('--source', $LocalSource, '-p:NuGetAudit=false')
        }
        Push-Location $PSScriptRoot
        try {
            & $dotnet build JLUConnect.sln -c Release --artifacts-path $build -v:q @extra
            if ($LASTEXITCODE -ne 0) { throw '构建失败，保留当前版本。' }
            & $dotnet test JLUConnect.sln -c Release --artifacts-path $build --no-build -v:minimal
            if ($LASTEXITCODE -ne 0) { throw '测试未通过，保留当前版本。' }
            if ($RefreshLauncher -or !(Test-Path -LiteralPath $launcher)) {
                $bootstrap = Join-Path $build 'launcher'
                & $dotnet publish src\JLUConnect.Launcher -c Release -r win-x64 --self-contained false --artifacts-path $build -p:DebugType=None -p:DebugSymbols=false -o $bootstrap -v:q @extra
                if ($LASTEXITCODE -ne 0) { throw '启动器构建失败。' }
                if (!(Test-Path -LiteralPath $launcher)) {
                    foreach ($suffix in 'deps.json','runtimeconfig.json','dll','exe') {
                        Copy-Item -LiteralPath (Join-Path $bootstrap "吉连.$suffix") -Destination $dest
                    }
                } elseif ($RefreshLauncher) {
                    # Only the managed resolver changes on 0.3.x -> 0.4.x. Leave the fixed entry and runtime untouched.
                    $dll = Join-Path $dest '吉连.dll'
                    $candidateDll = Join-Path $dest ("launcher-" + [guid]::NewGuid().ToString('N') + '.tmp')
                    $oldDll = Join-Path $build ("launcher-backup-$id.dll")
                    Copy-Item -LiteralPath $dll -Destination $oldDll
                    Copy-Item -LiteralPath (Join-Path $bootstrap '吉连.dll') -Destination $candidateDll
                    [IO.File]::Move($candidateDll,$dll,$true)
                    & $launcher --check | Out-Null
                    if ($LASTEXITCODE -ne 0) {
                        Copy-Item -LiteralPath $oldDll -Destination $candidateDll
                        [IO.File]::Move($candidateDll,$dll,$true)
                        throw '启动器更新自检失败，已恢复原入口。'
                    }
                }
            }
        } finally { Pop-Location }
        $runtimeVersion = & (Join-Path $PSScriptRoot 'Publish-ClientFiles.ps1') -Bundle $bundle -Build $build -DotnetRoot $DotnetRoot -LocalSource $LocalSource -InstallRoot $dest
        Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'docs\本地版.txt') -Destination (Join-Path $dest '使用说明.txt')
    }
    if (Test-Path -LiteralPath (Join-Path $bundle 'portable.flag')) { throw '版本目录中发现便携标记，未切换。' }
    foreach ($item in 'JLUConnect.App.exe','JLUConnect.App.dll','JLUConnect.App.deps.json','JLUConnect.App.runtimeconfig.json',
        'JLUConnect.Core.dll','JLUConnect.Infrastructure.dll','e_sqlite3.dll','Wpf.Ui.dll','JLUConnect.CLI.exe') {
        if ((Get-Item -LiteralPath (Join-Path $bundle $item)).Length -le 0) { throw "版本不完整，缺少 $item" }
    }
    if ([version]($id.Split('-')[0]) -ge [version]'0.4.0') {
        foreach ($item in 'JLUConnect.Agent.exe','JLUConnect.Agent.dll','JLUConnect.Agent.deps.json',
            'JLUConnect.Agent.runtimeconfig.json','Serilog.Extensions.Logging.dll') {
            if ((Get-Item -LiteralPath (Join-Path $bundle $item)).Length -le 0) { throw "版本不完整，缺少 $item" }
        }
    }
    $help = & (Join-Path $bundle 'JLUConnect.CLI.exe') --help
    if ($LASTEXITCODE -ne 0 -or "$help" -notmatch 'doctor') { throw '目标版本无法运行。' }
    $candidate = Join-Path $dest ("next-" + [guid]::NewGuid().ToString('N') + ".txt")
    [IO.File]::WriteAllText($candidate, $id)
    if (Test-Path -LiteralPath $active) {
        [IO.File]::Replace($candidate, $active, $previous)
    } else {
        [IO.File]::Move($candidate, $active)
    }
    & $launcher --check | Out-Null
    if ($LASTEXITCODE -ne 0) {
        if (Test-Path -LiteralPath $previous) { [IO.File]::Move($previous, $active, $true) }
        throw '启动器自检失败，未启用新版本。'
    }
    if (!$Rollback) {
        try {
            $fingerprint = Get-JluBundleFingerprint $bundle
            [IO.File]::WriteAllText("$bundle.jlu.sha256", $fingerprint)
            Move-JluRetiredBuildsToRecycleBin $dest
        } catch { Write-Warning '已完成更新，无法安全清理的版本将继续保留。' }
    }
    [PSCustomObject]@{ Entry = $launcher; Active = $id; Rollback = [bool]$Rollback }
} finally { $lock.Dispose() }

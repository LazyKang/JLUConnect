#requires -Version 5.1
<#
.SYNOPSIS
    Build the JLU Connect Inno Setup Windows installer, optionally signing binaries and the setup exe.
#>
[CmdletBinding()]
param(
    [string] $SourceDir,
    [string] $OutputDir,
    [string] $Arch = 'x64',
    [switch] $Sign
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
if (!$SourceDir) { $SourceDir = Join-Path $root 'out' }
if (!$OutputDir) { $OutputDir = Join-Path $root 'out\installer' }
$SourceDir = (Resolve-Path -LiteralPath $SourceDir).ProviderPath
$OutputDir = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputDir)

$version = (Get-Content -LiteralPath (Join-Path $root 'src-tauri\tauri.conf.json') -Raw -Encoding UTF8 | ConvertFrom-Json).version
if (!$version) { throw '无法读取版本号。' }

# Build-Rust can stage a new version in out\next while out still holds the old one.
$desktop = Join-Path $SourceDir 'jlu-connect.exe'
$cli = Join-Path $SourceDir 'jlu-cli.exe'
$desktopVersion = (Get-Item -LiteralPath $desktop).VersionInfo.ProductVersion
$cliHelp = & $cli --help
if ($LASTEXITCODE -ne 0 -or $desktopVersion -ne $version -or !($cliHelp -join ' ').Contains(" $version ")) {
    throw "打包目录中的桌面端或命令行版本与 $version 不符。请先构建，或用 -SourceDir 指定新版所在的完整目录。"
}

$iscc = $null
$cmd = Get-Command iscc.exe -ErrorAction SilentlyContinue
if ($cmd) { $iscc = $cmd.Source }
if (!$iscc) {
    foreach ($candidate in @(
        (Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe'),
        (Join-Path $env:ProgramFiles 'Inno Setup 6\ISCC.exe'),
        (Join-Path $env:LOCALAPPDATA 'Programs\Inno Setup 6\ISCC.exe')
    )) {
        if (Test-Path -LiteralPath $candidate -PathType Leaf) {
            $iscc = $candidate
            break
        }
    }
}
if (!$iscc) {
    throw '未找到 Inno Setup 6 (ISCC.exe)。请安装 Inno Setup 6 或在 GitHub Actions Windows Runner 上自动打包。'
}

if ($Sign) {
    $signScript = Join-Path $PSScriptRoot 'Sign-Binaries.ps1'
    & $signScript -Files @($desktop, $cli)
}

$null = [IO.Directory]::CreateDirectory($OutputDir)
$iss = Join-Path $root 'installer\JLUConnect.iss'
& $iscc "/DAppVersion=$version" "/DSourceDir=$SourceDir" "/DOutputDir=$OutputDir" "/DArch=$Arch" $iss
if ($LASTEXITCODE -ne 0) { throw "Inno Setup 编译失败，退出码 $LASTEXITCODE。" }

$setupExe = Join-Path $OutputDir "JLUConnect-Setup-$version-$Arch.exe"
if ($Sign -and (Test-Path -LiteralPath $setupExe)) {
    & (Join-Path $PSScriptRoot 'Sign-Binaries.ps1') -Files @($setupExe)
}
$hash = (Get-FileHash -LiteralPath $setupExe -Algorithm SHA256).Hash
Set-Content -LiteralPath ($setupExe + '.sha256') -Value "$hash  $(Split-Path -Leaf $setupExe)" -Encoding ASCII
Write-Output "安装包构建完成：$setupExe"
Write-Output "SHA256: $hash"

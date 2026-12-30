#requires -Version 5.1
[CmdletBinding()]
param(
    [string] $ToolsRoot,
    [string] $Destination = (Join-Path $PSScriptRoot 'out'),
    [switch] $Offline
)
$ErrorActionPreference = 'Stop'
$onWindows = if ($PSVersionTable.PSEdition -eq 'Core') { $IsWindows } else { $true }
if (!$onWindows -or ![Environment]::Is64BitOperatingSystem) { throw '需要 Windows x64。' }
$dest = if ([IO.Path]::IsPathRooted($Destination)) {
    [IO.Path]::GetFullPath($Destination)
} else {
    [IO.Path]::GetFullPath((Join-Path (Get-Location).Path $Destination))
}
$targetExe = Join-Path $dest 'jlu-connect.exe'
$portableTools = Join-Path $PSScriptRoot 'tools.local'
if (!$ToolsRoot -and (Test-Path -LiteralPath $portableTools)) {
    $ToolsRoot = [IO.File]::ReadAllText($portableTools).Trim()
}
# Only the build process uses private toolchain and package locations.
$names = @('PATH','CARGO_HOME','RUSTUP_HOME','CARGO_TARGET_DIR','CARGO_BUILD_JOBS','CARGO_INCREMENTAL',
 'RUSTFLAGS','CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER','CC_x86_64_pc_windows_gnu','AR_x86_64_pc_windows_gnu',
 'NPM_CONFIG_CACHE','WEBVIEW2_USER_DATA_FOLDER','WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS')
$previous = @{}
foreach ($n in $names) { $previous[$n] = [Environment]::GetEnvironmentVariable($n,'Process') }
Push-Location -LiteralPath $PSScriptRoot
try {
    if ($ToolsRoot) {
        $tools=[IO.Path]::GetFullPath($ToolsRoot)
        $clang = Get-ChildItem -LiteralPath $tools -Filter 'llvm-mingw-*-ucrt-x86_64' -Directory | Sort-Object Name -Descending | Select-Object -First 1
        if (!$clang) { throw '缺少 LLVM-MinGW，请指定工具目录，或移走 tools.local 后使用系统 Rust 工具链。' }
        $cc=Join-Path $clang.FullName 'bin'
        $env:CARGO_HOME=Join-Path $tools 'cargo'
        $env:RUSTUP_HOME=Join-Path $tools 'rustup'
        $env:PATH="$cc;$env:CARGO_HOME\bin;$env:PATH"
        $env:CARGO_TARGET_DIR=Join-Path $tools 'build'
        $env:CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=Join-Path $cc 'x86_64-w64-mingw32-gcc.exe'
        $env:CC_x86_64_pc_windows_gnu=Join-Path $cc 'clang.exe'
        $env:AR_x86_64_pc_windows_gnu=Join-Path $cc 'llvm-ar.exe'
        $env:RUSTFLAGS="-Lnative=$tools\link-libs"
        $env:CARGO_BUILD_JOBS='6'
        $env:CARGO_INCREMENTAL='0'
        $env:NPM_CONFIG_CACHE=Join-Path $tools 'npm'
    }
    if (!$env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR=Join-Path $PSScriptRoot 'target' }
    $release=Join-Path $env:CARGO_TARGET_DIR 'release'
    $env:WEBVIEW2_USER_DATA_FOLDER = Join-Path $env:CARGO_TARGET_DIR 'offline-ui-profile'
    $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = '--disable-background-networking --no-first-run'
    $flags=@('--locked','--release')
    $npmFlags=@('--ignore-scripts','--no-fund','--no-audit','--registry=https://registry.npmjs.org/')
    if ($Offline) { $flags+='--offline';$npmFlags+='--offline' }
    $lockHash=(Get-FileHash -LiteralPath 'frontend\package-lock.json' -Algorithm SHA256).Hash
    $installed=Join-Path $PSScriptRoot 'frontend\node_modules\.jlu-version'
    if (!(Test-Path -LiteralPath 'frontend\node_modules\.bin\vite.cmd') -or
          !(Test-Path -LiteralPath $installed) -or [IO.File]::ReadAllText($installed) -ne $lockHash) {
        & npm.cmd --prefix frontend ci @npmFlags
        if ($LASTEXITCODE) { throw '前端依赖安装失败。' }
        [IO.File]::WriteAllText($installed,$lockHash)
    }
    & npm.cmd --prefix frontend run build
    if ($LASTEXITCODE) { throw '前端构建失败。' }
    & cargo test -p jlu-core @flags
    if ($LASTEXITCODE) { throw 'Rust 核心测试失败。' }
    & cargo build --workspace @flags
    if ($LASTEXITCODE) { throw '桌面或命令行编译失败。' }
    foreach ($mode in '--check-cli','--check-ui') {
        & (Join-Path $release 'jlu-connect.exe') $mode | Out-Null
        if ($LASTEXITCODE) { throw "离线自检 $mode 失败，退出码 $LASTEXITCODE。" }
    }
    $running = Get-Process -Name 'jlu-connect','jlu-cli' -ErrorAction SilentlyContinue |
        Where-Object { $_.Path -and [IO.Path]::GetDirectoryName($_.Path) -eq $dest }
    if ($running) {throw '新版已编译。请在方便时从托盘退出正在使用的 Rust 版后重新部署。'}
    $null=New-Item -ItemType Directory -Path $dest -Force
    $files = @('jlu-cli.exe','jlu-connect.exe')
    if (Test-Path -LiteralPath "$release\WebView2Loader.dll") { $files=@('WebView2Loader.dll')+$files }
    foreach ($file in $files) {
        $path=Join-Path $dest $file
        $staged="$path.next"
        Copy-Item -LiteralPath (Join-Path $release $file) -Destination $staged -Force
        if (Test-Path -LiteralPath $path) { Remove-Item -LiteralPath $path -Force }
        [IO.File]::Move($staged, $path)
    }
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot '使用说明.txt') -Destination $dest -Force
    Write-Output "已部署到 $targetExe"
} finally {
    Pop-Location
    foreach ($n in $names) { [Environment]::SetEnvironmentVariable($n,$previous[$n],'Process') }
}
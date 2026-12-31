#requires -Version 5.1
[CmdletBinding()]
param(
    [string] $ToolsRoot,
    [string] $Destination = (Join-Path $PSScriptRoot 'out'),
    [switch] $Offline
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'scripts\Install-JluRelease.ps1')
$onWindows = if ($PSVersionTable.PSEdition -eq 'Core') { $IsWindows } else { $true }
if (!$onWindows -or ![Environment]::Is64BitOperatingSystem) { throw '需要 Windows x64。' }
$dest = if ([IO.Path]::IsPathRooted($Destination)) {
    [IO.Path]::GetFullPath($Destination)
} else {
    [IO.Path]::GetFullPath((Join-Path (Get-Location).Path $Destination))
}
$out = Join-Path $PSScriptRoot 'out'
$next = Join-Path $out 'next'
if (!$PSBoundParameters.ContainsKey('Destination')) {
    $inUse = Get-Process -Name 'jlu-connect','jlu-cli' -ErrorAction SilentlyContinue |
        Where-Object { $_.Path -and [IO.Path]::GetDirectoryName($_.Path) -eq $dest.TrimEnd('\') }
    if ($inUse) {
        $dest = $next
        Write-Output '旧版正在运行，本次验证通过后将新版放入 out\next。'
    }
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
    foreach ($part in 'frontend','tests') {
        $dir = Join-Path $PSScriptRoot $part
        $check = if ($part -eq 'frontend') { 'node_modules\.bin\vite.cmd' } else { 'node_modules\playwright-core\package.json' }
        $lockHash = (Get-FileHash -LiteralPath (Join-Path $dir 'package-lock.json') -Algorithm SHA256).Hash
        $installed = Join-Path $dir 'node_modules\.jlu-version'
        if (!(Test-Path -LiteralPath (Join-Path $dir $check)) -or
            !(Test-Path -LiteralPath $installed) -or [IO.File]::ReadAllText($installed) -ne $lockHash) {
            Push-Location -LiteralPath $dir
            try {
                & npm.cmd ci @npmFlags
                if ($LASTEXITCODE) { throw "$part 依赖安装失败。" }
                [IO.File]::WriteAllText($installed, $lockHash)
            } finally {
                Pop-Location
            }
        }
    }
    & npm.cmd --prefix frontend run build
    if ($LASTEXITCODE) { throw '前端构建失败。' }
    & node (Join-Path $PSScriptRoot 'tests\ui.cjs')
    if ($LASTEXITCODE) { throw '界面离线测试失败。' }
    & (Join-Path $PSScriptRoot 'tests\Install.Tests.ps1')
    & cargo test -p jlu-core @flags
    if ($LASTEXITCODE) { throw 'Rust 核心测试失败。' }
    & cargo build --workspace @flags
    if ($LASTEXITCODE) { throw '桌面或命令行编译失败。' }
    foreach ($mode in '--check-cli','--check-ui') {
        & (Join-Path $release 'jlu-connect.exe') $mode | Out-Null
        if ($LASTEXITCODE) { throw "离线自检 $mode 失败，退出码 $LASTEXITCODE。" }
    }
    $version = (Get-Content -LiteralPath 'src-tauri\tauri.conf.json' -Raw -Encoding UTF8 | ConvertFrom-Json).version
    $frontendVersion = (Get-Content -LiteralPath 'frontend\package.json' -Raw -Encoding UTF8 | ConvertFrom-Json).version
    $built = (Get-Item -LiteralPath (Join-Path $release 'jlu-connect.exe')).VersionInfo.ProductVersion
    $cliHelp = & (Join-Path $release 'jlu-cli.exe') --help
    if ($built -ne $version -or $frontendVersion -ne $version -or !($cliHelp -join ' ').Contains($version)) {
        throw '桌面、前端、命令行的版本不一致，已保留现有程序。'
    }
    Install-JluRelease -ReleaseDirectory $release -Destination $dest -Instructions (Join-Path $PSScriptRoot '使用说明.txt')
    Write-Output "已部署到 $targetExe"
    if ($dest.TrimEnd('\') -eq $next) {
        $hashes = [ordered]@{}
        foreach ($name in 'jlu-connect.exe','jlu-cli.exe','使用说明.txt','WebView2Loader.dll') {
            $item = Join-Path $release $name
            if ($name -eq '使用说明.txt') { $item = Join-Path $PSScriptRoot $name }
            if (Test-Path -LiteralPath $item -PathType Leaf) {
                $hashes[$name] = (Get-FileHash -LiteralPath $item -Algorithm SHA256).Hash
            }
        }
        [ordered]@{version=$version; hashes=$hashes} | ConvertTo-Json |
            Set-Content -LiteralPath (Join-Path $next 'release.json') -Encoding UTF8
        $installer = Join-Path $PSScriptRoot 'Install-Next.ps1'
        & $installer -CheckOnly
        try {
            $shell = New-Object -ComObject WScript.Shell
            $demo = $shell.CreateShortcut((Join-Path $next '离线演示.lnk'))
            $demo.TargetPath = $targetExe
            $demo.Arguments = '--demo'
            $demo.WorkingDirectory = $next
            $demo.Save()
            $switch = $shell.CreateShortcut((Join-Path $out '切换到新版.lnk'))
            $switch.TargetPath = Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'
            $switch.Arguments = '-NoProfile -File "' + $installer + '" -Interactive'
            $switch.WorkingDirectory = $PSScriptRoot
            $switch.IconLocation = $targetExe + ',0'
            $switch.Save()
        } catch { Write-Warning "创建快捷方式失败，可直接运行 Install-Next.ps1。$($_.Exception.Message)" }
        Write-Output '在方便短暂断网时从托盘退出旧版，双击 out\切换到新版 或运行 .\Install-Next.ps1。'
    }
} finally {
    Pop-Location
    foreach ($n in $names) { [Environment]::SetEnvironmentVariable($n,$previous[$n],'Process') }
}
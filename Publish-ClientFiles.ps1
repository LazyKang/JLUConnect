#requires -Version 7.0
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Bundle,
    [Parameter(Mandatory)][string]$Build,
    [Parameter(Mandatory)][string]$DotnetRoot,
    [string]$LocalSource,
    [string]$InstallRoot
)
$ErrorActionPreference = 'Stop'
$dotnet = Join-Path $DotnetRoot 'dotnet.exe'
if (-not [Environment]::Is64BitOperatingSystem -or -not $IsWindows) { throw '请在 64 位 Windows 上发布。' }
$runtimeVersion = Get-ChildItem -Directory -LiteralPath (Join-Path $DotnetRoot 'shared\Microsoft.WindowsDesktop.App') |
    Where-Object {
        $_.Name -match '^10\.0\.\d+$' -and
        (Test-Path -LiteralPath (Join-Path $DotnetRoot "shared\Microsoft.NETCore.App\$($_.Name)\coreclr.dll")) -and
        (Test-Path -LiteralPath (Join-Path $DotnetRoot "host\fxr\$($_.Name)\hostfxr.dll"))
    } | Sort-Object { [version]$_.Name } -Descending | Select-Object -First 1 -ExpandProperty Name
if (-not $runtimeVersion) { throw '请指定含 .NET 10 SDK 和 Desktop Runtime 的 x64 目录。' }
$null = New-Item -Path $bundle -ItemType Directory -Force
$extra = @()
if ($LocalSource) { $extra = @('--source', [IO.Path]::GetFullPath($LocalSource), '-p:NuGetAudit=false') }

$relative = 'runtime'
if ($InstallRoot) { $relative = '../../runtime' }
Push-Location $PSScriptRoot
try {
    foreach ($part in 'CLI','Agent','App') {
        # Publish to separate staging folders so an incremental publish cannot remove another
        # project's dependencies. Only merge the complete output of each part.
        $stage = Join-Path $build ("staging\" + [IO.Path]::GetFileName($bundle) + "\$part")
        & $dotnet publish "src\JLUConnect.$part" -r win-x64 -c Release --self-contained false --artifacts-path $build "-p:AppHostRelativeDotNet=$relative" -p:DebugType=None -p:DebugSymbols=false -o $stage -v:q @extra | Out-Host
        if ($LASTEXITCODE -ne 0) { throw "发布 $part 失败。" }
        Get-ChildItem -LiteralPath $stage -Force | Copy-Item -Destination $bundle -Recurse -Force
    }
} finally { Pop-Location }

# Do not copy the SDK or user files. Versions of the client share one local runtime.

$runtime = Join-Path $(if ($InstallRoot) { $InstallRoot } else { $bundle }) 'runtime'
foreach ($component in 'host\fxr','shared\Microsoft.NETCore.App','shared\Microsoft.WindowsDesktop.App') {
    $subdir = Join-Path $component $runtimeVersion
    $target = Join-Path $runtime $subdir
    if (Test-Path -LiteralPath $target -PathType Container) { continue }
    $parent = New-Item -Path (Join-Path $runtime $component) -ItemType Directory -Force
    $staging = Join-Path $parent.FullName ('.staging-' + [guid]::NewGuid().ToString('N'))
    Copy-Item -LiteralPath (Join-Path $DotnetRoot $subdir) -Destination $staging -Recurse
    [IO.Directory]::Move($staging, $target)
}
foreach ($notice in 'LICENSE.txt','ThirdPartyNotices.txt') {
    Copy-Item -LiteralPath (Join-Path $DotnetRoot $notice) -Destination $runtime
}
# Preserve dependency licenses and notices when provided by the NuGet packages.
$notices = Join-Path $bundle 'licenses'
$null = New-Item -Path $notices -ItemType Directory -Force
$packages = @{}
foreach ($part in 'App','CLI','Agent') {
    $assets = Get-Content -Raw -LiteralPath (Join-Path $build "obj\JLUConnect.$part\project.assets.json") | ConvertFrom-Json -AsHashtable
    foreach ($lib in $assets.libraries.GetEnumerator()) {
        if ($lib.Value.type -ne 'package' -or $packages.ContainsKey($lib.Key)) { continue }
        foreach ($source in $assets.packageFolders.Keys) {
            $path = Join-Path $source $lib.Value.path
            if (-not (Test-Path -LiteralPath $path)) { continue }
            $id = $lib.Key.Replace('/','-')
            $packages[$lib.Key] = "https://www.nuget.org/packages/$($lib.Key)"
            Get-ChildItem -File -LiteralPath $path | Where-Object { $_.Name -match '^(license|licence|notice|thirdpartynotices)(\.|$)' } |
                ForEach-Object { Copy-Item -LiteralPath $_.FullName -Destination (Join-Path $notices "$id-$($_.Name)") }
            break
        }
    }
}
$packages.Values | Sort-Object | Set-Content -Encoding utf8 -LiteralPath (Join-Path $notices 'Packages.txt')

foreach ($item in 'Serilog.Extensions.Logging.dll','JLUConnect.Agent.exe','JLUConnect.Agent.dll','JLUConnect.Agent.runtimeconfig.json','JLUConnect.Agent.deps.json','JLUConnect.App.exe','JLUConnect.App.dll','JLUConnect.CLI.exe','JLUConnect.Core.dll',
    'JLUConnect.Infrastructure.dll','Wpf.Ui.dll','e_sqlite3.dll','JLUConnect.App.deps.json','JLUConnect.App.runtimeconfig.json') {
    if (-not (Test-Path -LiteralPath (Join-Path $bundle $item) -PathType Leaf)) { throw "缺少 $item" }
}
foreach ($item in "shared/Microsoft.WindowsDesktop.App/$runtimeVersion/PresentationFramework.dll",
    "shared/Microsoft.NETCore.App/$runtimeVersion/coreclr.dll", "host/fxr/$runtimeVersion/hostfxr.dll") {
    if (-not (Test-Path -LiteralPath (Join-Path $runtime $item) -PathType Leaf)) { throw "运行时不完整 $item" }
}
$help = & (Join-Path $bundle 'JLUConnect.CLI.exe') --help
if ($LASTEXITCODE -ne 0 -or "$help" -notmatch 'doctor') { throw '命令行自检失败。' }
# Exercise the newly built desktop host before touching the version marker. Never run a legacy build here.
& (Join-Path $bundle 'JLUConnect.App.exe') --check-ui | Out-Null
if ($LASTEXITCODE -ne 0) { throw '桌面组件自检失败。' }
& (Join-Path $bundle 'JLUConnect.Agent.exe') --check-agent | Out-Host
if ($LASTEXITCODE -ne 0) { throw "后台与界面重连自检失败，错误码 $LASTEXITCODE。" }
return $runtimeVersion

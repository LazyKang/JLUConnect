#requires -Version 7.0
[CmdletBinding()]
param(
    [string]$Destination = (Join-Path $PSScriptRoot 'artifacts'),
    [string]$DotnetRoot = (Split-Path (Get-Command dotnet.exe -ErrorAction Stop).Source),
    [string]$LocalSource
)
$ErrorActionPreference = 'Stop'
$dotnet = Join-Path $DotnetRoot 'dotnet.exe'
if (-not [Environment]::Is64BitOperatingSystem -or -not $IsWindows) { throw '请在 64 位 Windows 上发布。' }
$version = ([xml](Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot 'Directory.Build.props'))).Project.PropertyGroup.Version
$dest = [IO.Path]::GetFullPath($Destination)
$build = Join-Path $dest ("build-" + [Guid]::NewGuid().ToString('N'))
$name = "JLUConnect-$version-win-x64-portable"
$bundle = Join-Path $build $name
$archive = Join-Path $dest "$name.zip"
if (Test-Path -LiteralPath $archive) { throw '目标压缩包已存在，请改用新发布目录。' }
$runtimeVersion = & (Join-Path $PSScriptRoot 'Publish-ClientFiles.ps1') -Bundle $bundle -Build $build -DotnetRoot $DotnetRoot -LocalSource $LocalSource
$null = New-Item -Path (Join-Path $bundle 'portable.flag') -ItemType File
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'docs\使用说明.txt') -Destination $bundle
[IO.Compression.ZipFile]::CreateFromDirectory($bundle,$archive,[IO.Compression.CompressionLevel]::Fastest,$true)
[PSCustomObject]@{ Folder=$bundle; Archive=$archive; RuntimeVersion=$runtimeVersion }


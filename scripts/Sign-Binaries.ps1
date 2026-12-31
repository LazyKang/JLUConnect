#requires -Version 5.1
<#
.SYNOPSIS
    Sign JLU Connect Windows binaries using Authenticode (signtool.exe) with RFC 3161 timestamping.
.DESCRIPTION
    Supports either:
    - PFX file via -PfxPath / $env:JLU_SIGN_PFX and -PfxPassword / $env:JLU_SIGN_PASSWORD
    - Windows Certificate Store SHA-1 thumbprint via -Thumbprint / $env:JLU_SIGN_THUMBPRINT
    - Optional -CreateSelfSigned to generate a local test certificate in Cert:\CurrentUser\My
#>
[CmdletBinding()]
param(
    [string[]] $Files,
    [string] $PfxPath = $env:JLU_SIGN_PFX,
    [string] $PfxPassword = $env:JLU_SIGN_PASSWORD,
    [string] $Thumbprint = $env:JLU_SIGN_THUMBPRINT,
    [string] $TimestampUrl = 'http://timestamp.digicert.com',
    [switch] $CreateSelfSigned,
    [switch] $Strict
)
$ErrorActionPreference = 'Stop'

function Find-SignTool {
    $cmd = Get-Command signtool.exe -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    $kits = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10\bin'
    if (Test-Path -LiteralPath $kits) {
        $found = Get-ChildItem -LiteralPath $kits -Filter 'signtool.exe' -Recurse -ErrorAction SilentlyContinue |
            Where-Object { $_.FullName -match '\\x64\\' } |
            Sort-Object FullName -Descending |
            Select-Object -First 1
        if ($found) { return $found.FullName }
    }
    return $null
}

if ($CreateSelfSigned) {
    $cert = New-SelfSignedCertificate `
        -Type CodeSigningCert `
        -Subject 'CN=JLU Connect Local Dev' `
        -CertStoreLocation 'Cert:\CurrentUser\My' `
        -NotAfter (Get-Date).AddYears(2)
    Write-Output "已生成本机测试代码签名证书，指纹：$($cert.Thumbprint)"
    Write-Output "可通过环境变量 `$env:JLU_SIGN_THUMBPRINT = '$($cert.Thumbprint)' 启用本地签名。"
    if (!$Files -or $Files.Count -eq 0) { return }
    $Thumbprint = $cert.Thumbprint
}

if (!$Files -or $Files.Count -eq 0) {
    throw '请通过 -Files 指定待签名的二进制文件路径。'
}

if (!$PfxPath -and !$Thumbprint) {
    $msg = '未配置代码签名证书（JLU_SIGN_PFX 或 JLU_SIGN_THUMBPRINT），已跳过签名。'
    if ($Strict) { throw $msg }
    Write-Output $msg
    return
}

$signtool = Find-SignTool
if (!$signtool) {
    $msg = '未找到 signtool.exe（请安装 Windows 10/11 SDK）。'
    if ($Strict) { throw $msg }
    Write-Warning $msg
    return
}

foreach ($file in $Files) {
    if (!(Test-Path -LiteralPath $file -PathType Leaf)) { continue }
    $args = @('sign', '/fd', 'SHA256', '/tr', $TimestampUrl, '/td', 'SHA256', '/d', 'JLU Connect')
    if ($PfxPath) {
        $args += @('/f', $PfxPath)
        if ($PfxPassword) { $args += @('/p', $PfxPassword) }
    } else {
        $args += @('/sha1', $Thumbprint)
    }
    $args += $file
    & $signtool @args
    if ($LASTEXITCODE -ne 0) {
        throw "代码签名失败：$file（退出码 $LASTEXITCODE）"
    }
    Write-Output "签名完成：$file"
}

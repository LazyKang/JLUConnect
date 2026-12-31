# Only temporary, non-executable text fixtures are used. Run directly from Windows PowerShell or PowerShell 7.
$ErrorActionPreference = 'Stop'
. (Join-Path (Split-Path -Parent $PSScriptRoot) 'scripts\Install-JluRelease.ps1')
$root = Join-Path ([IO.Path]::GetTempPath()) ('jlu-install-test-' + [Guid]::NewGuid().ToString('N'))
$release = Join-Path $root 'source'
$dest = Join-Path $root 'out'
$previous = Join-Path $dest '.previous'
$note = Join-Path $release '使用说明.txt'
$files = @('jlu-connect.exe','jlu-cli.exe','WebView2Loader.dll','使用说明.txt')
$null = [IO.Directory]::CreateDirectory($release)
function Assert-JluTestRelease([string]$Directory, [string]$Expected) {
    foreach ($name in $files) {
        if ([IO.File]::ReadAllText((Join-Path $Directory $name)) -ne "$Expected $name") { throw "Unexpected content of $name" }
    }
}
try {
    foreach ($version in @('first','second','third')) {
        foreach ($name in $files) { [IO.File]::WriteAllText((Join-Path $release $name), "$version $name") }
        if ($version -eq 'third') {
            $handle = [IO.File]::Open((Join-Path $dest 'jlu-connect.exe'), [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::Read)
            $failed = $false
            try {
                Install-JluRelease $release $dest $note
            } catch { $failed = $true } finally { $handle.Dispose() }
            if (!$failed) { throw 'Update while locked unexpectedly succeeded' }
            Assert-JluTestRelease $dest 'second'
        }
        Install-JluRelease $release $dest $note
        Assert-JluTestRelease $dest $version
        if ($version -eq 'first') { [IO.File]::WriteAllText((Join-Path $dest 'portable.flag'), 'keep') }
        if ($version -eq 'second') { Assert-JluTestRelease $previous 'first' }
    }
    Assert-JluTestRelease $previous 'second'
    if ([IO.File]::ReadAllText((Join-Path $dest 'portable.flag')) -ne 'keep') { throw 'Portable flag changed' }
    Write-Output 'Install, upgrade, locked-file rollback, retry and data preservation passed'
} finally {
    foreach ($folder in @($previous, $dest, $release)) {
        if (![IO.Directory]::Exists($folder)) { continue }
        foreach ($name in ($files + 'portable.flag')) {
            [IO.File]::Delete((Join-Path $folder $name))
        }
        [IO.Directory]::Delete($folder, $false)
    }
    [IO.Directory]::Delete($root, $false)
}

#requires -Version 7.0
# Selection test only. No deletion or recycle operations are run.
$ErrorActionPreference = "Stop"
. (Join-Path (Split-Path -Parent $PSScriptRoot) 'BuildRetention.ps1')
$base = [IO.Directory]::CreateTempSubdirectory('JluRetentionTest-').FullName
$ids = 1..6|ForEach-Object { "0.4.$_-20261230092000-aa1111" }
foreach ($id in $ids) {
    $bundle = Join-Path $base "builds\$id"
    $null=New-Item -ItemType Directory -Path "$bundle\licenses" -Force
    Set-Content -LiteralPath "$bundle\JLUConnect.Agent.exe" -Value 'sample'
    Set-Content -LiteralPath "$bundle\licenses\notice.txt" -Value 'license sample'
    if ($id -ne $ids[5]) { [IO.File]::WriteAllText("$bundle.jlu.sha256",(Get-JluBundleFingerprint $bundle)) }
}
Set-Content -LiteralPath (Join-Path $base "active.txt") -Value $ids[0]
Set-Content -LiteralPath (Join-Path $base "previous.txt") -Value $ids[1]
Set-Content -LiteralPath "$base\builds\$($ids[2])\JLUConnect.Agent.exe" -Value 'edited'
Set-Content -LiteralPath "$base\builds\$($ids[3])\settings.json" -Value 'profile'
$eligible=@(Get-JluRetiredBuilds $base)
if ($eligible.Count -ne 1 -or [IO.Path]::GetFileName($eligible[0].Path) -ne $ids[4]) { throw "Unexpected retention candidates $($eligible.Count)" }
Set-Content -LiteralPath "$base\previous.txt" -Value 'bad'
if (@(Get-JluRetiredBuilds $base).Count -ne 0) { throw 'broken pointer' }
"Retention selection passed. Nothing recycled. Fixture: $base"

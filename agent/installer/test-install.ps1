# Installs, upgrades and removes the agent for the current user, and tries the portable version.
#   agent/installer/test-install.ps1 <folder with the files>
# Only for test computers: it removes HKCUA.
param([Parameter(Mandatory)][string]$Dist)
$ErrorActionPreference = 'Stop'
function Check($what, $ok) { if (-not $ok) { throw "FAILED: $what" }; Write-Host "ok: $what" }
function Wait-For($what, [scriptblock]$test) {
    foreach ($i in 1..100) { if (& $test) { return Write-Host "ok: $what" }; Start-Sleep -Milliseconds 100 }
    throw "FAILED: $what"
}
$Dist = (Resolve-Path $Dist).Path
$home_ = "$env:LOCALAPPDATA\Programs\HKCUA"
$data = "$env:LOCALAPPDATA\HKCUA"
$key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\HKCUA'
$run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$link = "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\HK Computer Use Agent.lnk"
function Running { @(Get-Process HKCUA -ErrorAction SilentlyContinue).Count }

foreach ($line in Get-Content "$Dist\SHA256SUMS.txt") {
    $sum, $name = $line -split '\s+\*?', 2
    Check "checksum of $name" ((Get-FileHash "$Dist\$name").Hash -eq $sum)
}
$version = (Get-Content "$Dist\version.txt").Trim()
Check 'version inside the program' ((Get-Item "$Dist\HKCUA.exe").VersionInfo.ProductVersion -like "$version*")
Check 'nothing is installed yet' (-not (Test-Path $home_))

$setup = Start-Process "$Dist\HKCUA-Setup-x64.exe" '/S' -Wait -PassThru
Check 'setup ends well' ($setup.ExitCode -eq 0)
Check 'program' ((Get-FileHash "$home_\HKCUA.exe").Hash -eq (Get-FileHash "$Dist\HKCUA.exe").Hash)
Check 'entry under installed apps' ((Get-ItemProperty $key).DisplayVersion -eq $version)
Check 'Start menu' (Test-Path $link)
Check 'starts with Windows' ((Get-ItemProperty $run).HKCUA -eq "`"$home_\HKCUA.exe`" --tray")

Start-Process "$home_\HKCUA.exe" '--tray'
Wait-For 'the agent runs and keeps its settings' { (Running) -eq 1 -and (Test-Path $data) }
Set-Content "$data\kept.txt" 'mine'
Start-Process "$home_\HKCUA.exe" '--tray'
Start-Sleep 2
Check 'it runs only once' ((Running) -eq 1)

$setup = Start-Process "$Dist\HKCUA-Setup-x64.exe" '/S' -Wait -PassThru
Check 'setup over a running agent' ($setup.ExitCode -eq 0)
Check 'the old one has ended' ((Running) -eq 0)
Check 'settings stay' ((Get-Content "$data\kept.txt") -eq 'mine')

$place = Join-Path $env:RUNNER_TEMP 'hkcua portable'
Expand-Archive "$Dist\HKCUA-Portable-x64.zip" $place
Start-Process "$place\HKCUA.exe" '--tray'
Wait-For 'the portable version keeps its settings beside it' { Test-Path "$place\HKCUA-data" }
Start-Process "$place\HKCUA.exe" '--quit' -Wait
Wait-For 'the portable version ends' { (Running) -eq 0 }

Start-Process "$home_\HKCUA.exe" '--tray'
Wait-For 'the agent runs' { (Running) -eq 1 }
# The uninstaller copies itself and goes on in the background.
Start-Process "$home_\Uninstall.exe" '/S' -Wait
Wait-For 'the program is gone' { -not (Test-Path $home_) }
Check 'it has ended' ((Running) -eq 0)
Check 'the entry under installed apps is gone' (-not (Test-Path $key))
Check 'the shortcut is gone' (-not (Test-Path $link))
Check 'the start with Windows is gone' (-not (Get-ItemProperty $run).PSObject.Properties['HKCUA'])
Check 'settings stay without a question' ((Get-Content "$data\kept.txt") -eq 'mine')
Remove-Item $data -Recurse

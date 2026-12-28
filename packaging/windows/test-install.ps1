# Installs, uses and removes the .msi and the script on a throwaway Windows machine. Deletes HKMCP Hub data.
$ErrorActionPreference = 'Stop'
$data = Join-Path $env:ProgramData 'HKMCP-Hub'
$exe = Join-Path $env:ProgramFiles 'HKMCP Hub\hkmcp-hub.exe'
if (Test-Path $data) { throw "$data exists. This test deletes it, so it stops here." }
function Healthy { foreach ($i in 1..40) { try { Invoke-RestMethod http://127.0.0.1:8030/health | Out-Null; return } catch { Start-Sleep 1 } }; Get-ChildItem "$data\logs" -ErrorAction SilentlyContinue | Get-Content -Tail 30; throw 'The hub does not answer.' }
function Run { & $exe @args; if ($LASTEXITCODE -ne 0) { throw "hkmcp-hub $args failed" } }
function Check {
  Healthy
  $s = Get-CimInstance Win32_Service -Filter "Name='HKMCPHub'"
  if ($s.StartMode -ne 'Auto' -or $s.StartName -ne 'NT SERVICE\HKMCPHub') { throw "The service has start mode $($s.StartMode) and account $($s.StartName)." }
  if ((Get-Acl $data).Access.IdentityReference.Value -match 'Users|Everyone') { throw 'Other users can read the data folder.' }
  Run status
  Stop-Process -Id $s.ProcessId -Force; Start-Sleep 4; Healthy
  Run stop; Run start; Healthy; Run restart; Healthy
  # Setup, because a backup without an administrator is refused.
  $setup = @{ token = (Get-Content "$data\setup-token" -Raw).Trim(); username = 'tester'; password = [guid]::NewGuid().ToString() } | ConvertTo-Json
  Invoke-RestMethod http://127.0.0.1:8030/api/v1/auth/setup -Method Post -ContentType 'application/json' -Body $setup | Out-Null
  Run backup --output "$env:TEMP\hub-test.hkbak"
  Run restore "$env:TEMP\hub-test.hkbak"; Healthy
}
Write-Host '== Package'
$msi = (Resolve-Path dist/HKMCP-Hub-Windows-x64.msi).Path
$p = Start-Process msiexec "/i `"$msi`" /qn /l*v msi.log" -Wait -PassThru
if ($p.ExitCode -ne 0) { Get-Content msi.log -Tail 60; throw "msiexec ended with $($p.ExitCode)" }
Check
$p = Start-Process msiexec "/x `"$msi`" /qn" -Wait -PassThru
if ($p.ExitCode -ne 0 -or (Test-Path $exe) -or (Get-Service HKMCPHub -ErrorAction SilentlyContinue)) { throw 'The package was not removed.' }
if (-not (Test-Path $data)) { throw 'Removing the package must keep the data.' }
Remove-Item -Recurse -Force $data
Write-Host '== Script'
./dist/install.ps1
Check
./dist/uninstall.ps1 -Purge
if (Test-Path $data) { throw 'The data is still there.' }
Write-Host '== All passed'

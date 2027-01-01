# Runs inside the virtual machine: first with administrator rights to prepare it, then as the signed-in person to test.
param([string]$Part)
$ProgressPreference = 'SilentlyContinue'
$web = 'http://10.0.2.2:8000'
function Get-File($name, $to) { Invoke-WebRequest -UseBasicParsing "$web/$name" -OutFile $to }
function Send($file, $name) {
    foreach ($i in 1..5) {
        try { return Invoke-WebRequest -UseBasicParsing "$web/$name" -Method Put -InFile $file -TimeoutSec 15 | Out-Null } catch { "$(Get-Date -Format T) $name $_" >>C:\run\trouble.txt }
    }
}

if ($Part -eq 'prepare') {
    powercfg /change monitor-timeout-ac 0
    powercfg /change standby-timeout-ac 0
    # The hub of the test looks for its files on D:, where the DVD is now.
    Get-CimInstance Win32_Volume -Filter 'DriveType = 5' | Where-Object DriveLetter | ForEach-Object { mountvol $_.DriveLetter /d }
    Get-File chrome.msi C:\chrome.msi
    Start-Process msiexec '/i C:\chrome.msi /qn' -Wait
    # Somebody visits over Remote Desktop.
    Set-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Control\Terminal Server' fDenyTSConnections 0
    Enable-NetFirewallRule -Group '@FirewallAPI.dll,-28752'
    # Somebody would have to say yes to administrator rights. Here nobody is there, so Windows does not ask.
    Set-ItemProperty HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System ConsentPromptBehaviorAdmin 0
    $do = New-ScheduledTaskAction -Execute powershell.exe -Argument '-NoProfile -WindowStyle Hidden -ExecutionPolicy Bypass -File C:\guest.ps1 test'
    $who = New-ScheduledTaskPrincipal -UserId tester -LogonType Interactive -RunLevel Limited
    $how = New-ScheduledTaskSettingsSet -ExecutionTimeLimit (New-TimeSpan -Hours 1) -Priority 5
    Register-ScheduledTask test -Action $do -Principal $who -Settings $how -Trigger (New-ScheduledTaskTrigger -AtLogOn) | Out-Null
    $watch = New-ScheduledTaskAction -Execute powershell.exe -Argument '-NoProfile -ExecutionPolicy Bypass -File C:\guest.ps1 watch'
    Register-ScheduledTask watch -Action $watch -User SYSTEM -RunLevel Highest -Trigger (New-ScheduledTaskTrigger -AtStartup) | Out-Null
    shutdown /r /t 5
    exit
}

# Says over the serial port what goes on, also when the network or the test is gone.
if ($Part -eq 'watch') {
    $port = New-Object System.IO.Ports.SerialPort COM1, 115200
    $port.Open()
    while ($true) {
        $port.WriteLine("---- $(Get-Date -Format T)")
        $port.WriteLine((Get-CimInstance Win32_Process | Where-Object Name -match '^(powershell|cmd|agent-test|HKCUA|hkmcp-hub|lab)' | ForEach-Object { "$($_.ProcessId) of $($_.ParentProcessId) $($_.CommandLine)" } | Out-String))
        foreach ($f in 'tests.txt', 'unlock.txt', 'signin.txt', 'trouble.txt') {
            # The tests hold them, so another program reads them.
            if (Test-Path C:\run\$f) { $port.WriteLine("$f`: " + ((cmd /c "type C:\run\$f" | Select-Object -Last 3 | ForEach-Object { $_.Substring(0, [Math]::Min(300, $_.Length)) }) -join ' | ')) }
        }
        $web = [Net.Sockets.TcpClient]::new()
        $port.WriteLine("network: $($web.ConnectAsync('10.0.2.2', 8000).Wait(3000))")
        $web.Close()
        Start-Sleep 20
    }
}

# With administrator rights: the next start of Windows stays at its sign-in screen, with two accounts.
if ($Part -eq 'restart') {
    Unregister-ScheduledTask test -Confirm:$false
    Set-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon' AutoAdminLogon '0'
    net user tester virtual1 /y
    net user second virtual2 /add /y
    $do = New-ScheduledTaskAction -Execute powershell.exe -Argument '-NoProfile -ExecutionPolicy Bypass -File C:\guest.ps1 signin'
    $how = New-ScheduledTaskSettingsSet -ExecutionTimeLimit (New-TimeSpan -Hours 1) -Priority 5
    Register-ScheduledTask signin -Action $do -User SYSTEM -RunLevel Highest -Settings $how -Trigger (New-ScheduledTaskTrigger -AtStartup) | Out-Null
    shutdown /r /t 3
    exit
}

# The desktop needs a moment after the sign-in.
Start-Sleep 45
if ($Part -ne 'signin') {
New-Item -ItemType Directory -Force C:\run | Out-Null
Set-Location C:\run
Get-File files.zip files.zip
Expand-Archive files.zip . -Force
$env:RUNNER_TEMP = 'C:\run'
$setup = 0
"$((Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion').ProductName) $([Environment]::OSVersion.Version)" | Set-Content setup.txt
cmd /c 'powershell -NoProfile -ExecutionPolicy Bypass -File test-install.ps1 agent-dist >>setup.txt 2>&1'
$setup = $LASTEXITCODE
Send setup.txt setup.txt
Get-Process HKCUA -ErrorAction SilentlyContinue | Stop-Process -Force
}
Set-Location C:\run
$env:RUNNER_TEMP = 'C:\run'
subst D: C:\
$where = Get-Content tests-out\where.txt
New-Item -ItemType Directory -Force "$where/target/debug" | Out-Null
Copy-Item tests-out\hkmcp-hub.exe, tests-out\mock-mcp.exe "$where/target/debug/"
$env:HKCUA_EXE = 'C:\run\tests-out\HKCUA.exe'
$env:HKCUA_LAB = 'C:\run\tests-out\lab.exe'
# One that hangs ends after a while, because what it said until then is needed. Programs that the tests started may still
# hold the file, so a copy is sent.
function Test($what, $minutes, $name) {
    $p = Start-Process cmd "/c tests-out\agent-test.exe --ignored --test-threads 1 --nocapture $what >$name 2>&1" -WindowStyle Hidden -PassThru
    $null = $p.Handle
    $until = (Get-Date).AddMinutes($minutes)
    # What it said so far goes out all the time, because this machine is gone when something ends it.
    while (-not ($ended = $p.WaitForExit(20000)) -and (Get-Date) -lt $until) {
        cmd /c "type $name >sent.txt"
        Send sent.txt "so-far-$name"
    }
    $code = if ($ended) { $p.ExitCode } else {
        'hung'
        cmd /c 'tasklist /v >running.txt'
        Send running.txt running.txt
        taskkill /f /t /pid $p.Id | Out-Null
    }
    cmd /c "type $name >sent.txt"
    Send sent.txt $name
    $code
}
if ($Part -eq 'signin') {
    # Nobody has signed in since Windows started. This runs as Windows itself.
    $env:HKCUA_ACCOUNTS = 'tester:virtual1,second:virtual2'
    $signin = Test 'sign_in_before_anybody' 15 'signin.txt'
    "$((Get-Content before.txt).Trim()) $signin" | Set-Content done.txt
    Send done.txt done.txt
    exit
}
$env:HKCUA_PASSWORD = 'virtual1'
$env:HKCUA_VISITOR = "$web/visit.txt"
$env:HKCUA_TYPIST = "$web/type-password.txt"
$quick = try { Get-File quick.txt quick.txt; $true } catch { $false }
$tests = if ($quick) { 'skipped' } else { Test '--skip remote_unlock --skip sign_in_before_anybody' 8 'tests.txt' }
Get-Process HKCUA, lab -ErrorAction SilentlyContinue | Stop-Process -Force
$unlock = if ($quick) { 'skipped' } else { Test 'remote_unlock' 14 'unlock.txt' }
"$setup $tests $unlock" | Set-Content before.txt
Start-Process powershell '-NoProfile -ExecutionPolicy Bypass -File C:\guest.ps1 restart' -Verb RunAs -WindowStyle Hidden

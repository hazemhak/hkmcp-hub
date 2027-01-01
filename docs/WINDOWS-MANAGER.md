# Add a Windows computer

The hub reaches Windows computers through OpenSSH Server, a part of Windows 10, 11 and Server 2019 or newer, and runs PowerShell there.
When the hub itself runs on Windows, it can also look after its own computer without SSH.

## This computer (the hub runs on it)

**Windows Manager, Computers, Add computer**, *Connection type*: *This computer, where the hub runs*. No password is needed.
It works with the rights of the hub's service account, which are small on purpose: it can look at most things, but not change services or install
software. To do that, add the same computer through SSH with an administrator account and the address `127.0.0.1`.

## Another computer

### 1. Turn on OpenSSH Server there

Right-click Start, open **Terminal (Admin)** and run:

```powershell
Add-WindowsCapability -Online -Name OpenSSH.Server~~~~0.0.1.0
Start-Service sshd
Set-Service sshd -StartupType Automatic
```

On Windows Server 2025 OpenSSH Server is installed already; run only the last two lines. Without commands: [the steps in the README](../README.md#windows-manager).

Windows makes the firewall rule for port 22 itself, on Windows 11 only for *private* networks. Check that the network is private:
Settings, Network & internet, your network, *Private network*.

**Another port**: set `Port 2222` in `C:\ProgramData\ssh\sshd_config`, then:

```powershell
New-NetFirewallRule -Name sshd-2222 -DisplayName "OpenSSH 2222" -Direction Inbound -Protocol TCP -LocalPort 2222 -Action Allow
Restart-Service sshd
```

### 2. Choose the account

- **A local account with a password** is simplest. The user name is the short one that `whoami` shows after the `\`. A PIN is not a password.
- **A Microsoft account**: use the short local name from `whoami` and the Microsoft password. If Windows refuses it, make a local account for the hub,
  in PowerShell as administrator. It asks for a new password:
  ```powershell
  New-LocalUser -Name hkmcp -Password (Read-Host "Password" -AsSecureString) -PasswordNeverExpires
  Add-LocalGroupMember -SID S-1-5-32-544 -Member hkmcp
  ```
  The second line makes it an administrator. If the hub should only look, use `S-1-5-32-545` there, the group of ordinary users.
- **A domain account**: choose *Domain account* and enter the domain.
- **An administrator** can manage services, updates and software. Through SSH, Windows gives administrators their full rights without a UAC window.
  With an ordinary account the hub still shows most information and says what is missing.

**With a key** instead of a password: make one with `ssh-keygen -t ed25519 -f hub-key`. For an administrator, its `.pub` line goes into
`C:\ProgramData\ssh\administrators_authorized_keys`, which only administrators may be able to read:

```powershell
icacls C:\ProgramData\ssh\administrators_authorized_keys /inheritance:r /grant "Administrators:F" /grant "SYSTEM:F"
```

In other languages of Windows, use `*S-1-5-32-544` for Administrators and `*S-1-5-18` for SYSTEM. For an ordinary account the line goes into `.ssh\authorized_keys` in its own folder.

### 3. Add it

1. **Windows Manager, Computers, Add computer**. Enter the name, address, user name and password or key.
2. **Test and detect system**. Compare the fingerprint with the one on the computer (PowerShell as administrator):
   ```powershell
   Get-ChildItem $env:ProgramData\ssh\ssh_host_*_key.pub | ForEach-Object { ssh-keygen -lf $_ }
   ```
   One line must match. Then tick the box and choose **Trust this key**.
3. The hub shows the Windows version and what works. Choose **Save and Connect**.

Is the computer in the SSH Manager already? **From an SSH server** takes it over with its address, account and stored password.

**More computers**: repeat it, or duplicate one. One stored credential can serve several.

## Permissions

AI apps do not see it until you turn on **Allow MCP Access**. [Why](MANAGERS.md#which-devices-ai-apps-may-use)

It starts with **Monitoring**: apps can look, not touch. [What the profiles mean](MANAGERS.md#what-an-ai-app-may-do).
For *Operator*, fill in the allowed folders, services, applications and scheduled tasks. Empty means none.

## The hub's script and your antivirus

When the hub connects, it puts one PowerShell script on the computer and runs it. The script is plain text with an explanation at the top, so that you
and your antivirus can read it:

| Account | File |
|---|---|
| Administrator | `C:\Program Files\HKMCP Windows Manager\HKMCP-Windows-Manager.ps1`, which only administrators can change |
| Ordinary account | The same folder name in the account's own folder |
| *This computer, where the hub runs* | `C:\ProgramData\HKMCP-Hub\windows-manager\HKMCP-Windows-Manager.ps1` |

An antivirus may still stop it, because a program that takes PowerShell commands from another computer is something it should look at. Then:

1. Open the antivirus' history on that computer. In Windows: *Windows Security, Virus & threat protection, Protection history*. Check that it names this file.
2. Read the file if you like. It is the same as [worker.ps1](../src/native/worker.ps1) of your hub's version.
3. If you trust it, allow **only this file** in the antivirus, then choose **Test and detect system** again.

Do not turn the antivirus off, and do not allow all of PowerShell: harmful programs use it too. The hub never changes antivirus settings, and does not
look for another way when it is blocked. After you remove the computer from the hub, you can delete the folder.

## Good to know

- **Windows Updates**: *Look for updates* asks Windows. Windows does not install updates from a remote session, so the hub then uses a scheduled task
  that runs once and is removed again. The hub never restarts the computer by itself.
- **Applications** are installed, updated and removed with WinGet, which is part of Windows. It is often missing for accounts that never signed in at the
  computer, and on Windows Server before 2025. The hub does not install it or any other package manager.
- **Started programs** run in the background. They do not appear on the desktop of the person at the computer.
- **Restart and shutdown** always wait at least one minute, show a message to people who are signed in, and can be cancelled.
- **Processes and services that Windows needs** cannot be ended or stopped from here.
- **PowerShell 7** is used when it is installed, otherwise Windows PowerShell 5.1. *Advanced settings* lets you choose.

## If it does not work

| Message | Try |
|---|---|
| `Add-WindowsCapability` ends with an error, such as `0x800F0954` | Windows cannot download OpenSSH. Turn Windows Update on. In a company with its own update server, [Microsoft's guide](https://learn.microsoft.com/en-us/troubleshoot/windows-server/system-management-components/cant-install-openssh-features) shows other ways |
| Connection refused | `Get-Service sshd` on the computer: is it running? |
| Connection timeout | The firewall, or the network is set to *Public*. Sleeping computers do not answer |
| Authentication failed | See *Choose the account*. For keys of administrators, the file and its rights. The log is in Event Viewer: *Applications and Services Logs, OpenSSH, Operational* |
| Blocked by the antivirus | See [The hub's script and your antivirus](#the-hubs-script-and-your-antivirus) |
| Scripts are not allowed | A policy of the organisation forbids PowerShell scripts. The hub does not go around it |
| File transfer is off | Turn on the line `Subsystem sftp sftp-server.exe` in `C:\ProgramData\ssh\sshd_config`, then `Restart-Service sshd` |
| PowerShell not found | PowerShell is not in the path of the SSH session. Set *PowerShell version* under *Advanced settings* |
| The account is not an administrator | Use an administrator account to change services, updates and software |
| PowerShell is restricted by a policy | The organisation limits scripts. The hub does not go around it and shows what still works |
| WinGet is not available | Sign in at the computer once with this account and open the Microsoft Store, then let it update *App Installer* |

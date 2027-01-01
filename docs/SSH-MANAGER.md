# Add a Linux server, NAS or Raspberry Pi

## 1. Turn on SSH on the server

**Ubuntu, Debian, Raspberry Pi OS** (Raspberry Pi: also `sudo raspi-config`, Interface Options, SSH):

```
sudo apt update && sudo apt install -y openssh-server
sudo systemctl enable --now ssh
```

If a firewall is on: `sudo ufw allow OpenSSH`.

**Synology**: Control Panel, Terminal & SNMP, *Enable SSH service*. For files also Control Panel, File Services, FTP, *Enable SFTP service*.
The account must be in the *administrators* group.

**Another port**: set `Port 2222` in a file such as `/etc/ssh/sshd_config.d/port.conf`, then `sudo systemctl daemon-reload && sudo systemctl restart ssh.socket ssh`
(on older systems `sudo systemctl restart ssh`). Open that port in the firewall *before* you close your own session, and enter it as *SSH port* in the hub.

## 2. Choose how to sign in

**With a password**: nothing to prepare.

**With a key** (better). Make one only for the hub, on any computer:

```
ssh-keygen -t ed25519 -f hub-key -C hkmcp-hub
ssh-copy-id -i hub-key.pub user@server
```

Put the content of `hub-key` (not `.pub`) into the hub, then delete the file. Keys with a passphrase work; enter the passphrase too.
RSA, ECDSA and Ed25519 keys in OpenSSH or PEM format are accepted.

A separate account for the hub is a good idea. It then can do exactly what that account can do.

## 3. Add it

1. **SSH Manager, Servers, Add server**. Enter a name, the address, the user name and the password or key.
2. **Test Connection**. The hub shows the server's fingerprint and sends nothing until you agree.
3. Compare the fingerprint with the one on the server itself:
   ```
   for k in /etc/ssh/ssh_host_*_key.pub; do ssh-keygen -lf $k; done
   ```
   One line must match. Then tick the box and choose **Trust this key**.
4. **Save and Connect**.

If the fingerprint changes later, the hub stops connecting and shows both. That is normal after installing the server again. Otherwise find out why first.

**More servers**: repeat it, or use **Duplicate without secrets** in the menu of a similar one. One stored password or key can serve several
(*Offer it for other servers too*). Put servers into a *group* to give them the same permissions.

## 4. Permissions

AI apps do not see it until you turn on **Allow MCP Access**. [Why](MANAGERS.md#which-devices-ai-apps-may-use)

It starts with **Monitoring**: apps can look, not touch. [What the profiles mean](MANAGERS.md#what-an-ai-app-may-do).
For *Operator*, fill in *Allowed filesystem paths* and *Services an Operator may start and stop*. Empty means none.

## sudo

Under *Advanced settings, Administrator rights*:

| | |
|---|---|
| Only those of the account | No sudo. The default |
| sudo without a password | The account has `NOPASSWD` in sudoers |
| sudo with the stored password | The hub gives sudo the stored password through its input, never on a command line |

Services and packages need one of the last two, unless the account is root. Operations with sudo always wait for approval,
except on a server where you turned on [full control](MANAGERS.md#full-control-of-one-ssh-server). The warning there asks for this setting too.

## Terminal

The **Terminal** tab of a server opens a full terminal in the browser, as many as you like side by side. Programs that fill
the screen work, with colours, function keys and the mouse: mc, htop, vim, tmux, Hermes Agent and the like. Only
administrators of the hub have this tab, because a terminal can do everything the server's account can. AI apps never get one.

- **Keep running in the background.** Turn it on for a terminal, and it goes on in the hub when you close the browser. Open the
  same page again, from any computer, and it is there with its last output (about 1 MB). Without the switch a terminal ends five minutes after
  your last dashboard window was closed, so a reload or a short loss of the network does no harm.
- It ends when the hub itself restarts, for example for an update, or when the connection to the server is lost. For work that must survive that too, start `tmux`
  in the terminal.
- **Look.** Font size with − and + above the terminal. Ten colour schemes, own colours for text, background and cursor, the font and the cursor
  are behind the palette. This is saved in the browser.
- **Extra keys** shows Esc, Tab, Ctrl, Alt, arrows and F1 to F12, for phones and for keys that the browser keeps for itself.
- **Copy and paste**: mark text and press Ctrl+Shift+C, paste with Ctrl+Shift+V. On a Mac Cmd+C and Cmd+V. In programs that use the mouse, hold Shift to mark text (Option on a Mac).
- **Full screen** also passes keys such as Esc and Ctrl+W on to the server, in Chrome and Edge with https.
- Double-click a tab to rename it. A terminal is shown in one window at a time; opening it in another moves it there.
- The history of the server notes who had a terminal and for how long, not what was typed.

Arabic letters are shown separately and from left to right, as in most terminals.

## Using it

- **File Manager**: browse, search, upload, download, edit with colours, rename, copy, move, delete. The old version of an edited file is kept as a backup if you want.
- **Commands**: run something once, or *in the background* for long work. Commands have no terminal, so programs that ask questions do not work. Use `-y` and similar, or the *Terminal* tab.
- **Prepared commands** (Settings tab): write `journalctl -u {service} -n 50 --no-pager` once, and apps with the Operator profile can run it. They fill in `{service}`, which can never become part of the command itself.

## If it does not work

| Message | Try |
|---|---|
| Connection refused | SSH is not running, or on another port |
| Connection timeout, Host unreachable | Wrong address, or a firewall |
| Authentication failed | User name, password or key. Is the key in `~/.ssh/authorized_keys` of that user? The server's log says more: `journalctl -u ssh` |
| Host fingerprint changed | See step 3 |
| Invalid private key | Paste the whole file with its first and last line, and enter its passphrase |
| No common encryption method | The server only offers methods that are no longer safe. Update it |
| SFTP is off | The server refuses file transfer. See step 1 for Synology; elsewhere check `Subsystem sftp` in `sshd_config` |
| sudo did not work | See *sudo* above |
| A command ends after 60 seconds | Raise the time limit, or run it in the background |

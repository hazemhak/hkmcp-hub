# Services for your own devices

Services inside the hub that look after your servers, computers, ESXi hosts and NAS devices, for you in the dashboard and for AI apps through
the same MCP address as everything else. Nothing is installed on the other machines, and no other program is needed on the hub's.

- [SSH Manager: add a Linux server, NAS or Raspberry Pi](SSH-MANAGER.md)
- [Windows Manager: add a Windows computer](WINDOWS-MANAGER.md)
- [VMware ESXi: virtual machines, and new ones that install themselves](ESXI.md)
- [Synology NAS: files, storage, containers, backups and more](SYNOLOGY.md)
- [Computer Use Manager: let AI apps see and use a Windows computer](COMPUTER-USE.md) has rules of its own; the two parts below on access and modes count there too

All are off until an administrator turns them on: **Native Services**, then the service, then **Turn on**. ESXi and Synology also turn on with the first
device you add in the **Services Library**. A service that is off has no connections, no sessions and no tools.

## Which devices AI apps may use

Every device has a switch **Allow MCP Access**. It is **off** for a new device. While it is off, the device does not exist for AI apps: it is in no list, and
no tool, prepared command, file transfer, background work or overview reaches it, in any mode. You go on using it in the dashboard.

- You find the switch where you add a device, on its page, and for all devices together under **Access, Device Access**, where you can search, filter and change many at once.
- It works at once, for apps that are connected already too. Turning it off ends what an app has running there, and approvals you gave before are void.
- Only a signed-in administrator changes it. There is no tool for it, and an API key cannot do it.
- It is a door, not a permission. Behind it the permissions below still count.
- **After the update from an older version**, devices that apps could use keep their access. Devices that were off, or whose service was off, are closed. A notice shows how many.

An app that may run any command on one device can reach from there what that device can reach in your network. The switch cannot prevent that. Give such rights only where you would also give a person your keyboard.

## What an AI app may do

Every new device starts with the **Monitoring** profile. You change it with **Permissions** on the machine's page.

| Profile | An app can |
|---|---|
| Monitoring | Look at status, processes, services, logs, updates. No commands, no files, no changes |
| Operator | Also start and stop virtual machines and containers, work with files in the *allowed folders*, start and stop the *allowed services* and programs, and run the *prepared commands* you wrote |
| Administrator | Everything the account on the machine can do, including any command |
| Custom | Only what you tick |

The hub checks this on every call. It is a list of what is allowed, not a list of forbidden words in commands.

Where the limits come from, from the outside in ([full control](#full-control-of-one-machine) replaces the second):

1. **Tools for AI apps** (Settings tab): a kind of operation that is off here is off for everyone.
2. **The machine's permissions**, or those of its group when it has none of its own.
3. **Apps and keys** (Settings tab): a limit for one app or one API key. It can only take away: fewer tools, fewer machines, a lower profile.
4. The normal rules of the hub: endpoints, users, read-only keys. See [Configuration](../CONFIGURATION.md#endpoints-users-and-keys).

A limit on an *app* goes by the name the app gives itself, so an app could avoid it by using another name. For a limit that holds,
give the app an API key of its own and limit the key.

## Approvals

These wait for your yes, unless you choose otherwise: any free command, deleting and overwriting files, installing and removing software,
updates, changes to services, ending processes, anything as root, restart and shutdown.

The request appears on the manager's **Overview**, and the menu shows how many wait. **View details** shows exactly what will run, where, and who asks.

- A yes counts once, for exactly this operation with these values on this machine. Any change needs a new request.
- Only an administrator who is signed in to the dashboard can decide. An app can never approve anything, its own requests least of all.
- The app waits 25 seconds for you. After that it is told to ask again when you have decided. The request itself stays valid for 15 minutes.

What you do yourself in the dashboard asks "are you sure?" instead.

### Full control of one machine

If you want no questions at all on an SSH server or a Windows computer, open it and turn on **Full control for AI apps**. For a Windows computer you can also
choose **Full control** in the list under **Permissions for AI apps**. It is off for every machine
until you do, and it asks you to read and confirm a warning first. While it is on, apps may do everything on that machine without approval:
any command, on a server also as root, every file, services, software, restart and shutdown.

**This is a real risk.** Nobody checks a command before it runs. An app can make a mistake, and text in a file, log or web page can mislead it.
Use it only where you can lose everything and restore it, and keep a recent backup somewhere else.

- Only a signed-in administrator can turn it on. An app, an API key or the Operator role cannot.
- A red *Full control* badge shows it in the list and on the server's page. The history marks what ran without the usual approval.
- Turning it off works at once: one click, no question.
- These limits stay: kinds of operations you turned off for everyone, limits under **Apps and keys**, read-only keys, and the fingerprint check.
  To give full control to one app only, limit the others there.
- The file and process tools still refuse a few things that end badly, such as deleting `/etc` or the hub's own connection. A free command can do them.
- Copies of a machine start without it, and it turns itself off when you change the address, port or account. A backup of the hub keeps it.
- On a Windows computer, apps can do what the account of the SSH connection may do. With an administrator account that is everything.
- For root on a server, choose how: see [sudo](SSH-MANAGER.md#sudo).

## Compact, Full and Custom Mode

| Mode | An app sees |
|---|---|
| **Compact** (the default) | A few grouped tools per service, such as `ssh_files` or `esxi_vm`, and chooses an *action* |
| **Full** | One tool for each operation, such as `ssh_read_file` |
| **Custom** | The tools you tick, grouped or single |

Permissions, approvals and Allow MCP Access are the same in every mode: a mode only changes what is shown. A long list of tools costs an AI app attention and
money in every conversation ([measured](PERFORMANCE.md#devices-esxi-and-synology)), so stay with Compact unless an app has trouble with it.

**Settings, Tools for AI apps** sets the mode for all services. Each service can have its own in its tab **Settings**, and one app under **Apps and keys**.
Connected apps are told about a change. Nothing has to be restarted.

## Work over several devices

**Native Services, Infrastructure** has tools that use several devices in one call: an overview and a check of all of them, the state of backups, copying a file from any device to
any other, packing folders and Compose files of a server to a NAS, and a new server on the ESXi host with the most free memory. Every part follows the
permissions of its device, and a device without MCP access stays out. Files pass through the hub in small pieces and are compared afterwards.


## Connect ChatGPT, Hermes and others

The tools appear at the hub's normal addresses. Nothing separate has to be connected.

**ChatGPT** needs a public https address ([how](../README.md#your-own-https-address)) and signs in with OAuth.
In ChatGPT's settings add a connector with the address `https://your-address/mcp`, sign in to the hub and approve.
**Hermes Agent** and most others use a key: create one under **API Keys**, then copy the finished configuration from **Groups and Endpoints, Connect a client**.

Apps that are connected already may need to read their tool list again after you turn a manager on. In ChatGPT that is *Refresh* on the connector.

Good first sentences: "List my servers and tell me if any disk is nearly full." "Which Windows services failed today?"

To give an app only these tools, make an endpoint with only these services in it, and a key for that endpoint.

## Passwords and keys

- They are stored encrypted (XChaCha20-Poly1305). The master key is not in the database.
- Nobody can read them again: not the dashboard, not an app, not an export.
- **Settings, Credentials** lists what is stored and which machine uses it. Give one a new password or key there and every machine that uses it has it.
- **Duplicate without secrets** copies a machine without its password.

## History

**Command History** records who did what, where, how long it took and how it ended. File contents and command output are never stored, and
secrets are removed. What apps look at is recorded too; what you only look at in the dashboard is not.
Entries are kept for 90 days (Settings).

## Backup and restore

A normal backup of the hub (**Backup and Restore**) holds the devices, who may use them, groups, permissions, confirmed fingerprints, prepared commands and the
encrypted credentials. Set a passphrase: without it the backup can only be opened on the same hub.
Installation images are not in it, because of their size.
After restoring on another computer, everything connects as before. *This computer* in the Windows Manager then means the new one, if that runs Windows.

## Speed

One connection per machine stays open and is shared, and so does a PowerShell session on Windows. The first request pays for connecting; later ones do not.
Measured numbers: [Performance](PERFORMANCE.md#ssh-manager-and-windows-manager).

A command that may have run already is never sent again after a lost connection. The answer then says that the result is not known.

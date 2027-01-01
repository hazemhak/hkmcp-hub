# Synology NAS

The hub looks after Synology devices with DSM 7 and 6.2: storage and health, files, containers, backups, users, network, cameras, Drive, Photos and Download Station.
It uses the same web interface as DSM itself. No SSH and no extra package is needed.

What was tried and what was not is in [TASKS.md](../TASKS.md#tested). Tried so far: a stand-in built from the function list of a real NAS, not a real device.

## Add a NAS

1. Make an account for the hub in DSM: **Control Panel, User & Group, Create**. Storage, system, packages and containers are only open to members of the group *administrators*.
   Without it the hub still works with files and the apps the account may use.
2. In the hub: **Services Library**, **Synology NAS**, **Add Service**. Or **Native Services, Synology NAS, Devices, Add Synology NAS**.
3. Enter the address, the account and the password. The port is 5001 (https). Then **Test Connection**.
4. With a certificate that no public authority signed, the hub shows the fingerprint and sends no password yet. Compare it with the one in the browser, then trust it.
5. The account uses 2-factor authentication? Save, then enter a code of the authenticator app once. The NAS then knows the hub.
6. Choose the permissions. A new NAS starts with **Monitoring**, which only looks.
7. **Allow MCP Access** lets AI apps use it. It is off at the start. See [Which devices AI apps may use](MANAGERS.md#which-devices-ai-apps-may-use).

## What it can do

The hub asks each NAS which functions it has and shows only what fits. There is no way for an app to call an interface the hub has no operation for.

| Area | From Synology's public guides? |
|---|---|
| Files, search, compress, extract, links to share | Yes |
| Download Station | Yes |
| Cameras, recordings | Yes, for what it shows; events and storage partly |
| System, load, disks, SMART, volumes, users, packages | No |
| Containers and Compose projects | No |
| Hyper Backup, snapshots | No |
| Reverse proxy, certificates, network | No |
| Synology Drive, Synology Photos | No |

"No" means that Synology does not describe it. The hub uses it the way DSM's own pages do. **An update of DSM can change or break it.** The switch
**Functions without a public guide** in the settings of the device turns all of these off.

## Limits that are always there

- **Files** of apps with the *Operator* profile stay inside the **Allowed folders**. The place on the disk that the NAS reports counts, so a link does not lead out. `..` is refused.
- **Compose files are checked** before the NAS gets them, and again before an app starts a project. Privileged mode, the network of the NAS, devices, the Docker socket, system folders and folders outside the
  allowed ones are refused. **Containers with full rights** in the device's settings allows them for that NAS.
- **Pictures** of cameras and photos are only given to apps when you turn on **Pictures of cameras and photos for AI apps**.
- **Links to share** always need your approval. They end after 7 days when nothing else is asked for.
- **Secrets** in Compose files and in the settings of containers are taken out of what apps see.
- Deleting a shared folder, a volume or a package is not possible from here.
- Restarting, turning off, deleting, changing users, permissions and the reverse proxy need your approval each time.

## If it does not work

| Sign | What to do |
|---|---|
| *The certificate has changed* | Normal after a new certificate in DSM. Otherwise find out why before you trust it |
| Only files work | The account is not in the group *administrators* |
| *The NAS blocked this address* | Too many wrong passwords. In DSM: Control Panel, Security, Protection, *Allow/Block List* |
| A function is missing | Its package is not installed or not running. Then **Refresh capabilities** on the page of the device |
| Something worked before an update of DSM | Probably one of the functions without a public guide. Please report it with the version of DSM |

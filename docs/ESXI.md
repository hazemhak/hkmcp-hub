# VMware ESXi

The hub looks after standalone ESXi hosts: virtual machines, storage, networks, snapshots, and new machines that install themselves. It speaks
VMware's own API over https. It needs no vCenter, no SSH on the host and no program there, and it never turns SSH on.

What was tried and what was not is in [TASKS.md](../TASKS.md#tested). Tried so far: VMware's own simulator, and the automatic installation of 14 systems in virtual machines outside ESXi. Not yet: a real host.

## Add a host

1. Make an account for the hub on the host: in the ESXi web page **Host, Manage, Security & users, Users, Add user**, then **Host, Actions, Permissions, Add user**.
   *Read-only* is enough to look. For changes and installations it needs *Administrator*.
2. In the hub: **Services Library**, **VMware ESXi**, **Add Service**. Or **Native Services, VMware ESXi, Hosts, Add**.
3. Enter the address, the account and the password, then **Test Connection**. The port is 443.
4. ESXi makes its own certificate, so the hub shows its fingerprint and sends no password yet. Compare it with the one on the host's screen
   (*View support information*) or in the browser. Then trust it. From then on the hub only accepts this certificate.
5. Choose the permissions. A new host starts with **Monitoring**, which only looks.
6. **Allow MCP Access** lets AI apps use it. It is off at the start. See [Which devices AI apps may use](MANAGERS.md#which-devices-ai-apps-may-use).

| | |
|---|---|
| ESXi 6.7 | What this was made for. VMware ended its support in October 2022, so keep the host away from the internet |
| ESXi 7 and 8 | Use the same API |
| Free licence | The API only allows looking. The hub says so on the host's page. It does not go around this |
| Cluster, vMotion, templates | Need vCenter and are not here |

## New machines that install themselves

**VMware ESXi, Hosts**, choose the host, then **Install a system**. Or ask an AI app: "Make an Ubuntu 24.04 server called web with 4 GB memory and Docker."

The work goes on in the background, also when you close the browser. A restart of the hub does not stop an installation that has begun. The hub

1. checks the name, the free space, the memory, the network and the image,
2. copies the image to the host, unless it is there,
3. makes the machine, with a second small disc that answers the questions of the installer,
4. waits until the system has installed itself and turned off,
5. takes out the discs and **deletes the one with the answers**, because it holds the password in the form the installer needs,
6. starts the machine, waits for VMware Tools and SSH, and writes a report.

| System | How | Image |
|---|---|---|
| Ubuntu Server 22.04, 24.04, 26.04, Ubuntu Desktop 24.04 | Autoinstall | The hub downloads it |
| Debian 12, 13 | Preseed | The hub downloads it |
| Rocky Linux and AlmaLinux 8, 9, 10 | Kickstart | The hub downloads it |
| Windows Server 2016 to 2025, Windows 10 | Autounattend | Your own file and licence |
| Cloud images as `.vmdk` on a datastore | cloud-init | Your own file |

- **Windows 11 is missing on purpose.** It wants a TPM, and VMware offers a virtual one only with vCenter. The hub does not trick the setup.
- A host only knows systems of its time. On ESXi 6.7 the hub uses the closest type it offers, which VMware may not support for very new systems.
- The installation needs internet in the new machine for packages.
- **The password**: choose a stored one, or the hub makes one and stores it under **Settings, Credentials**. It is never in an answer to an app.
- **Images**: official ones come over https from the maker's site and count only with the SHA-256 from there. Signatures (GPG) are not checked. Your own are added in the tab **OS Image Library**.
- **Deployment Profiles** keep values you use often. Only an administrator can put a script or a product key in one; an app can name a profile, but not read either.
- **Add it to the hub** registers the new machine in the SSH or Windows Manager, with the fingerprint the hub sees first and **without** AI access.

## The screen of a machine

See and use the screen of a virtual machine in the dashboard, on a computer or a phone. It is VMware's own console, so it also works while a
system installs itself, before it has a network, and nothing has to be installed in the machine.

1. Open the host, **Overview**, and turn on **Screens of the virtual machines**. It is off for every host at first
2. Under **Virtual machines**, open the menu of a machine that is on and choose **Screen**

| On the page | |
|---|---|
| Phone | Tap to click, tap with two fingers for the right button, drag with two fingers to scroll. The keyboard button opens the phone's keyboard |
| **⋯** Extra keys | Ctrl, Alt and Shift for the next key, Esc, Tab, arrows and, under **More keys**, Ctrl+Alt+Del, Alt+Tab, F1 and others |
| Real size | Shows a part of the screen sharply. **Move the picture** moves it with the finger or the mouse |
| **Only watch** | Your mouse and keyboard do nothing there |

- **Only administrators** can turn it on and use it. AI apps have no tool for it. The history of the host and the audit log say who opened which screen and when. What is typed or shown is not recorded
- Everybody who looks at the same machine shares one screen, also with the ESXi page
- The account of the host needs the privilege *Virtual machine, Interaction, Console interaction*
- Letters are typed as on an English (US) keyboard. If the system inside uses another layout, other letters can appear, as in VMware's own console. Copying and pasting between the two is not possible
- A reverse proxy in front of the hub must pass WebSockets on. Cloudflare Tunnel and Tailscale do

## Backups of machines

**Back up to a NAS** copies all disks and the settings of a machine to a folder on a [Synology NAS](SYNOLOGY.md) with VMware's own export. A running machine is copied from a
snapshot that is removed afterwards. Each piece has a checksum. **Restore** always makes a new machine and never touches the old one.

- **A snapshot is not a backup.** It lies on the same disks, and it grows with every change.
- Restore one now and then to see that it works.
- Programs such as databases are in the state of a power cut, unless VMware Tools could bring them to rest first.

## Files

Paths look like `[datastore1] iso/ubuntu.iso`. With the *Operator* profile, apps only reach the **Allowed folders** of the host. Disks and settings of machines
cannot be overwritten as files, and apps cannot copy them as files either, because the disk of a running machine would be torn.

## If it does not work

| Sign | What to do |
|---|---|
| *The certificate has changed* | Normal after the host was installed again or got a new certificate. Otherwise find out why before you trust it |
| *The licence does not allow changes* | The host has the free licence |
| Signing in fails although the password is right | ESXi locks an account for 15 minutes after several wrong tries. The hub stops trying by itself |
| An installation stops moving | Open the machine's [screen](#the-screen-of-a-machine). The installer shows there what it is missing, mostly a network |
| *The connection did not open* on the page of a screen | A proxy between you and the hub does not pass WebSockets on |
| The new system does not answer over SSH | The hub may be in another network. The report says what it saw |

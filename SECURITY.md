# Security

## Report a problem

Tell the person who runs this hub, or open a private security advisory in the repository. Do not post details in public first.

## What is protected

| | |
|---|---|
| Passwords | Argon2id (19 MiB, 2 passes). At least 10 characters |
| Two-factor sign-in | Optional per user (TOTP). A code works once |
| First start | Needs a one-time code from the log or data folder, so a stranger on your network cannot claim the hub |
| Sessions | Random, stored as a hash, `HttpOnly`, `SameSite`, `Secure` under HTTPS. Changes need a CSRF token |
| API keys and OAuth tokens | Shown once, stored as a hash, can expire and be revoked at once. OAuth uses PKCE and single-use refresh tokens. Reuse of an old one disconnects the app |
| Credentials for servers | Encrypted with XChaCha20-Poly1305. They never go back to the browser |
| Master key | In `master.key`, next to the database but never in it or in a backup without its own encryption. Or in `HKMCP_MASTER_KEY` |
| Backups | Encrypted. With a passphrase they use the age format |
| Logs | Credentials are removed before a line is written |
| Requests to other addresses | Private, loopback and cloud-metadata addresses are refused unless the server has *Allow private network addresses* and the network is on the list. The address is checked after the name is looked up and after every redirect |
| Attempts and load | Limits on sign-ins, requests, waiting requests and request size |
| Updates | Installed only with the signature of the key built into the program. On Linux a small root service replaces the program. It trusts nothing in the hub's data folder and checks the signature and version itself |

## Programs the hub starts

- Only programs on the allowlist run, always as a program with arguments, never through a shell. Shells are refused even when listed.
- An installation shows its source and exact command. The approval is bound to it: if anything changes, it must be approved again. Versions are pinned, and Docker images are pinned to their digest.
- Each program gets a clean environment with only its own variables. The hub's key and other servers' credentials are not in it.
- `docker run` accepts a short list of options. Privileged mode, the host network, system folders and the Docker socket are refused.
- On Linux (kernel 5.13 or newer) programs cannot open the hub's data folder, so the master key, the database, backups and other servers' folders stay out of reach. This uses Landlock.
- On Linux the service runs as the user `hkmcp` without extra rights, and the system is read-only to it. On Windows it uses a virtual service account, and on macOS the hidden account `_hkmcp`.

## SSH Manager and Windows Manager

- **Only machines an administrator added.** An app names one of them. It can never give an address of its own.
- **Fingerprints.** The hub sends no password and proves no key before an administrator has confirmed the server's fingerprint. If it changes, connecting stops.
- **Permissions are a list of what is allowed**, checked in the hub on every call. New machines allow looking only. Commands are not searched for "dangerous" words, because that does not work: who may run commands may do what the account may do.
- **Approvals** are bound to the operation, the machine, the values and the app. They count once and expire. Only a signed-in administrator decides, and no tool or API key can.
- **Full control** of an SSH server or a Windows computer is the one exception, off by default. A signed-in administrator can turn it on for one machine after a warning. Apps then need no approval there, not even as root.
- **Terminals** are for signed-in administrators in the dashboard only. No tool or API key reaches them, and nobody sees another person's. A socket opens only with the token of the hub's own page. Terminals end when the server is turned off or the account loses its role. The hub keeps the last 1 MB of output in memory, never on disk, and the history notes the time, not the text.
- **Files** stay inside the allowed folders, also through links: the server's own answer for the real path counts.
- **Values never become commands.** They travel as data. Passwords never appear on a command line, sudo's included.
- **Agent and port forwarding** are never requested.
- **What a machine answers is data.** The tools say so to the app, but an AI app can still be misled by text in a log or file. Approvals are the protection.
- **The history** holds operations with their values, but no file contents, no output and no secrets.

Not protected: a machine you allow an *Administrator* profile on is as open to the app as the account you gave the hub.
The limit for an *app* goes by its own name; give apps you do not trust their own key. Whoever controls the hub's computer can use its stored credentials.

## Access of AI apps to devices, ESXi and Synology

- **A device is closed until an administrator opens it.** The hub checks this on every call, in every mode, for single tools, grouped tools, lists of commands and work over several devices, and again right before it talks to the device. Closing ends running work. No tool and no API key can open one.
- **Full, Compact and Custom Mode only change what is shown.** The check of a call is the same code.
- **Remote Desktop** is off for each Windows computer until an administrator turns it on, and only administrators can use it. There is no tool for AI apps. It means full control of the computer as the chosen account, so protect the accounts of administrators with a second factor. The hub is the Remote Desktop client: the Windows password stays in the hub, encrypted with its key, and never goes to the browser. The connection runs inside SSH, whose host key was checked, and only with Network Level Authentication, which does not hand the password to a computer that cannot prove itself. The certificate of Remote Desktop itself is not checked, because Windows makes it up for itself. A socket opens only with the token of the hub's own page, ends within 20 seconds after the administrator lost the role, and each connection is in the audit log and the history of the computer. What is typed and copied is not recorded.
- **Screens of virtual machines** are off for each ESXi host until an administrator allows them, and only administrators can use them. There is no tool for AI apps. The hub asks the host for a ticket that counts once, opens the connection itself with the confirmed certificate, and passes only the data on: neither the ticket nor the password reaches the browser, a log or an answer. Each opening is in the history and the audit log. Turning the switch or the host off, or signing out, ends open screens.
- **Certificates** of ESXi and Synology are checked. One that no public authority signed has to be confirmed by its SHA-256 fingerprint before the password is sent, and then only that one counts. There is no switch to ignore them.
- **Only written operations.** The hub has a fixed list. An app cannot send a request of its own to VMware's or Synology's interface.
- **Sessions and passwords** never appear in answers, errors, logs or the history. The sign-in cookie or session id is taken out of addresses before an error is shown.
- **Folders**: apps with the Operator profile stay inside the allowed folders, also through links as far as the NAS reports them. Anything with `..` is refused.
- **Compose files** are read by the hub before the NAS gets them, and again before an app starts a project. Privileged containers, the NAS's own network, devices, the Docker socket and folders outside the allowed ones are refused. What a variable decides counts as not allowed.
- **Installation discs** hold the password in the form the installer needs, for Windows in readable form. They lie on the host's datastore while the system installs, and are deleted afterwards. If that fails, the report says so.
- **Images** are checked against the SHA-256 from the maker's own site over https. Signatures with GPG are not checked.
- **Nothing that cannot be undone without you.** Deleting, going back to a snapshot, restoring, restarting a host, new machines, users, permissions and Compose projects always need approval and cannot be set to run without.
- **Unclear results are not repeated.** When an answer is lost, the hub says so instead of sending a change again.

Not protected: an app with free commands on one device reaches from there what that device reaches. Functions of Synology without a public guide can behave differently after an update of DSM.

## Computer Use Manager

- **Pairing** needs a code that an administrator makes. It works once, for 10 minutes, and guesses are limited. The computer then gets a token of its own.
  The hub keeps only its hash, and Windows encrypts it on the computer for the signed-in person. *Take access away* ends it at once.
- **Encrypted only.** Agents and hub refuse each other without `https`, except on the hub's own computer. A certificate of the hub's own is accepted only by its fingerprint, which a person compares.
- **The computer connects to the hub**, never the other way round. The agent opens no port.
- **Two sets of switches**, in the dashboard and at the computer. Both have to allow an action. The agent checks again which program is in front before every click and key.
- **No command windows.** Command Prompt, PowerShell, script hosts, Registry Editor, Task Manager and their shortcuts are blocked unless an administrator allows them for that computer. There is no tool that runs a command.
- **A person comes first.** Ctrl+Alt+F12, the icon next to the clock and the dashboard stop everything. No app can undo a stop. A frame on the screen shows that an app works, and the agent waits while somebody uses the mouse or keyboard.
- **Windows' own borders stay.** No access to what the locked screen shows, administrator prompts and programs with administrator rights.
- **Nothing happens twice.** Work ends when the connection breaks. The hub never sends a request again, and the agent refuses one it has already seen.
- **Passwords** in fields that Windows or the page marks as such are never read. They can still be seen in pictures if the program shows them.
- **The history** has the actions, but only the length of typed text. Pictures are never stored.
- **Live view and manual control** are for operators and administrators, from the hub's own page only. Each start is in the history.
- **Updates of the agent** are installed only with the right signature and a newer version.

### Remote unlock

Off until an administrator of the hub and a person at the computer both turn it on. It adds a credential provider to Windows' sign-in screen,
the documented way for programs to offer a sign-in.

- **The password** is stored on that computer only, encrypted by Windows, in a place that only Windows itself and administrators can open. It never goes to the hub, a log or an AI app.
- **Each unlock needs a fresh signature of the hub.** The sign-in screen makes a random number, the hub signs it with a key for that computer alone, and the add-on checks it. A program on the computer, or a recorded request, cannot unlock it.
- **One wrong try and it is over.** When Windows refuses the password, it is deleted.
- **AI apps** need an approval each time, unless you turn that off for the computer. An emergency stop locks at once, and no app can unlock after it.
- **The normal ways to sign in stay.** The add-on shows nothing until the hub has signed, and Windows does not load it in safe mode.

What it costs:

- **Whoever controls the hub can unlock the computer**, and use it through the agent. Protect the hub with two-factor sign-in.
- **Whoever stands at the computer** can use it while it is unlocked. Do not turn this on where others pass by. This also holds
  for a desktop that you used over Remote Desktop: unlocking shows it on the computer's own screen.
- **An administrator of the computer can recover the password.** Windows has no place that is hidden from them.

### Sign-in from the hub

The same add-on, the same signatures and the same limits as [remote unlock](#remote-unlock), for the accounts that an administrator added at the computer.
Off until then. What is different:

- **A Windows service named HKCUA** runs as the system, from `C:\Program Files\HKCUA`, where only administrators can write. It opens one connection
  to the hub and listens on no port. It does nothing but sign in, lock, start the agent in the account it signed in, and install signed updates. It is
  there only while accounts are set up.
- **Each signature is for one account.** The hub signs the computer, the account and a fresh random number together.
- **The service has its own copy of the computer's token**, encrypted, readable only for Windows itself and administrators. Taking the computer's access away in the hub ends it
  and deletes the stored passwords.
- **Whoever controls the hub can use every account that you add**, also while nobody is there. Do not add an administrator's account when
  an ordinary one is enough.

### Chat at the computer

Nothing of it runs until somebody at the computer chooses an AI provider in the agent.

- **Keys and the ChatGPT sign-in** are stored on that computer only, encrypted by Windows for the signed-in person. The hub never gets them. A program of the same person could still ask Windows to decrypt them.
- **Keys go only over `https`**. Plain `http` is accepted only for addresses on your own network.
- **The person at the computer is the only one who gives orders.** Neither the hub nor an app can write in the chat.
- **The dashboard's permissions and approvals do not apply to it.** The switches of the agent, the fixed list of blocked command windows and system tools, the frame on the screen and Ctrl+Alt+F12 do. A box at the computer asks before sensitive actions, unless you change that.
- **The provider sees** what you write and say, and the texts and pictures of the screen that the task needs. OpenAI is asked not to store them. For the rest, the provider's own terms apply.
- **Text on the screen can mislead the model**, as with every AI app. The model is told that it is data, which is no guarantee. Choose *everything it does* for work with pages and mails you do not trust.

## Tailscale and Cloudflare Tunnel

- **The hub itself has no root rights.** A small root service, `hkmcp-hub-access`, carries out a fixed list of actions, such as *install Tailscale* or *stop the tunnel*. It never takes a command, a file name or another program, checks every value again, and uses no shell. It starts when it is needed and ends after two minutes.
- **MCP servers cannot use it.** A request needs a key from the hub's data folder, which Landlock keeps from them. On kernels older than 5.13 Landlock does not exist, so there a local MCP server could read it. To turn the service off: `sudo systemctl mask --now hkmcp-hub-access.socket`.
- **Packages** come from the makers' own sources for Ubuntu, signed with their keys.
- **Keys** of Tailscale and Cloudflare are stored encrypted, never shown again and never logged. The token of the tunnel is in a file that only root can read. The tunnel runs as a user of its own.
- **Visitors** through both keep their real addresses for the sign-in limit, the allowed addresses and the audit log. An address they invent in a header is not believed.
- **Opening the hub to the internet** asks first and suggests two-factor sign-in.

## Read-only access

It is an explicit list. A read-only key, user or endpoint can call only the tools that an administrator confirmed.
What a tool says about itself does not matter, and a changed tool loses its confirmation.

## What is not protected

- **An AI app on a computer can do harm** within what you allow: send a mail, delete a file, buy something. Text in a web page or a mail can mislead it. Allow only the programs it needs, and let it ask you for what matters.
- **An allowed program can start other programs**, for example the address bar of File Explorer. The agent does not control what comes up when it is a blocked one, but it cannot prevent the start.
Please read this part.

- **An MCP server you install is software you trust.** It runs with the rights of the `hkmcp` user. It cannot change the system, but
  it can use the network and read other files that this user can read. **On Windows, macOS and Linux before 5.13 that includes the hub's own data
  folder.** Run software you do not trust with Docker, or on another machine.
- **An administrator controls the machine's `hkmcp` account**, because they choose what runs. Give that role to few people.
  The rules for programs prevent mistakes and simple attacks, not a determined administrator.
- **Tool answers are passed on as they are.** A server can return text that tries to mislead an assistant. The hub does not judge content.
- **HTTP without HTTPS can be read on your network.** Use HTTPS when others share the network.
- The hub's confirmation of read-only tools is a person's judgement. It cannot be checked automatically.
- TLS uses the *ring* library, which has no post-quantum key exchange yet.

## Good practice

1. Turn on two-factor sign-in for administrators.
2. Make a key per client, limited to one endpoint, with an expiry date.
3. Give assistants a read-only endpoint unless they need more.
4. Do not expose port 8030 to the internet. Use a reverse proxy with HTTPS.
5. Set a backup passphrase and keep it somewhere else.

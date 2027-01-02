# Computer Use Manager

AI apps such as ChatGPT, Claude and Hermes see and use your Windows 10 and 11 computers through the hub: programs, windows, mouse, keyboard,
Chrome and Edge. You decide what is allowed, watch live, take over, and stop everything with one key.

On each computer runs a small program, **HK Computer Use Agent (HKCUA)**. It connects to the hub by itself, so nothing has to be opened in
its firewall or router. The hub needs no screen and can run on a server. The agent needs no Python, Node.js, Docker or AI model.
If you like, you can also [chat or talk with it at the computer](#chat-and-talk-without-a-hub), with an AI model of your choice, with or without a hub.

The agent is for **64-bit Windows 11, and Windows 10 from version 2004**. It is a different thing from the [Windows Manager](WINDOWS-MANAGER.md), which looks after a
computer (services, updates, files, PowerShell) without touching its screen.

## Add a computer

First: the hub needs an `https` address that the computer can reach, because the agent sends its token over nothing else. The one exception
is an agent on the hub's own computer. Ways to get one: [your own https address](../README.md#your-own-https-address),
[Tailscale or Cloudflare](SECURE-ACCESS.md), or the hub's own certificate under **Settings, Network**.

1. In the dashboard open **Native Services, Computer Use Manager** and press **Turn on**.
2. On the Windows computer open the same page, tab **Agent Downloads**, and run `HKCUA-Setup-x64.exe`. Windows may say that it does not
   know the publisher, because the program carries no paid certificate: **More info, Run anyway**.
3. The window of the agent opens. In the dashboard press **Add a computer**.
4. Enter the hub address and the code. A code works once and for 10 minutes.
5. Press **Connect**. The computer appears in the dashboard within seconds.
6. Look at the tab **Permissions**. A new computer allows everything except command windows, and asks you before an app reads the clipboard,
   runs a script in a web page, or ends a program by force.

With the hub's own certificate, the agent shows a fingerprint. Accept it only when the dashboard shows the same one next to the code.

**Behind a reverse proxy** the proxy has to pass on WebSockets. On a Synology: **Control Panel, Login Portal, Advanced, Reverse Proxy**,
edit the entry, tab **Custom Header**, **Create, WebSocket**. nginx and Caddy: see
[Configuration](../CONFIGURATION.md#https). If the agent says that the hub does not answer as expected, this is usually the reason.

| File | For |
|---|---|
| `HKCUA-Setup-x64.exe` | Installs for you alone, without administrator rights. Start menu, and optionally start with Windows |
| `HKCUA-Portable-x64.zip` | Unpack anywhere. Settings stay in `HKCUA-data` beside it |
| `HKCUA.exe` | The program itself |
| `SHA256SUMS.txt` | Checksums |

Without a window: `HKCUA.exe --tray --hub https://hub.example.com --code <code> --name "Office PC"`, with `--fingerprint <SHA-256>` for the
hub's own certificate. `HKCUA.exe --quit` ends it.

## Connect an AI app

Nothing special: the tools are at the same MCP address as everything else. An app that was connected before you turned the manager on may
need a refresh of its tool list. In ChatGPT: the connector's page, **Refresh**.

| Tool | |
|---|---|
| `computer_list` | The computers and how they are |
| `computer_state` | Windows and their buttons, fields and texts, as short text with a mark (`e12`) for each |
| `computer_execute` | Many actions in one call |
| `computer_screenshot` | A picture of the screen, a window or a part. The same picture is not sent twice |
| `computer_workflow` | Save and run lists of actions |
| `computer_control` | Pause and resume, lock and unlock, sign in an account |
| `computer_stop` | End running work |

These are the tools of **Compact Mode**. **Full Mode** adds ten for single actions, such as `computer_click`. Most apps work better without them. [More about the modes](MANAGERS.md#compact-full-and-custom-mode)

A new computer is closed to AI apps until you turn on [Allow MCP Access](MANAGERS.md#which-devices-ai-apps-may-use) for it.

### Why it is fast

The app sends a whole task at once, and the agent does it on the computer without asking the AI in between:

```json
{
  "computer_id": "Office PC",
  "actions": [
    {"action": "open_app", "name": "notepad"},
    {"action": "type", "text": "Hello, مرحبا"},
    {"action": "key", "keys": "ctrl+s"},
    {"action": "wait_for_window", "title": "Save as"},
    {"action": "type", "target": {"name": "File name", "role": "edit"}, "text": "hello.txt", "clear": true, "enter": true},
    {"action": "if", "test": {"window": "Confirm Save As"}, "then": [{"action": "click", "target": "Yes"}]}
  ],
  "return_state": "final"
}
```

- It finds buttons and fields by name through Windows' own interface for screen readers (UI Automation), and remembers them.
- It waits for windows, texts and pages to appear instead of waiting a fixed time.
- After typing it checks that the text is there. An element that Windows has replaced in the meantime is looked up again.
- The answer is a few words of text. Pictures are sent only when asked for.

| `mode` | |
|---|---|
| `auto` | Web pages opened with `browser_open` directly, everything else through Windows. The usual choice |
| `native` | Only through Windows, also in a browser |
| `browser` | Only the page opened with `browser_open` |
| `vision` | Only positions in a picture, `{"x": 200, "y": 90}`, for games and drawings without readable parts |
| `workflow` | A saved workflow |

Every action also takes `if`, `timeout_ms`, `optional` and `retries`. `repeat` runs steps several times.

### Chrome and Edge

`browser_open` starts Chrome or Edge in a window of its own with its own profile. There the agent reads and fills pages directly, which is
the fastest way. You can sign in to websites in that window once; it stays signed in. It does not touch your normal browser profile.
In your normal browser windows apps can work too, but through Windows and the mouse, like in any other program.

## Permissions

For each computer, in the tab **Permissions**:

- **What apps may do**: see the screen, mouse and keyboard, programs, clipboard, browser. The same switches are in the window of the agent.
  Both have to be on.
- **Which programs**: only some, or all except some. The check is made for every click and every key, by the program that is really in front.
- **Command windows and system tools** (Command Prompt, PowerShell, Terminal, Registry Editor, Task Manager and similar) are off. Also the
  keys that lead to them, such as Win+R. For commands use the Windows Manager.
- **When to ask you first**: for sensitive actions, always, or never. You approve on the Overview page. One yes counts for one request.

Limits for single apps, keys and endpoints work as for [every other server](../CONFIGURATION.md#endpoints-users-and-keys).

## Keep control

- **Ctrl+Alt+F12 on the computer stops everything at once.** After that, only a person can let the work go on: in the menu of the icon next
  to the clock, or in the dashboard. No app can.
- **Emergency stop** and **Stop all computers** in the dashboard do the same.
- A frame around the screen shows that an app is working, and the icon next to the clock changes.
- When somebody uses the mouse or keyboard, the agent waits until they have been quiet for 2 seconds. You can turn this off.
- When the connection breaks, work ends and pressed keys are let go. Nothing is repeated when it comes back.
- **Activity History** shows every request with its values. Typed text is shown by its length only, never the text itself.

**Live Desktop Control** shows the screen in the browser. Only parts that change are sent. **Take control** gives you mouse and keyboard;
apps wait until you give control back. For text in another language use the text box below the picture. Choose *Low Bandwidth* on a slow
connection, and *High Quality* to read small text.

**Zoom** with two fingers, with Ctrl and the mouse wheel, or with the buttons above the picture. Drag the picture to move it. While you control the
computer, a finger and the mouse belong to that computer: move the picture with two fingers, or hold the mouse at the edge of the picture. Ctrl and
the wheel then go to the program there, so use the buttons. The percentage shows the whole screen again.

## Remote unlock

A locked computer can be unlocked from the dashboard, and by AI apps when you allow it. It is off until you turn it on in two places.

1. In the dashboard: **Permissions**, choose the computer, turn on **Unlock and sign in from the hub**, and save.
2. At the computer: open HKCUA, press **Turn on…** next to **Remote unlock**, agree to administrator rights, and enter the password of
   your Windows account. The password, not the PIN. For a Microsoft account it is the password of that account.

Then a locked computer has a button **Unlock** in the dashboard. AI apps use `computer_control` with the action `unlock`, and you approve
each time under **Pending approvals**. You can turn that question off for a computer.

- **It locks again** after 3 minutes without work, or the time that you set, and at once after an emergency stop. Only when it was unlocked from the hub.
- **The password stays on that computer**, encrypted. The hub never has it. Every try is in **Activity History**.
- **When you change your Windows password**, the next unlock fails once. The old password is then deleted and never tried again, so your
  account is not locked. Enter the new one in the window of the agent.
- **After you close Remote Desktop** your programs run on without a screen. Unlocking brings them to the computer's own screen, where people
  near it can see them until it locks again.
- **After an update of the agent** its window may ask you to turn remote unlock on again. Press **Turn on…** and enter the password once more.
- **Signing in by hand stays as it was**: password, PIN, fingerprint and face.
- **To turn it off**, press **Turn off…** in the window of the agent. That deletes the password and removes the add-on from the sign-in screen.
  Removing the agent does it too.

It needs a computer that is **awake**, with you **still signed in**. After a restart or after signing out, use [sign-in from the hub](#sign-in-from-the-hub). It does not work while the computer
sleeps, or while somebody is connected to it over Remote Desktop. An account without a password cannot be unlocked this way, and computers with an ARM
processor cannot load the add-on. Where Windows asks for Ctrl+Alt+Del before signing in, as Windows Server and some company computers do,
it does not work either. Set Windows to keep the computer awake: **Settings, System, Power**.

While it is unlocked, anybody near the screen can use the computer. Read [what it means for security](../SECURITY.md#remote-unlock) first.

## Sign-in from the hub

The hub can also sign in when **nobody is signed in**, for example after a restart, and with **any account of the computer that you choose**.
One setup covers all of them. It is off until you turn it on in two places. It needs version 0.16 in the hub and on the computer.

1. In the dashboard: **Permissions**, choose the computer, turn on **Unlock and sign in from the hub**, and save.
2. At the computer, with an account that is connected to the hub: open HKCUA, press **Accounts…** next to **Sign-in from the hub**, then
   **Add an account, or enter a new password…**. Agree to administrator rights, and enter the name and the Windows password of the account.
   The password, not the PIN. Repeat it for each account.

From then on a small Windows service starts with the computer and connects to the hub, also at the sign-in screen. The dashboard shows
**Nobody is signed in** with a button to sign an account in. AI apps see the names in `computer_list` as `can_sign_in`, and use
`computer_control` with the action `sign_in` and the `account`. You approve each time, unless you turned that off for the computer.

- **The agent starts by itself** in the account that was signed in. Nothing has to be set up in the other accounts.
- **It locks again** after the time without work, as with remote unlock. The programs run on behind the lock.
- **Another account** can be signed in when the screen is locked. The first one stays signed in, as with *Switch user* in Windows. An open
  desktop is never taken away: lock it first.
- **The first sign-in of a new account** takes a minute or two, because Windows prepares its desktop.
- **The passwords stay on that computer**, encrypted. When Windows refuses one, it is deleted and never tried again. Enter the new one in the same place.
- **To turn it off**, press **Accounts…** and choose **Turn off and remove all**. That deletes the passwords and the service. Removing the
  agent, or taking its access away in the hub, deletes the passwords too.

The computer has to be **on, awake and connected to the network**. A BitLocker PIN or a start-up password comes before Windows and has to be typed
there. Wi-Fi has to connect before somebody signs in; a cable is safer. Accounts without a password, computers with an ARM processor, and computers
that ask for Ctrl+Alt+Del before signing in cannot use it. When the hub has a certificate of your own authority, install that
authority for the whole computer, not only for your account.

Read [what it means for security](../SECURITY.md#sign-in-from-the-hub) first.

## Chat and talk without a hub

The agent can also work on its own. You write or say what you want, an AI model of your choice decides on the steps, and the agent does them.
It needs no hub, and it works beside one: when an app from the hub is busy, the chat waits, and the other way round.

1. Open HKCUA and press **AI models…**, or choose it in the menu of the icon next to the clock.
2. Choose what the chat uses, enter the key or sign in, and press **Save**.
3. Press **Open the chat**. Write, or press **Talk**.

| The chat uses | You need | Understanding your voice |
|---|---|---|
| ChatGPT with my subscription | **Sign in…**, which opens ChatGPT's page in your browser | By Windows |
| OpenAI with an API key | A key from platform.openai.com. OpenAI charges for use | By OpenAI |
| Google Gemini with an API key | A key from aistudio.google.com | By Gemini |
| My own provider (OpenAI-compatible) | The address, the name of a model, and a key if the provider wants one. Also for models on your own network, such as Ollama or LM Studio | By Windows |

A Gemini subscription cannot be used, because Google offers no official way for that. The model has to be able to use tools. One that also
understands pictures can do more.

**Talking** goes in turns: you speak, it works and answers, and then it listens again until you press **End talking**. It does not listen
while it works or speaks, so you cannot interrupt it by voice. Windows recognises only the languages that are installed for its speech recognition,
and Arabic is not among them. For Arabic save an OpenAI or Gemini key, even when the chat uses something else: a saved key is then used for listening.
Answers are read by a voice of Windows. If it has none for the language, Gemini reads them when you saved a key for it. Otherwise they are only shown.

**What it may do**

- The switches under *What apps may do* in the window of the agent count here too. The permissions, blocked programs and approvals in the
  dashboard do not: they are for apps from the hub.
- Command windows and system tools are always out of reach, and a locked computer stays locked.
- Under **AI models…** you choose when a box at the computer asks you first: never, before sensitive actions, or before everything.
- **Stop** in the chat and **Ctrl+Alt+F12** end the work and the listening at once.

**What goes to the provider**: what you write and say, and what the agent reads on the screen for the task, including pictures. If the chat
listens or reads with the key of another provider, that one gets the sound or the answer. The hub sees none of it.
The conversation is not saved and is gone when the agent ends. Read [what it means for security](../SECURITY.md#chat-at-the-computer).

## Workflows

A workflow is a saved list of actions with a name. AI apps save one with `computer_workflow`, or you write it in the tab **Workflows**.
Words like `{{text}}` are filled in when it runs. A workflow has no more rights than its actions: permissions and approvals are checked each time.

## Update

Run the new setup over the old one. Name, pairing and settings stay. If the hub's release was made with a signing key, the dashboard can
also send the update: **Connected Computers**, the menu of the computer, **Update the agent**. The agent installs only a newer version
with the right signature.

## Limits

- **Locked screen, sign-in screen and the Windows administrator prompt** cannot be seen or used. Windows does not allow it, and the agent does not try to
  get around it. Somebody has to be signed in. A locked computer can be unlocked when you set up [remote unlock](#remote-unlock), and accounts can be
  signed in when you set up [sign-in from the hub](#sign-in-from-the-hub). Over Remote Desktop
  the screen locks when you disconnect.
- **Programs that run as administrator** cannot be controlled, unless the agent itself runs as administrator. Better do that part yourself.
- **Programs that draw everything themselves**, such as games and some design programs, offer no names of buttons. There an app has to work with pictures.
- **Frames from another website inside a page**, such as payment forms, are not read directly. The agent uses Windows and the mouse there.
- **Protected films** are black in pictures.
- **An allowed program can start others.** The address bar of File Explorer, for example, can start a command. The agent refuses to
  *control* a command window, but it cannot watch what every allowed program does. For work you do not trust, allow single programs only.
- **Text on the screen can mislead an AI app.** The tools say that it is data and not an instruction, but that is no guarantee. Approvals are the protection.
- Other systems than Windows 10 and 11 on 64-bit Intel and AMD computers are not part of this version.

## Measured speed

[PERFORMANCE.md](PERFORMANCE.md#computer-use-agent) has the numbers. The tab **Performance** shows those of your own computers.

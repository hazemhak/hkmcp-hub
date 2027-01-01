# HK Computer Use Agent: state of the work

For whoever goes on with it, person or AI. The guide for users is [docs/COMPUTER-USE.md](docs/COMPUTER-USE.md), the rules for code are in
[AGENTS.md](AGENTS.md). Last update: 2027-01-01, version 0.16.0, not released.

## Phases

| | State |
|---|---|
| 1. Repository read, backup, branch | Done |
| 2. Protocol (`protocol/`) and hub (`src/computer/`, `src/api/computer.rs`, `migrations/0003_computer.sql`) | Done |
| 3. Agent (`agent/`) | Done |
| 4. Dashboard (`web/src/components/computer/`) | Done, English and Arabic |
| 5. Setup, portable version, checksums, workflows | Done. The release workflow with the agent in it has not run yet |
| 6. Tests and measurements on real Windows | Done, on Windows 11 (ARM64 machine), Server 2022 and 2025, and Windows 10 22H2 |
| 7. Guides | Done |

## How it fits together

- Hub and agent speak MessagePack over a WebSocket that the agent opens: `/api/v1/computers/agent`. `protocol/src/lib.rs` has every message.
  New fields and messages need no new version as long as both sides ignore what they do not know; a test checks that.
- The manager is a server of the kind `native` with the id `native-computer`, so endpoints, keys, read-only access and logs work as for all others.
  Approvals and history use the tables of the SSH and Windows managers with the manager `computer`.
- Threads of the agent: `main` has the message loop, icon, hotkey and frame. `hub` talks to the hub. `work` runs requests one after another.
  `look` answers questions about the state and makes single pictures. `live` streams.
- Remote unlock: `agent/unlock` is the credential provider, a DLL that the agent's program contains (`HKCUA_UNLOCK_DLL` at build time; without it the
  agent says that it cannot unlock). `agent/src/unlock.rs` sets it up with administrator rights and carries messages between it and the hub.
  `src/computer/unlock.rs` checks who may, and signs. `protocol/src/unlock.rs` has what is signed.
- Sign-in from the hub: `agent/src/service.rs`. The same program runs as a Windows service and connects with the same token as a second link, marked
  `Info.service`; the hub keeps it in `Computers::services`, beside `links`. It asks the add-on in the sign-in screen of the computer's own screen for
  one account, and starts the agent there with a `Handover` in its environment. Only the agent of the session in front stays connected
  (`Front` in `HKLM\SOFTWARE\HKCUA\Service`). `src/computer/unlock.rs` has the hub's side.
- Chat: `brain.rs` keeps the settings (`ai.json`, secrets sealed by Windows) and runs the conversation. Its tools put jobs in the same queue as the
  hub's, marked `Job.chat`, so one waits for the other. `ai.rs` speaks to the providers, `account.rs` signs in with ChatGPT, `chat.rs` has the
  two windows, `voice.rs` the microphone and voices, `ears.rs` finds where speech starts and ends. `ai`, `account` and `ears` also build and test on Linux.
- `input.rs` is the only place that sends input. Everything it sends carries a mark, so whatever has none comes from a person. A stop takes the
  same lock, so nothing is sent after it.
- Another system would get an agent of its own that speaks the same protocol. `Info.os`, `Info.features` and `Info.arch` tell the hub what it can do.

## Decisions worth knowing

- **Normal browser windows are not opened to the DevTools protocol.** Chrome refuses it for the default profile, and any program on the computer could then read all its sessions. The agent starts a window with a profile of its own.
- **Resolution, not only quality, goes down** when the connection is slow, and a still picture is refined afterwards.
- **No agent in development builds of the hub.** Only Windows can build it, so `agent-dist/` is filled by the release workflow.
- **The agent cannot unlock anything itself.** The sign-in screen checks the hub's signature over its own random number, so neither a program of the same person nor a replayed message can.
- **Two ways to talk to providers, not three.** OpenAI's Responses for a key and for ChatGPT's subscription, Chat Completions for Gemini and all others.
- **Voice goes in turns**, not through Gemini's Live API. So it works with every provider, and the same rules and approvals hold as for written messages.
- **The subscription of ChatGPT** takes no sound and no OpenAI computer tool, so Windows does the listening and the agent's own tools do the work.
- **The minimum in the setup is Windows build 19041**, Windows 10 version 2004. Older ones cannot leave the agent's frame out of pictures.

## Tests

| | |
|---|---|
| `cargo test -p hkcua-protocol` | Messages, limits of requests |
| `cargo test --features test-tools --test computer` | Hub with a stand-in for the agent (`tests/support/mock_agent.rs`). Runs everywhere |
| `cd web && npx playwright test computers` | Dashboard with the same stand-in |
| `cargo test -p hkcua` | Parts of the agent. Only on Windows |
| `tests/agent.rs` | The real agent, on a real desktop: see the top of the file. `agent/examples/lab.rs` is the program it clicks through |
| `agent/installer/test-install.ps1` | Setup, upgrade, portable version, removal |

All but the first two of those for Windows run in `.github/workflows/agent.yml`, on every push that touches the agent.

## Results

The desktop tests and the setup test pass on the four systems, the one of the chat (`chat_without_a_hub`) too. The numbers are in [docs/PERFORMANCE.md](docs/PERFORMANCE.md#computer-use-agent),
and what was tested and what was not is in [TASKS.md](TASKS.md).

## What the real desktops taught

- The Start menu and the search keep the front for themselves. `win::focus` closes them with Escape first.
- Text fields of Windows 11 (`RichEditD2DPT`, XAML) read late which letter a Unicode key event stands for. `Element::late` finds them, and
  `type_late` types letter by letter.
- Setting the value of a list through UI Automation does not tell the program. The agent clicks the entry.
- Showing the frame and starting to listen for a person's input delays the first input by about 10 ms. Both stay for 2 seconds after a request.
- GitHub's Windows 11 machines show the first-run page of Windows in front. The workflow closes it, and keeps their window of WSL from opening.
- The old agent's window is gone a moment before its process, and Windows keeps the file until then. `--quit` waits for the process.

## Open

- Try it on ordinary Windows 10 and 11 computers: graphics card, several screens, scaling, Remote Desktop
- An update of the agent from the dashboard with a real signed release

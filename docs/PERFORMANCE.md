# Performance

Measured on 2026-12-28 with version 0.1.0 (release build) on a Linux virtual machine with 4 cores. The load generator and the
mock MCP servers ran on the same machine, so they shared its processor with the hub.

| | Target | Measured | |
|---|---|---|---|
| Start until `/health` answers | under 2 s | 11 ms (median) | met |
| Memory when idle, no servers | under 60 MB | 28.7 MB | met |
| Memory with 120 connected servers and 1,428 tools | | 78.6 MB | over 60 MB |
| Added time per call, connection already open | under 5 ms | 0.5 ms (median) | met |
| Servers at once | over 100 | 120 | met |
| Requests at once | 500 | 500 clients, 30,000 requests, none failed | met |

**One call at a time**

| | Median | 95% | 99% |
|---|---|---|---|
| Straight to an HTTP server | 0.42 ms | | |
| The same server through the hub | 0.93 ms | 1.26 ms | 1.43 ms |
| A local program through the hub | 0.73 ms | | 1.11 ms |

**500 clients at once**: 8,521 requests per second; median 57 ms, 95% 87 ms, 99% 100 ms.

- The memory is the hub's own. Local MCP servers are separate programs.
- After 500 clients at once the hub used 352 MB, and still 339 MB 20 seconds later. It uses this memory again but does not give it back quickly.
- Not measured: a Raspberry Pi, Windows, and real servers over the internet.

Measure it yourself:

```
cargo test --release --features test-tools --test bench -- --ignored --nocapture
```

## Devices, ESXi and Synology

Measured on 2027-01-01 with a release build of 0.15.0 on a Linux virtual machine with 4 cores. The devices were a simulator of ESXi and a stand-in for a NAS on the
same machine, so these numbers show what the hub adds. **A real host or NAS, and your network, take longer.**

**What the list of tools costs an AI app.** With all services on and every permission, in characters of JSON. Four characters are very roughly one token.

| Service | Compact | Full | Compact saves |
|---|---|---|---|
| SSH | 9 tools, 11,765 | 41 tools, 21,243 | 45 % |
| Windows | 11 tools, 15,624 | 57 tools, 29,982 | 48 % |
| Computer Use | 7 tools, 6,276 | 17 tools, 11,096 | 43 % |
| VMware ESXi | 12 tools, 22,341 | 65 tools, 43,568 | 49 % |
| Synology NAS | 14 tools, 26,553 | 118 tools, 63,763 | 58 % |
| Infrastructure | 2 tools, 6,423 | 8 tools, 7,463 | 14 % |
| **All** | **55 tools, 88,977** | **306 tools, 177,110** | **50 %** |

Less is shown when a device allows less. Custom Mode can go lower still.

**Requests through MCP**, 50 each

| | Median | 95% |
|---|---|---|
| ESXi: host, machines, datastores | 2 to 3 ms | 4 to 5 ms |
| ESXi: load of the host | 4.2 ms | 5.1 ms |
| Synology: load, disks, containers, a folder | 1 to 2 ms | 2 to 3 ms |
| First request, with sign-in | 15 ms ESXi, 66 ms Synology | |

**The hub itself**

| | |
|---|---|
| Memory when idle, all these services off | 47 MB (0.14.0: 52 MB) |
| Memory after these measurements, one host and one NAS connected | 69 MB |
| Memory while a 4 GB image goes into the library, and from there to the host | 77 MB, 11 MB more than before |
| Time for each of the two | 6 to 7 s, on one machine without a network |
| Processor with both connected and nobody looking | 0.45 % of one core |

## SSH Manager and Windows Manager

Measured on 2026-12-29 with a release build. Hub and server ran on the same machine, so add the delay of your network to each number (a wired
network at home adds about 1 ms, Wi-Fi more). Each number includes the hub's own request, checks and history. The targets are for a wired network.

**Linux** (virtual machine with 4 cores, OpenSSH, 100 runs each)

| | Target | Median | 95% |
|---|---|---|---|
| A command (`hostname`) | under 50 ms | 10 ms | 12 ms |
| Memory use | under 50 ms | 6 ms | 8 ms |
| Processor, memory, disks and uptime together | under 300 ms | 218 ms | 220 ms |
| 50 processes | | 13 ms | 16 ms |
| A folder with 100 files | under 100 ms | 3 ms | 4 ms |
| A text file of 100 KB | | 3 ms | 4 ms |
| Connect, sign in and first command | | 87 ms | 94 ms |
| For comparison: the `ssh` program, new for each command | | 231 ms | 248 ms |

200 ms of the third line are the measurement itself: processor use needs two looks at the counters.
16 commands of 200 ms sent at once took 846 ms, because 4 run at a time.

| The hub itself | |
|---|---|
| Memory with 1 connection | 50 MB |
| Memory with 21 connections | 55 MB |
| Processor with 21 idle connections | 0.15 % of one core |

**Windows** (GitHub's Windows Server 2022 machine with 4 threads, a debug build, 15 runs each, median)

| | Target | Over SSH, PowerShell 7 | Over SSH, PowerShell 5.1 | This computer |
|---|---|---|---|---|
| A command (`hostname`) | under 100 ms | 28 ms | 24 ms | 27 ms |
| `(Get-Service EventLog).Status` | under 100 ms | 19 ms | 17 ms | 17 ms |
| Memory use | under 300 ms | 13 ms | 9 ms | 1 ms |
| Processor, memory, disks and uptime together | under 300 ms | **315 ms** | **314 ms** | 243 ms |
| 50 processes with their processor use | | 330 ms | 342 ms | 212 ms |
| 50 services | | 92 ms | 90 ms | 91 ms |
| A folder with 100 files | under 100 ms | 15 ms | 30 ms | 31 ms |
| Connect, sign in, start PowerShell, first command | | 470 ms | 421 ms | 444 ms |

The combined status over SSH is a little over its target. Most of that time Windows spends on its own processor counters.
The hub used 50 to 56 MB, and 0.05 seconds of processor time or less in 20 idle seconds. Each kept PowerShell session used 93 to 213 MB on the Windows
computer. It is closed after the idle time in the settings.

```
cargo test --release --features test-tools --test native -- --ignored --nocapture speed
cargo test --features test-tools --test windows -- --nocapture speed
```

## Computer use agent

Measured on 2026-12-30 with version 0.11.0 on GitHub's test machines: virtual, without a graphics card, one screen of 1024×768, hub and
agent on the same machine. The hub was a debug build, the agent a release build. The Windows 11 machine has an ARM processor and runs the
x64 program through Windows' translation, so an ordinary Windows 11 computer is probably faster. None of these numbers contains the time that an AI
needs to think, or that a program or website needs to load, except in the second table.

Windows 10 was measured on 2026-12-31 with version 0.11.0 and the change that lets it run there: Enterprise 22H2 in a virtual machine with 4 processor
cores and 8 GB on GitHub's Linux machine. Five runs were made and this is one of the faster ones; in the slowest, typing took twice as long.

Median / 95 %, by the agent's own clock. The tab **Performance** shows the same for your computers.

| | Target | Windows 11 on ARM | Server 2022 | Server 2025 | Windows 10 22H2 |
|---|---|---|---|---|---|
| Mouse and keyboard, one input | under 5 ms | 0.6 / 0.7 ms | 0.4 / 0.6 ms | 0.5 / 0.6 ms | 0.3 / 0.4 ms |
| Find a known element again | under 10 ms | 0.9 / 1.1 ms | 0.7 / 0.8 ms | 0.5 / 0.7 ms | 0.6 / 0.7 ms |
| Find an element for the first time in a window |  | 84.2 / 85.0 ms | 55.5 / 55.5 ms | 40.4 / 41.3 ms | 29.9 / 34.6 ms |
| Picture of the screen | under 20 ms | 9.0 / 14.0 ms | 1.1 / 29.8 ms | 10.1 / 24.7 ms | 0.1 / 23.0 ms |
| Compress it | under 30 ms | 10.2 / 10.8 ms | 6.5 / 7.0 ms | 5.2 / 5.3 ms | 3.8 / 4.3 ms |
| Emergency stop, from the key press to the app's answer | under 100 ms | 15, at most 30 ms | 3, at most 8 ms | 8, at most 10 ms | 10, at most 14 ms |
| Processor at rest | under 1 % | 0.00 % | 0.00 % | 0.00 % | 0.00 % |
| Memory at rest | under 100 MB | 24.6 MB | 12.8 MB | 16.2 MB | 10.6 MB |
| Memory after the work |  | 55.7 MB | 41.8 MB | 44.1 MB | 37.7 MB |
| Added by the hub and the network, per request |  | 1.0 / 1.3 ms | 0.7 / 0.9 ms | 0.5 / 0.6 ms | 0.4 / 0.7 ms |

All targets are met, except by the slowest 5 % of the pictures on the two servers and on Windows 10. These machines draw the screen with the processor.
In an earlier run on the ARM machine the slowest inputs took 9 ms.

| Whole tasks, as the app sees them | Windows 11 on ARM | Server 2022 | Server 2025 | Windows 10 22H2 |
|---|---|---|---|---|
| One click as one request of the app | 9.0 ms | 5.9 ms | 4.3 ms | 4.0 ms |
| The same, with waiting for a quiet screen and the new state | 95.3 ms | 96.4 ms | 90.5 ms | 87.0 ms |
| 100 clicks in one request | 552 ms | 492 ms | 386 ms | 316 ms |
| 1,050 letters typed and checked | 2400 ms | 2109 ms | 1552 ms | 1294 ms |
| A form in Chrome, 14 actions in one request | 778 ms | 733 ms | 856 ms | 836 ms |
| The same in Edge | 759 ms | 812 ms | 761 ms | 815 ms |
| Back after a restart of the hub | 1442 ms | 849 ms | 1074 ms | 983 ms |

- How fast text appears depends on the program. The agent stays at most about 80 letters ahead of it, so that a stop leaves little behind.
  In newer Windows 11 programs such as Notepad it waits for each letter, because they mix up letters that come at once.
- The live view sent about 30 pictures per second with a moving pointer in less than 40 KB per second. A whole new picture needs more.
- Not measured: several screens, 4K, a real graphics card, and the live view over the internet.

```
HKCUA_EXE=…\HKCUA.exe HKCUA_LAB=…\lab.exe cargo test --features test-tools --test agent -- --ignored --nocapture speed
```

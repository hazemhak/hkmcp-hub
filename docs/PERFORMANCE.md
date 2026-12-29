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

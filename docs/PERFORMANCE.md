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

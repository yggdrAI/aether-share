# Architecture

```
 apps      command line      desktop (Linux, Windows)      Android (Java)  
               └──────────────────────┴──────────────────────┘
 engine    engine.rs   one per device: devices, pairing, transfers, settings, history; calls in, events out
 parts     discovery   pair   send   receive   queue   transfer   route   names   store   ticket   proto
 network   iroh: QUIC, TLS 1.3, path choice, hole punching, optional relay        mdns-sd: DNS-SD
```

Everything about networks, safety and files is in `crates/core`. Apps only show state and pass on decisions, so a rule cannot hold on one platform and not on another.

| Part | Job |
|---|---|
| `engine` | The only thing apps talk to |
| `discovery` | Who is nearby. Hints only, never trusted |
| `pair` | Six digits or a one-time secret |
| `send`, `receive` | One transfer over as many connections as it takes |
| `queue` | How many transfers run at once, and in which order |
| `transfer` | State, speed, pause; the shared sending limit |
| `route` | Tells whether data goes locally, over the internet, or through a relay |
| `names` | Turns names from outside into harmless ones |
| `store` | Key, settings, devices, history |

## Decisions
- **iroh instead of own transport code.** Connecting by key, encryption, moving a running connection to a better path, NAT traversal and relays are hard to get right, and it is stable (1.x) and MIT/Apache-2.0. WebRTC, ICE and TURN would do the same job a second time.
- **QUIC only, no TCP.** A network that blocks UDP completely is reached through the relay, which uses HTTPS.
- **Own transfer protocol instead of `iroh-blobs`.** That library keeps files in a store of its own, which means copying multi-gigabyte files before sending and after receiving.
- **One running hash per file** does the work of chunk hashes, file hash and resume data. A file is read once.
- **No list of chunks on disk.** What a partial file contains is measured when it goes on, so a crash cannot leave a wrong record.
- **Partial files lie next to their destination** in `.aether-partial`, so putting them in place is a rename and never a second copy.
- **JSON for control messages**, because they are few and other implementations should be easy to write. File data is binary.

## Memory
At most `streams` chunks of 1 MiB on each side for each transfer, and up to 48 MiB waiting in the connection. File sizes do not matter; an offer costs some hundred bytes for each file.

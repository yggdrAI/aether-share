# Architecture

```
 apps      command line      desktop (Linux, Windows)      Android (Java)  
               └──────────────────────┴──────────────────────┘
 engine    engine.rs   one per device: devices, pairing, transfers, settings, history; calls in, events out
 parts     discovery   pair   send   receive   queue   transfer   route   names   store   ticket   proto   library   update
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
| `library` | The list of received files, and the rules that sort them |
| `update` | Looks for a new version, fetches and verifies it. Installing is left to each app |

## Decisions
- **iroh instead of own transport code.** Connecting by key, encryption, moving a running connection to a better path, NAT traversal and relays are hard to get right, and it is stable (1.x) and MIT/Apache-2.0. WebRTC, ICE and TURN would do the same job a second time.
- **QUIC only, no TCP.** A network that blocks UDP completely is reached through the relay, which uses HTTPS.
- **Own transfer protocol instead of `iroh-blobs`.** That library keeps files in a store of its own, which means copying multi-gigabyte files before sending and after receiving.
- **One running hash per file** does the work of chunk hashes, file hash and resume data. A file is read once.
- **No list of chunks on disk.** What a partial file contains is measured when it goes on, so a crash cannot leave a wrong record.
- **Partial files lie next to their destination** in `.aether-partial`, so putting them in place is a rename and never a second copy.
- **Sorting is a step after the transfer**, not a part of it. A file arrives, is verified and put in its place exactly as without rules; only then a rule may move it. If that fails, the file stays where it is and the transfer still counts as done. The price: for a moment it can be seen in the main folder.
- **Moving never replaces.** An empty file or folder takes the free name first, then the rename goes over it. To another disk it is copied, compared, and only then removed.
- **The list of files is a list, not a database.** `received.json` holds the last 5000 entries and is written whole. SQLite would find things faster in a million of them, and add C code to three platforms. The files themselves are the truth: what is gone from the disk is shown as gone.
- **Own updater instead of Tauri's.** That one does not know Android, `.deb` or `.rpm`, and wants its key on the build server. This one is some 300 lines, the same on every platform, uses the HTTPS client that iroh brings along, and its key stays with the owner.
- **JSON for control messages**, because they are few and other implementations should be easy to write. File data is binary.

## Memory
At most `streams` chunks of 1 MiB on each side for each transfer, and up to 48 MiB waiting in the connection. File sizes do not matter; an offer costs some hundred bytes for each file.

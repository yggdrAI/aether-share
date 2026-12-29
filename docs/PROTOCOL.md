# Aether Share protocol, version 1

What another implementation needs to talk to Aether Share. The reference is `crates/core/src/proto.rs`.

## Connection
- QUIC through [iroh](https://github.com/n0-computer/iroh), ALPN `aether-share/1`. A device **is** its Ed25519 public key; iroh proves during the TLS 1.3 handshake that the other side holds the key that was dialled.
- The dialling side opens one bidirectional stream, the **control stream**. Each message on it is a 4-byte big-endian length followed by JSON with a `type` field. An offer may be 64 MiB long, everything else 64 KiB.
- Both sides first send `hello` with `version` (1), `name` and `platform`; the dialling side starts. The message after that decides what the connection is for: `ping`, `pair_commit`, `pair_token` or `offer`.

## Discovery
Both ways only say where a device might be. Nothing in them is trusted.
- **DNS-SD** service `_aethershare._udp.local.` with TXT `v` (1), `id` (key as 64 hex digits), `n` (name), `p` (platform), `p6` (port for IPv6). The SRV record has the port for IPv4.
- **Broadcast**: JSON on UDP port 45711: `{"aether":1,"id":…,"name":…,"platform":…,"port":…,"ask":true}`. Whoever receives one with `ask` answers the sender alone, with `ask:false`, at most once a second for each address. Sent twice at the start, then once a minute. The same question sent to a single address finds a device by its IP address.
- **Invitation**: `AETHERSHARE:` and Base32 (no padding) of the postcard-encoded `Ticket`: version, address with key, name, optional 16-byte secret.

## Pairing by comparing digits
A dials B.
1. A picks a random 32-byte `na` and sends `pair_commit { hash: C }`, with `C = KDF("aether-share/1 pairing commitment", A ‖ B ‖ na)`.
2. B picks `nb`, sends `pair_nonce`.
3. A sends `pair_reveal { nonce: na }`. B checks it against `C`.
4. Both show `KDF("aether-share/1 pairing code", A ‖ B ‖ na ‖ nb)`: the first 8 bytes as a big-endian number, modulo 1 000 000. `A` and `B` are the public keys, `KDF` is BLAKE3 `derive_key`.
5. Each sends `pair_confirm { ok }` once its person has answered. Trust starts if both are true.

## Pairing with an invitation
`pair_token { token }`, answered with `pair_confirm`. A secret works once, for five minutes.

## Transfer
1. `offer { id, items, text }`: either `text` (up to 1 MiB) or `items`, each with `path` (list of names), `kind` (`file` or `dir`), `size`, `modified` (milliseconds since 1970). `id` is 32 lower-case hex digits and must be the same when the same files are offered again.
2. The receiver answers `decline { reason }` or `accept { done, have }`. `done` lists indices of items that are complete. `have` describes partial files: for rising offsets, the BLAKE3 hash of everything before that offset.
3. For each remaining file the sender finds the highest offset at which its own hash agrees, and opens a unidirectional stream:

   | Field | Bytes |
   |---|---|
   | index | 4, big-endian |
   | offset where it starts | 8, big-endian |
   | then, repeated: length `n`, 1 to 1 048 576 | 4, big-endian |
   | BLAKE3 hash of the file from its beginning to the end of this chunk | 32 |
   | data | n |
   | at the end: length 0 and the hash of the whole file | 36 |

   At most 32 such streams are open at once. Since each hash covers everything before it, it verifies the chunk, its position, and the part from an earlier connection.
4. The receiver answers each file with `file_done { index }` once it is verified and in place, or `file_retry { index }` to get it again from the start.
5. `complete` ends the transfer. The sender closes the connection.

At any time: `pause`, `resume`, `cancel`, and from the receiver `fail { reason }`. A connection that ends without `complete`, `cancel`, `decline` or `fail` was lost: the sender connects again and repeats the offer.

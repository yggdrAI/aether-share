# Aether Share

Send files, folders and text straight to nearby devices. No account, no cloud, no size limit.

- **Direct.** Devices find each other in the local network. Internet connections exist, and are off until you switch them on.
- **Encrypted, always.** TLS 1.3 inside QUIC. Pair two devices by comparing six digits or with a one-time code.
- **Verified.** A file appears under its name only after every byte of it was checked.
- **Goes on where it stopped.** After a pulled cable, a changed address or a killed program, only what is missing is sent.
- **Sorted, if you like.** Rules put what arrives into folders by kind, sender, date or name, and a searchable list knows where everything is.
- **You decide.** Every offer needs a yes, unless you switched that off for a paired device.

**State: 0.4.0, an early version.** It was tested on Linux (Arch, Hyprland), and on Android 16 in an emulator. On Windows, every release is installed and receives a file on GitHub's Windows Server before it comes out. A real phone and an ordinary Windows computer have seen little use yet. There is no macOS or iOS app. [What works where](docs/COMPATIBILITY.md) has the details.

## Install
**[Download the latest version](https://github.com/yggdrAI/aether-share/releases/latest)**

- **Android** 11 or newer: the `.apk`. Open it on the phone, and allow installing from there.
- **Windows**: the `-setup.exe`. It is not signed, so Windows may warn: *More info*, *Run anyway*. Allow it in private networks when the firewall asks.
- **Linux**: the `.deb` (Ubuntu, Debian), the `.rpm` (Fedora) or the `.AppImage` (others; allow it to be executed).

**Upgrading**: the app looks once a day, downloads the new version and asks before it installs it. Or install it over the old one by hand. Settings and paired devices stay. `SHA256SUMS` next to the downloads has their checksums.

### Building it yourself
[All details](docs/BUILDING.md).

- **Android**: `scripts/android.sh` makes `dist/aether-share-android.apk`.
- **Windows**: `scripts/windows.sh` makes the programs on Linux.
- **Linux**: with Rust 1.95 or newer and the [libraries for your system](docs/BUILDING.md):

```sh
cargo build --release --locked --workspace
packaging/linux/install.sh          # for your user only; "install.sh remove" undoes it
```

On Arch: `cd packaging/arch && makepkg -si`. Only the command line: `cargo build --release --locked`, which needs none of those libraries.

A firewall has to let UDP ports 45710, 45711 and 5353 in.

## Use
Open **Aether Share** on both devices, drop files into the window, choose a device, press Send. On a phone, share to Aether Share from any app, or press *Choose files*. In Dolphin, right-click a file and choose *Send with Aether Share*.

**To somebody in another place**: both switch on internet connections in the settings, then pair with a code once. After that it works like at home, directly if the networks allow it and through an encrypted relay if not, which is slow.

**Files** lists what you received. Under *Sorting* there, take the suggestions or write rules of your own, such as *Photos go to Photos/2026*. Each rule says in a sentence what it does, nothing is sorted until you switch it on, and files that are there already move only after you saw the list of what would happen.

Or in a terminal:

```sh
aether-share receive                        # wait for files, and ask before taking them
aether-share devices                        # who is nearby
aether-share send laptop photos/ film.mkv   # a name, the start of an id, an IP address or a code
aether-share text laptop 'https://example.org'
aether-share pair laptop                    # compare six digits; without a name it shows an invitation
aether-share trust laptop --auto-accept true
aether-share config                         # all settings
```

If a transfer was stopped, send the same files again and it continues. `aether-share help` lists the rest.

## More
- [Security](SECURITY.md): what is protected, and what is not. Nobody independent has reviewed this code.
- [Architecture](docs/ARCHITECTURE.md) and [protocol](docs/PROTOCOL.md)
- [Building](docs/BUILDING.md), [releasing](docs/RELEASING.md) and [contributing](CONTRIBUTING.md)

## Licence
[MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), as you prefer. Licences of the libraries used are in [THIRD-PARTY.md](THIRD-PARTY.md).

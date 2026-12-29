# Building

Rust 1.95 or newer, from [rustup](https://rustup.rs) or your distribution.

| Wanted | Command |
|---|---|
| Command line only | `cargo build --release` |
| Everything | `cargo build --release --workspace` |
| Packages for this system | `cargo install tauri-cli --version '^2'`, then `cargo tauri build` in `apps/desktop` |

The desktop app also needs, on
- **Arch, CachyOS**: `webkit2gtk-4.1 gtk3 libayatana-appindicator`
- **Ubuntu, Debian**: `libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev patchelf build-essential`
- **Fedora**: `webkit2gtk4.1-devel libappindicator-gtk3-devel librsvg2-devel patchelf` and a C compiler
- **Windows**: the Visual Studio C++ build tools. WebView2 is part of Windows 11; the installer fetches it on older ones.

`scripts/android.sh` builds the Android app without Gradle; the first lines of the script say what it needs. It signs with a key that it makes once in `~/.config/aether-share-signing`. Keep that folder: an update only installs over an app signed with the same key.

`scripts/windows.sh` compiles the Windows programs on Linux. That shows that they build, not that they run.

`Cargo.lock` fixes every dependency; build with `--locked` to get exactly those. Builds have not been checked for being identical bit by bit.

After changing dependencies run `python3 scripts/notices.py`. It rewrites `THIRD-PARTY.md` and stops at licences that do not fit.

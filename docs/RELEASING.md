# Releasing

## The way
1. Change the version in `Cargo.toml` (it counts for every app), run `cargo check` so that `Cargo.lock` follows, and write a section `## 0.2.0, date` in `CHANGELOG.md`. It becomes the release notes, which people read in the app before they update.
2. Commit, wait for a green CI, then `git tag v0.2.0 && git push origin main v0.2.0`.
3. GitHub tests on Linux and Windows, builds the packages, installs and uses the Windows one on a real Windows, and makes a **draft**. The picture `windows-screen` of that run shows the window.
4. `scripts/release.sh prepare 0.2.0` adds the Android app and `SHA256SUMS` with its signature.
5. Try the files in `dist/v0.2.0`, then `scripts/release.sh publish 0.2.0`. It also downloads everything once without an account and compares.

A version that went wrong: publish a newer one. Apps never go back to an older version, and do not see drafts.

## The keys
Both are in `~/.config/aether-share-signing`, only on the owner's computer. **Keep a copy of that folder somewhere safe.** Neither belongs into the repository or into GitHub's secrets.

| File | For | If it is lost |
|---|---|---|
| `android.jks`, `android.jks.password` | The Android app. Android updates an app only with the same key | Everybody has to remove the app and install it anew |
| `release.pem` (Ed25519) | `SHA256SUMS`. The apps know its public half: `KEY` in `crates/core/src/update.rs` | Apps out there refuse every update from within the app; people have to download by hand once |

To make a new release key: `openssl genpkey -algorithm ed25519 -out release.pem`, and put the public half into `update.rs`.

The signature means that the owner released these files. It cannot show that GitHub built them honestly; whoever wants that too builds them and compares what they do.

There is no certificate for Windows (it costs money every year), so SmartScreen warns when the installer comes from a browser. Setting one up later needs `bundle.windows.certificateThumbprint` or `signCommand` in `tauri.conf.json`. The Linux packages carry no signature of their own.

## How the app updates itself
Once a day unless that is switched off, or with *About, Check now*. The app asks GitHub's public API for the latest release, and shows its number and notes. Then it downloads by itself (phones not over mobile data), or with *Download*. It fetches `SHA256SUMS`, checks the signature and the version in its first line, fetches the package and compares. *Install…* asks once more.

| Installed from | What happens |
|---|---|
| Windows setup | The new setup runs, and the app starts again |
| AppImage | The file is replaced, and the app starts again. The old one stays as `….AppImage.old`: rename it to go back |
| `.deb`, `.rpm` | The package opens in the system's installer, which asks for the password. If there is none: `sudo apt install ./file.deb` or `sudo dnf install ./file.rpm` |
| Android | Android asks. The first time, it also asks to allow installing from Aether Share |
| Built by hand, Arch package, command line | Only a link to the download page |

If something fails, the old version stays, the app says why, and it can be tried again. A half or changed download is thrown away.

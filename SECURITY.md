# Security

Please report problems privately through GitHub's "Report a vulnerability", not in a public issue.

## What is protected, and how
| Danger | Protection |
|---|---|
| Listening in, changing data on the way | TLS 1.3 inside QUIC, always; there is no unencrypted mode |
| Another device pretending to be yours | A device is its key. Pairing compares digits that nobody in between can steer, or uses a one-time secret from a QR code |
| Unwanted files | Every offer needs a yes. Automatic acceptance exists only for paired devices, and only once switched on for that device |
| Names such as `../../.bashrc`, `CON`, or text that runs backwards | Names are rebuilt by `names.rs`; nothing is ever written outside of the chosen folder |
| Overwriting your files | New names by default; overwriting is a setting |
| Damaged or half files | A file appears under its name only after all of it was verified |
| Flooding | Limits on connections, open questions, message sizes and streams, all before anything is stored |
| Running received files | Never happens, and they are not marked as executable |

The key and the list of devices are readable by your user only (mode 600 in a 700 folder on Linux).

## What is not protected
- **The key lies in a file**, not in the system's key store. Whoever can read your user's files can pose as this device.
- **Names nearby can be faked.** Before pairing, "Anna's phone" may be anybody. The apps mark devices that are not paired.
- **Others on your network see** that you use Aether Share, and your device's name. Switch discovery off to avoid that.
- **With internet connections on**, the relay and address servers see your key, your IP address, and how much is sent, never the content. This is off by default, and local transfers do not use them even then.
- **Received files are not scanned** for malware.
- Nobody independent has reviewed this code.

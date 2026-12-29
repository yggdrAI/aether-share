# Security

Please report problems privately through GitHub's "Report a vulnerability", not in a public issue.

## What is protected, and how
| Danger | Protection |
|---|---|
| Listening in, changing data on the way | TLS 1.3 inside QUIC, always; there is no unencrypted mode |
| Another device pretending to be yours | A device is its key. Pairing compares digits that nobody in between can steer, or uses a one-time secret from a QR code |
| Unwanted files | Every offer needs a yes. Automatic acceptance exists only for paired devices, and only once switched on for that device |
| Names such as `../../.bashrc`, `CON`, or text that runs backwards | Names are rebuilt by `names.rs`; nothing is ever written outside of the chosen folder |
| Overwriting your files | Never happens, neither when receiving nor when sorting or moving. If a name is taken, one of the two gets a number |
| Damaged or half files | A file appears under its name only after all of it was verified |
| Flooding | Limits on connections, open questions, message sizes and streams, all before anything is stored |
| Running received files | They are not marked as executable. *Open* exists only for pictures, films, music, documents, archives and folders; anything else is only shown in its folder |
| Sorting rules with names from others | A sender's or file's name can only become one folder or file name inside the folder for received files |
| False updates | Checksums signed with a key that is not on GitHub, bound to the version; never an older version; nothing is installed without a yes. [Details](docs/RELEASING.md) |

The key and the list of devices are readable by your user only (mode 600 in a 700 folder on Linux).

## What is not protected
- **The key lies in a file**, not in the system's key store. Whoever can read your user's files can pose as this device.
- **Names nearby can be faked.** Before pairing, "Anna's phone" may be anybody. The apps mark devices that are not paired.
- **Others on your network see** that you use Aether Share, and your device's name. Switch discovery off to avoid that.
- **With internet connections on**, the relay and address servers see your key, your IP address, and how much is sent, never the content. This is off by default, and local transfers do not use them even then.
- **Received files are not scanned** for malware, and a document can be dangerous to the program that opens it.
- **Looking for updates** asks GitHub, which sees your IP address. The apps do it once a day and download what is new; *About, Update automatically* switches that off. Nothing is installed before you say so. The command line never asks.
- **Deleting** in the list of files is final; there is no trash.
- Nobody independent has reviewed this code.

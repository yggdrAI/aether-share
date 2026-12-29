# What works where

**Tested**: somebody ran it on that system and it worked. **Written**: the code is there, nobody has tried it there. **No**: does not exist.

## Systems
| | Linux | Windows | Android |
|---|---|---|---|
| Engine and command line | Tested on Arch (CachyOS), x86-64 | Tested on Windows Server 2025 (GitHub) and under Wine 11.0 | Tested on Android 16, emulator, x86-64 |
| App | Tested on Hyprland (Wayland) | Tested on GitHub's Windows: installing, opening, receiving. Sending from Windows to a phone was reported to work | Tested on Android 16, emulator; no real phone yet. ARM builds are written |
| X11, GNOME, KDE Plasma | Written | | |
| Fedora, Ubuntu | Written | | |
| Installer | Script and PKGBUILD written | Tested | APK tested, also as an update |

macOS, iOS and a browser version do not exist.

Wine 12.0-rc2 cannot be used for testing: it loses most outgoing packets ("Failed to convert control message"). Wine 11.0 is fine.

## Ways to connect
| Way | State |
|---|---|
| Same network, IPv4 | Tested: virtual networks, and two programs on one computer. Not yet between two physical devices |
| Same network, IPv6 only | Tested on virtual networks, also without mDNS |
| Address entered by hand, IPv4 and IPv6 | Tested on virtual networks. `fe80::` addresses: No |
| Network cable between two computers, with addresses they gave themselves (169.254) | Tested on virtual networks |
| USB tethering, a phone's hotspot, Bluetooth tethering | Tested on virtual networks with their names, speed and delay. Not yet with real devices |
| VPN without broadcast, small packets | Tested on virtual networks, by address |
| A network that comes up while the app runs | Tested on virtual networks |
| Internet, found by identity alone, then direct | Tested between a computer and the Android emulator on it; off unless switched on |
| Internet, only through a relay, because UDP is blocked | Tested, slow: the free public relay passed on some 30 to 50 kB/s. A relay of your own can be entered in the settings |
| Bluetooth without tethering, making a Wi-Fi Direct group, switching a hotspot on from the app | No |

## Finding devices
| Way | State |
|---|---|
| mDNS | Tested |
| UDP broadcast, and IPv6 multicast, for networks that block mDNS | Tested |
| Invitation code | Tested |
| QR code | Shown by the apps. Scanning with the phone's camera: Written |

## Behaviour
| | State |
|---|---|
| Resume after a pulled cable, a changed address, a killed program | Tested on virtual networks, each with files compared afterwards |
| Resume after the Android app was killed in the middle | Tested |
| Answering from the notification while the phone sleeps | Tested |
| Pause, cancel, priority, several transfers, sending limit | Tested |
| Sending goes on by itself after the *sender's* app was closed | No: send the same files again, and it continues with what is missing |
| Number of streams adapts to the network | No: fixed, a setting |
| Key in the system's key store | No: a file only your user can read |
| Sorting, the list of files, moving, putting back, deleting | Tested on Linux, Windows and Android |
| Opening a file or its folder from the list | Tested on Android; Written on the desktop |
| Contacts | No |

## Trying it on a system that is not listed as tested
1. Start the app on two devices in the same network. Each shows the other within ten seconds.
2. Pair them. Both show the same six digits.
3. Send a folder with files of many sizes, some larger than 4 GB, one empty, one named with emoji. Compare checksums.
4. During a large transfer switch the network off for 20 seconds, then on. It continues, and does not start again.
5. The same, but end the receiving app instead.
6. Pause, continue, cancel. After cancelling there is no file under its final name.
7. Windows: accept the firewall's question for private networks. Repeat step 1 after refusing it, and note what happens.

Then change the tables here, with the system's version.

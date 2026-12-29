# Changelog

## 0.5.1, 2026-12-30
- **Fixed**: with the keyboard, one press of Enter could open a question such as *Clear the history?* and answer it at the same time. It now waits for a second press
- The keyboard's place on a page no longer jumps to another button when something appears or disappears
- Ctrl and a number opens the page with that place in the menu

## 0.5.0, 2026-12-30
- **More ways to connect**: networks with IPv6 only, also where they block the usual search, and IPv6 addresses entered by hand
- A cable, a hotspot or tethering that comes up while the app runs is noticed within seconds instead of up to a minute
- Transfers say if they go over Bluetooth, a USB cable, Wi-Fi Direct or a VPN
- **Devices, Show how** explains what to switch on for a hotspot, a cable, Bluetooth and the rest

## 0.4.0, 2026-12-30
- **A calmer look**: matte surfaces and one colour instead of shine, glow and rainbow borders, dark and light
- **Updates on the phone** are at the top of the settings, with *Check now*
- Android: allowing the first update no longer cancels it. Allow Aether Share, come back, and it goes on
- The bar for sending no longer covers devices while nothing is chosen

## 0.3.0, 2026-12-29
- **Updates by themselves**: the app looks once a day, downloads a new version in the background and says when it is ready. One press installs it. On a phone it does not use mobile data for that. *About, Update automatically* switches it off
- A new version is shown on top of every page, and as a notification
- Looking for updates says so if GitHub shows no version, instead of "This is the newest version"
- Clearer: paired or not is always readable on a device, release notes are laid out, and on phones nothing covers the list of devices
- The package of an update is deleted after it was installed

## 0.2.1, 2026-12-29
The first public version.

- **Files**: everything you received in one list, with search and filters by kind, sender, time and category. Open it, show it in its folder, move it, put it back, or remove it
- **Sorting**, if you want it: rules by kind, sender, date, ending or words in the name put new files into folders. Suggestions to start with, and a preview before anything that is there already is moved
- **Updates in the app**: looks for a new version when you ask, or once a day if you switch that on. Shows what is new, checks the signature, and installs only after your yes
- A new look on every page, dark and light, for the desktop and the phone. Better for keyboards and screen readers
- "Replace" no longer destroys the old file: it keeps it with a number. Nothing is ever overwritten
- Received files that were seen before are marked
- **History** can be searched and filtered
- Fixed: pairing with a code could get lost if the other program ended at the same moment

## 0.2.0, never published
- As 0.2.1, but an old entry in the list of files could point to a newer file that got its name, and phones could only accept files from the notification

## 0.1.0, never published
- Engine: discovery, pairing, verified and resumable transfers, trust, history, optional internet connections
- Command line app
- Desktop app
- Android app: share menu, folders, scanning codes, answering from the notification
- Congestion control that judges speed and delay (BBR), for Wi-Fi and far links
- Linux: user installation, Arch package, "Send with Aether Share" in Dolphin

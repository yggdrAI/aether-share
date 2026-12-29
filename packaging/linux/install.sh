#!/bin/bash
# Installs for this user only, from target/release. Undo: packaging/linux/install.sh remove
set -eu; cd "$(dirname "$0")/../.."; D=${XDG_DATA_HOME:-$HOME/.local/share}; B=$HOME/.local/bin
files=("$B/aether-share" "$B/aether-share-desktop" "$D/applications/aether-share.desktop" "$D/kio/servicemenus/aether-share-dolphin.desktop" "$D/icons/hicolor/scalable/apps/aether-share.svg")
if [ "${1:-}" = remove ]; then rm -f "${files[@]}"; echo "Removed. Key, settings and history stay in $D/aether-share."; exit; fi
for f in target/release/aether-share target/release/aether-share-desktop; do install -Dm755 $f "$B/$(basename $f).new"; mv "$B/$(basename $f).new" "$B/$(basename $f)"; done
install -Dm644 packaging/linux/aether-share.desktop "${files[2]}"; sed -i "s|^Exec=|Exec=$B/|" "${files[2]}"
install -Dm755 packaging/linux/aether-share-dolphin.desktop "${files[3]}"; sed -i "s|^Exec=|Exec=$B/|" "${files[3]}" # KDE asks for the execute bit in home folders
install -Dm644 apps/desktop/icons/icon.svg "${files[4]}"
echo "Installed for $USER. It is in the menu as Aether Share, and in Dolphin's right-click menu."

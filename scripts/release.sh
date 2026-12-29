#!/bin/bash
# The last steps of a release, on the owner's computer, because the two keys are only there. docs/RELEASING.md has the whole way.
#   scripts/release.sh notes 0.2.0      what is written next to the downloads, from CHANGELOG.md
#   scripts/release.sh prepare 0.2.0    takes the draft made by GitHub, adds the Android app and the signed checksums
#   scripts/release.sh publish 0.2.0    makes it public, and checks that anybody can download it
set -euo pipefail; cd "$(dirname "$0")/.."
do=${1:-} v=${2:-}; [[ $v =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { sed -n '2,5s/^# *//p' "$0"; exit 2; }
KEY=${RELEASE_KEY:-${XDG_CONFIG_HOME:-$HOME/.config}/aether-share-signing/release.pem}; D=dist/v$v; n=aether-share
die() { echo "$*" >&2; exit 1; }
WANTED=("$n-$v-android.apk" "$n-$v-windows-x64-setup.exe" "$n-$v-linux-x64."{AppImage,deb,rpm} "$n-cli-$v-windows-x64.exe" "$n-cli-$v-linux-x64")

# Large files over a bad connection: again if one breaks off, and four at a time
again() { for try in 1 2 3 4 5; do "$@" && return; [ $try = 5 ] || sleep 5; done; echo "gave up: $*" >&2; return 1; }
get() { again gh release download "v$v" -D "$D" -p "$1" --clobber; }
public() { curl -fsSL --retry 5 --retry-all-errors -o "$T/$1" "$U/latest/download/$1"; }
each() {
    local f=$1 x bad; shift; bad=$(mktemp)
    for x; do while [ "$(jobs -pr | wc -l)" -ge 4 ]; do sleep 0.1; done; { "$f" "$x" || echo "$x" >> "$bad"; } & done
    wait; [ ! -s "$bad" ] || { rm "$bad"; return 1; }; rm "$bad"
}

case $do in
notes)
    awk -v v="$v" '/^## /{on = index($0, "## " v ",") == 1; next} on' CHANGELOG.md | grep -q . || die "CHANGELOG.md says nothing about $v"
    awk -v v="$v" '/^## /{on = index($0, "## " v ",") == 1; next} on' CHANGELOG.md
    cat <<END

### Which file is mine?
| | |
|---|---|
| **Android** 11 or newer | \`$n-$v-android.apk\` |
| **Windows** 10 or 11 | \`$n-$v-windows-x64-setup.exe\` |
| **Ubuntu, Debian, Mint** | \`$n-$v-linux-x64.deb\` |
| **Fedora, openSUSE** | \`$n-$v-linux-x64.rpm\` |
| **Any other Linux** | \`$n-$v-linux-x64.AppImage\`, then allow it to be executed |
| Terminal only | \`$n-cli-$v-…\` |

**Upgrading:** install it over the old version. Settings, paired devices and history stay. From this version on, the app can also do it: *About, Check now*.

Windows may warn because the installer has no paid certificate: *More info*, *Run anyway*. Android asks to allow installing from your browser.

**Checking a download:** \`sha256sum -c SHA256SUMS --ignore-missing\`. The app checks this and the signature by itself.
END
    ;;
prepare)
    [ -f "$KEY" ] || die "The key for releases is missing: $KEY"
    [ "$(git rev-parse HEAD)" = "$(git rev-parse "v$v^{commit}")" ] && git diff --quiet HEAD || die "First: git checkout v$v, without changes"
    [ "$(gh release view "v$v" --json isDraft -q .isDraft)" = true ] || die "v$v is not a draft"
    pub=$(openssl pkey -in "$KEY" -pubout -outform DER | tail -c 32 | od -An -tx1 | tr -d ' \n')
    grep -q "\"$pub\"" crates/core/src/update.rs || die "The apps do not know this key, and would refuse the update"
    rm -rf "$D"; mkdir -p "$D"
    # The Android app is built while the rest is fetched
    each get $(gh release view "v$v" --json assets -q '.assets[].name') & got=$!
    scripts/android.sh || { kill $got; die "the Android app was not built"; }
    wait $got || die "not everything was fetched"
    cp dist/aether-share-android.apk "$D/$n-$v-android.apk"
    for f in "${WANTED[@]}"; do [ -s "$D/$f" ] || die "missing: $f"; done
    (cd "$D"; rm -f SHA256SUMS*; { echo "# aether-share $v"; sha256sum -- *; } > ../sums; mv ../sums SHA256SUMS; sha256sum -c --quiet SHA256SUMS)
    openssl pkeyutl -sign -rawin -inkey "$KEY" -in "$D/SHA256SUMS" -out "$D/SHA256SUMS.sig"
    again gh release upload "v$v" --clobber "$D/$n-$v-android.apk" "$D/SHA256SUMS" "$D/SHA256SUMS.sig" || die "cannot upload"
    echo "Ready in $D. Look at it, try it, then: scripts/release.sh publish $v"
    ;;
publish)
    [ "$(gh release view "v$v" --json assets -q '.assets | length')" = $((${#WANTED[@]} + 2)) ] || die "Something is missing. First: scripts/release.sh prepare $v"
    gh release edit "v$v" --draft=false --latest
    # As somebody without an account
    U=$(gh repo view --json url -q .url)/releases; T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
    each public "${WANTED[@]}" SHA256SUMS SHA256SUMS.sig || die "It is public, but not everything can be downloaded"
    (cd "$T"; sha256sum -c SHA256SUMS); cmp "$T/SHA256SUMS" "$D/SHA256SUMS"; cmp "$T/SHA256SUMS.sig" "$D/SHA256SUMS.sig"
    echo "Public: $U/latest"
    ;;
*) die "notes, prepare or publish?" ;;
esac

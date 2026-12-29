#!/bin/bash
# Builds dist/aether-share-android.apk with the tools of the Android SDK alone; no Gradle.
# ANDROID_HOME needs platforms;android-36, build-tools;36.0.0 and an NDK. Rust needs the targets below. ABIS="x86_64" builds for fewer.
# Signs with KEYSTORE. An update installs only over an app with the same key, so without one a key is made, and has to be kept.
set -eu; cd "$(dirname "$0")/.."; T=${TOOLS:-$HOME/.cache/aether-share-toolchain}
[ -d "$T/rustup" ] && export RUSTUP_HOME=$T/rustup CARGO_HOME=$T/cargo PATH="$T/cargo/bin:$PATH"
[ -d "$T/jdk" ] && export JAVA_HOME=$T/jdk; [ -n "${JAVA_HOME:-}" ] && export PATH="$JAVA_HOME/bin:$PATH"
SDK=${ANDROID_HOME:-$T/sdk}; B=$SDK/build-tools/36.0.0; P=$SDK/platforms/android-36/android.jar; NDK=${ANDROID_NDK_HOME:-$(ls -d "$SDK"/ndk/* | sort -V | tail -1)}
C=$NDK/toolchains/llvm/prebuilt/linux-x86_64/bin; A=apps/android; O=target/android; API=30
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1); IFS=. read -r a b c <<< "$VERSION"; CODE=$((a * 10000 + b * 100 + c))
rm -rf "$O/apk"; mkdir -p "$O/apk/classes" "$O/apk/java" dist

for abi in ${ABIS:-arm64-v8a armeabi-v7a x86_64}; do
    case $abi in arm64-v8a) t=aarch64-linux-android cc=aarch64-linux-android ;; armeabi-v7a) t=armv7-linux-androideabi cc=armv7a-linux-androideabi ;; x86_64) t=x86_64-linux-android cc=$t ;; *) echo "unknown: $abi"; exit 2 ;; esac
    u=${t//-/_}; U=$(echo "$u" | tr a-z A-Z)
    # Newer phones have memory pages of 16 kB. Nobody needs to know the builder's home folder
    env "CC_$u=$C/$cc$API-clang" "AR_$u=$C/llvm-ar" "CARGO_TARGET_${U}_LINKER=$C/$cc$API-clang" "CARGO_TARGET_${U}_RUSTFLAGS=-Clink-arg=-Wl,-z,max-page-size=16384 --remap-path-prefix=$HOME=/build" CARGO_TARGET_DIR="$O/rust" \
        cargo build --locked --release -p aether-share-android --target "$t"
    install -D "$O/rust/$t/release/libaethershare.so" "$O/apk/lib/$abi/libaethershare.so"
done

cd "$O/apk"; R=../../..; A=$R/$A
"$B/aapt2" compile --dir "$A/res" -o res.zip
mkdir assets; cp "$A"/assets/* "$R"/apps/desktop/ui/{app.js,style.css} assets/
"$B/aapt2" link -o base.apk -I "$P" --manifest "$A/AndroidManifest.xml" -A assets --java java --min-sdk-version $API --target-sdk-version 36 --version-code $CODE --version-name "$VERSION" res.zip
javac -nowarn -Xlint:-options --release 17 -classpath "$P" -d classes $(find "$A/java" java -name '*.java')
"$B/d8" --release --lib "$P" --min-api $API --output . $(find classes -name '*.class')
# Libraries are not compressed: Android maps them straight from the package
python3 -c "
import glob, zipfile
z = zipfile.ZipFile('base.apk', 'a')
z.write('classes.dex', compress_type=zipfile.ZIP_DEFLATED)
for f in sorted(glob.glob('lib/*/*.so')): z.write(f, compress_type=zipfile.ZIP_STORED)
z.close()"
"$B/zipalign" -f -P 16 4 base.apk aligned.apk
cd "$R"

K=${KEYSTORE:-${XDG_CONFIG_HOME:-$HOME/.config}/aether-share-signing/android.jks}
if [ ! -f "$K" ]; then
    mkdir -p "$(dirname "$K")"; chmod 700 "$(dirname "$K")"; (umask 077; head -c 24 /dev/urandom | base64 | tr -d '\n' > "$K.password")
    keytool -genkeypair -keystore "$K" -storepass:file "$K.password" -alias aether-share -keyalg RSA -keysize 4096 -validity 20000 -dname "CN=Aether Share"
    echo "Made a signing key: $K. Keep it and $K.password safe; without them no update can be installed."
fi
"$B/apksigner" sign --ks "$K" --ks-pass "file:$K.password" --out dist/aether-share-android.apk "$O/apk/aligned.apk"; rm -f dist/*.idsig
"$B/apksigner" verify dist/aether-share-android.apk; ls -l dist/aether-share-android.apk

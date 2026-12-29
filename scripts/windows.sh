#!/bin/bash
# Builds the Windows programs on Linux with the open llvm-mingw toolchain; no Microsoft files are needed.
# Only proves that it compiles and links: running it needs Windows (see .github/workflows/ci.yml).
# TOOLS holds a rustup installation with the target x86_64-pc-windows-gnullvm and llvm-mingw in mingw/.
set -eu; cd "$(dirname "$0")/.."; T=${TOOLS:-$HOME/.cache/aether-share-toolchain}
export RUSTUP_HOME=$T/rustup CARGO_HOME=$T/cargo PATH="$T/cargo/bin:$T/mingw/bin:$PATH" CARGO_TARGET_DIR=$PWD/target/windows
export CARGO_TARGET_X86_64_PC_WINDOWS_GNULLVM_LINKER=x86_64-w64-mingw32-clang
exec cargo build --release --target x86_64-pc-windows-gnullvm "$@"

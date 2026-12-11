#!/bin/bash
# Builds the Linux binaries of the OS (shell, MCP server, os-bay, core apps, the os-backdrop light field, the
# os-proof renderer, the os-sound audition tool, the os-update updater, the os-stt dictation engine, the os-bell
# Doorbell CLI, the os-calendar-sync and os-passwd helpers) from the single source
# folder on Windows (as cnr in WSL). Build output is kept on the WSL disk (building on /mnt/c is slow). os-sound is also
# linked into os-shell as a library. os-stt builds whisper.cpp from source: it needs cmake, a C++ compiler and libclang
# (clang) for bindgen.
# Usage: build-shell-linux.sh [crate...]   (default: every crate in APPS that exists)
set -uo pipefail
ROOT=${OS_ROOT:-/mnt/c/Users/Cnr/Desktop/os}
TARGET=${OS_TARGET:-/home/cnr/os-proto/target-linux}
APPS="os-shell os-mcp os-bay os-term os-files os-settings os-agents os-scroll os-note os-workspaces os-sound os-backdrop os-proof os-update os-stt os-bell os-view os-monitor os-disk os-snap os-models os-cut os-calendar"
# whisper.cpp (os-stt) for a portable x86-64-v3 baseline (AVX2, FMA, F16C, BMI2), never the build machine's -march=native.
export GGML_NATIVE=OFF
CRATES="${*:-$APPS}"
for p in $CRATES; do
  [ -f "$ROOT/proto/$p/Cargo.toml" ] || continue
  cargo build --release --manifest-path "$ROOT/proto/$p/Cargo.toml" --target-dir "$TARGET" 2>&1 \
    | grep -E "^error|^\s+-->|^\s+= help|Finished" | head -${MAXLINES:-30}
done
for p in $CRATES os-ws os-calendar-sync os-passwd; do [ -f "$TARGET/release/$p" ] && ls -la "$TARGET/release/$p"; done
exit 0

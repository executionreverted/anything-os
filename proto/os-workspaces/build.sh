#!/bin/bash
# Builds and tests os-ws in WSL (Arch, user cnr). Output: /home/cnr/os-proto/target-ws/release/os-ws
# Usage: bash build.sh [test]
set -uo pipefail
M=/mnt/c/Users/Cnr/Desktop/os/proto/os-workspaces/Cargo.toml
T=/home/cnr/os-proto/target-ws
if [ "${1:-}" = test ]; then
  cargo test --release --manifest-path "$M" --target-dir "$T" 2>&1 | grep -vE '^\s+(Compiling|Downloaded|Downloading)' | tail -${MAXLINES:-60}
fi
cargo build --release --manifest-path "$M" --target-dir "$T" 2>&1 | grep -E "^(error|warning)|^\s+-->|^\s+= |Finished|^\s*[0-9]+ \|" | head -${MAXLINES:-80}
ls -la "$T/release/os-ws" 2>/dev/null

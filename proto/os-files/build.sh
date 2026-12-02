#!/bin/bash
# Builds os-files in WSL (own target dir to avoid lock contention with other builds).
set -uo pipefail
source "$HOME/.cargo/env" 2>/dev/null || true
cargo build --release --manifest-path /mnt/c/Users/Cnr/Desktop/os/proto/os-files/Cargo.toml --target-dir /home/cnr/os-proto/target-files 2>&1 | grep -E "^(error|warning)|^\s+-->|^\s+= help|Finished" | head -${MAXLINES:-80}
ls -la /home/cnr/os-proto/target-files/release/os-files

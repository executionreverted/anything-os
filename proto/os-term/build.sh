#!/bin/bash
# Builds os-term in WSL into a separate target dir (does not touch the shell build).
set -e
source ~/.cargo/env 2>/dev/null || true
cargo build --release --manifest-path /mnt/c/Users/Cnr/Desktop/os/proto/os-term/Cargo.toml --target-dir /home/cnr/os-proto/target-term 2>&1 | grep -vE '^\s+(Compiling|Downloaded|Downloading)' | tail -80
ls -la /home/cnr/os-proto/target-term/release/os-term

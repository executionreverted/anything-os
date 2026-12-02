#!/bin/bash
# Builds os-agents in WSL into its own target dir (does not touch the other builds).
set -e
source ~/.cargo/env 2>/dev/null || true
cargo build --release --manifest-path /mnt/c/Users/Cnr/Desktop/os/proto/os-agents/Cargo.toml --target-dir /home/cnr/os-proto/target-agents 2>&1 | grep -vE '^\s+(Compiling|Downloaded|Downloading)' | tail -120
ls -la /home/cnr/os-proto/target-agents/release/os-agents

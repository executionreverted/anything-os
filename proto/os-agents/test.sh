#!/bin/bash
# Runs the os-agents parser unit tests in WSL.
source ~/.cargo/env 2>/dev/null || true
cargo test --release --manifest-path /mnt/c/Users/Cnr/Desktop/os/proto/os-agents/Cargo.toml --target-dir /home/cnr/os-proto/target-agents 2>&1 | grep -vE '^\s+(Compiling|Downloaded|Downloading)' | tail -80

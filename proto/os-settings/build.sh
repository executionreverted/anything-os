#!/bin/bash
# Builds os-settings in WSL (output on the WSL disk; building on /mnt/c is slow).
set -uo pipefail
cargo build --release --manifest-path /mnt/c/Users/Cnr/Desktop/os/proto/os-settings/Cargo.toml --target-dir /home/cnr/os-proto/target-settings 2>&1 \
  | grep -vE "^\s+(Compiling|Downloaded|Downloading)" | tail -n ${MAXLINES:-120}
ls -la /home/cnr/os-proto/target-settings/release/os-settings 2>/dev/null

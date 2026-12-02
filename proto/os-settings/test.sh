#!/bin/bash
# Runs the unit tests (release profile, sharing the build dir with build.sh).
cargo test --release --manifest-path /mnt/c/Users/Cnr/Desktop/os/proto/os-settings/Cargo.toml --target-dir /home/cnr/os-proto/target-settings 2>&1 \
  | grep -vE "^\s+(Compiling|Downloaded|Downloading)" | tail -n 40

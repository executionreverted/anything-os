#!/bin/bash
# Builds the gpui-component spike in WSL (Rust 1.100).
SRC=/mnt/c/Users/Cnr/Desktop/os/proto/ui-spike
cargo build --release --manifest-path "$SRC/Cargo.toml" --target-dir /home/cnr/os-proto/target-spike 2>&1 \
  | grep -E "^error|^\s+-->|^\s+= (help|note)|Finished" | head -60

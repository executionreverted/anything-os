#!/bin/bash
# Builds only os-shell and os-mcp (release, Linux) into the shared WSL target dir.
# Run from Windows: wsl -d archlinux -u cnr bash /mnt/c/Users/Cnr/Desktop/os/proto/os-shell/build-dev.sh
source "$HOME/.cargo/env" 2>/dev/null || true
TARGET=/home/cnr/os-proto/target-linux
LOG=/tmp/os-shell-build-dev.log
for crate in os-shell os-mcp; do
  echo "== building $crate"
  cargo build --release --manifest-path "/mnt/c/Users/Cnr/Desktop/os/proto/$crate/Cargo.toml" --target-dir "$TARGET" >"$LOG" 2>&1
  status=$?
  grep -vE '^\s+(Compiling|Downloaded|Downloading|Locking|Adding|Updating)' "$LOG"
  if [ "$status" != 0 ]; then echo "BUILD FAILED: $crate"; exit 1; fi
done
ls -la "$TARGET/release/os-shell" "$TARGET/release/os-mcp"

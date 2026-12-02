#!/bin/bash
# Read-only: report which GPU backend gpui-pre uses on Linux.
for d in ~/.cargo/registry/src/*/gpui-pre-0.3.15 ~/.cargo/registry/src/*/gpui-pre-platform-0.3.15 ~/.cargo/registry/src/*/gpui*; do
  [ -d "$d" ] || continue
  echo "== $d"
  grep -nE '^(blade|wgpu|ash|gpui[a-z_-]*) *=|^\[target|^\[features|^default *=|wayland|x11' "$d/Cargo.toml" | head -40
done
ls -d ~/.cargo/registry/src/*/ | head
ls ~/.cargo/registry/src/*/ | grep -iE 'gpui|blade|wgpu' | sort -u

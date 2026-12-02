#!/bin/bash
R=$(ls -d /home/cnr/.cargo/registry/src/*/ | head -1)
grep -rn "with_platform\|current_platform\|fn application" "$R"gpui-component-0.12.0 "$R"gpui-base-0.12.0 "$R"gpui-pre-0.3.15/src 2>/dev/null | grep -v "^.*://" | head -15
echo "---"
ls "$R" | grep -iE "gpui-(fast|platform)|gpui_platform" | head

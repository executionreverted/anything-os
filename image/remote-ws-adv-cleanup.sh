#!/bin/bash
# Removes the files left by remote-ws-adv-verify.sh (only its own /tmp paths).
pgrep -fa /tmp/ws-adv/bin/os-ws && echo "processes still running" || echo "no ws-adv processes"
rm -rf /tmp/ws-adv /tmp/os-ws-adv.bin /tmp/os-slots-adv.lua /tmp/ws-adv-pwn /tmp/remote-ws-adv-verify.sh /tmp/remote-ws-adv-precheck.sh
ls -d /tmp/ws-adv* /tmp/os-ws-adv* 2>&1
rm -f /tmp/remote-ws-adv-cleanup.sh

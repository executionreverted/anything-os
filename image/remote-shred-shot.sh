# Opens the input, asks the agent something short, and takes a burst of shots of the trail while the
# reply arrives (the top line should shred away). Does not touch windows.
export XDG_RUNTIME_DIR=/run/user/1000
export WAYLAND_DISPLAY=$(cd /run/user/1000 && ls -t | grep -E '^wayland-[0-9]+$' | head -1)
INBOX=~/.local/state/os-shell/inbox
echo "/prompt" >> $INBOX
sleep 1.5
echo "Reply with exactly three words: second shred test" >> $INBOX
rm -f /tmp/shred-*.png
for i in $(seq -w 1 60); do grim -g "560,640 800x200" /tmp/shred-$i.png; sleep 0.25; done
ls /tmp/shred-*.png | wc -l

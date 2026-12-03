# Opens the text input through the inbox and screenshots the bottom of the screen (does not touch windows).
export XDG_RUNTIME_DIR=/run/user/1000
export WAYLAND_DISPLAY=$(cd /run/user/1000 && ls -t | grep -E '^wayland-[0-9]+$' | head -1)
echo "/prompt" >> ~/.local/state/os-shell/inbox
sleep 2.5
grim -g "0,560 1920x520" /tmp/shot-prompt.png && echo "screenshot taken"

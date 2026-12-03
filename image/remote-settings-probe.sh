# Read-only probe for the settings app: which audio/bluetooth/network tools exist and what they report.
# Never prints secret values (only the variable names in secrets.env).
export XDG_RUNTIME_DIR=/run/user/$(id -u)
export PATH="$HOME/.npm-global/bin:$HOME/.local/bin:$HOME/.opencode/bin:$PATH"
for c in wpctl pw-dump pw-mon pactl bluetoothctl busctl nmcli opencode claude codex; do
  printf '%-13s %s\n' "$c" "$(command -v $c || echo -)"
done
echo "--- user services"
systemctl --user is-active pipewire.socket pipewire wireplumber pipewire-pulse 2>&1 | paste -sd' '
systemctl is-active bluetooth 2>&1
echo "--- wpctl status"
timeout 3 wpctl status 2>&1 | head -60
echo "--- pw-dump (types)"
timeout 3 pw-dump 2>/dev/null | grep -o '"media.class": "[^"]*"' | sort | uniq -c
echo "--- bluetoothctl"
timeout 3 bluetoothctl list 2>&1 | head
timeout 3 bluetoothctl show 2>&1 | head -20
echo "--- nmcli"
nmcli -t radio 2>&1; nmcli -t -f NAME,TYPE,DEVICE connection show 2>&1 | head
echo "--- agent"
cat ~/.config/os/agent.json 2>&1
[ -f ~/.config/os/secrets.env ] && { stat -c '%a %n' ~/.config/os/secrets.env; sed -nE 's/^(export +)?([A-Za-z_][A-Za-z0-9_]*)=.*/\2/p' ~/.config/os/secrets.env; }
ls -la ~/.local/state/os-shell/ 2>&1 | head
df -h / | tail -1

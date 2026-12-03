# Installs one app binary from /tmp/<name>.new without restarting the shell, then opens it.
# Usage: remote-install-app.sh <name>
set -u
name=${1:?app name}
[ -f "/tmp/$name.new" ] || { echo "missing /tmp/$name.new"; exit 1; }
sudo install -m 755 "/tmp/$name.new" "/usr/local/bin/$name" && rm -f "/tmp/$name.new" && echo "installed /usr/local/bin/$name"
export XDG_RUNTIME_DIR=/run/user/1000
export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1)
hyprctl dispatch "hl.dsp.exec_cmd(\"$name\")" >/dev/null && echo "opened $name"

# Read-only: how the running session picked its GPU, and what sysfs exposes for GPUs and power.
echo "== drm cards"
for c in /sys/class/drm/card[0-9]; do
  d=$c/device
  echo "$(basename $c) vendor=$(cat $d/vendor 2>/dev/null) device=$(cat $d/device 2>/dev/null) boot_vga=$(cat $d/boot_vga 2>/dev/null) driver=$(basename "$(readlink $d/driver)" 2>/dev/null)"
done
ls -l /dev/dri/by-path 2>/dev/null
echo "== power_supply"
for p in /sys/class/power_supply/*; do [ -e "$p" ] && echo "$(basename $p) type=$(cat $p/type) online=$(cat $p/online 2>/dev/null) status=$(cat $p/status 2>/dev/null)"; done
echo "== vulkan icds"; ls /usr/share/vulkan/icd.d/ /usr/share/glvnd/egl_vendor.d/ 2>&1
echo "== vulkan loader"; pacman -Q vulkan-icd-loader mesa nvidia-utils hyprland aquamarine 2>&1
echo "== shell adapter log"
grep -ahE "GPU adapter|Compositor GPU hint|Testing adapter|Selected GPU|  - .*vendor=" ~/.local/state/os-shell.log 2>/dev/null | tail -12
echo "== hyprland renderer"
grep -ahiE "drm|render|gpu|aq_" /run/user/$(id -u)/hypr/*/hyprland.log 2>/dev/null | head -15

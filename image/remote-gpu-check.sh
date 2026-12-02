# What renders the shell in this machine, and how much CPU it costs.
lspci 2>/dev/null | grep -iE "vga|3d|display" || echo "no PCI display device (Hyper-V synthetic video)"
ls /dev/dri 2>&1
vulkaninfo --summary 2>/dev/null | grep -E "deviceName|driverName" | head -4
nproc
top -b -n 2 -d 2 | grep -E "os-shell|Hyprland|foot" | tail -3
grep -aiE "vulkan|adapter|gpu|blade|llvmpipe|lavapipe" ~/.local/state/os-shell/*.log 2>/dev/null | tail -5

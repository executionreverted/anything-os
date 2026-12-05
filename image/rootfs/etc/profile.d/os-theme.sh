# Renders the OS theme for this user at login when its inputs changed (no-op otherwise, a few ms).
# System targets (fonts, GRUB, Firefox policies, icon theme) are refreshed in the background via
# passwordless sudo when available. See /usr/bin/os-theme.
if [ -r /usr/bin/os-theme ] && [ "$(id -u)" -ne 0 ] && [ -n "${HOME:-}" ]; then
  bash /usr/bin/os-theme auto >/dev/null 2>&1 || true
fi

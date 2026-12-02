# Renders the OS theme for this user at login when its inputs changed (no-op otherwise, a few ms).
# System targets (fonts, GRUB, Firefox policies, icon theme) are refreshed in the background via
# passwordless sudo when available. See /usr/local/bin/os-theme.
if [ -r /usr/local/bin/os-theme ] && [ "$(id -u)" -ne 0 ] && [ -n "${HOME:-}" ]; then
  bash /usr/local/bin/os-theme auto >/dev/null 2>&1 || true
fi

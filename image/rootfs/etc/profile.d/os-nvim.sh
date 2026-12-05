# The OS's Neovim config (LazyVim with the OS colours) for a user who has none, once. See /usr/bin/os-nvim-setup.
if [ -r /usr/bin/os-nvim-setup ] && command -v nvim >/dev/null 2>&1 && [ "$(id -u)" -ne 0 ] && [ -n "${HOME:-}" ]; then
  bash /usr/bin/os-nvim-setup >/dev/null 2>&1 || true
fi

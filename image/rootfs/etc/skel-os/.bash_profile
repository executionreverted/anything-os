# When auto-login happens on tty1, start the OS session (cage + os-shell) directly.
[[ -f ~/.bashrc ]] && . ~/.bashrc

if [ "$(tty)" = "/dev/tty1" ] && [ -z "${WAYLAND_DISPLAY:-}" ]; then
  /usr/bin/os-session
fi

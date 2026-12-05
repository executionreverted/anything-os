" OS defaults for Neovim: loaded before the user's own config, which wins over all of it.
if filereadable("/etc/xdg/nvim/os-defaults.lua")
  luafile /etc/xdg/nvim/os-defaults.lua
endif

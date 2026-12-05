-- OS defaults for Neovim. Read from /etc/xdg/nvim/sysinit.vim, before the user's own config,
-- so anything the user sets wins. No plugin manager, nothing is downloaded.
local o = vim.opt

vim.g.mapleader = " "
vim.g.maplocalleader = " "

-- look
o.termguicolors = true
o.number = true
o.relativenumber = false
o.cursorline = true
o.signcolumn = "yes"
o.scrolloff = 4
o.wrap = false
o.showmode = false
o.laststatus = 2
o.statusline = " %f %m%r%h%w%=%y  %l:%c  %P "
o.fillchars = { eob = " " }

-- editing
o.mouse = "a"
o.clipboard = "unnamedplus" -- needs wl-clipboard, which the image ships
o.undofile = true
o.swapfile = false
o.expandtab = true
o.shiftwidth = 2
o.tabstop = 2
o.smartindent = true
o.ignorecase = true
o.smartcase = true
o.splitright = true
o.splitbelow = true
o.updatetime = 250
o.timeoutlen = 400
o.completeopt = { "menu", "menuone", "noselect" }

-- Our colours, unless the user has a config of their own (which may pick another scheme).
local uv = vim.uv or vim.loop
local cfg = vim.fn.stdpath("config")
local has_own = uv.fs_stat(cfg .. "/init.lua") or uv.fs_stat(cfg .. "/init.vim")
if not has_own then
  pcall(vim.cmd.colorscheme, "os")
end

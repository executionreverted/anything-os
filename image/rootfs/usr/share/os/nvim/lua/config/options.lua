-- Options, loaded before lazy.nvim starts, after LazyVim's own defaults:
-- https://github.com/LazyVim/LazyVim/blob/main/lua/lazyvim/config/options.lua
-- Add yours here.

vim.opt.relativenumber = false

-- Fold markers without Nerd Font glyphs.
if vim.g.os_nerd_font ~= true then
  vim.opt.fillchars = vim.tbl_extend("force", vim.opt.fillchars:get(), { foldopen = "▾", foldclose = "▸" })
end

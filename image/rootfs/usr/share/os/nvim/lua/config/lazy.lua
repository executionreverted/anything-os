-- lazy.nvim, LazyVim and the plugins (after the LazyVim starter's lua/config/lazy.lua, Apache-2.0).
local uv = vim.uv or vim.loop
local data = vim.fn.stdpath("data")
local lazypath = data .. "/lazy/lazy.nvim"

-- 1. The image ships the plugins ready (/usr/share/os/nvim/lazy, their treesitter parsers in .../site):
--    a first start copies them, no download. Anything already in the user's data folder is kept.
local share = vim.env.OS_NVIM_SHARE or "/usr/share/os/nvim"
if not uv.fs_stat(lazypath) and uv.fs_stat(share .. "/lazy/lazy.nvim") then
  for _, dir in ipairs({ "lazy", "site" }) do
    if uv.fs_stat(share .. "/" .. dir) then
      vim.fn.mkdir(data .. "/" .. dir, "p")
      pcall(vim.fn.system, { "cp", "-a", "-n", share .. "/" .. dir .. "/.", data .. "/" .. dir .. "/" })
    end
  end
end

-- 2. Otherwise lazy.nvim comes from GitHub; LazyVim's installer window shows the rest.
if not uv.fs_stat(lazypath) then
  vim.api.nvim_echo({ { "First start: downloading the editor's plugins ...", "MoreMsg" } }, false, {})
  vim.cmd.redraw()
  local ok, out = pcall(vim.fn.system, {
    "git", "clone", "--filter=blob:none", "--branch=stable", "https://github.com/folke/lazy.nvim.git", lazypath,
  })
  if not ok or vim.v.shell_error ~= 0 then
    -- 3. Offline (or no git): plain Neovim with the OS colours and options, no error. The next start with
    --    a connection installs everything.
    if lazypath:match("/lazy/lazy%.nvim$") then
      vim.fn.delete(lazypath, "rf")
    end
    require("config.options")
    pcall(vim.cmd.colorscheme, "os")
    vim.api.nvim_echo({ { "" } }, false, {})
    vim.schedule(function()
      vim.notify(
        "The editor's plugins could not be downloaded (no network?). This is plain Neovim for now; "
          .. "they install the next time it starts online.",
        vim.log.levels.WARN
      )
    end)
    vim.g.os_plain = true
    return
  end
end
vim.opt.rtp:prepend(lazypath)

local nerd = vim.g.os_nerd_font == true
require("lazy").setup({
  spec = {
    -- LazyVim and its plugins
    { "LazyVim/LazyVim", import = "lazyvim.plugins" },
    -- ours: lua/plugins/*.lua (the OS colours, no Nerd Font needed, quiet offline)
    { import = "plugins" },
  },
  defaults = {
    -- only LazyVim's plugins lazy-load; set true to lazy-load your own too
    lazy = false,
    -- latest git commits: many plugins' releases are old
    version = false,
  },
  -- the installer window (first start) is already in the OS colours
  install = { colorscheme = { "os", "habamax" } },
  -- look for plugin updates in the background, quietly (:Lazy shows them)
  checker = { enabled = true, notify = false },
  change_detection = { notify = false },
  -- no luarocks: nothing here needs it, and it would want a Lua 5.1 toolchain
  rocks = { enabled = false },
  ui = {
    border = "rounded",
    icons = nerd and {} or {
      cmd = ":", config = "*", debug = "dbg ", event = "@", favorite = "*", ft = "ft ", init = "*",
      import = "+", keys = "key ", lazy = "lazy ", loaded = "●", not_loaded = "○", plugin = "",
      runtime = "rt ", require = "req ", source = "src ", start = ">", task = "-",
      list = { "●", "→", "*", "-" },
    },
  },
  performance = {
    rtp = {
      -- built-in plugins nobody here uses
      disabled_plugins = { "gzip", "tarPlugin", "tohtml", "tutor", "zipPlugin" },
    },
  },
})

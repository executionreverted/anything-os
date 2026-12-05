-- The OS colours. os-theme writes the "os" colorscheme (colors/os.lua) and its status line
-- (lua/lualine/themes/os.lua) from the current OS theme, and on a theme switch running editors reload it.
-- To use another scheme: install its plugin here and set colorscheme = "name".
local function os_colors()
  if not pcall(vim.cmd.colorscheme, "os") then
    vim.cmd.colorscheme("habamax") -- os-theme has not written colors/os.lua yet
  end
end

return {
  {
    "LazyVim/LazyVim",
    opts = {
      colorscheme = os_colors,
      news = { lazyvim = false, neovim = false },
    },
  },

  -- LazyVim's default schemes: not needed, not downloaded.
  { "folke/tokyonight.nvim", enabled = false },
  { "catppuccin/nvim", name = "catppuccin", enabled = false },

  {
    "lualine.nvim",
    optional = true,
    opts = function(_, opts)
      opts.options = opts.options or {}
      -- lua/lualine/themes/os.lua; lualine reads it again on every colorscheme change
      opts.options.theme = function()
        return #vim.api.nvim_get_runtime_file("lua/lualine/themes/os.lua", false) > 0 and "os" or "auto"
      end
      -- flat blocks, no powerline arrows
      opts.options.section_separators = { left = "", right = "" }
      opts.options.component_separators = { left = "", right = "" }
    end,
  },

  -- The buffer tabs keep the scheme's BufferLine* groups.
  { "bufferline.nvim", optional = true, opts = { options = { themable = true } } },
}

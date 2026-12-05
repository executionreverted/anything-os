-- The start screen and motion.
return {
  {
    "snacks.nvim",
    optional = true,
    opts = function(_, opts)
      opts.scroll = vim.tbl_deep_extend("force", opts.scroll or {}, { enabled = false }) -- no smooth-scroll animation
      if vim.tbl_get(opts, "dashboard", "preset") then
        local v = vim.version()
        opts.dashboard.preset.header = ("Neovim %d.%d.%d"):format(v.major, v.minor, v.patch)
      end
    end,
  },
}

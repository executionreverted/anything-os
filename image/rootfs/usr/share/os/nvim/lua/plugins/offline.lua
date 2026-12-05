-- Quiet without a network or a compiler. LazyVim installs treesitter parsers, mason tools and language
-- servers on its own; offline, or without the tree-sitter CLI and a C compiler, every attempt ends in an error
-- message. Here, what is missing waits until it can be installed: the next start online (and, for
-- parsers, with `tree-sitter` and `cc` on PATH) installs it as LazyVim would.
local uv = vim.uv or vim.loop

-- One DNS lookup per session, and only when something is missing.
local function online()
  if vim.g.os_online == nil then
    local ok, res = pcall(uv.getaddrinfo, "github.com", "https", { socktype = "stream" })
    vim.g.os_online = ok and type(res) == "table" and #res > 0
  end
  return vim.g.os_online
end

local function toolchain()
  local cc = vim.env.CC ~= nil or vim.fn.executable("cc") == 1 or vim.fn.executable("gcc") == 1
  return cc and vim.fn.executable("tree-sitter") == 1
end

return {
  {
    "nvim-treesitter",
    optional = true,
    -- LazyVim's build step compiles every parser again (and reports an error without a toolchain).
    build = function()
      local ok, TS = pcall(require, "nvim-treesitter")
      if ok and TS.update and toolchain() then
        TS.update(nil, { summary = true })
      end
    end,
    opts = function(_, opts)
      local ok, TS = pcall(require, "nvim-treesitter")
      if not ok or not TS.get_installed or type(opts.ensure_installed) ~= "table" then
        return
      end
      local have = {}
      for _, lang in ipairs(TS.get_installed()) do
        have[lang] = true
      end
      local missing = vim.tbl_filter(function(lang) return not have[lang] end, opts.ensure_installed)
      if #missing > 0 and not (toolchain() and online()) then
        opts.ensure_installed = vim.tbl_filter(function(lang) return have[lang] end, opts.ensure_installed)
      end
    end,
  },

  {
    "mason.nvim",
    optional = true,
    -- LazyVim's setup, with the download skipped while offline.
    config = function(_, opts)
      require("mason").setup(opts)
      local mr = require("mason-registry")
      mr:on("package:install:success", function()
        vim.defer_fn(function()
          -- a server just installed may serve the open buffer
          require("lazy.core.handler.event").trigger({ event = "FileType", buf = vim.api.nvim_get_current_buf() })
        end, 100)
      end)
      local missing = vim.tbl_filter(function(tool)
        local ok, yes = pcall(mr.is_installed, tool)
        return not (ok and yes)
      end, opts.ensure_installed or {})
      if #missing == 0 or not online() then
        return
      end
      mr.refresh(function(success)
        if success == false then
          return
        end
        for _, tool in ipairs(missing) do
          local ok, p = pcall(mr.get_package, tool)
          if ok and not p:is_installed() then
            p:install()
          end
        end
      end)
    end,
  },

  {
    "nvim-lspconfig",
    optional = true,
    -- Offline, a language server that is not installed yet is left off for this session (mason could not
    -- download it, and starting it would fail).
    opts = function(_, opts)
      if not (vim.lsp.config and opts.servers) then
        return
      end
      local missing = {}
      for name, server in pairs(opts.servers) do
        local on = server == true or (type(server) == "table" and server.enabled ~= false)
        if name ~= "*" and on then
          local ok, cfg = pcall(function() return vim.lsp.config[name] end)
          local cmd = ok and cfg and cfg.cmd
          if type(cmd) == "table" and type(cmd[1]) == "string" and vim.fn.executable(cmd[1]) == 0 then
            missing[#missing + 1] = name
          end
        end
      end
      if #missing > 0 and not online() then
        for _, name in ipairs(missing) do
          if type(opts.servers[name]) ~= "table" then
            opts.servers[name] = {}
          end
          opts.servers[name].enabled = false
        end
      end
    end,
  },
}

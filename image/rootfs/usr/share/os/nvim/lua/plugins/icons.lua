-- Without a Nerd Font (vim.g.os_nerd_font, init.lua): plain characters where LazyVim and its plugins draw
-- icon glyphs, so nothing shows as an empty box. With one, this file changes nothing.
if vim.g.os_nerd_font == true then
  return {}
end

local kinds = {}
for _, k in ipairs({
  "Array", "Boolean", "Class", "Codeium", "Color", "Control", "Collapsed", "Constant", "Constructor", "Copilot",
  "Enum", "EnumMember", "Event", "Field", "File", "Folder", "Function", "Interface", "Key", "Keyword", "Method",
  "Module", "Namespace", "Null", "Number", "Object", "Operator", "Package", "Property", "Reference", "Snippet",
  "String", "Struct", "Supermaven", "TabNine", "Text", "TypeParameter", "Unit", "Value", "Variable",
}) do
  kinds[k] = ""
end
local diagnostics = { Error = "E", Warn = "W", Hint = "H", Info = "I" }

return {
  {
    "LazyVim/LazyVim",
    opts = {
      icons = {
        misc = { dots = "…" },
        ft = { octo = "", gh = "", ["markdown.gh"] = "" },
        dap = {
          Stopped = { "> ", "DiagnosticWarn", "DapStoppedLine" },
          Breakpoint = "● ",
          BreakpointCondition = "◆ ",
          BreakpointRejected = { "x ", "DiagnosticError" },
          LogPoint = ".>",
        },
        diagnostics = diagnostics,
        git = { added = "+", modified = "~", removed = "-" },
        kinds = kinds,
      },
    },
  },

  -- file type icons as letters
  { "mini.icons", optional = true, opts = { style = "ascii" } },

  {
    "snacks.nvim",
    optional = true,
    opts = function(_, opts)
      opts.picker = vim.tbl_deep_extend("force", opts.picker or {}, {
        icons = {
          files = { enabled = false },
          keymaps = { nowait = "! " },
          undo = { saved = "* " },
          ui = { live = "~ ", selected = "● ", unselected = "○ " },
          git = {
            commit = "", staged = "●", added = "+", deleted = "-", ignored = "!", modified = "~",
            renamed = ">", unmerged = "=", untracked = "?",
          },
          diagnostics = { Error = "E ", Warn = "W ", Hint = "H ", Info = "I " },
          lsp = { unavailable = "-", enabled = "+ ", disabled = "- ", attached = "* " },
          kinds = kinds,
        },
      })
      opts.notifier = vim.tbl_deep_extend("force", opts.notifier or {}, {
        icons = { error = "E ", warn = "W ", info = "I ", debug = "D ", trace = "T " },
      })
      local keys = vim.tbl_get(opts, "dashboard", "preset", "keys")
      for _, key in ipairs(keys or {}) do
        key.icon = ""
      end
    end,
  },

  {
    "lualine.nvim",
    optional = true,
    opts = function(_, opts)
      -- the clock without its glyph
      opts.sections = opts.sections or {}
      opts.sections.lualine_z = { function() return os.date("%R") end }
    end,
  },

  {
    "bufferline.nvim",
    optional = true,
    opts = {
      options = {
        show_buffer_icons = false,
        show_buffer_close_icons = false,
        show_close_icon = false,
        modified_icon = "●",
        left_trunc_marker = "<",
        right_trunc_marker = ">",
      },
    },
  },

  { "which-key.nvim", optional = true, opts = { icons = { mappings = false } } },

  {
    "noice.nvim",
    optional = true,
    opts = {
      cmdline = {
        format = {
          cmdline = { icon = ":" },
          search_down = { icon = "/" },
          search_up = { icon = "?" },
          filter = { icon = "$" },
          lua = { icon = "lua" },
          help = { icon = "help" },
          input = { icon = ">" },
        },
      },
      popupmenu = { kind_icons = false },
    },
  },

  {
    "gitsigns.nvim",
    optional = true,
    opts = {
      signs = { delete = { text = "_" }, topdelete = { text = "‾" } },
      signs_staged = { delete = { text = "_" }, topdelete = { text = "‾" } },
    },
  },

  {
    "todo-comments.nvim",
    optional = true,
    opts = {
      keywords = {
        FIX = { icon = "!" }, TODO = { icon = "*" }, HACK = { icon = "!" }, WARN = { icon = "!" },
        PERF = { icon = "~" }, NOTE = { icon = "i" }, TEST = { icon = "t" },
      },
    },
  },

  { "trouble.nvim", optional = true, opts = { icons = { folder_closed = "+ ", folder_open = "- ", kinds = kinds } } },
}

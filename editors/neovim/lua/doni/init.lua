local M = {}

M.config = {
  lsp = {
    cmd = { "doni-lsp" },
    autostart = true,
    format_on_save = true,
  },
  eval = {
    cmd = "doni",
    split = "vertical",
  },
  -- Color of code by the thread it runs on (needs the LSP). Set a color to
  -- false to keep the theme's color for that thread.
  thread_colors = {
    io = "#61afef", -- constructor: file I/O thread
    audio = "#e06c75", -- realtime: audio thread
    interpreter = "#98c379", -- meta: interpreter thread
  },
}

function M.setup(opts)
  M.config = vim.tbl_deep_extend("force", M.config, opts or {})

  require("doni.treesitter").setup()
  require("doni.colors").setup(M.config.thread_colors)
  require("doni.lsp").setup(M.config.lsp)
  require("doni.eval").setup(M.config.eval)
  require("doni.commands").setup()
end

return M

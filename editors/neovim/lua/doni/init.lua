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
}

function M.setup(opts)
  M.config = vim.tbl_deep_extend("force", M.config, opts or {})

  require("doni.treesitter").setup()
  require("doni.lsp").setup(M.config.lsp)
  require("doni.eval").setup(M.config.eval)
  require("doni.commands").setup()
end

return M

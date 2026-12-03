local M = {}

function M.setup()
  vim.api.nvim_create_user_command("DoniEval", function()
    require("doni.eval").eval_file()
  end, { desc = "Evaluate current Doni file" })

  vim.api.nvim_create_user_command("DoniEvalSelection", function()
    require("doni.eval").eval_selection()
  end, { range = true, desc = "Evaluate selected Doni code" })

  vim.api.nvim_create_user_command("DoniInstallParser", function()
    if require("doni.treesitter").build(true) then
      vim.notify("doni: tree-sitter parser installed")
      for _, buf in ipairs(vim.api.nvim_list_bufs()) do
        if vim.bo[buf].filetype == "doni" then
          require("doni.treesitter").start(buf)
        end
      end
    end
  end, { desc = "Rebuild the Doni tree-sitter parser" })

  vim.api.nvim_create_user_command("DoniFormat", function()
    vim.lsp.buf.format({ name = "doni-lsp" })
  end, { desc = "Format current Doni file" })
end

return M

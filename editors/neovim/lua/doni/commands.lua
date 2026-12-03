local M = {}

function M.setup()
  vim.api.nvim_create_user_command("DoniEval", function()
    require("doni.eval").eval_file()
  end, { desc = "Evaluate current Doni file" })

  vim.api.nvim_create_user_command("DoniEvalSelection", function()
    require("doni.eval").eval_selection()
  end, { range = true, desc = "Evaluate selected Doni code" })
end

return M

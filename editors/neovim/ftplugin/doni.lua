vim.bo.commentstring = "// %s"
vim.bo.shiftwidth = 2
vim.bo.tabstop = 2
vim.bo.expandtab = true

vim.keymap.set("n", "<leader>dr", "<cmd>DoniEval<cr>", {
  buffer = true,
  desc = "Run current Doni file",
})

vim.keymap.set("v", "<leader>de", "<cmd>DoniEvalSelection<cr>", {
  buffer = true,
  desc = "Evaluate selected Doni code",
})

vim.bo.commentstring = "// %s"
vim.bo.shiftwidth = 4
vim.bo.tabstop = 4
vim.bo.expandtab = true

require("doni.treesitter").start(0)

vim.keymap.set("n", "<leader>dr", "<cmd>DoniEval<cr>", {
  buffer = true,
  desc = "Run current Doni file",
})

vim.keymap.set("v", "<leader>de", ":DoniEvalSelection<cr>", {
  buffer = true,
  desc = "Evaluate selected Doni code",
})

vim.keymap.set("n", "<leader>df", "<cmd>DoniFormat<cr>", {
  buffer = true,
  desc = "Format current Doni file",
})

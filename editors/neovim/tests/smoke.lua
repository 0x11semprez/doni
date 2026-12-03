-- Headless smoke test for the Neovim plugin, run from the repository root:
--   nvim --headless -u NONE -l editors/neovim/tests/smoke.lua
-- Exits non-zero if the plugin fails to load, detect the filetype or parse.

vim.opt.rtp:prepend("editors/neovim")
vim.cmd("filetype plugin on")

require("doni").setup({ lsp = { autostart = false } })

vim.cmd("edit examples/demo.doni")
assert(vim.bo.filetype == "doni", "filetype not detected: " .. vim.bo.filetype)

local tree = vim.treesitter.get_parser(0, "doni"):parse()[1]
assert(not tree:root():has_error(), "tree-sitter reported a parse error in demo.doni")

for _, group in pairs(require("doni.colors").groups) do
  local hl = vim.api.nvim_get_hl(0, { name = group })
  assert(hl.fg ~= nil, "thread color group missing: " .. group)
end

io.stdout:write("neovim smoke test passed\n")

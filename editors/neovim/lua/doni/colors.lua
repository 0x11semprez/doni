local M = {}

-- One color per thread. The LSP marks identifiers and block keywords with
-- a semantic-token modifier naming the thread their block runs on:
--   constructor -> ioThread, realtime -> audioThread, meta -> interpreterThread
local groups = {
  io = "@lsp.mod.ioThread.doni",
  audio = "@lsp.mod.audioThread.doni",
  interpreter = "@lsp.mod.interpreterThread.doni",
}

local function apply(colors)
  for thread, group in pairs(groups) do
    local color = colors[thread]
    if color then
      -- `default` lets a colorscheme or the user override the group.
      vim.api.nvim_set_hl(0, group, { fg = color, default = true })
    end
  end
end

---@param colors table<string, string|false> hex colors keyed by io/audio/interpreter
function M.setup(colors)
  apply(colors)
  vim.api.nvim_create_autocmd("ColorScheme", {
    group = vim.api.nvim_create_augroup("doni_thread_colors", { clear = true }),
    callback = function()
      apply(colors)
    end,
  })
end

M.groups = groups

return M

local M = {}

function M.setup(opts)
  vim.api.nvim_create_autocmd("FileType", {
    pattern = "doni",
    callback = function(ev)
      if not opts.autostart then
        return
      end

      local client_id = vim.lsp.start({
        name = "doni-lsp",
        cmd = opts.cmd,
        root_dir = vim.fs.root(ev.buf, { ".git", "Cargo.toml" }),
        capabilities = vim.lsp.protocol.make_client_capabilities(),
      })

      if client_id then
        vim.lsp.buf_attach_client(ev.buf, client_id)
      end
    end,
  })
end

return M

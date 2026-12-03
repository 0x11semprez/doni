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

      -- LazyVim (vim.g.autoformat) already formats on save through LSP.
      if opts.format_on_save and vim.g.autoformat == nil then
        vim.api.nvim_create_autocmd("BufWritePre", {
          buffer = ev.buf,
          callback = function()
            vim.lsp.buf.format({ bufnr = ev.buf, name = "doni-lsp", timeout_ms = 1000 })
          end,
        })
      end
    end,
  })
end

return M

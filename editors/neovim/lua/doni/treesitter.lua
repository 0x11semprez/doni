local M = {}

local function plugin_root()
  local source = debug.getinfo(1, "S").source:sub(2)
  return vim.fn.fnamemodify(source, ":p:h:h:h")
end

local function grammar_dir()
  return vim.fs.joinpath(plugin_root(), "..", "..", "tree-sitter-doni")
end

local function parser_path()
  return vim.fs.joinpath(plugin_root(), "parser", "doni.so")
end

local function is_stale(target, source)
  local t = vim.uv.fs_stat(target)
  local s = vim.uv.fs_stat(source)
  if not t then
    return true
  end
  return s ~= nil and s.mtime.sec > t.mtime.sec
end

--- Compile the tree-sitter parser into the plugin's parser/ directory.
--- Uses the tree-sitter CLI when present, otherwise a C compiler.
---@param force boolean? rebuild even if the parser is up to date
---@return boolean ok
function M.build(force)
  local grammar = grammar_dir()
  local parser_c = vim.fs.joinpath(grammar, "src", "parser.c")
  local out = parser_path()

  if not force and not is_stale(out, parser_c) then
    return true
  end

  if not vim.uv.fs_stat(parser_c) then
    vim.notify("doni: grammar sources not found at " .. grammar, vim.log.levels.ERROR)
    return false
  end

  vim.fn.mkdir(vim.fs.dirname(out), "p")

  local cmd
  if vim.fn.executable("tree-sitter") == 1 then
    cmd = { "tree-sitter", "build", "-o", out, grammar }
  else
    local cc = vim.env.CC or "cc"
    cmd = { cc, "-shared", "-fPIC", "-O2", "-I", vim.fs.joinpath(grammar, "src"), parser_c, "-o", out }
  end

  local result = vim.system(cmd, { text = true }):wait()
  if result.code ~= 0 then
    vim.notify("doni: parser build failed:\n" .. (result.stderr or ""), vim.log.levels.ERROR)
    return false
  end

  return true
end

function M.setup()
  M.build(false)
end

--- Start tree-sitter highlighting in a buffer.
---@param buf integer
function M.start(buf)
  local ok, err = pcall(vim.treesitter.start, buf, "doni")
  if not ok then
    vim.notify_once("doni: highlighting unavailable: " .. tostring(err), vim.log.levels.WARN)
  end
end

return M

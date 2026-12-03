local M = {}

local output_buf = nil
local output_win = nil

function M.setup(opts)
  M.opts = opts
end

local function get_output_buf()
  if output_buf and vim.api.nvim_buf_is_valid(output_buf) then
    return output_buf
  end

  output_buf = vim.api.nvim_create_buf(false, true)
  vim.api.nvim_set_option_value("buftype", "nofile", { buf = output_buf })
  vim.api.nvim_set_option_value("filetype", "doni-output", { buf = output_buf })
  vim.api.nvim_buf_set_name(output_buf, "[Doni Output]")
  return output_buf
end

local function show_output()
  if output_win and vim.api.nvim_win_is_valid(output_win) then
    return
  end

  local buf = get_output_buf()
  local split_cmd = M.opts.split == "horizontal" and "split" or "vsplit"
  vim.cmd(split_cmd)
  output_win = vim.api.nvim_get_current_win()
  vim.api.nvim_win_set_buf(output_win, buf)
  vim.cmd("wincmd p")
end

function M.eval_file()
  local file = vim.api.nvim_buf_get_name(0)
  if file == "" then
    vim.notify("doni: buffer has no file", vim.log.levels.WARN)
    return
  end

  vim.cmd("silent write")
  show_output()

  local buf = get_output_buf()
  vim.api.nvim_set_option_value("modifiable", true, { buf = buf })
  vim.api.nvim_buf_set_lines(buf, 0, -1, false, { "Running " .. file .. "..." })

  vim.fn.jobstart({ "doni", "run", file }, {
    stdout_buffered = true,
    stderr_buffered = true,
    on_stdout = function(_, data)
      if data then
        vim.schedule(function()
          if vim.api.nvim_buf_is_valid(buf) then
            vim.api.nvim_set_option_value("modifiable", true, { buf = buf })
            vim.api.nvim_buf_set_lines(buf, 0, -1, false, data)
            vim.api.nvim_set_option_value("modifiable", false, { buf = buf })
          end
        end)
      end
    end,
    on_stderr = function(_, data)
      if data then
        vim.schedule(function()
          if vim.api.nvim_buf_is_valid(buf) then
            vim.api.nvim_set_option_value("modifiable", true, { buf = buf })
            local lines = vim.api.nvim_buf_get_lines(buf, 0, -1, false)
            for _, line in ipairs(data) do
              table.insert(lines, line)
            end
            vim.api.nvim_buf_set_lines(buf, 0, -1, false, lines)
            vim.api.nvim_set_option_value("modifiable", false, { buf = buf })
          end
        end)
      end
    end,
  })
end

function M.eval_selection()
  local start_pos = vim.fn.getpos("'<")
  local end_pos = vim.fn.getpos("'>")
  local lines = vim.api.nvim_buf_get_lines(0, start_pos[2] - 1, end_pos[2], false)
  local code = table.concat(lines, "\n")

  show_output()

  local buf = get_output_buf()
  vim.api.nvim_set_option_value("modifiable", true, { buf = buf })
  vim.api.nvim_buf_set_lines(buf, 0, -1, false, { "Evaluating selection..." })

  vim.fn.jobstart({ "doni", "eval", code }, {
    stdout_buffered = true,
    stderr_buffered = true,
    on_stdout = function(_, data)
      if data then
        vim.schedule(function()
          if vim.api.nvim_buf_is_valid(buf) then
            vim.api.nvim_set_option_value("modifiable", true, { buf = buf })
            vim.api.nvim_buf_set_lines(buf, 0, -1, false, data)
            vim.api.nvim_set_option_value("modifiable", false, { buf = buf })
          end
        end)
      end
    end,
    on_stderr = function(_, data)
      if data then
        vim.schedule(function()
          if vim.api.nvim_buf_is_valid(buf) then
            vim.api.nvim_set_option_value("modifiable", true, { buf = buf })
            local lines_buf = vim.api.nvim_buf_get_lines(buf, 0, -1, false)
            for _, line in ipairs(data) do
              table.insert(lines_buf, line)
            end
            vim.api.nvim_buf_set_lines(buf, 0, -1, false, lines_buf)
            vim.api.nvim_set_option_value("modifiable", false, { buf = buf })
          end
        end)
      end
    end,
  })
end

return M

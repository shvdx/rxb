local SHELL = 'com.superlogical.terminal.shell'

local LIST_WAIT_MAX = 25
local GIGABYTE = 1e9
local MEGABYTE = 1e6

local SMALL_BOUNDS = { 0.3, 0.4, 0.4, 0.2 }

local STAY_AFTER_ERROR = '"$@" || { printf "enter closes this pane "; read -r _; }'
local SYSTEMS = { { id = 'ios', name = 'iOS' }, { id = 'android', name = 'Android' } }

local function check(result, err)
  if err ~= nil then
    error(err, 0)
  end

  return result
end

local function read_phones(ctx)
  local result = check(rex.exec.session(
    { 'rxb', 'sim', 'ls', '--json' },
    { block = ctx.block_id, timeout = LIST_WAIT_MAX }
  ))

  if result.timed_out then
    error('rxb sim ls gave no answer in ' .. LIST_WAIT_MAX .. ' s', 0)
  end
  if not result.ok then
    error(result.output, 0)
  end

  return check(rex.json.decode(result.output))
end

local function size_text(size)
  if type(size) ~= 'number' then
    return nil
  end
  if size >= GIGABYTE then
    return string.format('%.1f GB', size / GIGABYTE)
  end

  return string.format('%d MB', math.ceil(size / MEGABYTE))
end

local function row(verb, phone, detail)
  return {
    id = verb .. ' ' .. phone.id,
    title = verb .. ' ' .. phone.name,
    subtitle = phone.runtime,
    detail = detail,
  }
end

local function rows_of(phones)
  local rows = {}

  for _, phone in ipairs(phones) do
    if phone.state == 'booted' or phone.state == 'booting' then
      table.insert(rows, row('Open', phone, phone.state))
      table.insert(rows, row('Shut down', phone, phone.state))
    end
  end

  for _, phone in ipairs(phones) do
    if phone.state == 'shut down' then
      table.insert(rows, row('Boot', phone, size_text(phone.size)))
    end
  end

  for _, system in ipairs(SYSTEMS) do
    local is_set_up = false

    for _, phone in ipairs(phones) do
      is_set_up = is_set_up or phone.platform == system.id
    end

    if not is_set_up then
      table.insert(rows, {
        id = 'Set up ' .. system.id,
        title = 'Set up ' .. system.name,
        icon = 'plus',
      })
    end
  end

  return rows
end

local function block(options)
  return rex.layout.block { flavor = SHELL, label = 'rxb_sim', options = options }
end

local function command(...)
  return { command = { '/bin/sh', '-c', STAY_AFTER_ERROR, 'rxb_sim', 'rxb', 'sim', ... } }
end

local function split(ctx, options)
  check(rex.session.new_split {
    anchor_id = ctx.block_id,
    direction = 'horizontal',
    side = 'after',
    focus = true,
    layout = block(options),
  })
end

local function float(options)
  check(rex.session.new_layer { bounds = SMALL_BOUNDS, focus = false, layout = block(options) })
end

rex.action {
  name = 'rxb_sim',
  title = 'Simulators',
  description = 'Boot, open or shut down an iOS or Android simulator with rxb sim',
  keywords = 'rxb sim ios iphone ipad android pixel emulator',
  run = function(ctx)
    local answer, why, detail = rex.ui.pick {
      title = 'Simulators',
      placeholder = 'Filter simulators',
      items = rows_of(read_phones(ctx)),
    }

    if why == 'cancelled' or why == 'timeout' then
      return
    end
    if answer == nil then
      error('no list of simulators: ' .. (detail or why), 0)
    end

    local setup_id = answer:match '^Set up (.+)$'
    local down_id = answer:match '^Shut down (.+)$'
    local shown_id = answer:match '^Open (.+)$' or answer:match '^Boot (.+)$'

    if setup_id ~= nil then
      split(ctx, { initial_input = ' rxb sim setup ' .. setup_id .. '\r' })
    elseif down_id ~= nil then
      float(command('shutdown', down_id))
    else
      split(ctx, command('open', assert(shown_id)))
    end
  end,
}

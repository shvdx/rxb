-- Installed by `rxb rex install`, which overwrites this file.
local SHELL = 'com.superlogical.terminal.shell'

local LIST_WAIT_MAX = 25
local FOCUS_CHECK = 0.05
local FOCUS_CHECKS_MAX = 40

local GIGABYTE = 1e9
local MEGABYTE = 1e6

local SYSTEMS = { android = 'Android', ios = 'iOS' }
local SMALL_BOUNDS = { 0.3, 0.4, 0.4, 0.2 }
local STAY_AFTER_ERROR = '"$@" || { printf "enter closes this pane "; read -r _; }'
local THEN_FOCUS_OPENER = '; [ -z "$0" ] || rex focus "$0"'

local function check(result, err)
  if err ~= nil then
    error(err, 0)
  end

  return result
end

local function pick(title, items)
  local answer, why, detail = rex.ui.pick { title = title, items = items }

  if answer == nil and why ~= 'cancelled' and why ~= 'timeout' then
    error('no list of simulators: ' .. (detail or why), 0)
  end

  return answer
end

local function is_mac(ctx)
  local result = check(rex.exec.session({ 'uname', '-s' }, { block = ctx.block_id }))

  if result.timed_out then
    error('uname gave no answer', 0)
  end

  return result.ok and result.output:match '^%s*(%S*)' == 'Darwin'
end

local function pick_system(ctx)
  if not is_mac(ctx) then
    return 'android'
  end

  return pick('Simulators', {
    { id = 'android', title = SYSTEMS.android },
    { id = 'ios', title = SYSTEMS.ios },
  })
end

local function read_phones(ctx, system)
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

  local own = {}

  for _, phone in ipairs(check(rex.json.decode(result.output))) do
    if phone.platform == system then
      table.insert(own, phone)
    end
  end

  return own
end

local function phones_in(phones, states)
  local found = {}

  for _, phone in ipairs(phones) do
    if states[phone.state] then
      table.insert(found, phone)
    end
  end

  return found
end

local function pick_verb(system, running, stopped)
  local items = { { id = 'setup', title = 'Setup' } }

  if #stopped > 0 then
    table.insert(items, { id = 'boot', title = 'Boot' })
  end

  if #running > 0 then
    local detail = #running == 1 and running[1].name or #running .. ' booted'

    table.insert(items, { id = 'open', title = 'Open', detail = detail })
    table.insert(items, { id = 'shutdown', title = 'Shut down', detail = detail })
  end

  return pick(SYSTEMS[system] .. ' Simulator', items)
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

local function pick_phone(title, phones)
  if #phones == 1 then
    return phones[1].id
  end

  local items = {}

  for _, phone in ipairs(phones) do
    table.insert(items, {
      id = phone.id,
      title = phone.name,
      subtitle = phone.runtime,
      detail = size_text(phone.size),
    })
  end

  return pick(title, items)
end

local function focused_block_id()
  local view = check(rex.session.view {})

  for _, window in ipairs(view.windows or {}) do
    if window.window_id == view.active_window_id then
      return window.focused_block_id
    end
  end

  return nil
end

local function retake_focus_from_picker(ctx, block_id)
  for _ = 1, FOCUS_CHECKS_MAX do
    rex.sleep(FOCUS_CHECK)

    if focused_block_id() == ctx.block_id then
      rex.session.focus_block { block_id = block_id }
      return
    end
  end
end

local function block(options)
  return rex.layout.block { flavor = SHELL, label = 'rxb_sim', options = options }
end

local function split(ctx, options)
  local created = check(rex.session.new_split {
    anchor_id = ctx.block_id,
    direction = 'horizontal',
    side = 'after',
    focus = true,
    layout = block(options),
  })

  retake_focus_from_picker(ctx, created.block_ids[1])
end

local function float(ctx, options)
  local created = check(rex.session.new_layer {
    bounds = SMALL_BOUNDS,
    focus = true,
    layout = block(options),
  })

  retake_focus_from_picker(ctx, created.block_ids[1])
end

local function show(ctx, title, phones)
  local id = pick_phone(title, phones)

  if id ~= nil then
    split(ctx, {
      command = { '/bin/sh', '-c', STAY_AFTER_ERROR, 'rxb_sim', 'rxb', 'sim', 'open', id },
    })
  end
end

local function shut_down(ctx, phones)
  local id = pick_phone('Shut down', phones)
  local script = STAY_AFTER_ERROR .. THEN_FOCUS_OPENER
  local opener = ctx.block_id or ''

  if id ~= nil then
    float(ctx, { command = { '/bin/sh', '-c', script, opener, 'rxb', 'sim', 'shutdown', id } })
  end
end

rex.action {
  name = 'rxb_sim',
  title = 'Simulators',
  description = 'Set up, boot, open or shut down an iOS or Android simulator with rxb sim',
  keywords = 'rxb sim ios iphone ipad android pixel emulator',
  run = function(ctx)
    local system = pick_system(ctx)

    if system == nil then
      return
    end

    local phones = read_phones(ctx, system)
    local running = phones_in(phones, { booted = true, booting = true })
    local stopped = phones_in(phones, { ['shut down'] = true })

    local verb = pick_verb(system, running, stopped)

    if verb == 'setup' then
      split(ctx, { initial_input = ' rxb sim setup ' .. system .. '\r' })
    elseif verb == 'boot' then
      show(ctx, 'Boot', stopped)
    elseif verb == 'open' then
      show(ctx, 'Open', running)
    elseif verb == 'shutdown' then
      shut_down(ctx, running)
    end
  end,
}

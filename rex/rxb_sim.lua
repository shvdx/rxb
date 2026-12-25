-- Installed by `rxb rex install`, which overwrites this file.
local SHELL = 'com.superlogical.terminal.shell'

local ANSWER_WAIT_MAX = 25
local FOCUS_CHECK = 0.05
local FOCUS_CHECKS_MAX = 40
local QUICK_SECONDS_MAX = 3

local MEGABYTE = 1e6
local GIGABYTE = 1e9
local GIBIBYTE = 1024 ^ 3

local STORAGES_GB = { 6, 8, 12, 16, 24, 32, 48, 64 }
local RAMS_GB = { 1, 2, 3, 4, 6, 8, 12, 16 }

local SYSTEMS = { android = 'Android', ios = 'iOS' }
local RUNNING = { booted = true, booting = true }
local STOPPED = { ['shut down'] = true }

local MARK = 'rxb_answer'
local MORE = 'more'
local BACK = {}
local SKIPPED = {}

local SMALL_BOUNDS = { 0.3, 0.4, 0.4, 0.2 }
local WIDE_BOUNDS = { 0.2, 0.3, 0.6, 0.4 }

local STAY_AFTER_ERROR = '"$@" || { printf "enter closes this pane "; read -r _; }'
local THEN_MENU = [[
system=$1 verb=$2 model=$3 started=$(date +%s); shift 3
if "$@"; then
  nohup rex do rxb_sim -b "$0" system="$system" verb="$verb" model="$model" \
    from="$REX_BLOCK" seconds=$(($(date +%s) - started)) >/dev/null 2>&1 &
  sleep 0.5
else
  printf "enter closes this pane "; read -r _; rex focus "$0"
fi
]]

local function check(result, err)
  if err ~= nil then
    error(err, 0)
  end

  return result
end

local function answer_or_back(answer, why, detail)
  if answer ~= nil then
    return answer
  end

  if why ~= 'cancelled' then
    error('no answer: ' .. (detail or why), 0)
  end

  return BACK
end

local function pick(title, items)
  return answer_or_back(rex.ui.pick { title = title, items = items })
end

local function walk(steps)
  local asked = {}
  local index = 1

  while index <= #steps do
    local outcome = steps[index]()

    if outcome == BACK then
      index = table.remove(asked)

      if index == nil then
        return BACK
      end
    else
      if outcome ~= SKIPPED then
        table.insert(asked, index)
      end

      index = index + 1
    end
  end
end

local function runs_here(ctx)
  if ctx.server ~= nil then
    return false
  end

  if ctx.block_id == nil then
    return true
  end

  return check(rex.session.describe_block { block_id = ctx.block_id }).block.host == nil
end

local function finished(result, words)
  if result == nil or result.timed_out then
    error(words .. ' gave no answer in ' .. ANSWER_WAIT_MAX .. ' s', 0)
  end

  return result
end

local function run_there(ctx, command)
  local options = { block = ctx.block_id, timeout = ANSWER_WAIT_MAX }

  return check(rex.exec.session(command, options))
end

local function is_mac(ctx)
  local command = { 'uname', '-s' }

  local result = ctx.is_here and check(rex.exec(command, { timeout = ANSWER_WAIT_MAX }))
    or run_there(ctx, command)
  local system = finished(result, 'uname').stdout or result.output

  return result.ok and system:match '^%s*(%S*)' == 'Darwin'
end

local function start_here(words)
  local shell = os.getenv 'SHELL' or '/bin/sh'
  local started = check(rex.exec.start { shell, '-lc', 'echo ' .. MARK .. '; ' .. words })

  return function()
    local result = finished(started:wait(ANSWER_WAIT_MAX), words)

    return result.ok, result.ok and result.stdout:match(MARK .. '%s*(.*)') or result.stderr
  end
end

local function start_there(ctx, words)
  return function()
    local result = finished(run_there(ctx, { '/bin/sh', '-c', words }), words)

    return result.ok, result.output
  end
end

local function start_rxb(ctx, words)
  words = 'rxb sim ' .. words
  local finish = ctx.is_here and start_here(words) or start_there(ctx, words)
  local answer

  return function()
    if answer == nil then
      local is_ok, text = finish()

      if not is_ok then
        error(text, 0)
      end

      answer = check(rex.json.decode(text))
    end

    return answer
  end
end

local function start_choices(ctx, system, more)
  return start_rxb(ctx, 'create ' .. system .. ' --choices' .. (more or ''))
end

local function only(phones, key, wanted)
  local found = {}

  for _, phone in ipairs(phones) do
    if wanted[phone[key]] then
      table.insert(found, phone)
    end
  end

  return found
end

local function gigabytes(bytes, unit)
  return string.format('%.4g GB', math.floor(bytes / unit * 10 + 0.5) / 10)
end

local function size_text(phone)
  if phone.size == nil then
    return nil
  end

  if phone.size >= GIGABYTE then
    return gigabytes(phone.size, GIGABYTE)
  end

  return string.format('%d MB', math.ceil(phone.size / MEGABYTE))
end

local function about_text(phone)
  local texts = { phone.runtime }

  if phone.storage ~= nil then
    table.insert(texts, gigabytes(phone.storage, GIBIBYTE) .. ' storage')
  end

  if phone.ram ~= nil then
    table.insert(texts, gigabytes(phone.ram, GIBIBYTE) .. ' RAM')
  end

  return table.concat(texts, ', ')
end

local function rows_of(phones)
  local running, stopped = {}, {}

  for _, phone in ipairs(phones) do
    local is_stopped = STOPPED[phone.state]

    table.insert(is_stopped and stopped or running, {
      id = phone.id,
      title = phone.name,
      subtitle = about_text(phone),
      detail = is_stopped and size_text(phone) or phone.state,
    })
  end

  for _, row in ipairs(stopped) do
    table.insert(running, row)
  end

  return running
end

local function booted_text(phones)
  local running = only(phones, 'state', RUNNING)

  return #running > 0 and #running .. ' booted' or nil
end

local function newest_id(phones, model)
  local newest

  for _, phone in ipairs(phones) do
    local is_model = phone.name == model or phone.name:gsub(' %(%d+%)$', '') == model

    if is_model and (newest == nil or (phone.size or 0) < (newest.size or 0)) then
      newest = phone
    end
  end

  return newest and newest.id
end

local function newest_first(phones, model)
  local rows = rows_of(phones)
  local id = newest_id(phones, model)

  for index, row in ipairs(rows) do
    if row.id == id then
      table.insert(rows, 1, table.remove(rows, index))
      break
    end
  end

  return rows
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

local function open_pane(ctx, open, place, options)
  place.focus = true
  place.layout = rex.layout.block { flavor = SHELL, label = 'rxb_sim', options = options }

  local block_id = check(open(place)).block_ids[1]

  if ctx.is_called_back then
    check(rex.session.disown_block { block_ids = { block_id } })
  end

  retake_focus_from_picker(ctx, block_id)
end

local function run_in_split(ctx, verb, id)
  local place = { anchor_id = ctx.block_id, direction = 'horizontal', side = 'after' }

  open_pane(ctx, rex.session.new_split, place, {
    command = { '/bin/sh', '-c', STAY_AFTER_ERROR, 'rxb_sim', 'rxb', 'sim', verb, id },
  })
end

local function run_in_float(ctx, bounds, menu, ...)
  local command = { '/bin/sh', '-c', THEN_MENU, ctx.block_id or '' }

  for _, word in ipairs { menu.system, menu.verb or '', menu.model or '', 'rxb', 'sim', ... } do
    table.insert(command, word)
  end

  open_pane(ctx, rex.session.new_layer, { bounds = bounds }, { command = command })
end

local function is_still_there(ctx, block_id, seconds)
  local focused = focused_block_id()
  local is_quick = seconds <= QUICK_SECONDS_MAX

  if focused ~= block_id and not (is_quick and focused == ctx.block_id) then
    return false
  end

  for _ = 1, FOCUS_CHECKS_MAX do
    if rex.session.describe_block { block_id = block_id } == nil then
      break
    end

    rex.sleep(FOCUS_CHECK)
  end

  rex.session.focus_block { block_id = ctx.block_id }

  return true
end

local function pick_os(systems, more)
  local items = {}

  for index, system in ipairs(systems) do
    local detail = system.is_installed and 'installed' or 'downloads several GB'

    table.insert(items, { id = tostring(index), title = system.name, detail = detail })
  end

  if more ~= nil then
    table.insert(items, { id = MORE, title = more })
  end

  local answer = pick('OS', items)

  return systems[tonumber(answer)] or answer
end

local function quoted(word)
  return "'" .. word:gsub("'", "'\\''") .. "'"
end

local function ask_ios_version(ctx)
  local version =
    answer_or_back(rex.ui.input { title = 'iOS version', placeholder = '26.1' })

  if version == BACK then
    return BACK
  end

  local choices = start_choices(ctx, 'ios', ' --os ' .. quoted(version:match '^%s*(.-)%s*$'))()

  return choices.systems[1], choices
end

local function choose_os(ctx, system, installed)
  local all = system == 'android' and start_choices(ctx, system, ' --all') or nil

  while true do
    local choices = installed()
    local os_choice = pick_os(choices.systems, 'Other versions')

    if os_choice == BACK then
      return BACK
    end

    if os_choice == MORE and all ~= nil then
      choices = all()
      os_choice = pick_os(choices.systems, nil)
    elseif os_choice == MORE then
      os_choice, choices = ask_ios_version(ctx)
    end

    if os_choice ~= BACK then
      return os_choice, choices
    end
  end
end

local function size_in(text)
  local number, unit = text:lower():match '^%s*([%d%.]+)%s*(%a*)%s*$'
  local size = tonumber(number or '')

  if size == nil or (unit ~= '' and unit ~= 'gb' and unit ~= 'mb') then
    return nil
  end

  return unit == 'mb' and size / 1024 or size
end

local function size_rows(sizes, limits)
  local rows = { { id = tostring(limits.usual), title = limits.usual .. ' GB', detail = 'usual' } }

  for _, size in ipairs(sizes) do
    if size ~= limits.usual and size >= limits.least and size <= limits.most then
      table.insert(rows, { id = tostring(size), title = size .. ' GB' })
    end
  end

  return rows
end

local function agrees_to(title, size, warning)
  local answer = pick(title .. ', ' .. size .. ' GB', {
    { id = 'change', title = 'Choose another', subtitle = 'Warning: ' .. warning },
    { id = 'take', title = 'Take ' .. size .. ' GB anyway' },
  })

  return answer == 'take'
end

local function pick_size(title, sizes, limits, is_whole)
  if limits == nil then
    return SKIPPED
  end

  local label = title

  while true do
    local answer = answer_or_back(rex.ui.pick {
      title = label,
      placeholder = 'Pick one or type your own',
      items = size_rows(sizes, limits),
      allow_other = true,
    })

    if answer == BACK then
      return BACK
    end

    local size = size_in(type(answer) == 'table' and answer.text or answer)
    local is_valid = size ~= nil and size >= limits.least and (size % 1 == 0 or not is_whole)

    label = is_valid and title or title .. ', at least ' .. limits.least .. ' GB'

    if is_valid and (size <= limits.most or agrees_to(title, size, limits.warning)) then
      return size
    end
  end
end

local function create(ctx, system, installed)
  local os_choice, choices, model, storage, ram

  local outcome = walk {
    function()
      os_choice, choices = choose_os(ctx, system, installed)
      return os_choice
    end,
    function()
      model = pick(os_choice.name, os_choice.models)
      return model
    end,
    function()
      storage = pick_size('Storage', STORAGES_GB, choices.storage_gb, true)
      return storage
    end,
    function()
      ram = pick_size('RAM', RAMS_GB, choices.ram_gb, false)
      return ram
    end,
  }

  if outcome == BACK then
    return BACK
  end

  local words = { 'create', system, model }

  local function add(option, value)
    if value ~= '' and value ~= SKIPPED then
      table.insert(words, option)
      table.insert(words, tostring(value))
    end
  end

  add('--os', os_choice.version)
  add('--storage', storage)
  add('--ram', ram)

  local menu = { system = system, verb = 'open', model = model }

  run_in_float(ctx, WIDE_BOUNDS, menu, unpack(words))
end

local function pick_and_run(ctx, verb, title, rows)
  local id = pick(title, rows)

  if id == BACK then
    return BACK
  end

  run_in_split(ctx, verb, id)
end

local function shut_down(ctx, system, running)
  local id = #running == 1 and running[1].id or pick('Shut down', rows_of(running))

  if id == BACK then
    return BACK
  end

  run_in_float(ctx, SMALL_BOUNDS, { system = system }, 'shutdown', id)
end

local function delete(ctx, system, stopped)
  while true do
    local id = pick('Delete', rows_of(stopped))

    if id == BACK then
      return BACK
    end

    local phone = only(stopped, 'id', { [id] = true })[1]
    local answer = pick('Delete ' .. phone.name .. '?', {
      { id = 'keep', title = 'Keep it' },
      { id = 'delete', title = 'Delete it with its apps and data', detail = size_text(phone) },
    })

    if answer == 'delete' then
      run_in_float(ctx, SMALL_BOUNDS, { system = system }, 'delete', id, '--yes')
    end

    if answer ~= BACK then
      return
    end
  end
end

local function pick_system(phones)
  local items = {}

  for _, id in ipairs { 'android', 'ios' } do
    local detail = booted_text(only(phones, 'platform', { [id] = true }))

    table.insert(items, { id = id, title = SYSTEMS[id], detail = detail })
  end

  return pick('Simulators', items)
end

local function pick_verb(system, phones, running, stopped)
  local items = {
    { id = 'setup', title = 'Setup' },
    { id = 'create', title = 'Create' },
  }

  if #phones > 0 then
    table.insert(items, { id = 'open', title = 'Open', detail = booted_text(phones) })
  end

  if #running > 0 then
    local detail = #running == 1 and running[1].name or booted_text(running)

    table.insert(items, { id = 'shutdown', title = 'Shut down', detail = detail })
  end

  if #phones > 0 then
    table.insert(items, { id = 'list', title = 'List', detail = tostring(#phones) })
  end

  if #stopped > 0 and system == 'android' then
    table.insert(items, { id = 'edit', title = 'Edit' })
  end

  if #stopped > 0 then
    table.insert(items, { id = 'delete', title = 'Delete' })
  end

  return pick(SYSTEMS[system] .. ' Simulator', items)
end

local function act(ctx, system, loads, start)
  local phones = only(loads.phones(), 'platform', { [system] = true })
  local running = only(phones, 'state', RUNNING)
  local stopped = only(phones, 'state', STOPPED)

  local verbs = {
    setup = function()
      run_in_float(ctx, WIDE_BOUNDS, { system = system }, 'setup', system)
    end,
    create = function()
      return create(ctx, system, loads[system])
    end,
    open = function()
      return pick_and_run(ctx, 'open', 'Open', newest_first(phones, start.model))
    end,
    shutdown = function()
      return shut_down(ctx, system, running)
    end,
    list = function()
      return pick_and_run(ctx, 'open', 'Simulators', rows_of(phones))
    end,
    edit = function()
      return pick_and_run(ctx, 'edit', 'Edit', rows_of(stopped))
    end,
    delete = function()
      return delete(ctx, system, stopped)
    end,
  }

  local verb = start.verb or pick_verb(system, phones, running, stopped)

  while verb ~= BACK do
    if verbs[verb]() ~= BACK then
      return
    end

    verb = pick_verb(system, phones, running, stopped)
  end

  return BACK
end

rex.action {
  name = 'rxb_sim',
  title = 'Simulators',
  description = 'Set up, create, open, shut down or list iOS and Android simulators with rxb sim',
  keywords = 'rxb sim ios iphone ipad android pixel emulator',
  args = {
    system = 'string?',
    verb = 'string?',
    model = 'string?',
    from = 'string?',
    seconds = 'integer?',
  },
  run = function(ctx, args)
    ctx.is_here = runs_here(ctx)
    ctx.is_called_back = args.from ~= nil

    local has_ios = is_mac(ctx)
    local loads = {
      phones = start_rxb(ctx, 'list --json'),
      android = start_choices(ctx, 'android'),
      ios = has_ios and start_choices(ctx, 'ios') or nil,
    }

    if ctx.is_called_back and not is_still_there(ctx, args.from, args.seconds or 0) then
      return
    end

    local start = { verb = args.verb ~= '' and args.verb or nil, model = args.model }

    if not has_ios then
      act(ctx, 'android', loads, start)
      return
    end

    local system = args.system or pick_system(loads.phones())

    while system ~= BACK do
      if act(ctx, system, loads, start) ~= BACK then
        return
      end

      start = {}
      system = pick_system(loads.phones())
    end
  end,
}

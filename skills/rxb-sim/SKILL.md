---
name: rxb-sim
description: Use an iOS simulator from the shell with rxb sim, simctl and devicectl. Read the screen as text, tap, type, swipe, press buttons, launch apps, take screenshots. Use when asked to open, try, test or check an app or a screen in an iPhone or iPad simulator.
---
<!-- Installed by `rxb skills install`, which overwrites this file. -->

# rxb sim

rxb reads and touches the screen. Apple's `simctl` and `devicectl` do everything else. It needs a
Mac with Xcode, and works without a visible window.

If `rxb` has no `sim ui` command, it's too old. Ask the user to run `rxb upgrade`.

## Pick a simulator

```sh
rxb sim ls                       # names, what is running and its id
xcrun simctl boot "iPhone 17"    # `rxb sim boot` would show its live screen in a terminal
```

With one simulator running, leave `--device` out. With several, pass `--device NAME` or its id to
every command. The user may be using a running simulator themselves: ask before you use one that you
didn't start, or make your own with `xcrun simctl create`, and delete only that one afterwards.

## Look, act, look again

```sh
xcrun simctl launch booted com.apple.Preferences
rxb sim ui --wait Settings
```

```
Settings 402x874                          the app in front and the screen's size
heading "Settings" 82,140
button "General" 201,406                  role, name, where to tap
switch "Grid" = "0" 1114,398              = its value
field = "Search" 201,822                  no name, only a value
button "Send" (disabled) 350,60
```

```sh
rxb sim tap General              # by name, or a part of it that fits one element
rxb sim tap '#save'              # by accessibility id
rxb sim tap 201 406              # by position, from `ui`
rxb sim tap Photos --hold 1      # long press, in seconds
rxb sim type "hello"             # into the field that has the focus, so tap it first
rxb sim press enter              # enter, delete, tab, escape, space, left, right, up, down
rxb sim press cmd+a              # with cmd, shift, ctrl, option
rxb sim press home               # home, lock, volume-up, volume-down, action
rxb sim swipe up                 # the finger moves up, so the page scrolls down
rxb sim swipe 300 400 100 400    # from one point to another
```

- An app takes a few seconds to come to the front, and `ui` shows the old one until then. After
  `launch`, use `ui --wait` with the app's name. It also waits for any text on the screen, up to 15
  seconds.
- `ui` waits until the screen is still, and `tap` waits up to 4 seconds for its name. Don't sleep.
- Run `ui` after every action that changes the screen. Positions are only good for the screen they
  were read from.
- Only what is on the screen is listed. Swipe to find more.
- If several elements have the name, `tap` lists them with their positions.
- `type` pastes letters a US keyboard doesn't have, which replaces the simulator's clipboard.
- Games, maps and web pages may list little. Take a screenshot then. Its pixels are not positions:
  divide them by its width over the width `ui` prints.

## Everything else

`booted` means the running simulator. With several running, use an id from `rxb sim ls`.

```sh
xcrun simctl install booted path/to/My.app
xcrun simctl launch booted com.example.app
xcrun simctl terminate booted com.example.app
xcrun simctl listapps booted
xcrun simctl openurl booted https://example.com
xcrun simctl io booted screenshot out.png
xcrun simctl ui booted appearance dark        # or light
xcrun simctl privacy booted grant location com.example.app
xcrun simctl shutdown "iPhone 17"
xcrun devicectl device orientation set --device ID landscapeLeft   # or portrait
```

To let the user watch, ask them to run `rxb sim open "iPhone 17"` in a pane. It shows everything you
do, live. Don't open it yourself in a shell without a terminal.

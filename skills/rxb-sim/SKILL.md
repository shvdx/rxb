---
name: rxb-sim
description: Use an iOS simulator or an Android emulator from the shell. Read the screen as text, tap, type, swipe, press buttons, launch apps, take screenshots, with rxb sim, simctl and devicectl on iOS and with Google's android tool and adb on Android. Use when asked to open, try, test or check an app or a screen in an iPhone or iPad simulator or an Android emulator.
---
<!-- Installed by `rxb skills install`, which overwrites this file. -->

# rxb sim

On iOS rxb reads and touches the screen, and Apple's `simctl` and `devicectl` do everything else. It
needs a Mac with Xcode, and works without a visible window. On Android use Google's `android` tool
and `adb`: go to [Android](#android).

If `rxb` has no `sim ui` command, it's too old. Ask the user to run `rxb upgrade`.

## iOS: pick a simulator

```sh
rxb sim list                     # names, state, size, and the id of what is running
xcrun simctl boot "iPhone 17"    # `rxb sim boot` would show its live screen in a terminal
```

With one simulator running, leave `--device` out. With several, pass `--device NAME` or its id to
every command. The user may be using a running simulator themselves: ask before you use one that you
didn't start, or make your own with `rxb sim create ios "iPhone 17"`, and delete only that one
afterwards.

## iOS: look, act, look again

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

## iOS: everything else

`booted` means the running simulator. With several running, use an id from `rxb sim list`.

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

## Android

`rxb sim list` prints the id of a running phone, like `emulator-5554`. Pass it to every command. The
same rule as on iOS: ask before you use a phone that you didn't start.

```sh
rxb sim list
rxb sim create android "Pixel 9"     # a new phone, with --os 16, --storage 16, --ram 6 if needed
rxb sim ui --device emulator-5554    # fails on Android, and prints where Google's tool is
rxb sim boot "Pixel 9" | cat         # boots it, and doesn't show its live screen
rxb sim shutdown "Pixel 9"
```

If the tool is missing, ask the user to run `rxb sim setup android` in a terminal. It asks them
before it downloads, and so does `create` for an Android version that isn't installed. `adb` is in
`platform-tools` of the same SDK folder. Use both with their full path, they are often not on the
`PATH`.

```sh
android --no-metrics layout --flat --no-idle --device=emulator-5554
android --no-metrics input tap 'text=Connected devices' --device=emulator-5554
android --no-metrics input tap --wait=5000 'desc=Navigate up' --device=emulator-5554
android --no-metrics input text "hello" 'class=EditText' --device=emulator-5554
android --no-metrics input scroll --match=first --until='text=System' 'scrollable=true' --device=emulator-5554
android --no-metrics input key back --device=emulator-5554    # home, enter, power, --ctrl a
```

- Always pass `--no-metrics`, else it sends usage data to Google.
- `layout` prints JSON with a `center` for every element. Pass `--no-idle`: without it, it fails
  while something on the screen keeps moving, like a timer. In `input tap`, `--idle-interval=0` does
  that.
- A name matches a part of the text and ignores case. For the exact text use a pattern,
  `'text=/^Apps$/'`, also when it has a comma in it.
- If several elements match, it fails and lists them. Use the exact text then, or tap a position
  with `adb`.
- After opening an app or a page, use `--wait` with something that is on it, in milliseconds.
- `input text` replaces what is in the field.
- The first command installs a small helper app from Google on the phone. While it runs,
  `uiautomator` doesn't work.

```sh
adb -s emulator-5554 install path/to/app.apk
adb -s emulator-5554 shell monkey -p com.example.app 1                      # opens an app
adb -s emulator-5554 shell am force-stop com.example.app
adb -s emulator-5554 shell pm list packages -3
adb -s emulator-5554 shell am start -a android.intent.action.VIEW -d https://example.com
adb -s emulator-5554 shell input tap 433 925                                # in pixels, as in `layout`
adb -s emulator-5554 exec-out screencap -p > out.png                        # the same pixels
adb -s emulator-5554 shell cmd uimode night yes                             # dark mode, or no
adb -s emulator-5554 emu rotate
```

## Let the user watch

The live screen shows everything you do. In Rex, when `REX_BLOCK` is set, open it next to your own
pane:

```sh
rxb sim open "iPhone 17" --split right    # or left, up, down
```

It returns at once and doesn't take the focus. Do it once, and only if the user wants to watch. The
pane is theirs then, so don't close it. Anywhere else ask the user to run `rxb sim open "iPhone 17"`
in a pane. Never run `rxb sim open` without `--split` yourself, it needs a terminal. All of this is
the same for an Android phone.

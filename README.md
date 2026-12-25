# `rxb`

A terminal toolbox: a git and pull request view, live iOS and Android simulators over kitty graphics
(Rex, Ghostty), and a task list. It's opinionated, built from first principles, and grows whenever I
need something. Use it if it fits, patch it if it doesn't.

The colors come from your terminal's theme, light or dark.

[diff](#diff) · [sim](#sim) · [task](#task)

<table>
  <tr>
    <td valign="top">
      <picture>
        <source media="(prefers-color-scheme: light)" srcset="assets/sim-ios-light.png">
        <img width="333" alt="rxb sim: an iPhone" src="assets/sim-ios-dark.png">
      </picture>
      <br><sub>rxb&nbsp;sim:&nbsp;iOS&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;</sub>
    </td>
    <td valign="top">
      <picture>
        <source media="(prefers-color-scheme: light)" srcset="assets/sim-android-light.png">
        <img width="333" alt="rxb sim: an Android phone" src="assets/sim-android-dark.png">
      </picture>
      <br><sub>rxb&nbsp;sim:&nbsp;Android&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;</sub>
    </td>
    <td valign="top">
      <picture>
        <source media="(prefers-color-scheme: light)" srcset="assets/diff-changes-light.png">
        <img width="760" alt="rxb diff: changes" src="assets/diff-changes-dark.png">
      </picture>
      <br><sub>rxb&nbsp;diff:&nbsp;changes&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;</sub>
    </td>
    <td valign="top">
      <picture>
        <source media="(prefers-color-scheme: light)" srcset="assets/diff-commits-light.png">
        <img width="760" alt="rxb diff: commits" src="assets/diff-commits-dark.png">
      </picture>
      <br><sub>rxb&nbsp;diff:&nbsp;commits&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;</sub>
    </td>
    <td valign="top">
      <picture>
        <source media="(prefers-color-scheme: light)" srcset="assets/diff-pr-light.png">
        <img width="760" alt="rxb diff: a pull request" src="assets/diff-pr-dark.png">
      </picture>
      <br><sub>rxb&nbsp;diff:&nbsp;a&nbsp;pull&nbsp;request&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;</sub>
    </td>
    <td valign="top">
      <picture>
        <source media="(prefers-color-scheme: light)" srcset="assets/task-list-light.png">
        <img width="760" alt="rxb task: the list" src="assets/task-list-dark.png">
      </picture>
      <br><sub>rxb&nbsp;task:&nbsp;the&nbsp;list&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;</sub>
    </td>
    <td valign="top">
      <picture>
        <source media="(prefers-color-scheme: light)" srcset="assets/task-page-light.png">
        <img width="760" alt="rxb task: a task's page" src="assets/task-page-dark.png">
      </picture>
      <br><sub>rxb&nbsp;task:&nbsp;a&nbsp;task's&nbsp;page&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;</sub>
    </td>
  </tr>
</table>

## Install

On macOS or Linux (x86_64 or arm64):

```sh
curl -fsSL https://raw.githubusercontent.com/shvdx/rxb/main/install.sh | sh
```

The script downloads the release build for your machine, checks its sha256 and puts `rxb` in
`~/.local/bin`. If that folder isn't on your `PATH`, it adds it to `~/.zshenv`, `~/.bash_profile`
or `~/.profile`. On fish it prints the `fish_add_path` line to run instead.

| Variable             | Effect                                      |
| -------------------- | ------------------------------------------- |
| `RXB_INSTALL_DIR`    | install somewhere other than `~/.local/bin` |
| `RXB_VERSION`        | install a given release, like `v0.1.1`      |
| `RXB_NO_MODIFY_PATH` | leave shell profiles alone                  |

On Windows, download `rxb-x86_64-pc-windows-msvc.zip` from the
[releases page](https://github.com/shvdx/rxb/releases).

To update, run `rxb upgrade`. It checks the latest release and reinstalls over the current binary
when a newer one exists.

To build from source you need Rust 1.89 or newer and a C compiler (for the bundled SQLite):

```sh
cargo install --git https://github.com/shvdx/rxb
```

To teach your agents how to use rxb, install its skills. Run it again after an upgrade:

```sh
rxb skills install
```

It writes to `~/.agents/skills`, which Codex, opencode, pi and Gemini CLI read, and to
`~/.claude/skills` for Claude Code.

To get the simulators into Rex's command palette, run this. Run it again after an upgrade:

```sh
rxb rex install
```

For a key, add this to your `init.lua`:

```lua
rex.bind('alt+s', 'rxb_sim')
```

## diff

A keyboard-first git view: stage changes down to single lines, browse commits with a graph, switch
branches, resolve conflicts, commit, fetch, pull and push. Run it inside a repository:

```sh
rxb diff                    # opens on the Diff tab
rxb diff -t commits         # or start on another tab: diff, commits, prs, stash
rxb diff pr 12              # opens pull request #12 on the PRs tab
rxb diff pr 12 owner/repo   # any GitHub repo, no checkout needed; PRs is the only tab
```

Press `?` for every key.

**Diff** lists conflicts, changes, staged files and local branches on the left, and the diff of
the selected file on the right. Stage or unstage a folder, a file, one change or a selection of
lines with `space`. `c` commits what is staged, and `e` opens the file in your git editor (vi,
vim, nvim, nano and emacs open at the cursor's line).

<p>
  <img width="49%" alt="The Diff tab: changed and staged files and branches on the left, the diff of a file on the right, dark theme" src="assets/diff-changes-dark.png">
  <img width="49%" alt="The same in a light theme" src="assets/diff-changes-light.png">
</p>

**Commits** shows the branches on the left, with remote branches folded under their remote, and
the log of the selected branch with its graph on the right. `enter` opens a commit's diff.

<p>
  <img width="49%" alt="The Commits tab: branches on the left, the log with its graph on the right, dark theme" src="assets/diff-commits-dark.png">
  <img width="49%" alt="The same in a light theme" src="assets/diff-commits-light.png">
</p>

**PRs** needs the [GitHub CLI](https://cli.github.com) (`gh`), logged in. The left pane has
Open, Merged and Closed with the repo's totals, then the authors of the picked status. The list
shows the newest 200, and its last row loads the next 200. `enter` opens a pull request with three
tabs:

- **Overview**: the description, pending review comments, and the conversation. Each review lists
  its comments with the lines they were left on. `enter` on one opens Changes at that line.
- **Checks**: workflow jobs. `enter` expands a job into its steps, or opens a step in the browser.
- **Changes**: all changes, or one commit, then its files and diff. Lines with comments carry a
  `●` and the comments sit under them. `enter` on such a line lets you reply (`r`) or resolve
  (`x`).

<p>
  <img width="49%" alt="A pull request's Changes: its commits, files, and a diff with a comment and its reply under the line, dark theme" src="assets/diff-pr-dark.png">
  <img width="49%" alt="The same in a light theme" src="assets/diff-pr-light.png">
</p>

A review stays on your machine until you send it: `c` on diff lines adds a pending comment, and `R`
sends them all as a comment, an approval or a request for changes. An approval without any text asks
first. `c` in Overview comments on the pull request right away. If something can't be sent, your
text is kept in `~/.local/state/rxb/unsent`. `M` merges (merge, squash or rebase) or closes it, and
asks before it does.

**Stash** is not built yet.

### Keys

| Key                   | Does                                  |
| --------------------- | ------------------------------------- |
| `tab` / `S-tab`       | switch tab                            |
| `j` / `k`, `gg` / `G` | move, top, bottom                     |
| `enter` / `l`         | open a file, folder or commit         |
| `h`                   | fold, go to the parent, back to files |
| `space`               | stage or unstage; switch branch       |
| `V`, `y`              | select lines, copy them               |
| `]` / `[`             | next or previous change               |
| `s`                   | split or inline diff                  |
| `/`, `n` / `N`        | find, next or previous match          |
| `o` / `t`             | take ours or theirs in a conflict     |
| `c`                   | commit                                |
| `f` / `p` / `P`       | fetch, pull, push                     |
| `:`                   | run a shell command                   |
| `r`                   | reload                                |
| `q`                   | quit                                  |

In a pull request:

| Key                | Does                                            |
| ------------------ | ----------------------------------------------- |
| `1`-`3`, `h` / `l` | Overview, Checks, Changes                       |
| `c`                | comment on diff lines; in Overview, on the PR   |
| `R`                | send the review                                 |
| `enter`            | on a commented line: reply (`r`), resolve (`x`) |
| `d` `d`            | delete a pending comment in Overview            |
| `Y`                | copy a link to the lines or file                |
| `M`                | merge or close                                  |
| `o`                | open in the browser                             |
| `esc`              | back, then close                                |

### Mouse

Click a tab, file, folder, branch, commit or pull request to pick it. In PRs, a click on a
filter applies it, and a click on the row already picked opens it, like `enter`. The wheel
scrolls the pane under the pointer. Dragging over the diff selects those lines and copies them.
Hold `shift` (or `option` in some terminals) to use the terminal's own text selection.

### Terminal support

rxb asks the terminal for its colors and builds its tints from them, so it follows light and dark
themes. On Windows it uses built-in colors. Copying uses OSC 52, so the terminal has to allow
clipboard writes.

## sim

iOS simulators and Android emulators in a terminal pane: the live screen in the device's own frame,
with mouse and keyboard. It needs a Mac, with Xcode for iOS, and a terminal on the same Mac that
shows kitty graphics from shared memory, like [Rex](https://www.superlogical.com/rex) or
[Ghostty](https://ghostty.org).

<p>
  <img width="40%" alt="An iPhone 17 simulator in a terminal pane, with its toolbar under the phone, dark theme" src="assets/sim-ios-dark.png">
  <img width="40%" alt="The same in a light theme" src="assets/sim-ios-light.png">
</p>
<p>
  <img width="40%" alt="A Pixel 9 emulator in a terminal pane, its toolbar has a Back button too, dark theme" src="assets/sim-android-dark.png">
  <img width="40%" alt="The same in a light theme" src="assets/sim-android-light.png">
</p>

```sh
rxb sim setup android            # downloads the emulator and its tools, asks first
rxb sim setup ios                # checks that Xcode is there
rxb sim create android           # asks for the Android version, model, storage and RAM
rxb sim create ios               # asks for the iOS version and model
rxb sim create android "Pixel 9" --os 16 --storage 16 --ram 6
rxb sim create ios "iPhone 17" --os 26.1

rxb sim open                     # asks which one, boots it if needed and shows its live screen
rxb sim open "iPhone 17" --split right    # in a new pane: up, down, left or right
rxb sim shutdown "iPhone 17"     # without a name it asks which one
rxb sim list                     # what you have: system, state, size on the Mac, storage, RAM, id
rxb sim edit "Pixel 9"           # opens an Android phone's settings in git's editor
rxb sim delete "iPhone 17"       # deletes it with its apps and data, asks first
rxb sim boot "iPhone 17"         # like open, but in a script it only boots
```

Without `--os`, `create` takes the newest version you have. It asks before it downloads another one.
`--split` works in Rex and Ghostty.

In Rex, the command palette can do all of this too, once you've run [`rxb rex install`](#install).

Click to tap, drag to swipe and scroll with the wheel. A swipe up from the bottom edge goes home.
The buttons on an iPhone's frame work too.

What you type goes to the simulator, shortcuts like `cmd+a` included. The on-screen keyboard stays,
so you can click its emoji and language keys. Pasting goes through the simulator's clipboard and
replaces what was in it. On Android `cmd` works as `ctrl`, `esc` goes back, and a held key repeats.

`ctrl+x` closes the screen and leaves the simulator running in the background, `ctrl+c` does the
same. `rxb sim open` brings it back. `ctrl+q`, pressed twice, shuts the simulator down.

The toolbar has these buttons:

- **Back**, only on Android, goes back a page or closes the keyboard.
- **Home** goes to the home screen.
- **Lock** locks the phone, and wakes it again.
- **Screenshot** saves a full-size PNG to the Desktop.
- **Rotate** turns the phone a quarter to the right.
- **Dark mode** switches between light and dark.

While most of the screen moves, rxb draws it at 64% of its width and height to keep it smooth. It's
sharp again as soon as it stops.

### For agents

`rxb skills install` teaches agents how to use all of this.

On iOS these work without the live screen, and it shows what they do when it's open:

```sh
rxb sim ui                       # prints what's on the screen, with names and positions
rxb sim ui --wait Settings       # waits for an app or a text to appear first
rxb sim tap General              # taps it by name, or a position: rxb sim tap 201 406
rxb sim tap Photos --hold 1      # a long press
rxb sim type "hello"             # types into the field that has the focus
rxb sim swipe up                 # or down, left, right, or between two points
rxb sim press home               # a button, or a key like enter or cmd+a
```

With several simulators running, add `--device "iPhone 17"`. For the rest, like installing apps or
screenshots, use Apple's `xcrun simctl`.

On Android agents use Google's `android` tool and `adb`. `rxb sim setup android` downloads both, and
`rxb sim ui` prints where the tool is.

## task

A task list for all your projects, kept in one SQLite database on your machine.

<p>
  <img width="49%" alt="The task list: tasks of three projects grouped by state, with sub-issues under their task, dark theme" src="assets/task-list-dark.png">
  <img width="49%" alt="The same in a light theme" src="assets/task-list-light.png">
</p>

Register each project once, in its top folder:

```sh
cd ~/code/app
rxb task init APP                # tasks here get ids like APP-1
rxb task init APP "My app"       # or give it a name; without one it's the folder's name
```

A project can be any folder, it doesn't have to be a git repository. Then:

```sh
rxb task                         # opens the task list
rxb task add "Fix the login"     # adds to the project you're in, from any folder below it
rxb task add "Fix the login" --notes "Fails after a restart"
rxb task add "Test it" --under APP-1   # adds a sub-issue
rxb task ls                      # prints the open tasks
rxb task mv APP-1 progress       # moves it to another state
rxb task mv APP-2 --under APP-1  # makes it a sub-issue; `--under none` takes it out
rxb task show APP-1              # prints one task with its notes and activity
rxb task comment APP-1 "text"    # adds a comment; without text it reads what you pipe in
rxb task replies --by "claude"   # what others wrote or moved since claude's last entry
```

The states are the ones Linear uses: `backlog`, `todo`, `progress` and `review`, then `done`,
`canceled` and `duplicate`, which close a task. Tasks can't be deleted, only closed.

A task can have sub-issues, one level deep. They're listed right under it, each with its own state,
and the task shows how many are closed, like `2/5`. A sub-issue whose task isn't in the same tab
stands alone with that task's id. Closing a task leaves its sub-issues open and says how many. On a
task's page, `enter` opens the sub-issue under the cursor, and the other keys act on it too.

**Open** shows the open tasks of every project, and **Closed** the rest, newest first. `/`
filters both. In a tall enough window, a pane under the list shows the picked task with the start of
its notes.

`enter` opens a task on its own page. `e` there opens it in `$VISUAL` or `$EDITOR`: the first line
is the title, everything after it the notes. `m` adds a comment the same way. Below the notes, the
page lists who added the task, comments and every change of state, with who did it and when. That
name is your login, or whatever `--by "someone"` says on `add`, `mv` and `comment`, up to 32
characters.

<p>
  <img width="49%" alt="A task's page: notes, sub-issues, and a conversation with an agent, dark theme" src="assets/task-page-dark.png">
  <img width="49%" alt="The same in a light theme" src="assets/task-page-light.png">
</p>

A `●` marks a task that someone else added, commented on or moved since you last opened it, and the
tabs count them. Opening the task clears it.

New tasks go to the backlog. A task that changes state goes to the bottom of its new group.

### Keys

| Key                   | Does                                       |
| --------------------- | ------------------------------------------ |
| `tab` / `S-tab`       | switch between Open and Closed             |
| `j` / `k`, `gg` / `G` | move, top, bottom                          |
| `J` / `K`             | move the task down or up in its group      |
| `^d` / `^u`           | half a page down or up                     |
| `space`               | done; again to reopen                      |
| `c`                   | close as done, canceled or duplicate       |
| `b` / `t` / `s` / `r` | to backlog, todo, in progress, in review   |
| `a`                   | add a task                                 |
| `A`                   | add a sub-issue to the task                |
| `enter` / `esc`       | open the task, go back                     |
| `e`                   | edit the title; on a page, the whole task  |
| `m`                   | on a page: comment                         |
| `d` `d`               | on a page: delete the comment              |
| `/`                   | search ids, titles and notes; `esc` clears |
| `p`                   | show one project, or all                   |
| `?`                   | every key                                  |
| `q`                   | quit                                       |

### For agents

`rxb skills install` teaches agents to pick up tasks, comment on them and hand them over to you.

`--by` is meant for agents. With a name that isn't yours, `mv` only moves a task from backlog to
`todo`, or to `review` when it's finished. You decide if it's done. In a shell that an agent runs,
known by `$AI_AGENT` or `$CLAUDECODE`, a name other than yours is required.

`replies` is how an agent finds your answers, on every task it added, moved or commented on. An
answer stays in the list until the agent writes on that task again. Moves on closed tasks are left
out, they need no answer.

### Where it's stored

`~/.local/share/rxb/tasks.db`, or `$XDG_DATA_HOME/rxb/tasks.db` when that is set. On Windows it's
`%LOCALAPPDATA%\rxb\tasks.db`.

## License

[MIT + NO CLAUDE](LICENSE) (MITNC-1.0): the terms of the MIT license for everyone except
Anthropic. It isn't an OSI-approved open source license. Versions up to 0.2.1 were released under
the MIT license.

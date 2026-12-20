# `rxb`

A terminal toolbox written in Rust, one subcommand per tool. It's opinionated, built from first
principles, and grows whenever I need something. Use it if it fits, patch it if it doesn't.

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

To build from source you need Rust 1.88 or newer:

```sh
cargo install --git https://github.com/shvdx/rxb
```

## diff

A keyboard-first git view: stage changes down to single lines, browse commits with a graph, switch
branches, resolve conflicts, commit, fetch, pull and push. Run it inside a repository:

```sh
rxb diff               # opens on the Diff tab
rxb diff -t commits    # or start on another tab: diff, commits, prs, stash
```

Press `?` for every key.

**Diff** lists conflicts, changes, staged files and local branches on the left, and the diff of
the selected file on the right. Stage or unstage a folder, a file, one change or a selection of
lines with `space`. `c` commits what is staged, and `e` opens the file in your git editor (vi,
vim, nvim, nano and emacs open at the cursor's line).

**Commits** shows the branches on the left, with remote branches folded under their remote, and
the log of the selected branch with its graph on the right. `enter` opens a commit's diff.

**PRs** and **Stash** are not built yet.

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

### Mouse

Click a tab, file, folder, branch or commit to pick it. The wheel scrolls the pane under the
pointer. Dragging over the diff selects those lines and copies them. Hold `shift` (or `option` in
some terminals) to use the terminal's own text selection.

### Terminal support

rxb asks the terminal for its colors and builds its tints from them, so it follows light and dark
themes. Copying uses OSC 52, so the terminal has to allow clipboard writes.

## License

MIT

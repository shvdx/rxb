use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Target {
    Diff,
    Files,
    Branches,
    Log,
}

pub(super) struct Prompt {
    typed: String,
    before: String,
    pub(super) target: Target,
    nav: Nav,
    entry: usize,
    at: usize,
    top: usize,
}

impl Prompt {
    pub(super) fn new(target: Target, nav: Nav, history: &History) -> Prompt {
        Prompt {
            typed: String::new(),
            before: diff::find::query(),
            target,
            nav,
            entry: history.entry,
            at: history.at,
            top: history.top,
        }
    }

    fn restore(&self, nav: &mut Nav, history: &mut History) {
        *nav = self.nav;
        history.entry = self.entry;
        history.at = self.at;
        history.top = self.top;
    }
}

pub(super) fn prompt_key(state: &mut State, layout: &Layout, code: KeyCode) -> io::Result<()> {
    let Some(open) = state.prompt.as_mut() else {
        return Ok(());
    };
    let Screen {
        patch,
        nav,
        collapsed,
        ..
    } = screen_mut(state.tab, &mut state.opened, &mut state.work);

    match code {
        KeyCode::Char(c) => open.typed.push(c),
        KeyCode::Backspace if !open.typed.is_empty() => _ = open.typed.pop(),
        KeyCode::Enter => {
            let target = open.target;

            state.prompt = None;

            if layout.in_log && target == Target::Branches {
                follow_branch(&mut state.history, &state.branches)?;
            }

            return Ok(());
        }
        KeyCode::Esc | KeyCode::Backspace => {
            diff::find::set(&open.before);
            open.restore(nav, &mut state.history);
            state.prompt = None;
            return Ok(());
        }
        _ => return Ok(()),
    }

    diff::find::set(&open.typed);
    open.restore(nav, &mut state.history);

    let range = layout.range.clone();

    prompt_seek(
        open.target,
        &open.typed,
        patch,
        collapsed,
        nav,
        &mut state.history,
        range,
    );

    Ok(())
}

pub(super) fn prompt_seek(
    target: Target,
    query: &str,
    patch: &Patch,
    collapsed: &[bool],
    nav: &mut Nav,
    history: &mut History,
    range: Range<usize>,
) {
    let tree = &patch.tree;

    match target {
        Target::Diff => {
            let split_rows = if nav.is_split {
                Some(&patch.rows[..])
            } else {
                None
            };

            if let Some(at) = seek(&patch.lines, split_rows, range, nav.cursor, true, query) {
                land(nav, at);
            }
        }
        Target::Files => {
            let shown = visible(tree, collapsed);
            let from = shown.iter().position(|&k| k == nav.entry).unwrap_or(0);
            let hit = |k: usize| name_hit(&tree[shown[k]], query);

            if let Some(k) = seek_list(shown.len(), from, true, hit) {
                pick(nav, tree, shown[k]);
            }
        }
        Target::Branches => {
            let shown = history.rows();
            let from = shown.iter().position(|&k| k == history.entry).unwrap_or(0);
            let hit = |k: usize| name_hit(&history.tree[shown[k]], query);

            if let Some(k) = seek_list(shown.len(), from, true, hit) {
                history.entry = shown[k];
            }
        }
        Target::Log => {
            let hit = |k: usize| commit_hit(&history.commits[k], query);

            if let Some(k) = seek_list(history.commits.len(), history.at, true, hit) {
                history.at = k;
            }
        }
    }
}

pub(super) fn is_hit(
    lines: &[diff::Line],
    split_rows: Option<&[Row]>,
    at: usize,
    query: &str,
) -> bool {
    let hit = |i: usize| code(&lines[i]).is_some_and(|t| !diff::find::matches(t, query).is_empty());

    match split_rows {
        Some(rows) => match rows[at] {
            Row::Pair(old, new) => old.is_some_and(hit) || new.is_some_and(hit),
            Row::Wide(_) => false,
        },
        None => hit(at),
    }
}

pub(super) fn seek(
    lines: &[diff::Line],
    split_rows: Option<&[Row]>,
    range: Range<usize>,
    from: usize,
    forward: bool,
    query: &str,
) -> Option<usize> {
    if query.is_empty() {
        return None;
    }

    let hit = |at: &usize| is_hit(lines, split_rows, *at, query);

    if forward {
        let from = from.min(range.end);

        (from..range.end).chain(range.start..from).find(hit)
    } else {
        let from = from.min(range.end.saturating_sub(1));

        (range.start..=from)
            .rev()
            .chain((from + 1..range.end).rev())
            .find(hit)
    }
}

pub(super) fn target_of(in_log: bool, in_branches: bool, pane: Pane, focus: Focus) -> Target {
    match (in_log, pane, focus) {
        _ if in_branches => Target::Branches,
        (true, Pane::Branches, _) => Target::Branches,
        (true, Pane::Commits, _) => Target::Log,
        (false, _, Focus::List) => Target::Files,
        (false, _, Focus::Diff) => Target::Diff,
    }
}

pub(super) fn search_count(
    target: Target,
    patch: &Patch,
    collapsed: &[bool],
    nav: Nav,
    history: &History,
    query: &str,
) -> String {
    match target {
        Target::Diff => found_count(&patch.lines, &patch.rows, &patch.files, nav, query),
        Target::Files => {
            let shown = visible(&patch.tree, collapsed);
            let at = shown.iter().position(|&k| k == nav.entry).unwrap_or(0);

            tally(shown.len(), at, |k| name_hit(&patch.tree[shown[k]], query))
        }
        Target::Branches => {
            let shown = history.rows();
            let at = shown.iter().position(|&k| k == history.entry).unwrap_or(0);

            tally(shown.len(), at, |k| {
                name_hit(&history.tree[shown[k]], query)
            })
        }
        Target::Log => tally(history.commits.len(), history.at, |k| {
            commit_hit(&history.commits[k], query)
        }),
    }
}

pub(super) fn tally(count: usize, at: usize, hit: impl Fn(usize) -> bool) -> String {
    let total = (0..count).filter(|&k| hit(k)).count();

    if total == 0 {
        return "no match".to_owned();
    }

    let k = (0..=at.min(count - 1)).filter(|&k| hit(k)).count();

    format!("{k}/{total}")
}

pub(super) fn seek_list(
    count: usize,
    from: usize,
    forward: bool,
    hit: impl Fn(usize) -> bool,
) -> Option<usize> {
    if count == 0 {
        return None;
    }

    let from = from.min(count - 1);

    if forward {
        (from..count).chain(0..from).find(|&k| hit(k))
    } else {
        (0..=from)
            .rev()
            .chain((from + 1..count).rev())
            .find(|&k| hit(k))
    }
}

pub(super) fn step(
    count: usize,
    at: usize,
    forward: bool,
    hit: impl Fn(usize) -> bool,
) -> Option<usize> {
    if count == 0 {
        return None;
    }

    let from = if forward {
        (at + 1) % count
    } else {
        (at + count - 1) % count
    };

    seek_list(count, from, forward, hit)
}

pub(super) fn name_hit(entry: &Entry, query: &str) -> bool {
    !diff::find::matches(&entry.name, query).is_empty()
}

pub(super) fn commit_hit(commit: &Commit, query: &str) -> bool {
    [&commit.sha, &commit.author, &commit.refs, &commit.subject]
        .iter()
        .any(|text| !diff::find::matches(text, query).is_empty())
}

pub(super) fn lit(text: &str, style: Style) -> Vec<Span<'static>> {
    let found = diff::find::ranges(text);
    let hit = Style {
        bg: Some(palette::tints().found),
        ..style
    };

    let mut out = Vec::new();
    let mut at = 0;

    for range in found {
        if at < range.start {
            out.push(Span::styled(text[at..range.start].to_owned(), style));
        }

        out.push(Span::styled(text[range.clone()].to_owned(), hit));
        at = range.end;
    }

    if at < text.len() {
        out.push(Span::styled(text[at..].to_owned(), style));
    }

    out
}

pub(super) fn found_count(
    lines: &[diff::Line],
    rows: &[Row],
    files: &[FileStat],
    nav: Nav,
    query: &str,
) -> String {
    let split_rows = if nav.is_split { Some(rows) } else { None };
    let range = file_range(lines.len(), rows, files, nav.selected, nav.is_split);
    let hit = |at: &usize| is_hit(lines, split_rows, *at, query);
    let total = range.clone().filter(hit).count();

    if total == 0 {
        return "no match".to_owned();
    }

    let upto = nav.cursor.min(range.end.saturating_sub(1));
    let k = (range.start..=upto).filter(hit).count();

    format!("{k}/{total}")
}

pub(super) fn find_title(query: &str, is_typing: bool, count: &str) -> Line<'static> {
    let text = Style::new().fg(Color::Reset);
    let caret = if is_typing { "▏" } else { "" };

    Line::from(vec![
        Span::styled(" /", text),
        Span::styled(query.to_owned(), text.add_modifier(Modifier::BOLD)),
        Span::styled(format!("{caret}  {count} "), text),
    ])
    .right_aligned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seek_wraps_and_skips_headers() {
        let t = |s: &str| s.into();
        let lines = [
            diff::Line::File(t("foo.rs")),
            diff::Line::Hunk(t("@@ foo @@")),
            diff::Line::Same {
                old: 1,
                new: 1,
                line: t("foo"),
            },
            diff::Line::Del {
                old: 2,
                line: t("bar"),
            },
            diff::Line::Add {
                new: 2,
                line: t("Foo2"),
            },
            diff::Line::Same {
                old: 3,
                new: 3,
                line: t("baz"),
            },
        ];

        assert_eq!(seek(&lines, None, 0..6, 0, true, "foo"), Some(2));
        assert_eq!(seek(&lines, None, 0..6, 3, true, "foo"), Some(4));
        assert_eq!(seek(&lines, None, 0..6, 5, true, "foo"), Some(2));
        assert_eq!(seek(&lines, None, 0..6, 1, false, "foo"), Some(4));
        assert_eq!(seek(&lines, None, 0..6, 0, true, "Foo"), Some(4));
        assert_eq!(seek(&lines, None, 0..6, 0, true, "nope"), None);

        let rows = split_rows(&lines);

        assert_eq!(
            seek(&lines, Some(&rows), 0..rows.len(), 3, true, "foo"),
            Some(3)
        );
        assert_eq!(
            seek(&lines, Some(&rows), 0..rows.len(), 4, true, "bar"),
            Some(3)
        );
    }

    #[test]
    fn list_search_wraps_both_ways() {
        let names = ["main", "feat/x", "fix", "origin/main"];
        let hit = |k: usize| names[k].contains("ma");

        assert_eq!(seek_list(4, 0, true, hit), Some(0));
        assert_eq!(seek_list(4, 1, true, hit), Some(3));
        assert_eq!(step(4, 3, true, hit), Some(0));
        assert_eq!(step(4, 0, false, hit), Some(3));
        assert_eq!(step(4, 0, true, |_| false), None);
        assert_eq!(seek_list(0, 0, true, hit), None);
        assert_eq!(tally(4, 3, hit), "2/2");
        assert_eq!(tally(4, 1, hit), "1/2");
        assert_eq!(tally(4, 0, |_| false), "no match");
    }
}

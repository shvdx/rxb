use super::*;

pub(super) struct CommandLine {
    pub(super) typed: String,
    pub(super) pick: Option<usize>,
}

pub(super) struct Output {
    pub(super) title: String,
    pub(super) text: String,
    pub(super) top: usize,
    pub(super) follow: bool,
    pub(super) is_live: bool,
}

pub(super) fn command_key(
    terminal: &mut DefaultTerminal,
    state: &mut State,
    code: KeyCode,
) -> io::Result<()> {
    let Some(open) = state.command.as_mut() else {
        return Ok(());
    };
    let commands = &state.commands;
    let newest = |pick: usize| commands[commands.len() - 1 - pick].clone();

    match code {
        KeyCode::Char(c) => {
            open.typed.push(c);
            open.pick = None;
        }
        KeyCode::Backspace if !open.typed.is_empty() => {
            open.typed.pop();
            open.pick = None;
        }
        KeyCode::Up | KeyCode::Tab if !commands.is_empty() => {
            let pick = open.pick.map_or(0, |p| (p + 1).min(commands.len() - 1));

            open.pick = Some(pick);
            open.typed = newest(pick);
        }
        KeyCode::Down | KeyCode::BackTab => {
            open.pick = open.pick.and_then(|p| p.checked_sub(1));
            open.typed = open.pick.map_or(String::new(), newest);
        }
        KeyCode::Enter if open.typed.trim().is_empty() => state.command = None,
        KeyCode::Enter => {
            let line = state.command.take().map(|c| c.typed).unwrap_or_default();

            match diff::save_command(&line) {
                Ok(list) => state.commands = list,
                Err(_) => diff::remember(&mut state.commands, &line),
            }

            state.notice = Some(suspend(terminal, Some(&line), || diff::shell(&line))?);
            mouse(true)?;

            if let Err(err) = reload_all(&mut state.work, &mut state.history, &mut state.branches) {
                state.notice = Some(failure(&err));
            }
        }
        KeyCode::Esc | KeyCode::Backspace => state.command = None,
        _ => {}
    }

    Ok(())
}

pub(super) fn output_key(state: &mut State, code: KeyCode) -> io::Result<()> {
    let Some(open) = state.output.as_mut() else {
        return Ok(());
    };

    match code {
        KeyCode::Char('j') | KeyCode::Down => open.top += 1,
        KeyCode::Char('k') | KeyCode::Up => {
            open.top = open.top.saturating_sub(1);
            open.follow = false;
        }
        KeyCode::Char('y') => {
            let text: Vec<&str> = open.text.lines().map(latest).collect();

            copy(&text.join("\n"))?;
            state.notice = Some(format!("copied {} lines", text.len()));
        }
        KeyCode::Esc | KeyCode::Char('q') | KeyCode::Enter => {
            state.output = None;
            mouse(true)?;
        }
        _ => {}
    }

    Ok(())
}

pub(super) fn draw_help(frame: &mut Frame, top: Option<&mut usize>) {
    let Some(top) = top else {
        return;
    };

    let key_cols = HELP
        .iter()
        .flat_map(|(_, keys)| keys.iter().map(|(key, _)| key.len()))
        .max()
        .unwrap_or(0);

    let mut lines = Vec::new();

    for (title, keys) in HELP {
        if !lines.is_empty() {
            lines.push(Line::raw(""));
        }

        lines.push(Line::styled(
            format!(" {title}"),
            Style::new().add_modifier(Modifier::BOLD),
        ));

        for (key, what) in *keys {
            lines.push(Line::from(vec![
                Span::styled(format!("   {key:<key_cols$}"), Style::new().fg(Color::Blue)),
                Span::raw(format!("  {what}")),
            ]));
        }
    }

    let area = frame.area();
    let width = lines.iter().map(Line::width).max().unwrap_or(0) as u16 + 3;
    let width = width.min(area.width.saturating_sub(4));
    let height = (lines.len() as u16 + 2).min(area.height.saturating_sub(2));

    let popup = Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + (area.height - height) / 2,
        width,
        height,
    };

    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(palette::tints().rule))
        .title(Line::styled(" keys ", Style::new().fg(Color::Reset)));
    let inner = block.inner(popup);

    *top = (*top).min(lines.len().saturating_sub(inner.height as usize));

    frame.render_widget(ratatui::widgets::Clear, popup);
    frame.render_widget(block, popup);

    for (y, line) in (inner.y..inner.bottom()).zip(lines.into_iter().skip(*top)) {
        frame.render_widget(
            line,
            Rect {
                y,
                height: 1,
                ..inner
            },
        );
    }
}

pub(super) fn suspend<F>(
    terminal: &mut DefaultTerminal,
    title: Option<&str>,
    run: F,
) -> io::Result<String>
where
    F: FnOnce() -> io::Result<std::process::ExitStatus>,
{
    let mut out = io::stdout();

    execute!(out, DisableMouseCapture, LeaveAlternateScreen)?;
    ratatui::crossterm::terminal::disable_raw_mode()?;

    if let Some(title) = title {
        writeln!(out, "$ {title}")?;
    }

    let note = match run() {
        Ok(status) if status.success() => "done".to_owned(),
        Ok(status) => status.to_string(),
        Err(err) => err.to_string(),
    };

    ratatui::crossterm::terminal::enable_raw_mode()?;

    if title.is_some() {
        write!(out, "\n[{note}] press any key to return")?;
        out.flush()?;
        wait_key()?;
        write!(out, "\r\n")?;
    }

    execute!(out, EnterAlternateScreen, Clear(ClearType::All))?;
    *terminal = DefaultTerminal::new(CrosstermBackend::new(io::stdout()))?;
    Ok(note)
}

fn wait_key() -> io::Result<()> {
    loop {
        if let Event::Key(key) = event::read()?
            && key.kind == KeyEventKind::Press
        {
            return Ok(());
        }
    }
}

pub(super) fn line_at(rows: &[Row], nav: Nav) -> usize {
    if !nav.is_split {
        return nav.cursor;
    }

    match rows[nav.cursor] {
        Row::Wide(i) => i,
        Row::Pair(old, new) => new.or(old).unwrap_or(0),
    }
}

pub(super) fn edit_line(patch: &Patch, file: usize, at: Option<usize>) -> Option<u32> {
    let range = file_range(patch.lines.len(), &patch.rows, &patch.files, file, false);
    let start = at.unwrap_or(range.start).clamp(range.start, range.end);
    let is_conflict = patch.stages.get(file) == Some(&Stage::Unmerged);
    let changed = |line: &diff::Line| match line {
        diff::Line::Add { new, .. } => Some(*new),
        diff::Line::Del { old, .. } if is_conflict => Some(*old),
        _ => None,
    };
    let any = |line: &diff::Line| match line {
        diff::Line::Same { new, .. } => Some(*new),
        _ => changed(line),
    };
    let body = &patch.lines[start..range.end];

    if at.is_none()
        && let Some(line) = body.iter().find_map(changed)
    {
        return Some(line);
    }

    body.iter().find_map(any)
}

pub(super) fn draw_command(frame: &mut Frame, command: Option<&CommandLine>, commands: &[String]) {
    let Some(command) = command else {
        return;
    };

    let area = frame.area();
    let rows = commands.len().min(COMMAND_ROWS_MAX);
    let width = 60.min(area.width.saturating_sub(4));
    let height = (rows as u16 + 3).min(area.height.saturating_sub(2));

    let popup = Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + (area.height - height) / 2,
        width,
        height,
    };

    let text = Style::new().fg(Color::Reset);
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(palette::tints().rule))
        .title(Line::styled(" run ", text));
    let inner = block.inner(popup);
    let line = |y: u16| Rect {
        y,
        height: 1,
        ..inner
    };

    frame.render_widget(ratatui::widgets::Clear, popup);
    frame.render_widget(block, popup);

    let input_y = inner.bottom().saturating_sub(1);

    frame.render_widget(
        Line::from(vec![
            Span::styled(" :", text),
            Span::styled(command.typed.clone(), text.add_modifier(Modifier::BOLD)),
            Span::styled("▏", text),
        ]),
        line(input_y),
    );

    let first = command.pick.map_or(0, |p| (p + 1).saturating_sub(rows));
    let newest = commands.iter().rev().enumerate().skip(first);
    let muted = Style::new().fg(palette::tints().muted);

    for (y, (k, past)) in (inner.y..input_y).rev().zip(newest) {
        frame.render_widget(Line::styled(format!("  {past}"), muted), line(y));

        if command.pick == Some(k) {
            tint(frame, line(y), palette::tints().select);
        }
    }
}

pub(super) fn draw_output(frame: &mut Frame, output: Option<&mut Output>) {
    let Some(output) = output else {
        return;
    };

    const LIVE_ROWS: u16 = 16;
    const LIVE_COLS: u16 = 100;

    let area = frame.area();
    let longest = output
        .text
        .lines()
        .map(|l| Line::raw(latest(l)).width())
        .max()
        .unwrap_or(0);
    let width = if output.is_live {
        LIVE_COLS
    } else {
        longest.max(output.title.len()) as u16 + 4
    };
    let width = width.min(area.width.saturating_sub(4));
    let rows = wrap_text(&output.text, width.saturating_sub(4) as usize);
    let height = if output.is_live {
        LIVE_ROWS + 2
    } else {
        rows.len() as u16 + 2
    };
    let height = height.min(area.height.saturating_sub(4));
    let shown = height.saturating_sub(2) as usize;
    let last = rows.len().saturating_sub(shown);

    output.top = if output.follow {
        last
    } else {
        output.top.min(last)
    };
    output.follow = output.top == last;

    let popup = Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + (area.height - height) / 2,
        width,
        height,
    };

    let text = Style::new().fg(Color::Reset);
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(palette::tints().rule))
        .title(Line::styled(format!(" {} ", output.title), text));
    let inner = block.inner(popup);

    frame.render_widget(ratatui::widgets::Clear, popup);
    frame.render_widget(block, popup);

    for (y, row) in (inner.y..inner.bottom()).zip(&rows[output.top..]) {
        frame.render_widget(
            Line::styled(format!(" {row}"), text),
            Rect {
                y,
                height: 1,
                ..inner
            },
        );
    }
}

fn latest(line: &str) -> &str {
    line.rsplit('\r')
        .find(|part| !part.is_empty())
        .unwrap_or("")
}

pub(super) fn exit_label(status: &io::Result<std::process::ExitStatus>) -> String {
    match status {
        Ok(code) => code
            .code()
            .map_or_else(|| "killed".to_owned(), |n| format!("exit {n}")),
        Err(_) => "did not start".to_owned(),
    }
}

fn wrap_text(text: &str, cols: usize) -> Vec<String> {
    let cols = cols.max(1);
    let mut rows = Vec::new();

    for line in text.lines().map(latest) {
        let mut row = String::new();
        let mut used = 0;

        for c in line.chars().filter(|c| !c.is_control()) {
            let w = c.width().unwrap_or(0);

            if used + w > cols {
                rows.push(std::mem::take(&mut row));
                used = 0;
            }

            row.push(c);
            used += w;
        }

        rows.push(row);
    }

    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edit_opens_on_the_first_change_or_the_cursor() {
        let conflict = diff::conflict_lines("z.txt", "a\n<<<<<<< x\no\n=======\nt\n>>>>>>> y\nb");
        let patch = Patch::work(vec![
            (Stage::Unmerged, conflict),
            (Stage::Staged, Vec::new()),
            (Stage::Unstaged, Vec::new()),
            (Stage::Untracked, Vec::new()),
        ]);

        assert_eq!(edit_line(&patch, 0, None), Some(3));
        assert_eq!(edit_line(&patch, 0, Some(0)), Some(1));
        assert_eq!(edit_line(&patch, 0, Some(5)), Some(7));
    }

    #[test]
    fn progress_lines_keep_their_latest_state() {
        assert_eq!(
            latest("Counting 50%\rCounting 100%, done.\r"),
            "Counting 100%, done."
        );
        assert_eq!(latest("plain"), "plain");
        assert_eq!(wrap_text("a 1\ra 2\nb", 10), ["a 2", "b"]);
    }

    #[test]
    fn output_wraps_at_width_and_keeps_blank_lines() {
        assert_eq!(wrap_text("abcde\n\nfg", 2), ["ab", "cd", "e", "", "fg"]);
    }
}

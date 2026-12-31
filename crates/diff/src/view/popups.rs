use ratatui::widgets::Clear;

use super::*;

const COMMAND_COLS: u16 = 60;
const COMMAND_ROWS_MAX: usize = 8;
const OUTPUT_LIVE_COLS: u16 = 100;
const OUTPUT_LIVE_ROWS: u16 = 16;

pub struct CommandLine {
    pub typed: String,
    pub pick: Option<usize>,
}

pub struct Output {
    pub title: String,
    pub text: String,
    pub top: usize,
    pub follow: bool,
    pub is_live: bool,
}

pub fn draw_help(frame: &mut Frame, top: Option<&mut usize>) -> Rect {
    let Some(top) = top else {
        return Rect::default();
    };

    let area = frame.area();
    let lines = help_lines(area.width.saturating_sub(7).into());
    let widest = lines.iter().map(Line::width).max().unwrap_or(0) as u16;

    let width = (widest + 3).min(area.width.saturating_sub(4));
    let height = (lines.len() as u16 + 2).min(area.height.saturating_sub(2));
    let shown = height.saturating_sub(2) as usize;

    *top = (*top).min(lines.len().saturating_sub(shown));

    let popup = centered(area, width, height);
    let inner = draw_popup(frame, popup, "keys");

    for (y, line) in (inner.y..inner.bottom()).zip(lines.into_iter().skip(*top)) {
        frame.render_widget(line, row_rect(inner, y));
    }

    popup
}

fn help_lines(cols: usize) -> Vec<Line<'static>> {
    let key_cols = HELP
        .iter()
        .flat_map(|(_, keys)| keys.iter().map(|(key, _)| key.len()))
        .max()
        .unwrap_or(0);
    let what_cols = cols.saturating_sub(key_cols + 5);
    let title = Style::new().add_modifier(Modifier::BOLD);
    let key = Style::new().fg(Color::Blue);

    let mut lines = Vec::new();

    for (section, keys) in HELP {
        if !lines.is_empty() {
            lines.push(Line::raw(""));
        }

        lines.push(Line::styled(format!(" {section}"), title));

        for (name, what) in *keys {
            for (nth, row) in word_wrap(what, what_cols).into_iter().enumerate() {
                let name = if nth == 0 { name } else { "" };

                lines.push(Line::from(vec![
                    Span::styled(format!("   {name:<key_cols$}"), key),
                    Span::raw(format!("  {row}")),
                ]));
            }
        }
    }

    lines
}

pub fn centered(area: Rect, width: u16, height: u16) -> Rect {
    assert!(width <= area.width);
    assert!(height <= area.height);

    Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + (area.height - height) / 2,
        width,
        height,
    }
}

pub fn draw_popup(frame: &mut Frame, popup: Rect, title: &str) -> Rect {
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(palette::rule())
        .title(Line::styled(
            format!(" {title} "),
            Style::new().fg(Color::Reset),
        ));
    let inner = block.inner(popup);

    frame.render_widget(Clear, popup);
    frame.render_widget(block, popup);

    inner
}

pub fn draw_ask(frame: &mut Frame, area: Rect, title: &str, question: String) {
    let width = (question.width() as u16 + 2).min(area.width);
    let popup = centered(area, width, 3.min(area.height));
    let inner = draw_popup(frame, popup, title);

    frame.render_widget(Line::raw(question), inner);
}

pub fn command_key(
    terminal: &mut DefaultTerminal,
    state: &mut State,
    code: KeyCode,
) -> io::Result<()> {
    let Some(command) = state.command.as_mut() else {
        return Ok(());
    };

    let commands = &state.commands;
    let newest = |pick: usize| commands[commands.len() - 1 - pick].clone();

    match code {
        KeyCode::Char(c) => {
            command.typed.push(c);
            command.pick = None;
        }
        KeyCode::Backspace if !command.typed.is_empty() => {
            command.typed.pop();
            command.pick = None;
        }
        KeyCode::Up | KeyCode::Tab if !commands.is_empty() => {
            let pick = command
                .pick
                .map_or(0, |pick| (pick + 1).min(commands.len() - 1));

            command.pick = Some(pick);
            command.typed = newest(pick);
        }
        KeyCode::Down | KeyCode::BackTab => {
            command.pick = command.pick.and_then(|pick| pick.checked_sub(1));
            command.typed = command.pick.map_or(String::new(), newest);
        }
        KeyCode::Enter if command.typed.trim().is_empty() => state.command = None,
        KeyCode::Enter => run_command(terminal, state)?,
        KeyCode::Esc | KeyCode::Backspace => state.command = None,
        _ => {}
    }

    Ok(())
}

fn run_command(terminal: &mut DefaultTerminal, state: &mut State) -> io::Result<()> {
    let line = state.command.take().expect("run box is open").typed;

    let unsaved = match diff::save_command(&line) {
        Ok(list) => {
            state.commands = list;
            None
        }
        Err(err) => {
            diff::remember(&mut state.commands, &line);
            Some(format!("command history not saved: {err}"))
        }
    };
    let ended = step_out(terminal, state, Some(&line), || diff::shell(&line))?;
    let note = ending(&ended);

    state.notice = Some(match unsaved {
        Some(unsaved) => format!("{note} · {unsaved}"),
        None => note,
    });
    mouse(true)?;

    let reloaded = reload_all(state);

    note_failed(state, reloaded);

    Ok(())
}

pub fn draw_command(frame: &mut Frame, command: Option<&CommandLine>, commands: &[String]) -> Rect {
    let Some(command) = command else {
        return Rect::default();
    };

    let area = frame.area();
    let rows = commands.len().min(COMMAND_ROWS_MAX);
    let width = COMMAND_COLS.min(area.width.saturating_sub(4));
    let height = (rows as u16 + 3).min(area.height.saturating_sub(2));

    let text = Style::new().fg(Color::Reset);
    let muted = palette::muted();
    let input = Line::from(vec![
        Span::styled(" :", text),
        Span::styled(command.typed.clone(), text.add_modifier(Modifier::BOLD)),
        Span::styled("▏", text),
    ]);
    let first = command
        .pick
        .map_or(0, |pick| (pick + 1).saturating_sub(rows));
    let newest = commands.iter().rev().enumerate().skip(first);

    let popup = centered(area, width, height);
    let inner = draw_popup(frame, popup, "run");
    let input_y = inner.bottom().saturating_sub(1);

    frame.render_widget(input, row_rect(inner, input_y));

    for (y, (k, past)) in (inner.y..input_y).rev().zip(newest) {
        let row = row_rect(inner, y);

        frame.render_widget(Line::styled(format!("  {past}"), muted), row);

        if command.pick == Some(k) {
            tint(frame, row, palette::tints().select);
        }
    }

    popup
}

pub fn output_key(state: &mut State, code: KeyCode) -> io::Result<()> {
    let Some(output) = state.output.as_mut() else {
        return Ok(());
    };

    match code {
        KeyCode::Char('j') | KeyCode::Down => output.top += 1,
        KeyCode::Char('k') | KeyCode::Up => {
            output.top = output.top.saturating_sub(1);
            output.follow = false;
        }
        KeyCode::Char('y') => {
            let text: Vec<&str> = output.text.lines().map(latest).collect();

            state.notice = Some(copy(&text.join("\n"), &plural(text.len(), "line"))?);
        }
        KeyCode::Esc | KeyCode::Char('q') | KeyCode::Enter => {
            state.output = None;
            mouse(true)?;
        }
        _ => {}
    }

    Ok(())
}

pub fn draw_output(frame: &mut Frame, output: Option<&mut Output>) -> Rect {
    let Some(output) = output else {
        return Rect::default();
    };

    let area = frame.area();
    let cols = if output.is_live {
        OUTPUT_LIVE_COLS
    } else {
        widest(output) as u16 + 4
    };
    let width = cols.min(area.width.saturating_sub(4));

    let rows = wrap_text(&output.text, width.saturating_sub(4) as usize);
    let rows_max = if output.is_live {
        OUTPUT_LIVE_ROWS
    } else {
        rows.len() as u16
    };
    let height = (rows_max + 2).min(area.height.saturating_sub(4));

    let shown = height.saturating_sub(2) as usize;
    let last = rows.len().saturating_sub(shown);

    output.top = if output.follow {
        last
    } else {
        output.top.min(last)
    };
    output.follow = output.top == last;

    let text = Style::new().fg(Color::Reset);
    let popup = centered(area, width, height);
    let inner = draw_popup(frame, popup, &output.title);

    for (y, row) in (inner.y..inner.bottom()).zip(&rows[output.top..]) {
        frame.render_widget(Line::styled(format!(" {row}"), text), row_rect(inner, y));
    }

    popup
}

fn widest(output: &Output) -> usize {
    let longest = output
        .text
        .lines()
        .map(|line| text_cols(&printable(latest(line), 0)))
        .max()
        .unwrap_or(0);

    longest.max(text_cols(&output.title))
}

fn latest(line: &str) -> &str {
    line.rsplit('\r')
        .find(|part| !part.is_empty())
        .unwrap_or("")
}

fn wrap_text(text: &str, cols: usize) -> Vec<String> {
    let cols = cols.max(1);
    let mut rows = Vec::new();

    for line in text.lines().map(latest) {
        let mut row = String::new();
        let mut used = 0;

        for symbol in printable(line, 0).graphemes(true) {
            let width = symbol_cols(symbol);

            if used + width > cols {
                rows.push(mem::take(&mut row));
                used = 0;
            }

            row.push_str(symbol);
            used += width;
        }

        rows.push(row);
    }

    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_lines_keep_their_latest_state() {
        assert_eq!(
            latest("Counting 50%\rCounting 100%, done.\r"),
            "Counting 100%, done."
        );
        assert_eq!(latest("plain"), "plain");
        assert_eq!(wrap_text("a 1\ra 2\nb", 10), ["a 2", "b"]);
        assert_eq!(wrap_text("\tnew file", 20), ["    new file"]);
    }

    #[test]
    fn a_popup_is_as_wide_as_its_title_is_drawn() {
        let output = Output {
            title: "echo 漢字".to_owned(),
            text: "漢字".to_owned(),
            top: 0,
            follow: false,
            is_live: false,
        };

        assert_eq!(widest(&output), 9);
    }

    #[test]
    fn help_lines_wrap_beside_their_key() {
        let lines = help_lines(39);
        let whole = help_lines(500);
        let text = |lines: &[Line]| -> String {
            lines
                .iter()
                .flat_map(|line| line.spans.iter().skip(1))
                .flat_map(|span| span.content.split_whitespace())
                .collect()
        };

        assert!(lines.iter().all(|line| line.width() <= 39));
        assert!(lines.len() > whole.len());
        assert_eq!(text(&lines), text(&whole));
    }

    #[test]
    fn output_wraps_at_width_and_keeps_blank_lines() {
        assert_eq!(wrap_text("abcde\n\nfg", 2), ["ab", "cd", "e", "", "fg"]);
    }
}

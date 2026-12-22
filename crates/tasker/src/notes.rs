use std::{
    env, fs,
    io::{self, Write},
    path::Path,
    process::Command,
};

use tempfile::TempPath;

pub fn edit(id: &str, notes: &str, save: impl FnOnce(&str) -> io::Result<()>) -> io::Result<()> {
    let mut file = tempfile::Builder::new()
        .prefix(&format!("{id}-"))
        .suffix(".md")
        .tempfile()?;
    file.write_all(notes.as_bytes())?;

    let path = file.into_temp_path();
    let result = run_editor(&path).and_then(|()| {
        let text = fs::read_to_string(&path)?;
        save(text.trim_end())
    });

    match result {
        Ok(()) => Ok(()),
        Err(err) => Err(with_kept_text(path, notes, &err)),
    }
}

fn with_kept_text(path: TempPath, notes: &str, err: &io::Error) -> io::Error {
    let is_unchanged = fs::read(&path).is_ok_and(|text| text == notes.as_bytes());

    if is_unchanged {
        return io::Error::other(format!("notes not changed: {err}"));
    }

    match path.keep() {
        Ok(path) => io::Error::other(format!("{err}, your text is in {}", path.display())),
        Err(keep_err) => io::Error::other(format!("{err}, and the text was lost: {keep_err}")),
    }
}

fn run_editor(path: &Path) -> io::Result<()> {
    let editor = editor_name();

    let status = editor_command(&editor, path)
        .status()
        .map_err(|err| io::Error::other(format!("could not run {editor}: {err}")))?;

    if !status.success() {
        return Err(io::Error::other(format!("{editor} failed, {status}")));
    }

    Ok(())
}

fn editor_name() -> String {
    let chosen = ["VISUAL", "EDITOR"]
        .into_iter()
        .filter_map(|name| env::var(name).ok())
        .find(|editor| !editor.trim().is_empty());
    let fallback = if cfg!(windows) { "notepad" } else { "vi" };

    chosen.unwrap_or_else(|| fallback.to_owned())
}

fn editor_command(editor: &str, path: &Path) -> Command {
    if cfg!(windows) {
        let mut words = editor.split_whitespace();
        let mut command = Command::new(words.next().unwrap_or(editor));
        command.args(words).arg(path);

        return command;
    }

    let mut command = Command::new("sh");
    command
        .args(["-c", &format!("{editor} \"$@\""), editor])
        .arg(path);

    command
}

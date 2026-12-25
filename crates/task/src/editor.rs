use std::{
    env, fs,
    io::{self, ErrorKind, Write},
    path::Path,
    process::Command,
};

use tempfile::TempPath;

use crate::signals;

const SH_NOT_FOUND: i32 = 127;

pub fn edit(id: &str, text: &str, save: impl FnOnce(&str) -> io::Result<()>) -> io::Result<()> {
    let mut file = tempfile::Builder::new()
        .prefix(&format!("{id}-"))
        .suffix(".md")
        .tempfile()?;
    file.write_all(text.as_bytes())?;

    let path = file.into_temp_path();
    let result = run_editor(&path).and_then(|()| {
        let edited = fs::read_to_string(&path)?;
        save(&edited)
    });

    match result {
        Ok(()) => Ok(()),
        Err(err) => Err(with_kept_text(path, text, &err)),
    }
}

fn with_kept_text(path: TempPath, before: &str, err: &io::Error) -> io::Error {
    let is_unchanged = fs::read(&path).is_ok_and(|text| text == before.as_bytes());

    if is_unchanged {
        return io::Error::other(format!("nothing changed: {err}"));
    }

    match path.keep() {
        Ok(path) => io::Error::other(format!("{err}, your text is in {}", path.display())),
        Err(keep_err) => io::Error::other(format!("{err}, and the text was lost: {keep_err}")),
    }
}

fn run_editor(path: &Path) -> io::Result<()> {
    let editor = editor_name();

    let result = signals::without_ctrl_c(|| editor_command(&editor, path).status());

    let is_missing = match &result {
        Ok(status) => cfg!(unix) && status.code() == Some(SH_NOT_FOUND),
        Err(err) => err.kind() == ErrorKind::NotFound,
    };

    if is_missing {
        return Err(io::Error::other(format!(
            "{editor} was not found, set $VISUAL or $EDITOR"
        )));
    }

    let status =
        result.map_err(|err| io::Error::other(format!("could not run {editor}: {err}")))?;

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
        let words = windows_words(editor);
        let (program, args) = words.split_first().unwrap_or((&editor, &[]));
        let mut command = Command::new(program);
        command.args(args).arg(path);

        return command;
    }

    let mut command = Command::new("sh");
    command
        .args(["-c", &format!("{editor} \"$@\""), editor])
        .arg(path);

    command
}

fn windows_words(editor: &str) -> Vec<&str> {
    if Path::new(editor).is_file() {
        return vec![editor];
    }

    let mut words = Vec::new();

    for (index, part) in editor.split('"').enumerate() {
        if index % 2 == 1 {
            words.push(part);
        } else {
            words.extend(part.split_whitespace());
        }
    }

    words
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_windows_editor_can_have_spaces_in_its_path() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("my editor.exe");
        fs::write(&file, "").unwrap();
        let file = file.to_str().unwrap();

        assert_eq!(windows_words("code --wait"), ["code", "--wait"]);
        assert_eq!(windows_words(file), [file]);
        assert_eq!(
            windows_words("\"C:\\Program Files\\Vim\\gvim.exe\" -f"),
            ["C:\\Program Files\\Vim\\gvim.exe", "-f"]
        );
    }
}

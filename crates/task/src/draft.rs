use std::{
    fs,
    io::{self, Write},
};

use tempfile::TempPath;

pub fn edit(id: &str, text: &str, save: impl FnOnce(&str) -> io::Result<()>) -> io::Result<()> {
    let mut file = tempfile::Builder::new()
        .prefix(&format!("{id}-"))
        .suffix(".md")
        .tempfile()?;
    file.write_all(text.as_bytes())?;

    let path = file.into_temp_path();
    let result = editor::edit(&path, None).and_then(|()| {
        let edited = fs::read_to_string(&path)?;
        save(&edited)
    });

    match result {
        Ok(()) => Ok(()),
        Err(err) => Err(with_kept_text(path, text, &err)),
    }
}

fn with_kept_text(path: TempPath, before: &str, err: &io::Error) -> io::Error {
    let has_nothing_new =
        fs::read(&path).is_ok_and(|text| text == before.as_bytes() || text.trim_ascii().is_empty());

    if has_nothing_new {
        return io::Error::other(format!("nothing changed: {err}"));
    }

    match path.keep() {
        Ok(path) => io::Error::other(format!("{err}, your text is in {}", path.display())),
        Err(keep_err) => io::Error::other(format!("{err}, and the text was lost: {keep_err}")),
    }
}

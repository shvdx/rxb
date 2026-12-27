use std::{
    env,
    io::{self, ErrorKind},
    iter,
    path::{self, Path},
    process::{Command, Stdio},
};

mod signals;

const VARIABLES: &[&str] = &["EDITOR", "VISUAL", "GIT_EDITOR"];
const FALLBACKS: &[&str] = if cfg!(windows) {
    &["vi", "vim", "notepad"]
} else {
    &["vi", "vim"]
};

const LINE_EDITORS: &[&str] = &["emacs", "nano", "nvim", "vi", "vim"];
const NO_REPOSITORY: &str = "--git-dir=/nonexistent";
const SH_NOT_FOUND: i32 = 127;

pub fn edit(file: &Path, line: Option<u32>) -> io::Result<()> {
    let set = VARIABLES.iter().filter_map(|name| env::var(name).ok());
    let editor = chosen(
        set.chain(iter::once_with(git_editor).flatten()),
        is_installed,
    )?;

    run(&editor, file, line)
}

fn chosen(
    mut set: impl Iterator<Item = String>,
    is_installed: impl Fn(&str) -> bool,
) -> io::Result<String> {
    if let Some(editor) = set.find(|editor| !editor.trim().is_empty()) {
        return Ok(editor.trim().to_owned());
    }

    let fallback = FALLBACKS.iter().find(|name| is_installed(name));

    fallback
        .map(|name| (*name).to_owned())
        .ok_or_else(|| io::Error::other("no editor was found, set $EDITOR"))
}

fn git_editor() -> Option<String> {
    let output = Command::new("git")
        .args([NO_REPOSITORY, "config", "--get", "core.editor"])
        .stdin(Stdio::null())
        .output()
        .ok()?;

    String::from_utf8(output.stdout).ok()
}

fn is_installed(name: &str) -> bool {
    let file = format!("{name}{}", env::consts::EXE_SUFFIX);
    let folders = env::var_os("PATH").unwrap_or_default();

    env::split_paths(&folders).any(|folder| folder.join(&file).is_file())
}

fn run(editor: &str, file: &Path, line: Option<u32>) -> io::Result<()> {
    let file = path::absolute(file)?;
    let mut command = command(&with_line(editor, line), &file);
    let ended = signals::without_ctrl_c(|| command.status());

    let is_missing = match &ended {
        Ok(status) => cfg!(unix) && status.code() == Some(SH_NOT_FOUND),
        Err(err) => err.kind() == ErrorKind::NotFound,
    };

    if is_missing {
        return Err(io::Error::new(
            ErrorKind::NotFound,
            format!("the editor {editor} was not found, set $EDITOR"),
        ));
    }

    let status = ended.map_err(|err| io::Error::other(format!("could not run {editor}: {err}")))?;

    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("{editor} failed, {status}")))
    }
}

fn with_line(editor: &str, line: Option<u32>) -> String {
    let program = editor.split_whitespace().next().unwrap_or_default();
    let name = Path::new(program).file_stem();
    let name = name.and_then(|name| name.to_str()).unwrap_or_default();

    match line.filter(|_| LINE_EDITORS.contains(&name)) {
        Some(line) => format!("{editor} +{line}"),
        None => editor.to_owned(),
    }
}

fn command(editor: &str, file: &Path) -> Command {
    if cfg!(windows) {
        let words = windows_words(editor);
        let (program, args) = words.split_first().unwrap_or((&editor, &[]));
        let mut command = Command::new(program);
        command.args(args).arg(file);

        return command;
    }

    let mut command = Command::new("sh");
    command
        .args([
            "-c",
            &format!("trap : INT QUIT; {editor} \"$1\""),
            "rxb-edit",
        ])
        .arg(file);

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
    use std::fs;

    use super::*;

    fn choose(set: &[&str], installed: &[&str]) -> Result<String, String> {
        let set = set.iter().map(|editor| (*editor).to_owned());

        chosen(set, |name| installed.contains(&name)).map_err(|err| err.to_string())
    }

    #[test]
    fn the_first_editor_that_is_set_wins_then_vi_or_vim() {
        assert_eq!(VARIABLES, ["EDITOR", "VISUAL", "GIT_EDITOR"]);

        assert_eq!(choose(&["a", "b"], &["vi"]), Ok("a".to_owned()));
        assert_eq!(choose(&["", " ", "b -w\n"], &["vi"]), Ok("b -w".to_owned()));
        assert_eq!(choose(&[], &["vim", "vi"]), Ok("vi".to_owned()));
        assert_eq!(choose(&[""], &["vim"]), Ok("vim".to_owned()));

        let error = choose(&[], &[]).expect_err("no editor");
        assert_eq!(error, "no editor was found, set $EDITOR");
    }

    #[test]
    fn only_editors_that_take_a_line_get_one() {
        assert_eq!(with_line("vim", Some(7)), "vim +7");
        assert_eq!(
            with_line("/usr/bin/nvim -p", Some(3)),
            "/usr/bin/nvim -p +3"
        );
        assert_eq!(with_line("code --wait", Some(3)), "code --wait");
        assert_eq!(with_line("vi", None), "vi");
    }

    #[test]
    fn a_windows_editor_can_have_spaces_in_its_path() {
        let folder = tempfile::tempdir().expect("a temporary folder");
        let file = folder.path().join("my editor.exe");
        fs::write(&file, "").expect("a written file");

        let path = file.to_str().expect("a UTF-8 path");
        assert_eq!(windows_words(path), [path]);
        assert_eq!(
            windows_words("\"C:\\a b\\c.exe\" -w"),
            ["C:\\a b\\c.exe", "-w"]
        );
        assert_eq!(windows_words("code --wait"), ["code", "--wait"]);
    }

    #[cfg(unix)]
    #[test]
    fn the_file_name_is_never_part_of_the_command() {
        let folder = tempfile::tempdir().expect("a temporary folder");
        let file = folder.path().join("-a $(touch hacked) \"b\";c.md");
        fs::write(&file, "").expect("a written file");

        let script = "sh -c 'printf %s \"$1\" > \"$1\"' x";
        run(script, &file, Some(2)).expect("an editor that ends well");

        let written = fs::read_to_string(&file).expect("a file");
        assert_eq!(written, file.to_str().expect("a UTF-8 path"));
        assert!(!Path::new("hacked").exists());
    }

    #[cfg(unix)]
    #[test]
    fn ctrl_c_does_not_fail_an_editor_that_goes_on() {
        let folder = tempfile::tempdir().expect("a temporary folder");
        let file = folder.path().join("a.md");

        let script = "sh -c 'kill -INT $PPID; printf done > \"$1\"' x";
        run(script, &file, None).expect("an editor that ends well");

        assert_eq!(fs::read_to_string(&file).expect("a file"), "done");
    }

    #[cfg(unix)]
    #[test]
    fn a_missing_and_a_failing_editor_are_told_apart() {
        let error = |editor: &str| run(editor, Path::new("a"), None).expect_err("an error");

        let missing = error("rxb-no-such-editor --wait");
        assert_eq!(missing.kind(), ErrorKind::NotFound);
        assert!(
            missing
                .to_string()
                .contains("rxb-no-such-editor --wait was not found")
        );

        assert_eq!(error("false").to_string(), "false failed, exit status: 1");
    }
}

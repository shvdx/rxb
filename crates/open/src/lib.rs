use std::{
    env,
    io::{self, BufWriter, ErrorKind, IsTerminal, Write},
    path::{self, Path, PathBuf},
    process::Stdio,
};

use clap::ValueEnum;
use split::{Split, kept_open};

mod border;
mod browser;
mod diagram;
mod find;
mod folds;
mod help;
mod img;
mod input;
mod json;
mod lines;
mod link;
mod load;
mod markdown;
mod moves;
mod notices;
mod outline;
mod page;
mod pdf;
mod pictures;
mod rows;
mod screen;
mod select;
mod sheet;
mod view;
mod workers;

use img::{
    album::check_terminal,
    decode::{size_in, size_of},
    picture::{Address, Found, Picture},
};
use input::{
    Input, PIPE_NAME, check_file, guessed, is_pdf, is_picture, kind_of, piped, read, read_pdf,
    text_of,
};
use json::{mistake::page_of, tree::Tree};
use page::{Block, Content};
use pdf::Pages;

pub use input::{KIND_HELP, Kind};
pub use lines::markdown_lines;
pub use pdf::{DRAW_COMMAND, draw_pdf};
pub use pictures::Pictures;
pub use split::{HELP as SPLIT_HELP, Side};
pub use workers::is_working;

pub const AT_HELP: &str = "Go to a path in JSON, like .files[0], or print it into a pipe";

pub struct Options {
    pub file: Option<PathBuf>,
    pub kind: Option<Kind>,
    pub at: Option<String>,
    pub side: Option<Side>,
}

struct Document {
    input: Input,
    contents: Contents,
    at: Option<String>,
}

enum Contents {
    Page { blocks: Vec<Block>, is_alone: bool },
    Json(Tree),
    Pdf(Pages),
}

pub fn run(options: Options) -> io::Result<()> {
    let Options {
        file,
        kind,
        at,
        side,
    } = options;

    let input = Input {
        file: file.filter(|file| file != Path::new("-")),
        kind,
    };

    if input.file.is_none() {
        check_pipe(side)?;
    }

    let split = side.map(Split::new).transpose()?;
    let shown = input.clone();

    let named = |err| io::Error::other(format!("{}: {err}", shown.name()));
    let mut document = Document::open(input).map_err(named)?;

    if let Some(path) = &at {
        let (tree, nodes) = values_at(&document.contents, path).map_err(named)?;

        if split.is_none() && !io::stdout().is_terminal() {
            return print(tree, &nodes);
        }
    }

    if let Some(split) = split {
        return show_in(&split, &shown, at.as_deref());
    }

    if !io::stdout().is_terminal() {
        return Err(io::Error::other("this screen needs a terminal"));
    }

    document.at = at;
    screen::run(document)
}

fn check_pipe(side: Option<Side>) -> io::Result<()> {
    if io::stdin().is_terminal() {
        return Err(io::Error::other("give a file, or pipe something in"));
    }

    if side.is_some() {
        return Err(io::Error::other(
            "--split needs a file, a new pane can't read the pipe",
        ));
    }

    Ok(())
}

impl Document {
    fn open(input: Input) -> io::Result<Document> {
        let contents = match &input.file {
            Some(file) => file_contents(file, input.kind)?,
            None => piped_contents(piped()?, input.kind)?,
        };

        Ok(Document {
            input,
            contents,
            at: None,
        })
    }

    fn again(input: &Input) -> io::Result<Document> {
        if input.file.is_none() {
            return Err(io::Error::other("piped input can be read only once"));
        }

        Document::open(input.clone())
    }
}

fn file_contents(file: &Path, kind: Option<Kind>) -> io::Result<Contents> {
    check_file(file)?;

    let kind = match kind {
        Some(kind) => kind,
        None => kind_of(file)?,
    };

    match kind {
        Kind::Image => check_terminal()?,
        Kind::Pdf => {
            check_terminal()?;
            return Ok(Contents::Pdf(Pages::open(read_pdf(file)?)?));
        }
        kind => return Ok(Contents::of(kind, read(file)?)),
    }

    size_of(file)?;

    let name = file.file_name().unwrap_or(file.as_os_str());

    Ok(Contents::alone(picture(&name.to_string_lossy(), None)))
}

fn piped_contents(bytes: Vec<u8>, kind: Option<Kind>) -> io::Result<Contents> {
    let holds_pdf = match kind {
        Some(kind) => kind == Kind::Pdf,
        None => is_pdf(&bytes),
    };

    if holds_pdf {
        check_terminal()?;
        return Ok(Contents::Pdf(Pages::open(bytes)?));
    }

    let is_image = match kind {
        Some(kind) => kind == Kind::Image,
        None => is_picture(&bytes),
    };

    if is_image {
        check_terminal()?;

        let found = Found::Picture {
            size: size_in(&bytes)?,
            fetched: Some(bytes),
        };

        return Ok(Contents::alone(picture(PIPE_NAME, Some(found))));
    }

    let source = text_of(&bytes)?;

    Ok(match kind {
        Some(kind) => Contents::of(kind, source),
        None => guessed(source),
    })
}

fn picture(name: &str, found: Option<Found>) -> Content {
    let label = format!("[image: {}]", text::printable(name, 0));
    let file = Address::File(name.to_owned());
    let picture = Picture::new(file.clone(), file, label);

    if let Some(found) = found {
        _ = picture.dark.found.set(found);
    }

    Content::Pictures(vec![picture])
}

impl Contents {
    fn of(kind: Kind, source: String) -> Contents {
        match kind {
            Kind::Markdown => Contents::markdown(&source),
            Kind::Json => Contents::json(source),
            Kind::Mermaid => Contents::diagram(source),
            Kind::Image | Kind::Pdf => unreachable!("only text is read as text"),
        }
    }

    fn markdown(source: &str) -> Contents {
        Contents::page(markdown::blocks(source))
    }

    fn json(source: String) -> Contents {
        match Tree::read(source.clone()) {
            Ok(tree) => Contents::Json(tree),
            Err(mistake) => Contents::page(page_of(&source, mistake)),
        }
    }

    fn diagram(source: String) -> Contents {
        Contents::alone(Content::Diagram(source))
    }

    fn page(blocks: Vec<Block>) -> Contents {
        Contents::Page {
            blocks,
            is_alone: false,
        }
    }

    fn alone(content: Content) -> Contents {
        let block = Block {
            anchors: Vec::new(),
            lead: Vec::new(),
            content,
            gap: None,
            is_centered: false,
            line: 1,
        };

        Contents::Page {
            blocks: vec![block],
            is_alone: true,
        }
    }
}

fn values_at<'a>(contents: &'a Contents, path: &str) -> io::Result<(&'a Tree, Vec<u32>)> {
    let Contents::Json(tree) = contents else {
        return Err(io::Error::other("--at needs valid JSON"));
    };

    let shown = text::printable(path, 0);
    let steps = json::path::Path::read(path)
        .map_err(|err| io::Error::other(format!("can't read the path {shown}, {err}")))?;
    let nodes = steps.nodes(tree);

    if nodes.is_empty() {
        return Err(io::Error::other(format!("there is nothing at {shown}")));
    }

    Ok((tree, nodes))
}

fn print(tree: &Tree, nodes: &[u32]) -> io::Result<()> {
    let mut out = BufWriter::new(io::stdout().lock());

    let printed = nodes
        .iter()
        .try_for_each(|&node| writeln!(out, "{}", tree.text(node as usize)))
        .and_then(|()| out.flush());

    match printed {
        Err(err) if err.kind() == ErrorKind::BrokenPipe => Ok(()),
        printed => printed,
    }
}

fn show_in(split: &Split, input: &Input, at: Option<&str>) -> io::Result<()> {
    let program = env::current_exe()?;
    let file = path::absolute(input.file.as_deref().unwrap_or(Path::new("")))?;
    let file = file
        .to_str()
        .ok_or_else(|| io::Error::other("--split can't pass on a name that is not UTF-8"))?;

    let kind = input.kind.and_then(|kind| kind.to_possible_value());
    let kind = kind.map(|kind| format!("--as={}", kind.get_name()));

    let at = at.map(|at| format!("--at={at}"));

    let mut args = vec!["open"];
    args.extend(kind.as_deref());
    args.extend(at.as_deref());
    args.extend(["--", file]);

    let shown = kept_open(&program, &args, &[]);
    let output = split.command(&shown).stdin(Stdio::null()).output()?;

    if output.status.success() {
        return Ok(());
    }

    let reason = String::from_utf8_lossy(&output.stderr);
    let reason = text::printable(reason.trim(), 0);

    Err(io::Error::other(format!(
        "could not split the pane: {reason}"
    )))
}

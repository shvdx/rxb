use std::{path::PathBuf, process};

use clap::{Parser, Subcommand};

mod rex;
mod skills;
mod upgrade;

#[derive(Debug, Parser)]
#[command(version, about, long_about = None)]
struct Args {
    #[command(subcommand)]
    commands: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    Browser,
    Doc,
    Diff {
        #[arg(long, short, value_enum, default_value_t = diff::Tab::Diff)]
        tab: diff::Tab,
        #[command(subcommand)]
        open: Option<DiffOpen>,
    },
    Open {
        #[arg(help = "The file, leave it out to show what is piped in")]
        file: Option<PathBuf>,
        #[arg(long = "as", value_name = "KIND", help = open::KIND_HELP)]
        kind: Option<open::Kind>,
        #[arg(long, value_name = "PATH", help = open::AT_HELP)]
        at: Option<String>,
        #[arg(
            long,
            value_name = "SIDE",
            num_args = 0..=1,
            require_equals = true,
            default_missing_value = "right",
            help = open::SPLIT_HELP
        )]
        split: Option<open::Side>,
    },
    #[command(name = open::DRAW_COMMAND, hide = true)]
    DrawPdf {
        version: String,
    },
    Sim {
        #[command(subcommand)]
        cmd: sim::Cmd,
    },
    Task {
        #[command(subcommand)]
        cmd: Option<task::Cmd>,
    },
    Rex {
        #[command(subcommand)]
        cmd: RexCmd,
    },
    Skills {
        #[command(subcommand)]
        cmd: SkillsCmd,
    },
    Upgrade,
}

#[derive(Debug, Subcommand)]
enum DiffOpen {
    #[command(about = "Open a pull request")]
    Pr {
        #[arg(
            value_name = "NUMBER|LINK",
            help = "Like 12 or https://github.com/owner/repo/pull/12"
        )]
        target: diff::PrTarget,
        #[arg(help = "Like owner/repo, when the number is from another repository")]
        repo: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
enum RexCmd {
    Install,
}

#[derive(Debug, Subcommand)]
enum SkillsCmd {
    Install,
}

fn main() {
    let result = match Args::parse().commands {
        Commands::Browser => {
            println!("browser");
            Ok(())
        }
        Commands::Doc => {
            println!("doc");
            Ok(())
        }
        Commands::Diff { tab, open } => {
            let pr = open
                .map(|DiffOpen::Pr { target, repo }| target.with_repo(repo))
                .transpose();

            pr.and_then(|pr| diff::diff(tab, pr))
        }
        Commands::Open {
            file,
            kind,
            at,
            split,
        } => open::run(open::Options {
            file,
            kind,
            at,
            side: split,
        }),
        Commands::DrawPdf { version } => open::draw_pdf(&version),
        Commands::Sim { cmd } => sim::run(cmd),
        Commands::Task { cmd } => task::run(cmd),
        Commands::Rex {
            cmd: RexCmd::Install,
        } => rex::install(),
        Commands::Skills {
            cmd: SkillsCmd::Install,
        } => skills::install(),
        Commands::Upgrade => upgrade::upgrade(),
    };

    if let Err(err) = result {
        eprintln!("rxb: {err}");
        process::exit(1);
    }
}

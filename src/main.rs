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
    Pr { number: u32, repo: Option<String> },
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
    let args = Args::parse();

    match args.commands {
        Commands::Browser => println!("browser"),
        Commands::Doc => println!("doc"),
        Commands::Diff { tab, open } => {
            let pr = open.map(|DiffOpen::Pr { number, repo }| diff::PrTarget { number, repo });

            if let Err(err) = diff::diff(tab, pr) {
                eprintln!("rxb: {err}");
                std::process::exit(1);
            }
        }
        Commands::Sim { cmd } => {
            if let Err(err) = sim::run(cmd) {
                eprintln!("rxb: {err}");
                std::process::exit(1);
            }
        }
        Commands::Task { cmd } => {
            if let Err(err) = task::run(cmd) {
                eprintln!("rxb: {err}");
                std::process::exit(1);
            }
        }
        Commands::Rex {
            cmd: RexCmd::Install,
        } => {
            if let Err(err) = rex::install() {
                eprintln!("rxb: {err}");
                std::process::exit(1);
            }
        }
        Commands::Skills {
            cmd: SkillsCmd::Install,
        } => {
            if let Err(err) = skills::install() {
                eprintln!("rxb: {err}");
                std::process::exit(1);
            }
        }
        Commands::Upgrade => {
            if let Err(err) = upgrade::upgrade() {
                eprintln!("rxb: {err}");
                std::process::exit(1);
            }
        }
    }
}

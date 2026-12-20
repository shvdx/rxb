use clap::{Parser, Subcommand};

mod diff;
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
        #[arg(long)]
        staged: bool,
        target: Option<String>,
    },
    Upgrade,
}

fn main() {
    let args = Args::parse();

    match args.commands {
        Commands::Browser => println!("browser"),
        Commands::Doc => println!("doc"),
        Commands::Diff { .. } => {
            if let Err(err) = diff::diff() {
                eprintln!("rxb: {}", err)
            }
        }
        Commands::Upgrade => {
            if let Err(err) = upgrade::upgrade() {
                eprintln!("rxb: {err}");
            }
        }
    }
}

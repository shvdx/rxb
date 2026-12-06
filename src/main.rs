use clap::{Parser, Subcommand};

mod board;
mod browser;
mod diff;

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
}

fn main() {
    let args = Args::parse();

    match args.commands {
        Commands::Browser => println!("browser"),
        Commands::Doc => println!("doc"),
        Commands::Diff { .. } => match diff::diff() {
            Ok(patch) => {
                for line in patch {
                    println!("{:?}", line)
                }
            }
            Err(err) => eprintln!("rxb: {err}"),
        },
    }

    println!("Hello, world!");
}

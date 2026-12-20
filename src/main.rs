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
        #[arg(long, short, value_enum, default_value_t = diff::Tab::Diff)]
        tab: diff::Tab,
        target: Option<String>,
    },
    Upgrade,
}

fn main() {
    let args = Args::parse();

    match args.commands {
        Commands::Browser => println!("browser"),
        Commands::Doc => println!("doc"),
        Commands::Diff { tab, .. } => {
            if let Err(err) = diff::diff(tab) {
                eprintln!("rxb: {}", err);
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

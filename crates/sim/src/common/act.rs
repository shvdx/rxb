use clap::{Args, Subcommand};

#[derive(Debug, Subcommand)]
pub enum Act {
    #[command(about = "Print what's on the screen, with names and positions (iOS)")]
    Ui {
        #[arg(
            long,
            value_name = "TEXT",
            help = "Wait up to 15 s for an app or a text first"
        )]
        wait: Option<String>,
        #[command(flatten)]
        on: On,
    },
    #[command(about = "Tap a name, an #id or a position from ui (iOS)")]
    Tap {
        #[arg(
            required = true,
            num_args = 1..=2,
            help = "Like Settings, '#save' or 201 406"
        )]
        target: Vec<String>,
        #[arg(long, value_name = "SECONDS", help = "Press longer, 0.1 to 10")]
        hold: Option<f64>,
        #[command(flatten)]
        on: On,
    },
    #[command(about = "Type into the field that has the focus (iOS)")]
    Type {
        text: String,
        #[command(flatten)]
        on: On,
    },
    #[command(about = "Swipe in a direction or between two points (iOS)")]
    Swipe {
        #[arg(
            required = true,
            num_args = 1..=4,
            help = "up, down, left, right, or from and to like 300 400 100 400"
        )]
        path: Vec<String>,
        #[command(flatten)]
        on: On,
    },
    #[command(about = "Press a button or a key (iOS)")]
    Press {
        #[arg(help = "home, lock, volume-up, volume-down, action, or a key like enter or cmd+a")]
        name: String,
        #[command(flatten)]
        on: On,
    },
}

#[derive(Debug, Args)]
pub struct On {
    #[arg(
        long,
        short,
        value_name = "NAME",
        help = "Name or id, needed when several are running"
    )]
    pub device: Option<String>,
}

impl Act {
    pub fn device(&self) -> Option<String> {
        let (Act::Ui { on, .. }
        | Act::Tap { on, .. }
        | Act::Type { on, .. }
        | Act::Swipe { on, .. }
        | Act::Press { on, .. }) = self;

        on.device.clone()
    }
}

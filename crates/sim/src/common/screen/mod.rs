pub mod blend;
pub mod blur;
pub mod canvas;
pub mod errands;
pub mod grid;
pub mod input;
pub mod kitty;
pub mod labels;
#[cfg(not(unix))]
pub mod no_unix;
pub mod open;
pub mod pane;
pub mod parser;
pub mod phone;
pub mod picture;
pub mod reduced;
pub mod scale;
#[cfg(target_os = "macos")]
pub mod scale_mac;
#[cfg(not(target_os = "macos"))]
pub mod scale_other;
pub mod screenshot;
pub mod shell;
pub mod skin;
pub mod toolbar;
#[cfg(unix)]
pub mod unix;
pub mod zlib;

#[cfg(not(unix))]
pub use no_unix as system;
#[cfg(unix)]
pub use unix as system;

#[cfg(target_os = "macos")]
pub use scale_mac as scale_system;
#[cfg(not(target_os = "macos"))]
pub use scale_other as scale_system;

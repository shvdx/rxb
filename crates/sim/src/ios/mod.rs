pub mod accessibility;
pub mod act;
pub mod create;
pub mod elements;
pub mod frame;
pub mod hid;
pub mod live;
pub mod named_keys;
pub mod objc;
pub mod screen;
pub mod setup;
pub mod simctl;

pub use act::run as act;
pub use create::{add as create, systems};
pub use setup::check_tools as set_up;
pub use simctl::{boot, delete, devices, problem, shut_down};

pub const NO_DEVICES: &str = "there is no simulator yet, create one with: \
    rxb sim create ios, or: rxb sim create android";

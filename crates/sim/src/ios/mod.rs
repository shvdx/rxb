pub mod accessibility;
pub mod act;
pub mod elements;
pub mod frame;
pub mod hid;
pub mod live;
pub mod objc;
pub mod screen;
pub mod setup;
pub mod simctl;

pub const NO_DEVICES: &str = "no simulator can run yet, set one up with: \
    rxb sim setup ios, or: rxb sim setup android";

pub mod accessibility;
pub mod act;
pub mod create;
pub mod elements;
pub mod frame;
pub mod hid;
pub mod live;
pub mod objc;
pub mod screen;
pub mod setup;
pub mod simctl;

pub const NO_DEVICES: &str = "there is no simulator yet, create one with: \
    rxb sim create ios, or: rxb sim create android";

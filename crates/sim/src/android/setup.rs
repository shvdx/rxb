use std::io;

use crate::{
    android::{
        sdk::{Sdk, Tool},
        tools,
    },
    common::setup::agrees_to_download,
};

pub const TERMS_URL: &str = "https://developer.android.com/studio/terms";

pub fn ensure_all() -> io::Result<()> {
    let sdk = Sdk::find_or_new()?;

    ensure(&sdk, &sdk.missing_tools())
}

pub fn ensure_tools() -> io::Result<()> {
    let sdk = Sdk::find_or_new()?;
    let mut missing = sdk.missing_tools();

    if !sdk.images()?.is_empty() {
        missing.retain(|tool| tool.is_needed_to_run());
    }

    ensure(&sdk, &missing)
}

fn ensure(sdk: &Sdk, missing: &[Tool]) -> io::Result<()> {
    if missing.is_empty() {
        return Ok(());
    }

    tools::check_can_run()?;

    let names: Vec<&str> = missing.iter().map(|tool| tool.name()).collect();

    let question = format!(
        "Missing for Android: {}. Downloading from Google accepts its terms,\n\
         {TERMS_URL}\n\
         Download?",
        names.join(", ")
    );

    agrees_to_download(&question, sdk.root())?;

    sdk.download_tools(missing)
}

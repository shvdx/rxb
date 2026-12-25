use std::io;

use serde_json::{Value, json};

use crate::common::{
    machine::ram_bytes,
    prompt::{ask, print},
    units::{GIBIBYTE, GIGABYTE},
};

const STORAGE_MIN_GB: u32 = 6;
const STORAGE_MAX_GB: u32 = 1024;
const STORAGE_OFFERED_GB: u32 = 64;

const RAM_MIN_MB: u32 = 1024;
const RAM_MAX_GB: u32 = 128;

const MB_PER_GB: u32 = 1024;

pub const USUAL: Memory = Memory {
    storage_gb: 6,
    ram_mb: 4096,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Memory {
    pub storage_gb: u32,
    pub ram_mb: u32,
}

pub struct Disk {
    pub free: u64,
    pub download: u64,
}

pub fn ask_storage() -> io::Result<u32> {
    let usual = USUAL.storage_gb;
    let question = format!("Storage in GB, from {STORAGE_MIN_GB} [{usual}]: ");

    ask_size(&question, usual, storage_in)
}

pub fn ask_ram() -> io::Result<u32> {
    let (least, usual) = (gigabytes(RAM_MIN_MB), gigabytes(USUAL.ram_mb));
    let question = format!("RAM in GB, from {least} [{usual}]: ");

    ask_size(&question, USUAL.ram_mb, ram_in)
}

fn ask_size(
    question: &str,
    usual: u32,
    parse: impl Fn(&str) -> Result<u32, String>,
) -> io::Result<u32> {
    match ask(question)?.as_str() {
        "" => Ok(usual),
        answer => parse(answer).map_err(io::Error::other),
    }
}

pub fn storage_in(text: &str) -> Result<u32, String> {
    let range = STORAGE_MIN_GB..=STORAGE_MAX_GB;
    let whole = megabytes_in(text).filter(|megabytes| megabytes % MB_PER_GB == 0);

    whole
        .map(|megabytes| megabytes / MB_PER_GB)
        .filter(|gigabytes| range.contains(gigabytes))
        .ok_or_else(|| {
            format!("{text} is not a whole number from {STORAGE_MIN_GB} to {STORAGE_MAX_GB} GB")
        })
}

pub fn ram_in(text: &str) -> Result<u32, String> {
    let range = RAM_MIN_MB..=RAM_MAX_GB * MB_PER_GB;
    let megabytes = megabytes_in(text).filter(|megabytes| range.contains(megabytes));

    megabytes.ok_or_else(|| {
        let least = gigabytes(RAM_MIN_MB);

        format!("{text} is not a number from {least} to {RAM_MAX_GB} GB")
    })
}

fn megabytes_in(text: &str) -> Option<u32> {
    let text = text.trim().to_ascii_lowercase();

    let (number, unit) = match text.strip_suffix("mb") {
        Some(number) => (number, 1),
        None => (text.strip_suffix("gb").unwrap_or(&text), MB_PER_GB),
    };

    let megabytes = number.trim().parse::<f64>().ok()? * f64::from(unit);
    let is_possible = (1.0..=f64::from(u32::MAX)).contains(&megabytes);

    is_possible.then_some(megabytes as u32)
}

fn gigabytes(megabytes: u32) -> f64 {
    f64::from(megabytes) / f64::from(MB_PER_GB)
}

pub fn print_warnings(memory: Memory, disk: &Disk) -> io::Result<()> {
    if first_start_bytes(memory.storage_gb) + disk.download > disk.free {
        print(&format!("Warning: {}\n", storage_warning(disk.free)))?;
    }

    let ram = ram_bytes()?;

    if memory.ram_mb > ram_offered_gb(ram) * MB_PER_GB {
        print(&format!("Warning: {}\n", ram_warning(ram)))?;
    }

    Ok(())
}

fn first_start_bytes(storage_gb: u32) -> u64 {
    u64::from(storage_gb) * GIBIBYTE * 12 / 10
}

fn storage_warning(free: u64) -> String {
    format!("it may not start, only {} GB are free", free / GIGABYTE)
}

fn ram_offered_gb(ram: u64) -> u32 {
    let half = ram / GIBIBYTE / 2;
    let half = u32::try_from(half).unwrap_or(RAM_MAX_GB);

    half.max(USUAL.ram_mb / MB_PER_GB)
}

fn ram_warning(ram: u64) -> String {
    format!(
        "it may be slow or not start, this computer has {} GB",
        ram / GIBIBYTE
    )
}

pub fn storage_choices(free: u64) -> Value {
    json!({
        "least": STORAGE_MIN_GB,
        "most": storage_that_fits(free),
        "usual": USUAL.storage_gb,
        "warning": storage_warning(free),
    })
}

fn storage_that_fits(free: u64) -> u32 {
    let fits = |storage: &u32| first_start_bytes(*storage) <= free;

    (0..=STORAGE_OFFERED_GB).rev().find(fits).unwrap_or(0)
}

pub fn ram_choices() -> io::Result<Value> {
    let ram = ram_bytes()?;

    Ok(json!({
        "least": gigabytes(RAM_MIN_MB),
        "most": ram_offered_gb(ram),
        "usual": gigabytes(USUAL.ram_mb),
        "warning": ram_warning(ram),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_storage_is_a_whole_number_of_gigabytes() {
        for (text, storage) in [("6", 6), ("16 GB", 16), (" 128gb ", 128)] {
            assert_eq!(storage_in(text).unwrap(), storage);
        }

        for wrong in ["", "5", "1025", "6.5", "-6", "NaN", "inf", "six"] {
            assert!(storage_in(wrong).is_err());
        }
    }

    #[test]
    fn a_ram_can_be_a_part_of_a_gigabyte() {
        for (text, ram) in [
            ("1", 1024),
            ("1.5", 1536),
            ("9 GB", 9216),
            ("2048 MB", 2048),
        ] {
            assert_eq!(ram_in(text).unwrap(), ram);
        }

        assert_eq!(
            ram_in("0.5").unwrap_err(),
            "0.5 is not a number from 1 to 128 GB"
        );
        assert!(ram_in("129").is_err());
    }

    #[test]
    fn only_storage_that_can_start_is_offered() {
        assert_eq!(storage_that_fits(38 * GIGABYTE), 29);
        assert_eq!(storage_that_fits(900 * GIGABYTE), STORAGE_OFFERED_GB);
        assert_eq!(storage_that_fits(0), 0);
    }
}

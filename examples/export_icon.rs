//! Export the generated Kestrel application mark as a PNG for packaging scripts.
//!
//! Usage: `cargo run --release --example export_icon -- <output.png> [size]`

use std::env;
use std::process::ExitCode;

use image::{ImageBuffer, Rgba};

fn main() -> ExitCode {
    let mut args = env::args().skip(1);
    let Some(output) = args.next() else {
        eprintln!("usage: export_icon <output.png> [size]");
        return ExitCode::from(2);
    };
    let size = match args.next() {
        Some(value) => match value.parse::<u32>() {
            Ok(size) if (16..=1024).contains(&size) => size,
            _ => {
                eprintln!("icon size must be an integer between 16 and 1024");
                return ExitCode::from(2);
            }
        },
        None => 256,
    };

    let icon = kestrel::icons::app_icon_sized(size);
    let Some(buffer) =
        ImageBuffer::<Rgba<u8>, Vec<u8>>::from_raw(icon.width, icon.height, icon.rgba)
    else {
        eprintln!("the generated icon has an invalid size");
        return ExitCode::from(1);
    };
    if let Err(error) = buffer.save(&output) {
        eprintln!("could not write {output}: {error}");
        return ExitCode::from(1);
    }
    ExitCode::SUCCESS
}

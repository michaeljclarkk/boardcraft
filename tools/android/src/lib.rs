//! Build-only Android packaging, source preparation and read-only device preflight.
#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod commands;
mod device;
mod package;
mod prepare;
mod process;
#[path = "../../src/web_platform.rs"]
mod web_platform;

pub use commands::run;

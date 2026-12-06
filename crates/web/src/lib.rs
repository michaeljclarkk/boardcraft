//! Browser shell. The host owns authentication and all database access.
#![forbid(unsafe_code)]
#![warn(missing_docs)]

#[cfg(target_family = "wasm")]
mod binding;
#[cfg(target_family = "wasm")]
mod board_transport;
#[cfg(target_family = "wasm")]
mod file_picker;
#[cfg(target_family = "wasm")]
mod file_saver;
#[cfg(target_family = "wasm")]
mod image_decoder;
#[cfg(target_family = "wasm")]
mod session;
#[cfg(target_family = "wasm")]
mod shell;
#[cfg(target_family = "wasm")]
mod startup;

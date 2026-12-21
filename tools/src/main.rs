mod commands;
mod dev;
#[cfg(windows)]
mod installer;
#[cfg(windows)]
mod postgres;
#[path = "../../crates/boardcraft-server/examples/web_board_view/lifetime.rs"]
mod viewer_lifetime;
mod web_platform;

fn main() -> std::process::ExitCode {
    match commands::run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e:#}");
            std::process::ExitCode::FAILURE
        }
    }
}

use crate::{device, package, prepare};
use anyhow::Result;
use clap::{Parser, Subcommand};
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    about = "Prepare and package Android; device preflight is read-only and explicitly scoped"
)]
struct Cli {
    /// Checkout root (defaults to the checkout containing this crate).
    #[arg(long, global = true, default_value = concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))]
    root: PathBuf,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Verify or prepare the exact pinned, patched mobile source.
    PrepareMobile,
    /// Run isolated public-source preparation and tamper-rejection checks.
    TestPrepareMobile,
    /// Build a debuggable APK signed with the local development key.
    BuildDebug(Apk),
    /// Build an aligned, unsigned APK for external release signing.
    BuildRelease(Apk),
    /// Refuse shared/remote adb and validate the already booted dedicated AVD.
    CheckDevice,
}

#[derive(clap::Args)]
struct Apk {
    #[arg(long)]
    output_apk: PathBuf,
    /// Device ABI: x86_64 (default) or arm64.
    #[arg(long, default_value = "x86_64")]
    abi: String,
}

/// Parse the operator command and run it, propagating prerequisite and acceptance failures.
pub fn run() -> Result<()> {
    let cli = Cli::parse();
    let root = dunce::canonicalize(cli.root)?;
    match cli.command {
        Command::PrepareMobile => {
            crate::web_platform::prepare_core(
                &root,
                std::env::var_os("CARGO_HOME")
                    .as_deref()
                    .map(std::path::Path::new),
            )?;
            prepare::prepare(&root.join("android"))
        }
        Command::TestPrepareMobile => prepare::verify_preparation(&root.join("android")),
        Command::BuildDebug(apk) => package::build(&root, &apk.output_apk, &apk.abi, false),
        Command::BuildRelease(apk) => package::build(&root, &apk.output_apk, &apk.abi, true),
        Command::CheckDevice => device::Device::from_env()?.validate(),
    }
}

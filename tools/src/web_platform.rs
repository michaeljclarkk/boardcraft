//! Prepare the workspace path dependency without writing to Cargo's registry.
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Command,
};

const MARKER: &str = ".boardcraft-source";
// Marker written into prepared sources; tree verification hashes their contents.
const PREPARED_MARKER: &str = "8F7C8385AF073742A7BB3357A45A90BEF9800A2903D56122ED6EA102D68B64CC";

struct Source {
    name: &'static str,
    directory: &'static str,
    checksum: &'static str,
    tree: &'static str,
    patch: &'static [u8],
}

#[allow(dead_code)] // tools/android only prepares the native core sources.
const WEB: Source = Source {
    name: "gpui-pre-web-0.3.14",
    directory: "gpui-pre-web",
    checksum: "4c07064ebec2ae4aad179c3255fe71a5b0f83b9a757d6c767ec7b9c290f4183d",
    tree: "1a145448b8a3bd093511f5ee128fb3e2e71601cd33367b203f259f1d6ae870e2",
    patch: include_bytes!("../patches/gpui-pre-web.patch"),
};

const CORE: Source = Source {
    name: "gpui-pre-0.3.14",
    directory: "gpui-pre-0.3.14",
    checksum: "ab22c23c1304a0b3f34f64568f59a4ce2abbfab3727273a90c66b37924d31089",
    tree: "94456b6eafd43ae0734aeb31887f36b81f7f5bf9835a28ffe03e509ff5d9a029",
    patch: include_bytes!("../patches/gpui-pre.patch"),
};

const RENDERER: Source = Source {
    name: "gpui-pre-wgpu-0.3.14",
    directory: "gpui-pre-wgpu-0.3.14",
    checksum: "2bbfee2ae183cf4bf5b1ee3a73f2b8fd726f0b78861b0c950308f6e9d0a33f2c",
    tree: "bc502ed4f2d378762985cc528a20b5ff192f3d52de13dd2f75de06daaecd860e",
    patch: include_bytes!("../patches/gpui-pre-wgpu.patch"),
};

const COSMIC: Source = Source {
    name: "cosmic-text-0.19.0",
    directory: "cosmic-text-0.19.0",
    checksum: "be17b688510d934ce13f48a2beba700e11583e281e0fda99c22bb256a14eda73",
    tree: "02ad00d08572e89bb3a30976f488836d05d41b5b2fc9ff5ad2cfdca706f1fcbf",
    patch: include_bytes!("../patches/cosmic-text.patch"),
};

fn cached(home: &Path, archive_name: &str) -> Result<Option<PathBuf>> {
    let dirs = match home.join("registry/cache").read_dir() {
        Ok(dirs) => dirs,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    for dir in dirs {
        let archive = dir?.path().join(archive_name);
        if archive.is_file() {
            return Ok(Some(archive));
        }
    }
    Ok(None)
}

fn need(command: &mut Command, action: &str) -> Result<()> {
    ensure!(
        command
            .status()
            .with_context(|| action.to_owned())?
            .success(),
        "Could not {action}"
    );
    Ok(())
}

#[allow(dead_code)] // tools/android only prepares the native core sources.
pub(crate) fn prepare(root: &Path, cargo_home: Option<&Path>) -> Result<()> {
    prepare_source(root, cargo_home, &WEB)?;
    prepare_core(root, cargo_home)
}

pub(crate) fn prepare_core(root: &Path, cargo_home: Option<&Path>) -> Result<()> {
    prepare_source(root, cargo_home, &CORE)?;
    prepare_source(root, cargo_home, &RENDERER)?;
    prepare_source(root, cargo_home, &COSMIC)
}

fn prepare_source(root: &Path, cargo_home: Option<&Path>, recipe: &Source) -> Result<()> {
    let deps = root.join("crates/web/.deps");
    let dest = deps.join(recipe.directory);
    if dest.try_exists()? {
        return verify_tree(&dest, recipe.tree);
    }
    fs::create_dir_all(&deps)?;
    let work = tempfile::Builder::new()
        .prefix("prepare-")
        .tempdir_in(&deps)?;
    let archive_name = format!("{}.crate", recipe.name);
    let archive = match cargo_home
        .map(|dir| cached(dir, &archive_name))
        .transpose()?
        .flatten()
    {
        Some(path) => path,
        None => {
            let path = work.path().join(&archive_name);
            let (package, _) = recipe
                .name
                .rsplit_once('-')
                .ok_or_else(|| anyhow::anyhow!("invalid prepared source name"))?;
            let url = format!("https://static.crates.io/crates/{package}/{archive_name}");
            need(
                Command::new("curl")
                    .args([
                        "--fail",
                        "--silent",
                        "--show-error",
                        "--proto",
                        "=https",
                        "--output",
                    ])
                    .arg(&path)
                    .arg(url),
                "download pinned public platform crate",
            )?;
            path
        }
    };
    ensure!(
        format!("{:x}", Sha256::digest(fs::read(&archive)?)) == recipe.checksum,
        "Public crate checksum mismatch"
    );
    need(
        Command::new("tar")
            .arg("-xf")
            .arg(archive)
            .arg("-C")
            .arg(work.path()),
        "extract pinned platform crate",
    )?;
    let source = work.path().join(recipe.name);
    let patch = work.path().join("input.patch");
    fs::write(&patch, recipe.patch)?;
    need(
        Command::new("git")
            .current_dir(&source)
            .env("GIT_CEILING_DIRECTORIES", work.path())
            .args(["-c", "core.autocrlf=false", "apply", "--whitespace=error"])
            .arg(patch),
        "apply pinned input compatibility patch",
    )?;
    fs::write(source.join(MARKER), PREPARED_MARKER)?;
    verify_tree(&source, recipe.tree)?;
    fs::rename(&source, &dest)
        .context("install prepared platform (another preparer may already have finished)")
}

fn verify_tree(dest: &Path, expected: &str) -> Result<()> {
    let marker = fs::read_to_string(dest.join(MARKER))
        .context("Refusing to replace an unowned source directory")?;
    ensure!(
        marker.trim().len() == 64 && marker.trim().bytes().all(|c| c.is_ascii_hexdigit()),
        "Invalid platform source marker"
    );
    // Hash each prepared path and its contents. Excluding the fixed marker
    // keeps the digest independent of checkout line endings.
    fn files(root: &Path, dir: &Path, names: &mut Vec<String>) -> Result<()> {
        for entry in dir.read_dir()? {
            let entry = entry?;
            let kind = entry.file_type()?;
            let path = entry.path();
            if kind.is_dir() {
                files(root, &path, names)?;
            } else {
                ensure!(kind.is_file(), "Unexpected platform source entry");
                let name = path
                    .strip_prefix(root)?
                    .to_str()
                    .context("unexpected platform path")?
                    .replace('\\', "/");
                if name != MARKER {
                    names.push(name);
                }
            }
        }
        Ok(())
    }
    let mut names = vec![];
    files(dest, dest, &mut names)?;
    names.sort();
    let mut tree = Sha256::new();
    for name in names {
        tree.update(name.as_bytes());
        tree.update([0]);
        tree.update(Sha256::digest(fs::read(dest.join(name))?));
    }
    ensure!(
        format!("{:x}", tree.finalize()) == expected,
        "Platform source differs; existing files left intact"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn refuses_to_replace_or_claim_an_existing_unowned_directory() {
        let d = tempfile::tempdir().unwrap();
        let dest = d.path().join("crates/web/.deps/gpui-pre-web");
        fs::create_dir_all(&dest).unwrap();
        let owned = dest.join("owner-edit");
        fs::write(&owned, "keep").unwrap();
        assert!(
            prepare(d.path(), None)
                .unwrap_err()
                .to_string()
                .contains("unowned")
        );
        assert_eq!(fs::read(owned).unwrap(), b"keep");
        assert!(!dest.join(MARKER).exists());
    }
    #[cfg(feature = "platform-smoke")]
    #[test]
    fn fresh_public_preparation_matches_expected_tree_and_reuses_it() -> Result<()> {
        let d = tempfile::tempdir()?;
        prepare(d.path(), None)?;
        prepare(d.path(), None)?;
        let deps = d.path().join("crates/web/.deps");
        assert_eq!(deps.read_dir()?.count(), 4);
        let bad = deps.join("gpui-pre-web/extra.rs");
        fs::write(&bad, "outside the recipe")?;
        assert!(prepare(d.path(), None).is_err());
        assert!(bad.is_file());
        Ok(())
    }
}

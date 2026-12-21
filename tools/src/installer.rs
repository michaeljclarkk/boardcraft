//! Assemble only release payloads. Keep development settings and data out of the MSI.
use anyhow::{Context, Result, ensure};
use image::{Rgba, RgbaImage, imageops};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

fn directory(key: &str) -> Result<PathBuf> {
    let path = PathBuf::from(env::var_os(key).with_context(|| format!("set {key}"))?);
    ensure!(path.is_absolute() && path.is_dir(), "invalid {key}");
    Ok(path)
}

fn copy(src: &Path, dest: &Path, names: &[&str]) -> Result<()> {
    for name in names {
        let source = src.join(name);
        let target = dest.join(name);
        fs::create_dir_all(target.parent().unwrap())?;
        fs::copy(&source, target).with_context(|| format!("copy {}", source.display()))?;
    }
    Ok(())
}

fn tree(src: &Path, dest: &Path, include: fn(&str) -> bool) -> Result<()> {
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| anyhow::anyhow!("invalid filename"))?;
        if !include(&name) {
            continue;
        }
        let kind = entry.file_type()?;
        if kind.is_dir() {
            tree(&entry.path(), &dest.join(name), include)?;
        } else {
            ensure!(kind.is_file(), "unexpected link: {name}");
            copy(src, dest, &[&name])?;
        }
    }
    Ok(())
}

fn wizard_artwork(stage: &Path, png: &[u8]) -> Result<()> {
    let logo = image::load_from_memory_with_format(png, image::ImageFormat::Png)?.into_rgba8();
    // WiX's standard 370-dialog-unit banner and full-page background. Keep
    // the title area and the right-hand text column clear for MSI controls.
    for (name, height, size, x, y) in [
        ("Banner.bmp", 58, 44, 435, 7),
        ("Dialog.bmp", 312, 120, 22, 96),
    ] {
        let mut canvas = RgbaImage::from_pixel(493, height, Rgba([255; 4]));
        if height == 312 {
            imageops::replace(
                &mut canvas,
                &RgbaImage::from_pixel(164, height, Rgba([23, 48, 73, 255])),
                0,
                0,
            );
        }
        let mark = imageops::resize(&logo, size, size, imageops::FilterType::Lanczos3);
        imageops::overlay(&mut canvas, &mark, x, y);
        image::DynamicImage::ImageRgba8(canvas)
            .into_rgb8()
            .save(stage.join(name))?;
    }
    Ok(())
}

pub fn build(root: &Path, output: Option<&Path>) -> Result<()> {
    let wix = directory("WIX_BIN")?;
    let pg = directory("PG_ROOT")?;
    let crt = directory("VC_CRT")?;
    let out = root.join("out");
    fs::create_dir_all(&out)?;
    let work = tempfile::tempdir_in(&out)?;
    let stage = work.path();
    let server = stage.join("Server");
    let common = stage.join("Common");
    let db = server.join("pgsql");
    let version = Command::new(pg.join("bin/postgres.exe"))
        .arg("--version")
        .output()?;
    ensure!(
        version.status.success() && String::from_utf8(version.stdout)?.contains(" 17."),
        "expected PostgreSQL 17"
    );
    copy(
        root,
        &common,
        &[
            "NOTICE",
            "LICENSE-APACHE",
            "LICENSE-MIT",
            "LICENSE-MPL-2.0.txt",
            "ATTRIBUTION.md",
        ],
    )?;
    for dest in [&common, &db.join("bin")] {
        copy(
            &crt,
            dest,
            &["vcruntime140.dll", "vcruntime140_1.dll", "msvcp140.dll"],
        )?;
    }
    copy(
        &pg,
        &db,
        &[
            "server_license.txt",
            "commandlinetools_3rd_party_licenses.txt",
            "bin/postgres.exe",
            "bin/icuuc67.dll",
            "bin/icuin67.dll",
            "bin/icudt67.dll",
            "bin/libintl-9.dll",
            "bin/libiconv-2.dll",
            "bin/libxml2.dll",
            "bin/liblz4.dll",
            "bin/libzstd.dll",
            "bin/zlib1.dll",
            "bin/libssl-3-x64.dll",
            "bin/libcrypto-3-x64.dll",
            "bin/libpq.dll",
            "bin/initdb.exe",
            "bin/pg_ctl.exe",
            "bin/pg_dump.exe",
            "bin/psql.exe",
            "bin/pg_restore.exe",
            "lib/plpgsql.dll",
            "lib/dict_snowball.dll",
            "share/extension/plpgsql.control",
            "share/extension/plpgsql--1.0.sql",
        ],
    )?;
    tree(&pg.join("lib"), &db.join("lib"), |n| {
        n.starts_with("utf8_and_") && n.ends_with(".dll")
    })?;
    for dir in ["share/timezone", "share/timezonesets", "share/tsearch_data"] {
        tree(&pg.join(dir), &db.join(dir), |_| true)?;
    }
    tree(&pg.join("share"), &db.join("share"), |n| {
        n.ends_with(".sample")
            || n.ends_with(".sql")
            || matches!(n, "postgres.bki" | "sql_features.txt" | "errcodes.txt")
    })?;
    let web = root.join("crates/web/dist");
    copy(
        &web,
        &server.join("web"),
        &["index.html", "boardcraft-icon.png", "LICENSE.txt"],
    )?;
    for ext in [".js", ".wasm"] {
        let mut count = 0;
        for entry in fs::read_dir(&web)? {
            let name = entry?.file_name();
            let name = name.to_string_lossy();
            if name.starts_with("boardcraft-web-") && name.ends_with(ext) {
                copy(&web, &server.join("web"), &[&name])?;
                count += 1;
            }
        }
        ensure!(count == 1, "expected one Trunk {ext} file");
    }
    let status = Command::new("cargo")
        .current_dir(root)
        .args([
            "test",
            "--locked",
            "-p",
            "boardcraft-server",
            "--bin",
            "boardcraft-server",
            "--",
            "--ignored",
            "--exact",
            "service::fresh_workspace_and_restart",
        ])
        .env("BOARDCRAFT_STAGE", &server)
        .status()?;
    ensure!(status.success(), "staged workspace test failed");
    // Wrap the existing 192px PNG as an ICO for Windows shortcuts and Apps.
    let png = fs::read(root.join("android/res/mipmap-xxxhdpi/boardcraft.png"))?;
    wizard_artwork(stage, &png)?;
    let mut icon = vec![0, 0, 1, 0, 1, 0, png[19], png[23], 0, 0, 1, 0, 32, 0];
    icon.extend((png.len() as u32).to_le_bytes());
    icon.extend(22u32.to_le_bytes());
    icon.extend(png);
    fs::write(stage.join("Boardcraft.ico"), icon)?;
    let run = |exe: &str, args: &[&str]| -> Result<()> {
        let status = Command::new(wix.join(exe))
            .current_dir(stage)
            .args(args)
            .status()?;
        ensure!(status.success(), "{exe} failed");
        Ok(())
    };
    for group in ["Common", "Server"] {
        run(
            "heat.exe",
            &[
                "dir",
                group,
                "-nologo",
                "-ag",
                "-srd",
                "-sreg",
                "-scom",
                "-dr",
                "INSTALLDIR",
                "-cg",
                group,
                "-var",
                &format!("var.{group}"),
                "-out",
                &format!("{group}.wxs"),
            ],
        )?;
    }
    let release = root.join("target/release");
    let metadata = Command::new("cargo")
        .current_dir(root)
        .args(["metadata", "--locked", "--no-deps", "--format-version", "1"])
        .output()?;
    ensure!(metadata.status.success(), "read workspace metadata");
    let metadata: serde_json::Value = serde_json::from_slice(&metadata.stdout)?;
    let version = metadata["packages"]
        .as_array()
        .context("packages")?
        .iter()
        .find(|pkg| pkg["name"] == "boardcraft-server")
        .and_then(|pkg| pkg["version"].as_str())
        .context("server version")?;
    let output = output
        .map(|path| root.join(path))
        .unwrap_or_else(|| out.join(format!("Boardcraft-{version}-x64.msi")));
    ensure!(
        output.extension().is_some_and(|ext| ext == "msi"),
        "expected an .msi output"
    );
    run(
        "candle.exe",
        &[
            "-nologo",
            "-arch",
            "x64",
            "-dCommon=Common",
            "-dServer=Server",
            &format!("-dRelease={}", release.display()),
            &format!("-dVersion={version}"),
            root.join("installer/Boardcraft.wxs")
                .to_str()
                .context("checkout path")?,
            "Common.wxs",
            "Server.wxs",
        ],
    )?;
    run(
        "light.exe",
        &[
            "-nologo",
            "-ext",
            "WixUIExtension",
            "-spdb",
            "-out",
            output.to_str().context("output path")?,
            "Boardcraft.wixobj",
            "Common.wixobj",
            "Server.wixobj",
        ],
    )?;
    println!("{}", output.display());
    Ok(())
}

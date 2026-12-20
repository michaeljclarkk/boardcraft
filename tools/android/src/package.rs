use crate::{
    prepare,
    process::{self, SHORT, checked, text},
};
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

// Development-only identity. The private directory is ignored by the checkout.
const SIGNING_KEY_ENV: &str = "BOARDCRAFT_ANDROID_SIGNING_KEY";
const DEFAULT_SIGNING_KEY: &str = ".private/boardcraft-android-development.p12";
// `android` is deliberately conventional and is not a production secret.
const SIGNING_ALIAS: &str = "boardcraft";
const SIGNING_PASSWORD: &str = "android";

// Official AndroidX bytecode only; no application-authored Java or product UI.
const FILE_PROVIDER_AAR: &str =
    "https://dl.google.com/dl/android/maven2/androidx/core/core/1.17.0/core-1.17.0.aar";
const FILE_PROVIDER_SHA256: &str =
    "e1bd22bbcf5cee3a992dedb7d2d3c3b31c9f761c01e56d00ea443c8aaa981182";

fn file_provider_dex(
    work: &Path,
    tools: &Path,
    platform: &Path,
    payload: &Path,
) -> Result<PathBuf> {
    let directory = work.join("androidx-fileprovider");
    fs::create_dir(&directory)?;
    let archive = directory.join("core-1.17.0.aar");
    checked(
        Command::new("curl")
            .args([
                "--fail",
                "--silent",
                "--show-error",
                "--location",
                "--proto",
                "=https",
                "--output",
            ])
            .arg(&archive)
            .arg(FILE_PROVIDER_AAR),
        SHORT,
    )?;
    ensure!(
        format!("{:x}", Sha256::digest(fs::read(&archive)?)) == FILE_PROVIDER_SHA256,
        "Official AndroidX Core archive checksum mismatch"
    );
    checked(
        Command::new(process::tool("JAVA_HOME", "bin/jar.exe", "jar"))
            .current_dir(&directory)
            .arg("xf")
            .arg(&archive)
            .args(["classes.jar", "META-INF/androidx/core/core/LICENSE.txt"]),
        SHORT,
    )?;
    let notices = payload.join("assets/notices");
    fs::create_dir_all(&notices)?;
    fs::copy(
        directory.join("META-INF/androidx/core/core/LICENSE.txt"),
        notices.join("androidx-core-1.17.0-LICENSE.txt"),
    )?;
    // Retain the standard provider and its reachable helpers only. Importing
    // all of Core would introduce unrelated Kotlin/lifecycle dependencies.
    // Its public class/method names must remain stable for the manifest/JNI.
    let rules = directory.join("fileprovider.pro");
    fs::write(
        &rules,
        concat!(
            "-keep,allowoptimization class androidx.core.content.FileProvider { *; }\n",
            "-dontwarn androidx.annotation.**\n",
            "-dontwarn org.jspecify.annotations.**\n",
            "-dontwarn kotlin.Metadata\n",
        ),
    )?;
    let output = directory.join("dex");
    fs::create_dir(&output)?;
    checked(
        Command::new(process::tool("JAVA_HOME", "bin/java.exe", "java"))
            .arg("-cp")
            .arg(tools.join("lib/d8.jar"))
            .args([
                "com.android.tools.r8.R8",
                "--release",
                "--min-api",
                "29",
                "--lib",
            ])
            .arg(platform)
            .arg("--pg-conf")
            .arg(rules)
            .arg("--output")
            .arg(&output)
            .arg(directory.join("classes.jar")),
        SHORT,
    )?;
    let dex = output.join("classes.dex");
    ensure!(
        dex.is_file(),
        "AndroidX FileProvider bytecode was not produced"
    );
    Ok(dex)
}

pub(crate) fn build(root: &Path, output: &Path, abi: &str, release: bool) -> Result<()> {
    ensure!(
        output.is_absolute() && !output.exists(),
        "output-apk must be a new absolute file path"
    );
    let (target, lib_abi) = match abi {
        "x86_64" => ("x86_64-linux-android", "x86_64"),
        "arm64" | "arm64-v8a" => ("aarch64-linux-android", "arm64-v8a"),
        _ => anyhow::bail!("unsupported ABI {abi}; use x86_64 or arm64"),
    };
    let parent = output.parent().context("APK parent directory")?;
    ensure!(parent.is_dir(), "APK output parent must already exist");
    let _lease = process::build_lock(root)?;
    crate::web_platform::prepare_core(
        root,
        std::env::var_os("CARGO_HOME").as_deref().map(Path::new),
    )?;
    prepare::prepare(&root.join("android"))?;
    let mut command = process::cargo(
        root,
        &[
            "build",
            "--manifest-path",
            "android/Cargo.toml",
            "--locked",
            "--target",
            target,
            "--lib",
            "--message-format=json-render-diagnostics",
        ],
    );
    if release {
        command.arg("--release");
    }
    // Android 16 requires native load segments to support 16 KB pages. Keep the
    // ELF alignment explicit so every packaged ABI passes the platform check.
    let mut rustflags = std::env::var("RUSTFLAGS").unwrap_or_default();
    if !rustflags.contains("max-page-size=16384") {
        rustflags.push_str(" -C link-arg=-Wl,-z,max-page-size=16384");
    }
    command.env("RUSTFLAGS", rustflags.trim());
    // Compiler diagnostics are separate from the JSON artifact stream.
    let output_json = text(&mut command, Duration::from_secs(3600))?;
    let (library, proxy) = artifacts(&output_json)?;
    let sdk = sdk()?;
    let platform = sdk.join("platforms/android-36/android.jar");
    let tools = sdk.join("build-tools/36.1.0");
    let work = tempfile::Builder::new()
        .prefix("boardcraft-apk-")
        .tempdir_in(parent)?;
    let payload = work.path().join("payload");
    let lib = payload.join(format!("lib/{lib_abi}"));
    fs::create_dir_all(&lib)?;
    fs::copy(library, lib.join("libboardcraft_android.so"))?;
    let notices = payload.join("assets/notices");
    fs::create_dir_all(&notices)?;
    for file in [
        "NOTICE",
        "ATTRIBUTION.md",
        "LICENSE-MIT",
        "LICENSE-APACHE",
        "LICENSE-MPL-2.0.txt",
        "crates/boardcraft-ui/assets/fonts/Figtree-OFL.txt",
        "crates/boardcraft-ui/assets/fonts/FiraMono-LICENSE.txt",
        "crates/boardcraft-ui/assets/fonts/OpenSans-LICENSE.txt",
        "crates/boardcraft-ui/assets/maps/ATTRIBUTION.txt",
        "crates/boardcraft-ui/assets/maps/ODbL-1.0.txt",
    ] {
        let destination = notices.join(file);
        fs::create_dir_all(destination.parent().context("notice directory")?)?;
        fs::copy(root.join(file), destination)?;
    }
    let classes = work.path().join("classes");
    fs::create_dir(&classes)?;
    // Android OS bridges remain byte-for-byte from the prepared GPUI host.
    // Signature uses its generic result proxy; Files keeps the path importer.
    checked(
        Command::new(process::tool("JAVA_HOME", "bin/javac.exe", "javac"))
            .args(["--release", "8", "-classpath"])
            .arg(&platform)
            .args(["-encoding", "UTF-8", "-d"])
            .arg(&classes)
            .arg(&proxy)
            .arg(proxy.with_file_name("GpuiPathPicker.java"))
            .arg(proxy.with_file_name("GpuiFilePicker.java"))
            .arg(proxy.with_file_name("GpuiPickerActivity.java")),
        SHORT,
    )?;
    let mut bytecode = Vec::new();
    class_files(&classes, &mut bytecode)?;
    ensure!(!bytecode.is_empty(), "no upstream IME bytecode produced");
    let provider_dex = file_provider_dex(work.path(), &tools, &platform, &payload)?;
    checked(
        Command::new(tools.join("d8.bat"))
            .args([
                if release { "--release" } else { "--debug" },
                "--min-api",
                "29",
                "--lib",
            ])
            .arg(&platform)
            .arg("--output")
            .arg(&payload)
            .args(bytecode)
            .arg(provider_dex),
        SHORT,
    )?;
    let unsigned = work.path().join("unsigned.apk");
    let aligned = work.path().join("aligned.apk");
    let signed = work.path().join("signed.apk");
    checked(
        Command::new(tools.join("aapt.exe"))
            .arg("package")
            .args((!release).then_some("--debug-mode"))
            .arg("-M")
            .arg(root.join("android/AndroidManifest.xml"))
            .arg("-S")
            .arg(root.join("android/res"))
            .arg("-I")
            .arg(platform)
            .arg("-F")
            .arg(&unsigned)
            .args(["-0", "so"])
            .arg(payload),
        SHORT,
    )?;
    checked(
        Command::new(tools.join("zipalign.exe"))
            .args(["-P", "16", "4"])
            .arg(unsigned)
            .arg(&aligned),
        SHORT,
    )?;
    let artifact = if release {
        aligned
    } else {
        let configured_key = std::env::var_os(SIGNING_KEY_ENV).map(PathBuf::from);
        let key = signing_key(root, configured_key.as_deref())?;
        checked(
            Command::new(tools.join("apksigner.bat"))
                .args(["sign", "--ks"])
                .arg(&key)
                .args(["--ks-pass"])
                .arg(format!("pass:{SIGNING_PASSWORD}"))
                .args(["--ks-key-alias", SIGNING_ALIAS, "--out"])
                .arg(&signed)
                .arg(aligned),
            SHORT,
        )?;
        checked(
            Command::new(tools.join("apksigner.bat"))
                .arg("verify")
                .arg(&signed),
            SHORT,
        )?;
        signed
    };
    // persist_noclobber preserves an existing file even if it appeared during compilation.
    let mut published = tempfile::NamedTempFile::new_in(parent)?;
    std::io::copy(&mut fs::File::open(artifact)?, published.as_file_mut())?;
    published.as_file().sync_all()?;
    published.persist_noclobber(output).map_err(|e| e.error)?;
    work.close()?;
    let kind = if release {
        "unsigned release"
    } else {
        "signed debug"
    };
    println!("Built {lib_abi} Android {kind} APK");
    Ok(())
}

fn signing_key_path(root: &Path, configured: Option<&Path>) -> PathBuf {
    let path = configured
        .map(|path| path.to_owned())
        .unwrap_or_else(|| root.join(DEFAULT_SIGNING_KEY));
    if path.is_absolute() {
        path
    } else {
        root.join(path)
    }
}

fn signing_key(root: &Path, configured: Option<&Path>) -> Result<PathBuf> {
    let path = signing_key_path(root, configured);
    if path.exists() {
        ensure!(
            path.is_file(),
            "Android signing key path is not a file: {}",
            path.display()
        );
        validate_signing_key(&path)?;
        return Ok(path);
    }

    let parent = path.parent().context("Android signing key parent")?;
    fs::create_dir_all(parent)?;
    let temporary = tempfile::Builder::new()
        .prefix(".boardcraft-signing-")
        .tempdir_in(parent)?;
    let candidate = temporary.path().join("boardcraft.p12");
    checked(
        Command::new(process::tool("JAVA_HOME", "bin/keytool.exe", "keytool"))
            .arg("-genkeypair")
            .arg("-keystore")
            .arg(&candidate)
            .args([
                "-storetype",
                "PKCS12",
                "-storepass",
                SIGNING_PASSWORD,
                "-keypass",
                SIGNING_PASSWORD,
                "-alias",
                SIGNING_ALIAS,
                "-keyalg",
                "RSA",
                "-keysize",
                "2048",
                "-validity",
                "3650",
                "-dname",
                "CN=Boardcraft Android Development",
            ]),
        SHORT,
    )
    .context("create Android development signing key")?;
    validate_signing_key(&candidate)?;
    // Never replace a key that appeared while this invocation was preparing a
    // new one. A failed build leaves the published key untouched. Hard-link
    // publication is deliberately no-clobber on Unix and Windows.
    fs::hard_link(&candidate, &path).with_context(|| {
        format!(
            "publish Android development signing key without replacing {}",
            path.display()
        )
    })?;
    fs::remove_file(&candidate)?;
    Ok(path)
}

fn validate_signing_key(path: &Path) -> Result<()> {
    checked(
        Command::new(process::tool("JAVA_HOME", "bin/keytool.exe", "keytool"))
            .args(["-list", "-keystore"])
            .arg(path)
            .args([
                "-storetype",
                "PKCS12",
                "-storepass",
                SIGNING_PASSWORD,
                "-alias",
                SIGNING_ALIAS,
            ]),
        SHORT,
    )
    .with_context(|| {
        format!(
            "validate Android development signing key {} (expected PKCS12 alias `{SIGNING_ALIAS}` and password `{SIGNING_PASSWORD}`)",
            path.display()
        )
    })
}

fn class_files(path: &Path, files: &mut Vec<PathBuf>) -> Result<()> {
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            class_files(&entry.path(), files)?;
        } else if entry.path().extension().is_some_and(|e| e == "class") {
            files.push(entry.path());
        }
    }
    files.sort();
    Ok(())
}

pub(crate) fn sdk() -> Result<PathBuf> {
    std::env::var_os("ANDROID_HOME")
        .map(PathBuf::from)
        .context("set ANDROID_HOME to the Android SDK")
}

fn artifacts(lines: &str) -> Result<(PathBuf, PathBuf)> {
    let mut library = None;
    let mut proxy = None;
    for line in lines.lines() {
        let record: serde_json::Value =
            serde_json::from_str(line).context("invalid Cargo artifact output")?;
        if record["reason"] != "compiler-artifact" {
            continue;
        }
        if record["target"]["name"] == "gpui_mobile" {
            let manifest = record["manifest_path"]
                .as_str()
                .context("mobile artifact manifest")?;
            proxy = Some(Path::new(manifest).parent().context("mobile manifest parent")?.join("example/android/gradle/app/src/main/java/dev/gpui/mobile/GpuiInputActivity.java"));
        } else if record["target"]["name"] == "boardcraft_android" {
            library = record["filenames"].as_array().and_then(|files| {
                files
                    .iter()
                    .filter_map(|v| v.as_str())
                    .map(PathBuf::from)
                    .find(|p| {
                        p.file_name()
                            .is_some_and(|n| n == "libboardcraft_android.so")
                    })
            });
        }
    }
    Ok((
        library.context("missing current Boardcraft Android library artifact")?,
        proxy.context("missing current mobile host artifact")?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_signing_key_is_private_and_explicit_paths_are_root_aware() {
        let root = tempfile::tempdir().unwrap();
        assert_eq!(
            signing_key_path(root.path(), None),
            root.path().join(DEFAULT_SIGNING_KEY)
        );
        assert_eq!(
            signing_key_path(root.path(), Some(Path::new("keys/boardcraft.p12"))),
            root.path().join("keys/boardcraft.p12")
        );
        let absolute = root.path().join("external/boardcraft.p12");
        assert_eq!(signing_key_path(root.path(), Some(&absolute)), absolute);
    }

    #[test]
    fn rejects_relative_or_existing_apk_before_preparing_or_compiling() {
        let work = tempfile::tempdir().unwrap();
        let existing = work.path().join("existing.apk");
        fs::write(&existing, b"preserve this output").unwrap();
        for output in [Path::new("relative.apk"), existing.as_path()] {
            assert_eq!(
                build(work.path(), output, "x86_64", false)
                    .unwrap_err()
                    .to_string(),
                "output-apk must be a new absolute file path"
            );
        }
        assert_eq!(fs::read(existing).unwrap(), b"preserve this output");
        assert!(!work.path().join("android/.deps").exists());
    }

    #[test]
    fn android_manifest_keeps_the_permanent_identity_and_shared_version() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let workspace_version = |path| {
            fs::read_to_string(root.join(path))
                .unwrap()
                .split_once("[workspace.package]")
                .unwrap()
                .1
                .lines()
                .take_while(|line| !line.starts_with('['))
                .find_map(|line| line.strip_prefix("version = \""))
                .and_then(|line| line.strip_suffix('"'))
                .unwrap()
                .to_owned()
        };
        let version = workspace_version("Cargo.toml");
        assert_eq!(workspace_version("android/Cargo.toml"), version);
        let manifest = fs::read_to_string(root.join("android/AndroidManifest.xml")).unwrap();
        assert!(!manifest.contains("android:debuggable"));
        assert!(manifest.contains("package=\"com.mjc.boardcraft\""));
        assert!(manifest.contains(&format!("android:versionName=\"{version}\"")));
        assert!(manifest.contains("android:label=\"Boardcraft\""));
        assert!(manifest.contains("android:value=\"boardcraft_android\""));
        assert!(manifest.contains("android:authorities=\"com.mjc.boardcraft.fileprovider\""));
    }
}

//! Android's external-file handoff. The shared viewer owns every control and
//! keeps the returned lease alive; this adapter owns only its private cache URI.
use boardcraft_ui::session::{FileDownload, FileOpenFuture};
use gpui_kit::BackgroundExecutor;
use gpui_mobile::android::jni as host_jni;
use jni::{JValue, jni_sig, jni_str};
use std::{
    any::Any,
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
};

const AUTHORITY: &str = "dev.boardcraft.kitfixture.fileprovider";
const PREPARE_FAILED: &str = "The file could not be prepared for another app.";
const OPEN_FAILED: &str = "The file could not be opened in another app.";

pub(super) fn open(download: FileDownload, executor: &BackgroundExecutor) -> FileOpenFuture {
    // Copying bytes must not block the Android activity's pause/resume handshake.
    // If the shared viewer drops this future, a late cache result drops its lease.
    let prepared = executor.spawn(async move { prepare(download) });
    Box::pin(async move {
        let lease = prepared.await?;
        // Launch only when the retained UI task is polled again, after the copy.
        // A cancelled/stale viewer therefore cannot launch from the worker.
        if launch(&lease)? {
            Ok(Some(Box::new(lease) as Box<dyn Any>))
        } else {
            Ok(None)
        }
    })
}

struct AndroidFileLease {
    directory: PathBuf,
    file: PathBuf,
    uri: Option<String>,
    name: String,
    content_type: String,
}

impl Drop for AndroidFileLease {
    fn drop(&mut self) {
        if let Some(uri) = &self.uri {
            revoke(uri);
        }
        // These are the only files/directories this lease created. Never clear
        // another preview, app data, a draft journal or the complete cache root.
        let _ = fs::remove_file(&self.file);
        let _ = fs::remove_dir(self.directory.join("original"));
        let _ = fs::remove_dir(&self.directory);
    }
}

fn prepare(download: FileDownload) -> Result<AndroidFileLease, String> {
    let (name, content_type, bytes) = download.into_parts();
    let name = name
        .rsplit(['/', '\\'])
        .next()
        .filter(|name| !name.trim().is_empty() && !matches!(*name, "." | ".."))
        .unwrap_or("Attachment")
        .replace(['\0', '\r', '\n'], "_");
    // Visible metadata can contain hundreds of UTF-16 characters while Linux
    // caps a path component in bytes. Keep that name in the provider's display
    // metadata, never in the private cache filename.
    let extension = name
        .rsplit_once('.')
        .map(|(_, extension)| extension)
        .filter(|extension| {
            !extension.is_empty()
                && extension.len() <= 16
                && extension.bytes().all(|byte| byte.is_ascii_alphanumeric())
        });
    let cached_name = extension.map_or_else(
        || "content".to_owned(),
        |extension| format!("content.{}", extension.to_ascii_lowercase()),
    );
    let cache = cache_root()?;
    if !cache.is_absolute() {
        return Err(PREPARE_FAILED.to_owned());
    }
    let cache = fs::canonicalize(cache).map_err(|_| PREPARE_FAILED.to_owned())?;
    let root = cache.join("file-preview");
    fs::create_dir_all(&root).map_err(|_| PREPARE_FAILED.to_owned())?;
    if fs::canonicalize(&root).map_err(|_| PREPARE_FAILED.to_owned())? != root {
        return Err(PREPARE_FAILED.to_owned());
    }
    let directory = root.join(uuid::Uuid::new_v4().to_string());
    fs::create_dir(&directory).map_err(|_| PREPARE_FAILED.to_owned())?;
    let mut lease = AndroidFileLease {
        file: directory.join("original").join(cached_name),
        directory,
        uri: None,
        name,
        content_type,
    };
    fs::create_dir(lease.directory.join("original")).map_err(|_| PREPARE_FAILED.to_owned())?;
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&lease.file)
        .map_err(|_| PREPARE_FAILED.to_owned())?;
    output
        .write_all(&bytes)
        .map_err(|_| PREPARE_FAILED.to_owned())?;
    drop(output);
    lease.uri = Some(file_uri(&lease.file, &lease.name)?);
    if lease.content_type.trim().is_empty()
        || lease
            .content_type
            .eq_ignore_ascii_case("application/octet-stream")
    {
        lease.content_type = inferred_type(&lease.name)?;
    }
    Ok(lease)
}

fn cache_root() -> Result<PathBuf, String> {
    host_jni::with_env(|env| {
        let activity = host_jni::activity(env)?;
        let result: jni::errors::Result<PathBuf> = env.with_local_frame(12, |env| {
            let directory = env
                .call_method(
                    &activity,
                    jni_str!("getCacheDir"),
                    jni_sig!("()Ljava/io/File;"),
                    &[],
                )?
                .l()?;
            let path = env
                .call_method(
                    &directory,
                    jni_str!("getAbsolutePath"),
                    jni_sig!("()Ljava/lang/String;"),
                    &[],
                )?
                .l()?;
            Ok(PathBuf::from(host_jni::get_string(env, &path)))
        });
        if result.is_err() {
            env.exception_clear();
        }
        result.map_err(|_| PREPARE_FAILED.to_owned())
    })
}

fn file_uri(path: &Path, display_name: &str) -> Result<String, String> {
    host_jni::with_env(|env| {
        let activity = host_jni::activity(env)?;
        let provider = host_jni::find_app_class(env, "androidx.core.content.FileProvider")?;
        let result: jni::errors::Result<String> = env.with_local_frame(16, |env| {
            let path = env.new_string(path.to_string_lossy())?;
            let file = env.new_object(jni_str!("java/io/File"), jni_sig!("(Ljava/lang/String;)V"), &[JValue::Object(&path)])?;
            let authority = env.new_string(AUTHORITY)?;
            let display_name = env.new_string(display_name)?;
            let uri = env
                .call_static_method(
                    &provider,
                    jni_str!("getUriForFile"),
                    jni_sig!("(Landroid/content/Context;Ljava/lang/String;Ljava/io/File;Ljava/lang/String;)Landroid/net/Uri;"),
                    &[JValue::Object(&activity), JValue::Object(&authority), JValue::Object(&file), JValue::Object(&display_name)],
                )?
                .l()?;
            let text = env.call_method(&uri, jni_str!("toString"), jni_sig!("()Ljava/lang/String;"), &[])?.l()?;
            Ok(host_jni::get_string(env, &text))
        });
        if result.is_err() {
            env.exception_clear();
        }
        result.map_err(|_| PREPARE_FAILED.to_owned())
    })
}

fn inferred_type(name: &str) -> Result<String, String> {
    let extension = name
        .rsplit_once('.')
        .map_or("", |(_, extension)| extension)
        .to_lowercase();
    host_jni::with_env(|env| {
        let result: jni::errors::Result<String> = env.with_local_frame(12, |env| {
            let map = env
                .call_static_method(
                    jni_str!("android/webkit/MimeTypeMap"),
                    jni_str!("getSingleton"),
                    jni_sig!("()Landroid/webkit/MimeTypeMap;"),
                    &[],
                )?
                .l()?;
            let extension = env.new_string(&extension)?;
            let kind = env
                .call_method(
                    &map,
                    jni_str!("getMimeTypeFromExtension"),
                    jni_sig!("(Ljava/lang/String;)Ljava/lang/String;"),
                    &[JValue::Object(&extension)],
                )?
                .l()?;
            Ok(if kind.is_null() {
                "application/octet-stream".to_owned()
            } else {
                host_jni::get_string(env, &kind)
            })
        });
        if result.is_err() {
            env.exception_clear();
        }
        result.map_err(|_| PREPARE_FAILED.to_owned())
    })
}

fn launch(lease: &AndroidFileLease) -> Result<bool, String> {
    let uri = lease
        .uri
        .as_deref()
        .ok_or_else(|| PREPARE_FAILED.to_owned())?;
    host_jni::with_env(|env| {
        let activity = host_jni::activity(env)?;
        let result: jni::errors::Result<bool> = env.with_local_frame(32, |env| {
            let text = env.new_string(uri)?;
            let uri = env
                .call_static_method(
                    jni_str!("android/net/Uri"),
                    jni_str!("parse"),
                    jni_sig!("(Ljava/lang/String;)Landroid/net/Uri;"),
                    &[JValue::Object(&text)],
                )?
                .l()?;
            let action = env.new_string("android.intent.action.VIEW")?;
            let intent = env.new_object(
                jni_str!("android/content/Intent"),
                jni_sig!("(Ljava/lang/String;)V"),
                &[JValue::Object(&action)],
            )?;
            let kind = env.new_string(&lease.content_type)?;
            env.call_method(
                &intent,
                jni_str!("setDataAndType"),
                jni_sig!("(Landroid/net/Uri;Ljava/lang/String;)Landroid/content/Intent;"),
                &[JValue::Object(&uri), JValue::Object(&kind)],
            )?;
            let manager = env
                .call_method(
                    &activity,
                    jni_str!("getPackageManager"),
                    jni_sig!("()Landroid/content/pm/PackageManager;"),
                    &[],
                )?
                .l()?;
            let handler = env
                .call_method(
                    &intent,
                    jni_str!("resolveActivity"),
                    jni_sig!(
                        "(Landroid/content/pm/PackageManager;)Landroid/content/ComponentName;"
                    ),
                    &[JValue::Object(&manager)],
                )?
                .l()?;
            if handler.is_null() {
                return Ok(false);
            }
            let name = env.new_string(&lease.name)?;
            let clip = env
                .call_static_method(
                    jni_str!("android/content/ClipData"),
                    jni_str!("newRawUri"),
                    jni_sig!(
                        "(Ljava/lang/CharSequence;Landroid/net/Uri;)Landroid/content/ClipData;"
                    ),
                    &[JValue::Object(&name), JValue::Object(&uri)],
                )?
                .l()?;
            env.call_method(
                &intent,
                jni_str!("setClipData"),
                jni_sig!("(Landroid/content/ClipData;)V"),
                &[JValue::Object(&clip)],
            )?;
            env.call_method(
                &intent,
                jni_str!("addFlags"),
                jni_sig!("(I)Landroid/content/Intent;"),
                &[JValue::Int(1)],
            )?; // FLAG_GRANT_READ_URI_PERMISSION.
            let chooser = env
                .call_static_method(
                    jni_str!("android/content/Intent"),
                    jni_str!("createChooser"),
                    jni_sig!(
                        "(Landroid/content/Intent;Ljava/lang/CharSequence;)Landroid/content/Intent;"
                    ),
                    &[JValue::Object(&intent), JValue::Object(&name)],
                )?
                .l()?;
            env.call_method(
                &chooser,
                jni_str!("addFlags"),
                jni_sig!("(I)Landroid/content/Intent;"),
                &[JValue::Int(1)],
            )?;
            env.call_method(
                &activity,
                jni_str!("startActivity"),
                jni_sig!("(Landroid/content/Intent;)V"),
                &[JValue::Object(&chooser)],
            )?;
            Ok(true)
        });
        if result.is_err() {
            env.exception_clear();
        }
        result.map_err(|_| OPEN_FAILED.to_owned())
    })
}

fn revoke(uri: &str) {
    let _ = host_jni::with_env(|env| {
        let activity = host_jni::activity(env)?;
        let result: jni::errors::Result<()> = env.with_local_frame(8, |env| {
            let text = env.new_string(uri)?;
            let uri = env
                .call_static_method(
                    jni_str!("android/net/Uri"),
                    jni_str!("parse"),
                    jni_sig!("(Ljava/lang/String;)Landroid/net/Uri;"),
                    &[JValue::Object(&text)],
                )?
                .l()?;
            env.call_method(
                &activity,
                jni_str!("revokeUriPermission"),
                jni_sig!("(Landroid/net/Uri;I)V"),
                &[JValue::Object(&uri), JValue::Int(1)],
            )?;
            Ok(())
        });
        if result.is_err() {
            env.exception_clear();
        }
        result.map_err(|_| OPEN_FAILED.to_owned())
    });
}

//! Android save-path adapter: one named file into the public Downloads
//! collection through MediaStore on API 29+, and into the public Downloads
//! directory on API 28 and below. The shared Rust Files screen owns the bytes
//! and every failure message it can recover from.
use boardcraft_ui::session::{FileDownload, FileSaveFuture};
use gpui_mobile::android::jni as host_jni;
use std::sync::atomic::{AtomicBool, Ordering};

const FAILED: &str = "The file could not be saved to Downloads.";
const STORAGE_PERMISSION: &str = "Allow storage access to save to Downloads, then retry.";
const WRITE_EXTERNAL_STORAGE: &str = "android.permission.WRITE_EXTERNAL_STORAGE";
const REQUEST_CODE: i32 = 0x0b0a;

/// The permission dialog is shown once per process; a later attempt either
/// finds the grant or reports the same recoverable message.
static PERMISSION_REQUESTED: AtomicBool = AtomicBool::new(false);

pub(super) fn save(download: FileDownload) -> FileSaveFuture {
    let result = write(download);
    Box::pin(async move { result })
}

fn write(download: FileDownload) -> Result<(), String> {
    use ::jni::{jni_sig, jni_str};
    host_jni::with_env(|env| {
        let (name, content_type, bytes) = download.into_parts();
        let result: Result<(), String> = (|| {
            let sdk = env
                .get_static_field(
                    jni_str!("android/os/Build$VERSION"),
                    jni_str!("SDK_INT"),
                    jni_sig!("I"),
                )
                .and_then(|value| value.i())
                .map_err(|_| FAILED.to_owned())?;
            if sdk < 29 {
                save_legacy(env, &name, &bytes)
            } else {
                save_mediastore(env, &name, content_type.as_str(), &bytes)
            }
        })();
        if result.is_err() {
            env.exception_clear();
        }
        result
    })
}

/// API 29+: insert a row into the MediaStore Downloads collection and write the
/// bytes through its output stream. Unchanged from the original adapter.
fn save_mediastore(
    env: &mut ::jni::Env<'_>,
    name: &str,
    content_type: &str,
    bytes: &[u8],
) -> Result<(), String> {
    use ::jni::{JValue, jni_sig, jni_str};
    let activity = host_jni::activity(env).map_err(|_| FAILED.to_owned())?;
    let content_type = if content_type.is_empty() {
        "application/octet-stream"
    } else {
        content_type
    };
    let resolver = env
        .call_method(
            &activity,
            jni_str!("getContentResolver"),
            jni_sig!("()Landroid/content/ContentResolver;"),
            &[],
        )
        .and_then(|value| value.l())
        .map_err(|_| FAILED.to_owned())?;
    let values = env
        .new_object(
            jni_str!("android/content/ContentValues"),
            jni_sig!("()V"),
            &[],
        )
        .map_err(|_| FAILED.to_owned())?;
    let key = env
        .new_string("_display_name")
        .map_err(|_| FAILED.to_owned())?;
    let value = env.new_string(name).map_err(|_| FAILED.to_owned())?;
    env.call_method(
        &values,
        jni_str!("put"),
        jni_sig!("(Ljava/lang/String;Ljava/lang/String;)V"),
        &[JValue::Object(&key), JValue::Object(&value)],
    )
    .map_err(|_| FAILED.to_owned())?;
    let key = env.new_string("mime_type").map_err(|_| FAILED.to_owned())?;
    let value = env
        .new_string(content_type)
        .map_err(|_| FAILED.to_owned())?;
    env.call_method(
        &values,
        jni_str!("put"),
        jni_sig!("(Ljava/lang/String;Ljava/lang/String;)V"),
        &[JValue::Object(&key), JValue::Object(&value)],
    )
    .map_err(|_| FAILED.to_owned())?;
    let downloads = env
        .find_class(jni_str!("android/provider/MediaStore$Downloads"))
        .map_err(|_| FAILED.to_owned())?;
    let collection = env
        .get_static_field(
            &downloads,
            jni_str!("EXTERNAL_CONTENT_URI"),
            jni_sig!("Landroid/net/Uri;"),
        )
        .and_then(|value| value.l())
        .map_err(|_| FAILED.to_owned())?;
    let inserted = env
        .call_method(
            &resolver,
            jni_str!("insert"),
            jni_sig!("(Landroid/net/Uri;Landroid/content/ContentValues;)Landroid/net/Uri;"),
            &[JValue::Object(&collection), JValue::Object(&values)],
        )
        .and_then(|value| value.l())
        .map_err(|_| FAILED.to_owned())?;
    if inserted.is_null() {
        return Err(FAILED.to_owned());
    }
    let stream = env
        .call_method(
            &resolver,
            jni_str!("openOutputStream"),
            jni_sig!("(Landroid/net/Uri;)Ljava/io/OutputStream;"),
            &[JValue::Object(&inserted)],
        )
        .and_then(|value| value.l())
        .map_err(|_| FAILED.to_owned())?;
    if stream.is_null() {
        return Err(FAILED.to_owned());
    }
    let data = env
        .byte_array_from_slice(bytes)
        .map_err(|_| FAILED.to_owned())?;
    env.call_method(
        &stream,
        jni_str!("write"),
        jni_sig!("([B)V"),
        &[JValue::Object(&data)],
    )
    .map_err(|_| FAILED.to_owned())?;
    env.call_method(&stream, jni_str!("close"), jni_sig!("()V"), &[])
        .map_err(|_| FAILED.to_owned())?;
    Ok(())
}

/// API 28 and below: write a uniquely named file into the public Downloads
/// directory after the legacy storage permission is granted.
fn save_legacy(env: &mut ::jni::Env<'_>, name: &str, bytes: &[u8]) -> Result<(), String> {
    use ::jni::{JValue, jni_sig, jni_str};
    let activity = host_jni::activity(env).map_err(|_| FAILED.to_owned())?;
    let permission = env
        .new_string(WRITE_EXTERNAL_STORAGE)
        .map_err(|_| FAILED.to_owned())?;
    // PackageManager.PERMISSION_GRANTED is 0.
    let granted = env
        .call_method(
            &activity,
            jni_str!("checkSelfPermission"),
            jni_sig!("(Ljava/lang/String;)I"),
            &[JValue::Object(&permission)],
        )
        .and_then(|value| value.i())
        .map_err(|_| FAILED.to_owned())?;
    if granted != 0 {
        request_storage_permission(env, &activity);
        return Err(STORAGE_PERMISSION.to_owned());
    }
    // Environment.DIRECTORY_DOWNLOADS is "Download".
    let downloads_name = env.new_string("Download").map_err(|_| FAILED.to_owned())?;
    let directory = env
        .call_static_method(
            jni_str!("android/os/Environment"),
            jni_str!("getExternalStoragePublicDirectory"),
            jni_sig!("(Ljava/lang/String;)Ljava/io/File;"),
            &[JValue::Object(&downloads_name)],
        )
        .and_then(|value| value.l())
        .map_err(|_| FAILED.to_owned())?;
    if directory.is_null() {
        return Err(FAILED.to_owned());
    }
    // An existing directory reports false and is still usable, so ignore this.
    _ = env.call_method(&directory, jni_str!("mkdirs"), jni_sig!("()Z"), &[]);
    let file = unique_file(env, &directory, name)?;
    let stream = env
        .new_object(
            jni_str!("java/io/FileOutputStream"),
            jni_sig!("(Ljava/io/File;)V"),
            &[JValue::Object(&file)],
        )
        .map_err(|_| FAILED.to_owned())?;
    let data = env
        .byte_array_from_slice(bytes)
        .map_err(|_| FAILED.to_owned())?;
    env.call_method(
        &stream,
        jni_str!("write"),
        jni_sig!("([B)V"),
        &[JValue::Object(&data)],
    )
    .map_err(|_| FAILED.to_owned())?;
    env.call_method(&stream, jni_str!("close"), jni_sig!("()V"), &[])
        .map_err(|_| FAILED.to_owned())?;
    Ok(())
}

/// The first `name`, `name (1).ext`, `name (2).ext`, … that does not exist in
/// `directory`.
fn unique_file<'local>(
    env: &mut ::jni::Env<'local>,
    directory: &::jni::objects::JObject<'local>,
    name: &str,
) -> Result<::jni::objects::JObject<'local>, String> {
    use ::jni::{JValue, jni_sig, jni_str};
    for index in 0..10_000 {
        let candidate = numbered_name(name, index);
        let candidate_name = env
            .new_string(candidate.as_str())
            .map_err(|_| FAILED.to_owned())?;
        let file = env
            .new_object(
                jni_str!("java/io/File"),
                jni_sig!("(Ljava/io/File;Ljava/lang/String;)V"),
                &[JValue::Object(directory), JValue::Object(&candidate_name)],
            )
            .map_err(|_| FAILED.to_owned())?;
        let exists = env
            .call_method(&file, jni_str!("exists"), jni_sig!("()Z"), &[])
            .and_then(|value| value.z())
            .map_err(|_| FAILED.to_owned())?;
        if !exists {
            return Ok(file);
        }
    }
    Err(FAILED.to_owned())
}

fn numbered_name(name: &str, index: usize) -> String {
    if index == 0 {
        return name.to_owned();
    }
    match name.rfind('.') {
        Some(dot) if dot > 0 => {
            format!("{} ({}).{}", &name[..dot], index, &name[dot + 1..])
        }
        _ => format!("{name} ({index})"),
    }
}

/// Ask once for the legacy write permission. Failure is non-fatal: the caller
/// still returns the recoverable message so the person can retry.
fn request_storage_permission(env: &mut ::jni::Env<'_>, activity: &::jni::objects::JObject<'_>) {
    if PERMISSION_REQUESTED.swap(true, Ordering::Relaxed) {
        return;
    }
    use ::jni::{JValue, jni_sig, jni_str};
    let result: ::jni::errors::Result<()> = (|| {
        let permission = env.new_string(WRITE_EXTERNAL_STORAGE)?;
        let permissions = env.new_object_array(1, jni_str!("java/lang/String"), &permission)?;
        env.call_method(
            activity,
            jni_str!("requestPermissions"),
            jni_sig!("([Ljava/lang/String;I)V"),
            &[JValue::Object(&permissions), JValue::Int(REQUEST_CODE)],
        )?;
        Ok(())
    })();
    if result.is_err() {
        env.exception_clear();
    }
}

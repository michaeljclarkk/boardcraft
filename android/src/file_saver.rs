//! Android save-path adapter: one named file into the public Downloads
//! collection through MediaStore. The shared Rust Files screen owns the bytes
//! and every failure message it can recover from.
use boardcraft_ui::session::{FileDownload, FileSaveFuture};
use gpui_mobile::android::jni as host_jni;

const FAILED: &str = "The file could not be saved to Downloads.";

pub(super) fn save(download: FileDownload) -> FileSaveFuture {
    let result = write(download);
    Box::pin(async move { result.map(|_| true) })
}

fn write(download: FileDownload) -> Result<(), String> {
    host_jni::with_env(|env| {
        let (name, content_type, bytes) = download.into_parts();
        let result = save_mediastore(env, &name, content_type.as_str(), &bytes);
        if result.is_err() {
            env.exception_clear();
        }
        result
    })
}

/// Insert a row into the MediaStore Downloads collection and write the bytes
/// through its output stream. This is the scoped-storage path Google requires
/// from API 29 onward and needs no broad external-storage permission.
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

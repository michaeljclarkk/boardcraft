//! Android's filtered photo picker. Shared Forms owns answers and validation.
use boardcraft_client::MAXIMUM_FILE_BYTES;
use boardcraft_ui::session::{FilePickFuture, FilePickOptions, SelectedFile};
use gpui_mobile::android::jni as host_jni;
use jni::{
    Env, JValue, jni_sig, jni_str,
    objects::{JByteArray, JObject, JString},
};

const FAILED: &str = "Could not read the selected image. Select it again.";

/// Resolve a clipboard content URI without reading its bytes.
pub(super) fn clipboard_metadata(uri: &str) -> Result<(String, u64), String> {
    host_jni::with_env(|env| {
        let activity = host_jni::activity(env)?;
        let result: jni::errors::Result<_> = env.with_local_frame(32, |env| {
            let resolver = env.call_method(&activity, jni_str!("getContentResolver"), jni_sig!("()Landroid/content/ContentResolver;"), &[])?.l()?;
            let value = env.new_string(uri)?;
            let uri = env.call_static_method(jni_str!("android/net/Uri"), jni_str!("parse"), jni_sig!("(Ljava/lang/String;)Landroid/net/Uri;"), &[JValue::Object(&value)])?.l()?;
            let fallback = "clipboard file";
            let name = display_name(env, &resolver, &uri, fallback)?;
            let null = JObject::null();
            let cursor = env.call_method(&resolver, jni_str!("query"), jni_sig!("(Landroid/net/Uri;[Ljava/lang/String;Ljava/lang/String;[Ljava/lang/String;Ljava/lang/String;)Landroid/database/Cursor;"), &[JValue::Object(&uri), JValue::Object(&null), JValue::Object(&null), JValue::Object(&null), JValue::Object(&null)])?.l()?;
            if cursor.is_null() { return Err(jni::errors::Error::NullPtr("clipboard file metadata")); }
            let size = (|| {
                if !env.call_method(&cursor, jni_str!("moveToFirst"), jni_sig!("()Z"), &[])?.z()? { return Err(jni::errors::Error::NullPtr("clipboard file metadata")); }
                let column = env.new_string("_size")?;
                let index = env.call_method(&cursor, jni_str!("getColumnIndex"), jni_sig!("(Ljava/lang/String;)I"), &[JValue::Object(&column)])?.i()?;
                if index < 0 || env.call_method(&cursor, jni_str!("isNull"), jni_sig!("(I)Z"), &[JValue::Int(index)])?.z()? { return Err(jni::errors::Error::NullPtr("clipboard file size")); }
                let size = env.call_method(&cursor, jni_str!("getLong"), jni_sig!("(I)J"), &[JValue::Int(index)])?.j()?;
                u64::try_from(size).map_err(|_| jni::errors::Error::NullPtr("clipboard file size"))
            })();
            if size.is_err() { env.exception_clear(); }
            let closed = env.call_method(&cursor, jni_str!("close"), jni_sig!("()V"), &[]);
            let size = size?;
            closed?;
            Ok((name, size))
        });
        if result.is_err() {
            env.exception_clear();
        }
        result.map_err(|_| {
            "Could not read clipboard file metadata. Select the file again.".to_owned()
        })
    })
}

pub(super) fn pick(options: FilePickOptions, cx: &mut gpui_kit::App) -> FilePickFuture {
    let types = options.accepted_mime_types;
    if !options.multiple && types == ["application/zip"] {
        let executor = cx.background_executor().clone();
        let selection = executor.spawn(async move {
            let Some(uri) = photo_uri(types)? else {
                return Ok(None);
            };
            let document = std::sync::Arc::new(open_zip(&uri)?);
            let (name, size) = clipboard_metadata(&uri)?;
            Ok::<_, String>(Some((document, name, size)))
        });
        return Box::pin(async move {
            let Some((document, name, size)) = selection.await? else {
                return Ok(None);
            };
            let whole = document.clone();
            let background = executor.clone();
            let file = SelectedFile::with_bounded_read(name, size, move |limit| {
                let file = whole.clone();
                Box::pin(background.spawn(async move {
                    if size > limit {
                        return Err("Selected file is too large.".into());
                    }
                    let len = usize::try_from(size).map_err(|_| "Selected file is too large.")?;
                    read_zip(&file, 0, len)
                }))
            })
            .with_range_reader(move |offset, len| {
                let file = document.clone();
                Box::pin(executor.spawn(async move {
                    if len > 1024 * 1024
                        || offset.checked_add(len as u64).is_none_or(|end| end > size)
                    {
                        return Err("Invalid file range.".into());
                    }
                    read_zip(&file, offset, len)
                }))
            });
            Ok(Some(vec![file]))
        });
    }
    if options.multiple
        || !matches!(
            types,
            ["image/png", "image/jpeg"] | ["image/png", "image/jpeg", "image/webp"]
        )
    {
        return boardcraft_ui::session::native_file_picker(options, cx);
    }
    // The upstream proxy waits for an Activity result. Never block GPUI's
    // native event thread, which must service Android's pause/resume handshakes.
    let selection = cx.background_executor().spawn(async move {
        let Some(uri) = photo_uri(types)? else {
            return Ok(None);
        };
        // Photo Picker returns a content URI. Read its granted stream into bounded
        // memory, rather than treating the URI as a path or retaining a handle.
        let fallback_name = uri.rsplit('/').next().unwrap_or(&uri);
        read_selected(&uri, fallback_name, MAXIMUM_FILE_BYTES).map(Some)
    });
    Box::pin(async move {
        let Some((name, bytes)) = selection.await? else {
            return Ok(None);
        };
        let size = bytes.len() as u64;
        Ok(Some(vec![SelectedFile::new(name, size, move || {
            let bytes = bytes.clone();
            Box::pin(async move { Ok(bytes) })
        })]))
    })
}

fn photo_uri(accepted: &[&str]) -> Result<Option<String>, String> {
    host_jni::with_env(|env| {
        let activity = host_jni::activity(env)?;
        let helper = host_jni::find_app_class(env, "dev.gpui.mobile.GpuiFilePicker")?;
        let result: jni::errors::Result<_> = env.with_local_frame(32, |env| {
            // MAUI uses WebView's single-file CreateIntent contract, wrapped
            // in a chooser. Let Android choose its Photos/Documents route.
            let action = env.new_string(if accepted == ["application/zip"] {
                "android.intent.action.OPEN_DOCUMENT"
            } else {
                "android.intent.action.GET_CONTENT"
            })?;
            let intent = env.new_object(
                jni_str!("android/content/Intent"),
                jni_sig!("(Ljava/lang/String;)V"),
                &[JValue::Object(&action)],
            )?;
            let category = env.new_string("android.intent.category.OPENABLE")?;
            env.call_method(
                &intent,
                jni_str!("addCategory"),
                jni_sig!("(Ljava/lang/String;)Landroid/content/Intent;"),
                &[JValue::Object(&category)],
            )?;
            // WebView uses the first accepted MIME as the primary type and
            // carries the complete accepted list in EXTRA_MIME_TYPES.
            let kind = env.new_string(accepted[0])?;
            env.call_method(
                &intent,
                jni_str!("setType"),
                jni_sig!("(Ljava/lang/String;)Landroid/content/Intent;"),
                &[JValue::Object(&kind)],
            )?;
            let null = JObject::null();
            let types =
                env.new_object_array(accepted.len() as i32, jni_str!("java/lang/String"), &null)?;
            for (index, &value) in accepted.iter().enumerate() {
                let value = env.new_string(value)?;
                types.set_element(env, index, &value)?;
            }
            let key = env.new_string("android.intent.extra.MIME_TYPES")?;
            env.call_method(
                &intent,
                jni_str!("putExtra"),
                jni_sig!("(Ljava/lang/String;[Ljava/lang/String;)Landroid/content/Intent;"),
                &[JValue::Object(&key), JValue::Object(&types)],
            )?;
            let chooser = env
                .call_static_method(
                    jni_str!("android/content/Intent"),
                    jni_str!("createChooser"),
                    jni_sig!(
                        "(Landroid/content/Intent;Ljava/lang/CharSequence;)Landroid/content/Intent;"
                    ),
                    &[JValue::Object(&intent), JValue::Object(&null)],
                )?
                .l()?;
            // The unchanged upstream bridge already starts its generic proxy,
            // awaits its latch and returns/cancels its URI list. JNI can invoke
            // this existing static method without another Java implementation.
            let result = env
                .call_static_method(
                    &helper,
                    jni_str!("launchPicker"),
                    jni_sig!(
                        "(Landroid/app/Activity;Landroid/content/Intent;)Ljava/util/ArrayList;"
                    ),
                    &[JValue::Object(&activity), JValue::Object(&chooser)],
                )?
                .l()?;
            if result.is_null()
                || env
                    .call_method(&result, jni_str!("size"), jni_sig!("()I"), &[])?
                    .i()?
                    == 0
            {
                return Ok(None);
            }
            let uri = env
                .call_method(
                    &result,
                    jni_str!("get"),
                    jni_sig!("(I)Ljava/lang/Object;"),
                    &[JValue::Int(0)],
                )?
                .l()?;
            Ok(Some(env.cast_local::<JString>(uri)?.to_string()))
        });
        if result.is_err() {
            env.exception_clear();
        }
        result.map_err(|_| "Could not open the file picker.".to_owned())
    })
}

pub(super) fn read_selected(
    uri: &str,
    fallback_name: &str,
    limit: u64,
) -> Result<(String, Vec<u8>), String> {
    host_jni::with_env(|env| {
        let activity = host_jni::activity(env)?;
        let result: jni::errors::Result<_> = env.with_local_frame(32, |env| {
            let resolver = env
                .call_method(
                    &activity,
                    jni_str!("getContentResolver"),
                    jni_sig!("()Landroid/content/ContentResolver;"),
                    &[],
                )?
                .l()?;
            let value = env.new_string(uri)?;
            let uri = env
                .call_static_method(
                    jni_str!("android/net/Uri"),
                    jni_str!("parse"),
                    jni_sig!("(Ljava/lang/String;)Landroid/net/Uri;"),
                    &[JValue::Object(&value)],
                )?
                .l()?;
            let name = display_name(env, &resolver, &uri, fallback_name)?;
            let stream = env
                .call_method(
                    &resolver,
                    jni_str!("openInputStream"),
                    jni_sig!("(Landroid/net/Uri;)Ljava/io/InputStream;"),
                    &[JValue::Object(&uri)],
                )?
                .l()?;
            if stream.is_null() {
                return Err(jni::errors::Error::NullPtr("selected image stream"));
            }
            let read = read_stream(env, &stream, limit);
            if read.is_err() {
                env.exception_clear();
            }
            let closed = env.call_method(&stream, jni_str!("close"), jni_sig!("()V"), &[]);
            if closed.is_err() {
                env.exception_clear();
            }
            let bytes = read?;
            closed?;
            Ok((name, bytes))
        });
        if result.is_err() {
            env.exception_clear();
        }
        result.map_err(|_| FAILED.to_owned())
    })
}

fn display_name(
    env: &mut Env<'_>,
    resolver: &JObject<'_>,
    uri: &JObject<'_>,
    fallback: &str,
) -> jni::errors::Result<String> {
    let null = JObject::null();
    let cursor = env
        .call_method(
            resolver,
            jni_str!("query"),
            jni_sig!("(Landroid/net/Uri;[Ljava/lang/String;Ljava/lang/String;[Ljava/lang/String;Ljava/lang/String;)Landroid/database/Cursor;"),
            &[
                JValue::Object(uri),
                JValue::Object(&null),
                JValue::Object(&null),
                JValue::Object(&null),
                JValue::Object(&null),
            ],
        )?
        .l()?;
    if cursor.is_null() {
        return Ok(fallback.to_owned());
    }
    let name: jni::errors::Result<String> = (|| {
        let populated = env
            .call_method(&cursor, jni_str!("moveToFirst"), jni_sig!("()Z"), &[])?
            .z()?;
        let column = env.new_string("_display_name")?;
        let index = env
            .call_method(
                &cursor,
                jni_str!("getColumnIndex"),
                jni_sig!("(Ljava/lang/String;)I"),
                &[JValue::Object(&column)],
            )?
            .i()?;
        if !populated || index < 0 {
            return Ok(fallback.to_owned());
        }
        let name = env
            .call_method(
                &cursor,
                jni_str!("getString"),
                jni_sig!("(I)Ljava/lang/String;"),
                &[JValue::Int(index)],
            )?
            .l()?;
        if name.is_null() {
            Ok(fallback.to_owned())
        } else {
            Ok(env.cast_local::<JString>(name)?.to_string())
        }
    })();
    if name.is_err() {
        env.exception_clear();
    }
    let closed = env.call_method(&cursor, jni_str!("close"), jni_sig!("()V"), &[]);
    if closed.is_err() {
        env.exception_clear();
    }
    let name = name?;
    closed?;
    Ok(name)
}

fn read_stream(
    env: &mut Env<'_>,
    stream: &JObject<'_>,
    limit: u64,
) -> jni::errors::Result<Vec<u8>> {
    let buffer = JByteArray::new(env, 64 * 1024)?;
    let mut chunk = vec![0i8; 64 * 1024];
    // Preserve one extra byte so the caller can reject an oversized stream.
    let bound = usize::try_from(limit)
        .unwrap_or(usize::MAX - 1)
        .saturating_add(1);
    let mut bytes = Vec::new();
    while bytes.len() < bound {
        let requested = (bound - bytes.len()).min(chunk.len());
        let count = env
            .call_method(
                stream,
                jni_str!("read"),
                jni_sig!("([BII)I"),
                &[
                    JValue::Object(&buffer),
                    JValue::Int(0),
                    JValue::Int(requested as i32),
                ],
            )?
            .i()?;
        if count == -1 {
            break;
        }
        if count <= 0 || count as usize > requested {
            return Err(jni::errors::Error::JniCall(jni::errors::JniError::Unknown));
        }
        buffer.get_region(env, 0, &mut chunk[..count as usize])?;
        if bytes.capacity() - bytes.len() < count as usize {
            bytes.reserve_exact(count as usize);
        }
        bytes.extend(chunk[..count as usize].iter().map(|value| *value as u8));
    }
    Ok(bytes)
}

// The picker proxy's temporary URI grant can expire before Upload is pressed.
// Keep the open descriptor only while this selection or a read is alive.
fn open_zip(uri: &str) -> Result<std::fs::File, String> {
    use std::os::fd::FromRawFd;
    host_jni::with_env(|env| {
        let activity = host_jni::activity(env)?;
        let result: jni::errors::Result<_> = env.with_local_frame(16, |env| {
            let resolver = env
                .call_method(
                    &activity,
                    jni_str!("getContentResolver"),
                    jni_sig!("()Landroid/content/ContentResolver;"),
                    &[],
                )?
                .l()?;
            let text = env.new_string(uri)?;
            let parsed = env
                .call_static_method(
                    jni_str!("android/net/Uri"),
                    jni_str!("parse"),
                    jni_sig!("(Ljava/lang/String;)Landroid/net/Uri;"),
                    &[JValue::Object(&text)],
                )?
                .l()?;
            let mode = env.new_string("r")?;
            let descriptor = env
                .call_method(
                    &resolver,
                    jni_str!("openFileDescriptor"),
                    jni_sig!(
                        "(Landroid/net/Uri;Ljava/lang/String;)Landroid/os/ParcelFileDescriptor;"
                    ),
                    &[JValue::Object(&parsed), JValue::Object(&mode)],
                )?
                .l()?;
            let fd = env
                .call_method(&descriptor, jni_str!("detachFd"), jni_sig!("()I"), &[])?
                .i()?;
            if fd < 0 {
                return Err(jni::errors::Error::NullPtr("selected ZIP"));
            }
            // SAFETY: detachFd transfers sole ownership to us. File closes it on drop.
            Ok(unsafe { std::fs::File::from_raw_fd(fd) })
        });
        if result.is_err() {
            env.exception_clear();
        }
        result.map_err(|_| "Could not open this ZIP. Choose a local copy.".to_owned())
    })
}

fn read_zip(file: &std::fs::File, offset: u64, len: usize) -> Result<Vec<u8>, String> {
    use std::os::unix::fs::FileExt;
    let mut bytes = vec![0; len];
    file.read_exact_at(&mut bytes, offset)
        .map_err(|_| "Could not read this ZIP. Choose a local copy.".to_owned())?;
    Ok(bytes)
}

//! Android's system text clipboard through the current Activity.

use boardcraft_ui::session::{ClipboardPaste, SelectedFile};
use gpui_kit::BackgroundExecutor;
use gpui_mobile::android::jni as host_jni;
use jni::{
    Env, JValue, jni_sig, jni_str,
    objects::{JObject, JString},
};

/// Read only on a user-initiated paste. Clipboard access can fail when the
/// activity is no longer foreground; in that case the editor retains its draft.
pub(super) fn read(executor: &BackgroundExecutor) -> Option<ClipboardPaste> {
    let (mut paste, uris) = host_jni::with_env(|env| {
        let activity = host_jni::activity(env)?;
        let result = env.with_local_frame(32, |env| read_primary_clip(env, &activity));
        if result.is_err() {
            env.exception_clear();
        }
        result.map_err(|_| "Could not read the Android system clipboard.".into())
    })
    .ok()
    .flatten()?;
    for uri in uris {
        let metadata = super::file_picker::clipboard_metadata(&uri);
        let (name, size) = metadata
            .clone()
            .unwrap_or_else(|_| ("clipboard file".into(), 0));
        let executor = executor.clone();
        paste.files.push(SelectedFile::with_bounded_read(
            name.clone(),
            size,
            move |limit| {
                let uri = uri.clone();
                let name = name.clone();
                let metadata = metadata.clone();
                let task = executor.spawn(async move {
                    metadata?;
                    super::file_picker::read_selected(&uri, &name, limit).map(|(_, bytes)| bytes)
                });
                Box::pin(async move { task.await })
            },
        ));
    }
    Some(paste)
}

fn read_primary_clip(
    env: &mut Env<'_>,
    activity: &JObject<'_>,
) -> jni::errors::Result<Option<(ClipboardPaste, Vec<String>)>> {
    let service = env.new_string("clipboard")?;
    let clipboard = env
        .call_method(
            activity,
            jni_str!("getSystemService"),
            jni_sig!("(Ljava/lang/String;)Ljava/lang/Object;"),
            &[JValue::Object(&service)],
        )?
        .l()?;
    if clipboard.is_null() {
        return Ok(None);
    }
    let clip = env
        .call_method(
            &clipboard,
            jni_str!("getPrimaryClip"),
            jni_sig!("()Landroid/content/ClipData;"),
            &[],
        )?
        .l()?;
    if clip.is_null()
        || env
            .call_method(&clip, jni_str!("getItemCount"), jni_sig!("()I"), &[])?
            .i()?
            == 0
    {
        return Ok(None);
    }
    let count = env
        .call_method(&clip, jni_str!("getItemCount"), jni_sig!("()I"), &[])?
        .i()?;
    let mut uris = Vec::new();
    // One extra item lets shared validation reject more than 20 files.
    for index in 0..count.min(21) {
        let uri = env.with_local_frame(8, |env| -> jni::errors::Result<Option<String>> {
            let item = env
                .call_method(
                    &clip,
                    jni_str!("getItemAt"),
                    jni_sig!("(I)Landroid/content/ClipData$Item;"),
                    &[JValue::Int(index)],
                )?
                .l()?;
            let uri = env
                .call_method(
                    &item,
                    jni_str!("getUri"),
                    jni_sig!("()Landroid/net/Uri;"),
                    &[],
                )?
                .l()?;
            if !uri.is_null() {
                let value = env
                    .call_method(
                        &uri,
                        jni_str!("toString"),
                        jni_sig!("()Ljava/lang/String;"),
                        &[],
                    )?
                    .l()?;
                Ok(Some(env.cast_local::<JString>(value)?.to_string()))
            } else {
                Ok(None)
            }
        })?;
        if let Some(uri) = uri {
            uris.push(uri);
        }
    }
    let item = env
        .call_method(
            &clip,
            jni_str!("getItemAt"),
            jni_sig!("(I)Landroid/content/ClipData$Item;"),
            &[JValue::Int(0)],
        )?
        .l()?;
    let html = env
        .call_method(
            &item,
            jni_str!("getHtmlText"),
            jni_sig!("()Ljava/lang/String;"),
            &[],
        )?
        .l()?;
    let html = if html.is_null() {
        None
    } else {
        Some(env.cast_local::<JString>(html)?.to_string())
    };
    let text = if uris.is_empty() {
        env.call_method(
            &item,
            jni_str!("coerceToText"),
            jni_sig!("(Landroid/content/Context;)Ljava/lang/CharSequence;"),
            &[JValue::Object(activity)],
        )?
        .l()?
    } else {
        JObject::null()
    };
    let text = if text.is_null() {
        String::new()
    } else {
        let text = env
            .call_method(
                &text,
                jni_str!("toString"),
                jni_sig!("()Ljava/lang/String;"),
                &[],
            )?
            .l()?;
        env.cast_local::<JString>(text)?.to_string()
    };
    Ok(Some((
        ClipboardPaste {
            text,
            html,
            files: Vec::new(),
            deferred_files: None,
        },
        uris,
    )))
}

pub(super) fn write(text: &str) -> bool {
    host_jni::with_env(|env| {
        let activity = host_jni::activity(env)?;
        let result = set_primary_clip(env, &activity, text);
        if result.is_err() {
            env.exception_clear();
        }
        result.map_err(|_| "Could not write to the Android system clipboard.".into())
    })
    .is_ok()
}

pub(super) fn write_rich(payload: &ClipboardPaste) -> bool {
    host_jni::with_env(|env| {
        let activity = host_jni::activity(env)?;
        let result = set_primary_clip_rich(env, &activity, &payload.text, payload.html.as_deref());
        if result.is_err() {
            env.exception_clear();
        }
        result.map_err(|_| "Could not write to the Android system clipboard.".into())
    })
    .is_ok()
}

fn set_primary_clip(
    env: &mut Env<'_>,
    activity: &JObject<'_>,
    text: &str,
) -> jni::errors::Result<()> {
    set_primary_clip_rich(env, activity, text, None)
}

fn set_primary_clip_rich(
    env: &mut Env<'_>,
    activity: &JObject<'_>,
    text: &str,
    html: Option<&str>,
) -> jni::errors::Result<()> {
    let service = env.new_string("clipboard")?;
    let clipboard = env
        .call_method(
            activity,
            jni_str!("getSystemService"),
            jni_sig!("(Ljava/lang/String;)Ljava/lang/Object;"),
            &[JValue::Object(&service)],
        )?
        .l()?;
    if clipboard.is_null() {
        return Err(jni::errors::Error::NullPtr("Android ClipboardManager"));
    }

    let label = env.new_string("Text")?;
    let text = env.new_string(text)?;
    let clip = if let Some(html) = html {
        let html = env.new_string(html)?;
        env.call_static_method(
            jni_str!("android/content/ClipData"), jni_str!("newHtmlText"),
            jni_sig!("(Ljava/lang/CharSequence;Ljava/lang/CharSequence;Ljava/lang/String;)Landroid/content/ClipData;"),
            &[JValue::Object(&label), JValue::Object(&text), JValue::Object(&html)],
        )?.l()?
    } else {
        env.call_static_method(
            jni_str!("android/content/ClipData"),
            jni_str!("newPlainText"),
            jni_sig!(
                "(Ljava/lang/CharSequence;Ljava/lang/CharSequence;)Landroid/content/ClipData;"
            ),
            &[JValue::Object(&label), JValue::Object(&text)],
        )?
        .l()?
    };
    env.call_method(
        &clipboard,
        jni_str!("setPrimaryClip"),
        jni_sig!("(Landroid/content/ClipData;)V"),
        &[JValue::Object(&clip)],
    )?;
    Ok(())
}

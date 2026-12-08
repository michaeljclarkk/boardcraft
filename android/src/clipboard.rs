//! Android's system text clipboard through the current Activity.

use gpui_mobile::android::jni as host_jni;
use jni::{Env, JValue, jni_sig, jni_str, objects::JObject};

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

fn set_primary_clip(
    env: &mut Env<'_>,
    activity: &JObject<'_>,
    text: &str,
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
    let clip = env
        .call_static_method(
            jni_str!("android/content/ClipData"),
            jni_str!("newPlainText"),
            jni_sig!(
                "(Ljava/lang/CharSequence;Ljava/lang/CharSequence;)Landroid/content/ClipData;"
            ),
            &[JValue::Object(&label), JValue::Object(&text)],
        )?
        .l()?;
    env.call_method(
        &clipboard,
        jni_str!("setPrimaryClip"),
        jni_sig!("(Landroid/content/ClipData;)V"),
        &[JValue::Object(&clip)],
    )?;
    Ok(())
}

//! Android notification adapter for the shared connected inbox.
use boardcraft_mobile_edit_client::InboxNotification;
use gpui_mobile::android::jni as host_jni;
use jni::{JValue, jni_sig, jni_str};

pub(super) fn request_permission() {
    let _ = host_jni::with_env(|env| {
        let activity = host_jni::activity(env)?;
        let result: jni::errors::Result<()> = env.with_local_frame(16, |env| {
            let sdk = env
                .get_static_field(
                    jni_str!("android/os/Build$VERSION"),
                    jni_str!("SDK_INT"),
                    jni_sig!("I"),
                )?
                .i()?;
            if sdk < 33 {
                return Ok(());
            }
            let permission = env.new_string("android.permission.POST_NOTIFICATIONS")?;
            let granted = env
                .call_method(
                    &activity,
                    jni_str!("checkSelfPermission"),
                    jni_sig!("(Ljava/lang/String;)I"),
                    &[JValue::Object(&permission)],
                )?
                .i()?;
            if granted != 0 {
                let permissions =
                    env.new_object_array(1, jni_str!("java/lang/String"), &permission)?;
                env.call_method(
                    &activity,
                    jni_str!("requestPermissions"),
                    jni_sig!("([Ljava/lang/String;I)V"),
                    &[JValue::Object(&permissions), JValue::Int(701)],
                )?;
            }
            Ok(())
        });
        if result.is_err() {
            env.exception_clear();
        }
        result.map_err(|e| e.to_string())
    });
}

pub(super) fn backgrounded() -> bool {
    host_jni::with_env(|env| {
        let activity = host_jni::activity(env)?;
        let result = env
            .call_method(&activity, jni_str!("hasWindowFocus"), jni_sig!("()Z"), &[])
            .and_then(|v| v.z());
        if result.is_err() {
            env.exception_clear();
        }
        result.map(|focused| !focused).map_err(|e| e.to_string())
    })
    .unwrap_or(false)
}

pub(super) fn show(row: &InboxNotification) {
    let _ = host_jni::with_env(|env| {
        let activity = host_jni::activity(env)?;
        let result: jni::errors::Result<()> = env.with_local_frame(32, |env| {
            let service = env.new_string("notification")?;
            let manager = env.call_method(&activity, jni_str!("getSystemService"), jni_sig!("(Ljava/lang/String;)Ljava/lang/Object;"), &[JValue::Object(&service)])?.l()?;
            if !env.call_method(&manager, jni_str!("areNotificationsEnabled"), jni_sig!("()Z"), &[])?.z()? { return Ok(()); }
            let channel_id = env.new_string("boardcraft_inbox")?;
            let channel_name = env.new_string("Notifications")?;
            let channel = env.new_object(jni_str!("android/app/NotificationChannel"), jni_sig!("(Ljava/lang/String;Ljava/lang/CharSequence;I)V"), &[JValue::Object(&channel_id), JValue::Object(&channel_name), JValue::Int(3)])?;
            env.call_method(&manager, jni_str!("createNotificationChannel"), jni_sig!("(Landroid/app/NotificationChannel;)V"), &[JValue::Object(&channel)])?;
            let builder = env.new_object(jni_str!("android/app/Notification$Builder"), jni_sig!("(Landroid/content/Context;Ljava/lang/String;)V"), &[JValue::Object(&activity), JValue::Object(&channel_id)])?;
            let title = env.new_string(&row.title)?;
            let body = env.new_string(row.excerpt.as_deref().unwrap_or(&row.message))?;
            env.call_method(&builder, jni_str!("setContentTitle"), jni_sig!("(Ljava/lang/CharSequence;)Landroid/app/Notification$Builder;"), &[JValue::Object(&title)])?;
            env.call_method(&builder, jni_str!("setContentText"), jni_sig!("(Ljava/lang/CharSequence;)Landroid/app/Notification$Builder;"), &[JValue::Object(&body)])?;
            // Android's built-in informational icon is always available.
            env.call_method(&builder, jni_str!("setSmallIcon"), jni_sig!("(I)Landroid/app/Notification$Builder;"), &[JValue::Int(17301659)])?;
            let action = env.new_string("android.intent.action.VIEW")?;
            let intent = env.new_object(jni_str!("android/content/Intent"), jni_sig!("(Ljava/lang/String;)V"), &[JValue::Object(&action)])?;
            let class = env.new_string("android.app.NativeActivity")?;
            env.call_method(&intent, jni_str!("setClassName"), jni_sig!("(Landroid/content/Context;Ljava/lang/String;)Landroid/content/Intent;"), &[JValue::Object(&activity), JValue::Object(&class)])?;
            let url = env.new_string(format!("boardcraft://notifications/{}", row.id))?;
            let uri = env.call_static_method(jni_str!("android/net/Uri"), jni_str!("parse"), jni_sig!("(Ljava/lang/String;)Landroid/net/Uri;"), &[JValue::Object(&url)])?.l()?;
            env.call_method(&intent, jni_str!("setData"), jni_sig!("(Landroid/net/Uri;)Landroid/content/Intent;"), &[JValue::Object(&uri)])?;
            let pending = env.call_static_method(jni_str!("android/app/PendingIntent"), jni_str!("getActivity"), jni_sig!("(Landroid/content/Context;ILandroid/content/Intent;I)Landroid/app/PendingIntent;"), &[JValue::Object(&activity), JValue::Int(0), JValue::Object(&intent), JValue::Int(0x0c00_0000)])?.l()?;
            env.call_method(&builder, jni_str!("setContentIntent"), jni_sig!("(Landroid/app/PendingIntent;)Landroid/app/Notification$Builder;"), &[JValue::Object(&pending)])?;
            env.call_method(&builder, jni_str!("setAutoCancel"), jni_sig!("(Z)Landroid/app/Notification$Builder;"), &[JValue::Bool(true)])?;
            let notification = env.call_method(&builder, jni_str!("build"), jni_sig!("()Landroid/app/Notification;"), &[])?.l()?;
            let tag = env.new_string(row.id.to_string())?;
            env.call_method(&manager, jni_str!("notify"), jni_sig!("(Ljava/lang/String;ILandroid/app/Notification;)V"), &[JValue::Object(&tag), JValue::Int(0), JValue::Object(&notification)])?;
            Ok(())
        });
        if result.is_err() {
            env.exception_clear();
        }
        result.map_err(|e| e.to_string())
    });
}

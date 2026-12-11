//! Browser document selection only. The shared Rust Files screen owns every draft and command.
use boardcraft_ui::session::{FilePickFuture, FilePickOptions, SelectedFile};
use futures::FutureExt;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::js_sys::{Array, Function, Object, Promise, Reflect, Uint8Array};

fn call(receiver: &JsValue, method: &str) -> Result<Promise, JsValue> {
    Reflect::get(receiver, &method.into())?
        .dyn_into::<Function>()?
        .call0(receiver)?
        .dyn_into::<Promise>()
}

fn cancelled(error: &JsValue) -> bool {
    Reflect::get(error, &"name".into())
        .ok()
        .and_then(|name| name.as_string())
        .is_some_and(|name| name == "AbortError")
}

pub(super) fn pick(selection: FilePickOptions, _: &mut gpui_kit::App) -> FilePickFuture {
    // Invoke the OS picker during the button gesture, before returning the future.
    // File handles are never journalled; reload asks the user to reselect them.
    let opened = (|| {
        let window = web_sys::window().ok_or_else(|| JsValue::from_str("No browser window"))?;
        let picker =
            Reflect::get(window.as_ref(), &"showOpenFilePicker".into())?.dyn_into::<Function>()?;
        let options = Object::new();
        Reflect::set(
            &options,
            &"multiple".into(),
            &JsValue::from_bool(selection.multiple),
        )?;
        if !selection.accepted_mime_types.is_empty() {
            let accept = Object::new();
            for mime_type in selection.accepted_mime_types {
                let extensions = Array::new();
                for extension in match *mime_type {
                    "image/png" => &[".png"][..],
                    "image/jpeg" => &[".jpg", ".jpeg"][..],
                    _ => &[],
                } {
                    extensions.push(&JsValue::from_str(extension));
                }
                Reflect::set(&accept, &JsValue::from_str(mime_type), &extensions)?;
            }
            let file_type = Object::new();
            Reflect::set(&file_type, &"accept".into(), &accept)?;
            let types = Array::new();
            types.push(&file_type);
            Reflect::set(&options, &"types".into(), &types)?;
        }
        picker
            .call1(window.as_ref(), &options)?
            .dyn_into::<Promise>()
    })();
    async move {
        let promise =
            opened.map_err(|_| "File selection is not available in this browser.".to_owned())?;
        let handles = match wasm_bindgen_futures::JsFuture::from(promise).await {
            Ok(handles) => Array::from(&handles),
            Err(error) if cancelled(&error) => return Ok(None),
            Err(_) => {
                return Err("The selected files could not be opened. Select them again.".into());
            }
        };
        if handles.length() > 50 {
            return Err(
                "Select up to 50 files at a time. Your existing selection is retained.".into(),
            );
        }
        let mut selected = Vec::with_capacity(handles.length() as usize);
        for handle in handles.iter() {
            let file =
                wasm_bindgen_futures::JsFuture::from(call(&handle, "getFile").map_err(|_| {
                    "The selected file could not be read. Select it again.".to_owned()
                })?)
                .await
                .map_err(|_| "The selected file could not be read. Select it again.".to_owned())?;
            let name = Reflect::get(&file, &"name".into())
                .ok()
                .and_then(|value| value.as_string())
                .ok_or_else(|| "The selected file has no readable name.".to_owned())?;
            let size = Reflect::get(&file, &"size".into())
                .ok()
                .and_then(|value| value.as_f64())
                .filter(|size| {
                    size.is_finite()
                        && *size >= 0.
                        && size.fract() == 0.
                        && *size <= u64::MAX as f64
                })
                .ok_or_else(|| "The selected file has no readable size.".to_owned())?
                as u64;
            selected.push(SelectedFile::with_bounded_read(name, size, move |limit| {
                let file = file.clone();
                async move {
                    let size_error = || {
                        format!(
                            "Choose a non-empty file up to {} MiB.",
                            limit / (1024 * 1024)
                        )
                    };
                    if size == 0 || size > limit {
                        return Err(size_error());
                    }
                    let promise = call(&file, "arrayBuffer").map_err(|_| {
                        "The selected file could not be read. Select it again.".to_owned()
                    })?;
                    let buffer = wasm_bindgen_futures::JsFuture::from(promise)
                        .await
                        .map_err(|_| {
                            "The selected file could not be read. Select it again.".to_owned()
                        })?;
                    let bytes = Uint8Array::new(&buffer);
                    if bytes.length() == 0 || u64::from(bytes.length()) > limit {
                        return Err(size_error());
                    }
                    Ok(bytes.to_vec())
                }
                .boxed_local()
            }));
        }
        Ok((!selected.is_empty()).then_some(selected))
    }
    .boxed_local()
}

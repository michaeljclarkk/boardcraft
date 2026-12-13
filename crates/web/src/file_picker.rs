//! Browser document selection only. The shared Rust Files screen owns every draft and command.
use boardcraft_ui::session::{
    ClipboardPaste, FilePickFuture, FilePickOptions, RichCopyCallback, RichPasteCallback,
    SelectedFile,
};
use futures::FutureExt;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::js_sys::{Array, Function, Object, Promise, Reflect, Uint8Array};

fn call(receiver: &JsValue, method: &str) -> Result<Promise, JsValue> {
    Reflect::get(receiver, &method.into())?
        .dyn_into::<Function>()?
        .call0(receiver)?
        .dyn_into::<Promise>()
}

/// The browser acknowledges this explicit Copy gesture asynchronously.
pub(super) fn write_text(text: String) -> futures::future::LocalBoxFuture<'static, bool> {
    let promise = (|| {
        let window = web_sys::window()?;
        let navigator = Reflect::get(window.as_ref(), &"navigator".into()).ok()?;
        let clipboard = Reflect::get(&navigator, &"clipboard".into()).ok()?;
        let write = Reflect::get(&clipboard, &"writeText".into())
            .ok()?
            .dyn_into::<Function>()
            .ok()?;
        write
            .call1(&clipboard, &text.into())
            .ok()?
            .dyn_into::<Promise>()
            .ok()
    })();
    async move {
        match promise {
            Some(promise) => wasm_bindgen_futures::JsFuture::from(promise).await.is_ok(),
            None => false,
        }
    }
    .boxed_local()
}

struct CopyEvents {
    window: web_sys::Window,
    copy: wasm_bindgen::closure::Closure<dyn FnMut(web_sys::Event)>,
    cut: wasm_bindgen::closure::Closure<dyn FnMut(web_sys::Event)>,
}

impl Drop for CopyEvents {
    fn drop(&mut self) {
        for (name, callback) in [("copy", &self.copy), ("cut", &self.cut)] {
            let _ = self.window.remove_event_listener_with_callback_and_bool(
                name,
                callback.as_ref().unchecked_ref(),
                true,
            );
        }
    }
}

pub(super) fn copy_events(accept: RichCopyCallback) -> Option<Box<dyn std::any::Any>> {
    fn listener(
        accept: RichCopyCallback,
        cut: bool,
    ) -> wasm_bindgen::closure::Closure<dyn FnMut(web_sys::Event)> {
        wasm_bindgen::closure::Closure::new(move |event: web_sys::Event| {
            let Some(payload) = accept(false) else {
                return;
            };
            let Ok(data) = Reflect::get(event.as_ref(), &"clipboardData".into()) else {
                return;
            };
            let Ok(set) =
                Reflect::get(&data, &"setData".into()).and_then(|v| v.dyn_into::<Function>())
            else {
                return;
            };
            let Some(html) = payload.html else {
                return;
            };
            if set
                .call2(&data, &"text/plain".into(), &payload.text.into())
                .is_err()
                || set.call2(&data, &"text/html".into(), &html.into()).is_err()
            {
                return;
            }
            event.prevent_default();
            event.stop_immediate_propagation();
            if cut {
                accept(true);
            }
        })
    }
    let window = web_sys::window()?;
    let copy = listener(accept.clone(), false);
    let cut = listener(accept, true);
    window
        .add_event_listener_with_callback_and_bool("copy", copy.as_ref().unchecked_ref(), true)
        .ok()?;
    if window
        .add_event_listener_with_callback_and_bool("cut", cut.as_ref().unchecked_ref(), true)
        .is_err()
    {
        let _ = window.remove_event_listener_with_callback_and_bool(
            "copy",
            copy.as_ref().unchecked_ref(),
            true,
        );
        return None;
    }
    Some(Box::new(CopyEvents { window, copy, cut }))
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
            selected.push(selected_file(file)?);
        }
        Ok((!selected.is_empty()).then_some(selected))
    }
    .boxed_local()
}

fn selected_file(file: JsValue) -> Result<SelectedFile, String> {
    let name = Reflect::get(&file, &"name".into())
        .ok()
        .and_then(|value| value.as_string())
        .ok_or_else(|| "The selected file has no readable name.".to_owned())?;
    let size = Reflect::get(&file, &"size".into())
        .ok()
        .and_then(|value| value.as_f64())
        .filter(|size| {
            size.is_finite() && *size >= 0. && size.fract() == 0. && *size <= u64::MAX as f64
        })
        .ok_or_else(|| "The selected file has no readable size.".to_owned())? as u64;
    Ok(SelectedFile::with_bounded_read(name, size, move |limit| {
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
            let promise = call(&file, "arrayBuffer")
                .map_err(|_| "The selected file could not be read. Select it again.".to_owned())?;
            let buffer = wasm_bindgen_futures::JsFuture::from(promise)
                .await
                .map_err(|_| "The selected file could not be read. Select it again.".to_owned())?;
            let bytes = Uint8Array::new(&buffer);
            if bytes.length() == 0 || u64::from(bytes.length()) > limit {
                return Err(size_error());
            }
            Ok(bytes.to_vec())
        }
        .boxed_local()
    }))
}

struct PasteEvents {
    window: web_sys::Window,
    callback: wasm_bindgen::closure::Closure<dyn FnMut(web_sys::Event)>,
}

impl Drop for PasteEvents {
    fn drop(&mut self) {
        let _ = self.window.remove_event_listener_with_callback_and_bool(
            "paste",
            self.callback.as_ref().unchecked_ref(),
            true,
        );
    }
}

/// Adapt the browser's actual paste event, without a DOM editor or a clipboard
/// permission read. File bytes remain lazy just like file-picker selections.
pub(super) fn paste_events(accept: RichPasteCallback) -> Option<Box<dyn std::any::Any>> {
    let window = web_sys::window()?;
    let callback = wasm_bindgen::closure::Closure::new(move |event: web_sys::Event| {
        let Ok(data) = Reflect::get(event.as_ref(), &"clipboardData".into()) else {
            return;
        };
        let text = |mime: &str| -> Option<String> {
            Reflect::get(&data, &"getData".into())
                .ok()?
                .dyn_into::<Function>()
                .ok()?
                .call1(&data, &mime.into())
                .ok()?
                .as_string()
        };
        let html = text("text/html").filter(|html| !html.is_empty());
        let text = text("text/plain").unwrap_or_default();
        let files = Reflect::get(&data, &"files".into())
            .ok()
            .map(|files| {
                Array::from(&files)
                    .iter()
                    .map(|file| {
                        selected_file(file).unwrap_or_else(|error| {
                            SelectedFile::new("Clipboard file".into(), 0, move || {
                                let error = error.clone();
                                async move { Err(error) }.boxed_local()
                            })
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        if accept(ClipboardPaste {
            text,
            html,
            files,
            deferred_files: None,
        }) {
            event.prevent_default();
            event.stop_immediate_propagation();
        }
    });
    window
        .add_event_listener_with_callback_and_bool("paste", callback.as_ref().unchecked_ref(), true)
        .ok()?;
    Some(Box::new(PasteEvents { window, callback }))
}

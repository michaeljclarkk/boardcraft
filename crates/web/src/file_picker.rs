//! Browser document selection only. The shared Rust Files screen owns every draft and command.
use boardcraft_ui::session::{
    ClipboardPaste, FilePickFuture, FilePickOptions, RichCopyCallback, RichPasteCallback,
    SelectedFile,
};
use futures::{FutureExt, channel::oneshot};
use std::{cell::RefCell, rc::Rc};
use wasm_bindgen::{JsCast, JsValue};
use web_sys::js_sys::{Array, Function, Promise, Reflect, Uint8Array};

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
    keydown: wasm_bindgen::closure::Closure<dyn FnMut(web_sys::Event)>,
    copy: wasm_bindgen::closure::Closure<dyn FnMut(web_sys::Event)>,
    cut: wasm_bindgen::closure::Closure<dyn FnMut(web_sys::Event)>,
}

impl Drop for CopyEvents {
    fn drop(&mut self) {
        for (name, callback) in [
            ("copy", &self.copy),
            ("cut", &self.cut),
            ("keydown", &self.keydown),
        ] {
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
            if set
                .call2(&data, &"text/plain".into(), &payload.text.into())
                .is_err()
            {
                return;
            }
            if let Some(html) = payload.html
                && set.call2(&data, &"text/html".into(), &html.into()).is_err()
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
    let cut = listener(accept.clone(), true);
    // Canvas selections have no browser selection range. Some hosts consume
    // the key without dispatching a copy event. Use the trusted key gesture
    // for plain selections, leaving rich clipboard formats to the copy event.
    let keydown = wasm_bindgen::closure::Closure::new(move |event: web_sys::Event| {
        let Some(key) = event.dyn_ref::<web_sys::KeyboardEvent>() else {
            return;
        };
        if !(key.ctrl_key() || key.meta_key())
            || key.alt_key()
            || key.shift_key()
            || !key.key().eq_ignore_ascii_case("c")
            || key.is_composing()
        {
            return;
        }
        if let Some(payload) = accept(false)
            && payload.html.is_none()
            && !payload.text.is_empty()
        {
            let write = write_text(payload.text);
            wasm_bindgen_futures::spawn_local(async move {
                let _ = write.await;
            });
        }
    });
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
    let events = CopyEvents {
        window,
        copy,
        cut,
        keydown,
    };
    events
        .window
        .add_event_listener_with_callback_and_bool(
            "keydown",
            events.keydown.as_ref().unchecked_ref(),
            true,
        )
        .ok()?;
    Some(Box::new(events))
}

struct PickerInput {
    input: web_sys::HtmlElement,
    change: wasm_bindgen::closure::Closure<dyn FnMut(web_sys::Event)>,
    cancel: wasm_bindgen::closure::Closure<dyn FnMut(web_sys::Event)>,
}

impl Drop for PickerInput {
    fn drop(&mut self) {
        for (name, callback) in [("change", &self.change), ("cancel", &self.cancel)] {
            let _ = self
                .input
                .remove_event_listener_with_callback(name, callback.as_ref().unchecked_ref());
        }
        self.input.remove();
    }
}

pub(super) fn pick(selection: FilePickOptions, _: &mut gpui_kit::App) -> FilePickFuture {
    // The hidden input only requests the browser's OS chooser. Start it within
    // the button gesture; shared Rust owns selection, drafts and every command.
    let opened = (|| {
        let window = web_sys::window().ok_or_else(|| JsValue::from_str("No browser window"))?;
        let document = window
            .document()
            .ok_or_else(|| JsValue::from_str("No browser document"))?;
        let input = document
            .create_element("input")?
            .dyn_into::<web_sys::HtmlElement>()?;
        input.set_attribute("type", "file")?;
        input.set_attribute("hidden", "")?;
        input.set_attribute("accept", &selection.accepted_mime_types.join(","))?;
        Reflect::set(
            input.as_ref(),
            &"multiple".into(),
            &JsValue::from_bool(selection.multiple),
        )?;
        let (send, receive) = oneshot::channel();
        let send = Rc::new(RefCell::new(Some(send)));
        let changed_input = input.clone();
        let changed_send = send.clone();
        let change = wasm_bindgen::closure::Closure::new(move |_: web_sys::Event| {
            let result = (|| {
                let files =
                    Reflect::get(changed_input.as_ref(), &"files".into()).map_err(|_| {
                        "The selected files could not be opened. Select them again.".to_owned()
                    })?;
                let files = Array::from(&files);
                if files.length() > 50 {
                    return Err(
                        "Select up to 50 files at a time. Your existing selection is retained."
                            .into(),
                    );
                }
                let selected = files
                    .iter()
                    .map(selected_file)
                    .collect::<Result<Vec<_>, _>>()?;
                Ok((!selected.is_empty()).then_some(selected))
            })();
            if let Some(send) = changed_send.borrow_mut().take() {
                let _ = send.send(result);
            }
        });
        let cancel = wasm_bindgen::closure::Closure::new(move |_: web_sys::Event| {
            if let Some(send) = send.borrow_mut().take() {
                let _ = send.send(Ok(None));
            }
        });
        let pending = PickerInput {
            input,
            change,
            cancel,
        };
        pending
            .input
            .add_event_listener_with_callback("change", pending.change.as_ref().unchecked_ref())?;
        pending
            .input
            .add_event_listener_with_callback("cancel", pending.cancel.as_ref().unchecked_ref())?;
        document
            .body()
            .ok_or_else(|| JsValue::from_str("No browser body"))?
            .append_child(&pending.input)?;
        pending.input.click();
        Ok::<_, JsValue>((pending, receive))
    })();
    async move {
        let (pending, receive) =
            opened.map_err(|_| "File selection is not available in this browser.".to_owned())?;
        let result = receive
            .await
            .map_err(|_| "The selected files could not be opened. Select them again.".to_owned())?;
        drop(pending);
        result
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
    let range_file = file.clone();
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
    })
    .with_range_reader(move |offset, len| {
        let file = range_file.clone();
        Box::pin(async move {
            let slice = Reflect::get(&file, &"slice".into())
                .ok()
                .and_then(|v| v.dyn_into::<Function>().ok())
                .ok_or_else(|| "Could not read the selected file.".to_owned())?;
            let end = offset
                .checked_add(len as u64)
                .filter(|end| *end <= size)
                .ok_or_else(|| "Invalid file range.".to_owned())?;
            let blob = slice
                .call2(&file, &(offset as f64).into(), &(end as f64).into())
                .map_err(|_| "Could not read the selected file.".to_owned())?;
            let promise = call(&blob, "arrayBuffer")
                .map_err(|_| "Could not read the selected file.".to_owned())?;
            let buffer = wasm_bindgen_futures::JsFuture::from(promise)
                .await
                .map_err(|_| "Could not read the selected file.".to_owned())?;
            Ok(Uint8Array::new(&buffer).to_vec())
        })
    }))
}

struct PasteEvents {
    events: &'static [&'static str],
    window: web_sys::Window,
    callback: wasm_bindgen::closure::Closure<dyn FnMut(web_sys::Event)>,
}

impl Drop for PasteEvents {
    fn drop(&mut self) {
        for event in self.events {
            let _ = self.window.remove_event_listener_with_callback_and_bool(
                event,
                self.callback.as_ref().unchecked_ref(),
                true,
            );
        }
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
    Some(Box::new(PasteEvents {
        window,
        callback,
        events: &["paste"],
    }))
}

pub(super) fn file_drop_events(
    accept: boardcraft_ui::session::FileDropCallback,
) -> Option<Box<dyn std::any::Any>> {
    let window = web_sys::window()?;
    let callback = wasm_bindgen::closure::Closure::new(move |event: web_sys::Event| {
        let field = |name: &str| Reflect::get(event.as_ref(), &name.into()).ok();
        let Some(data) = field("dataTransfer") else {
            return;
        };
        let Ok(types) = Reflect::get(&data, &"types".into()) else {
            return;
        };
        if !Array::from(&types)
            .iter()
            .any(|t| t.as_string().as_deref() == Some("Files"))
        {
            return;
        }
        let Some(x) = field("clientX").and_then(|v| v.as_f64()) else {
            return;
        };
        let Some(y) = field("clientY").and_then(|v| v.as_f64()) else {
            return;
        };
        let files = if event.type_() == "drop" {
            let Ok(list) = Reflect::get(&data, &"files".into()) else {
                return;
            };
            Some(
                Array::from(&list)
                    .iter()
                    .map(|file| {
                        selected_file(file).unwrap_or_else(|error| {
                            SelectedFile::new("Dropped file".into(), 0, move || {
                                let error = error.clone();
                                async move { Err(error) }.boxed_local()
                            })
                        })
                    })
                    .collect(),
            )
        } else {
            None
        };
        if accept(x as f32, y as f32, files) {
            event.prevent_default();
            event.stop_immediate_propagation();
        }
    });
    let listener = PasteEvents {
        window,
        callback,
        events: &["dragover", "drop"],
    };
    for event in listener.events {
        listener
            .window
            .add_event_listener_with_callback_and_bool(
                event,
                listener.callback.as_ref().unchecked_ref(),
                true,
            )
            .ok()?;
    }
    Some(Box::new(listener))
}

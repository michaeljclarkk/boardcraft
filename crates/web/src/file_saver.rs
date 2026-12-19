//! Browser file saving only. The shared Rust Files screen owns every command,
//! the accepted bytes and the failure copy; this adapter turns them into the
//! browser's ordinary named download.
use boardcraft_ui::session::{FileDownload, FileSaveFuture};
use wasm_bindgen::JsCast;
use web_sys::js_sys::{Array, Uint8Array};

pub(super) fn save(_: &mut gpui_kit::App, download: FileDownload) -> FileSaveFuture {
    let result = (|| -> Result<(), String> {
        let window =
            web_sys::window().ok_or_else(|| "This browser window is unavailable.".to_owned())?;
        let document = window
            .document()
            .ok_or_else(|| "This browser page is unavailable.".to_owned())?;
        let (name, content_type, bytes) = download.into_parts();
        let part = Uint8Array::from(bytes.as_slice());
        let parts = Array::new();
        parts.push(&part);
        let options = web_sys::BlobPropertyBag::new();
        options.set_type(&content_type);
        let blob = web_sys::Blob::new_with_u8_array_sequence_and_options(&parts, &options)
            .map_err(|_| "The file could not be prepared for download.".to_owned())?;
        let url = web_sys::Url::create_object_url_with_blob(&blob)
            .map_err(|_| "The file could not be prepared for download.".to_owned())?;
        let anchor = document
            .create_element("a")
            .map_err(|_| "The browser blocked the download.".to_owned())?
            .dyn_into::<web_sys::HtmlAnchorElement>()
            .map_err(|_| "The browser blocked the download.".to_owned())?;
        anchor.set_download(&name);
        anchor.set_href(&url);
        // The application opens the authenticated file URL in a new tab; a named
        // object URL instead keeps the original name and never leaves the app.
        anchor.click();
        web_sys::Url::revoke_object_url(&url)
            .map_err(|_| "The browser blocked the download.".to_owned())?;
        Ok(())
    })();
    Box::pin(async move { result.map(|_| true) })
}

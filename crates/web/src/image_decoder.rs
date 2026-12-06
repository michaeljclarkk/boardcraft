//! Browser still-image decoding only. The shared Files preview owns when a
//! picture is shown and how its pixels are drawn; this adapter hands the
//! browser's own AVIF-capable decoder back as straight-alpha RGBA8.
use boardcraft_ui::session::{DecodedImage, ImageDecodeFuture};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::js_sys::{Array, Promise, Uint8Array};

pub(super) fn decode(content_type: String, bytes: Vec<u8>) -> ImageDecodeFuture {
    let started = (|| -> Result<Promise, String> {
        let part = Uint8Array::from(bytes.as_slice());
        let parts = Array::new();
        parts.push(&part);
        let options = web_sys::BlobPropertyBag::new();
        options.set_type(&content_type);
        let blob = web_sys::Blob::new_with_u8_array_sequence_and_options(&parts, &options)
            .map_err(|_: JsValue| "The picture could not be prepared.".to_owned())?;
        web_sys::window()
            .ok_or_else(|| "This browser window is unavailable.".to_owned())?
            .create_image_bitmap_with_blob(&blob)
            .map_err(|_: JsValue| "This browser could not start decoding the picture.".to_owned())
    })();
    Box::pin(async move {
        let bitmap = JsFuture::from(started?)
            .await
            .map_err(|_: JsValue| "This browser could not decode the picture.".to_owned())?
            .dyn_into::<web_sys::ImageBitmap>()
            .map_err(|_: JsValue| "The decoder did not return a picture.".to_owned())?;
        let (width, height) = (bitmap.width(), bitmap.height());
        if width == 0 || height == 0 {
            bitmap.close();
            return Err("The picture has no visible pixels.".to_owned());
        }
        let canvas = web_sys::OffscreenCanvas::new(width, height)
            .map_err(|_: JsValue| "This browser cannot prepare the picture.".to_owned())?;
        let context = canvas
            .get_context("2d")
            .map_err(|_: JsValue| "This browser cannot prepare the picture.".to_owned())?
            .ok_or_else(|| "This browser cannot prepare the picture.".to_owned())?
            .dyn_into::<web_sys::OffscreenCanvasRenderingContext2d>()
            .map_err(|_| "This browser cannot prepare the picture.".to_owned())?;
        let drawn = context
            .draw_image_with_image_bitmap(&bitmap, 0.0, 0.0)
            .map_err(|_: JsValue| "This browser could not draw the picture.".to_owned());
        bitmap.close();
        drawn?;
        // The browser reports non-premultiplied RGBA; the shared preview
        // swizzles it to GPUI's BGRA frame itself.
        let image = context
            .get_image_data(0.0, 0.0, width as f64, height as f64)
            .map_err(|_: JsValue| "The picture pixels could not be read.".to_owned())?;
        DecodedImage::new(width, height, image.data().to_vec())
            .ok_or_else(|| "The picture pixels could not be read.".to_owned())
    })
}

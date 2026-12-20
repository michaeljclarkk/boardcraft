//! Windows rich clipboard adapter for the shared editor.
//!
//! The Win32 clipboard formats and their conversions are OS services owned by
//! the desktop shell. The shared UI exposes the editor's capability hooks
//! (`Session::read_rich_clipboard` / `Session::write_rich_clipboard`); the
//! desktop shell installs these functions in `connected.rs`.
use boardcraft_ui::session::{ClipboardPaste, FilePickFuture, SelectedFile, selected_path_file};
use gpui_kit::BackgroundExecutor;
use std::{fs, path::PathBuf};

fn html_clipboard_bytes(fragment: &str) -> Vec<u8> {
    let prefix = "<html><body><!--StartFragment-->";
    let suffix = "<!--EndFragment--></body></html>";
    let template = "Version:1.0\r\nStartHTML:0000000000\r\nEndHTML:0000000000\r\nStartFragment:0000000000\r\nEndFragment:0000000000\r\n";
    let start_html = template.len();
    let start_fragment = start_html + prefix.len();
    let end_fragment = start_fragment + fragment.len();
    let end_html = end_fragment + suffix.len();
    let header = format!(
        "Version:1.0\r\nStartHTML:{start_html:010}\r\nEndHTML:{end_html:010}\r\nStartFragment:{start_fragment:010}\r\nEndFragment:{end_fragment:010}\r\n"
    );
    let mut bytes = format!("{header}{prefix}{fragment}{suffix}").into_bytes();
    bytes.push(0);
    bytes
}

/// Write both rich and plain representations during an explicit copy gesture.
pub fn write_rich_clipboard(payload: &ClipboardPaste) -> bool {
    use std::ffi::c_void;
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetActiveWindow() -> *mut c_void;
        fn OpenClipboard(owner: *mut c_void) -> i32;
        fn CloseClipboard() -> i32;
        fn EmptyClipboard() -> i32;
        fn RegisterClipboardFormatW(name: *const u16) -> u32;
        fn SetClipboardData(format: u32, memory: *mut c_void) -> *mut c_void;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalAlloc(flags: u32, bytes: usize) -> *mut c_void;
        fn GlobalLock(memory: *mut c_void) -> *mut c_void;
        fn GlobalUnlock(memory: *mut c_void) -> i32;
        fn GlobalFree(memory: *mut c_void) -> *mut c_void;
    }
    struct Memory(*mut c_void);
    impl Drop for Memory {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    GlobalFree(self.0);
                }
            }
        }
    }
    fn allocate(bytes: &[u8]) -> Option<Memory> {
        unsafe {
            let memory = Memory(GlobalAlloc(2, bytes.len()));
            if memory.0.is_null() {
                return None;
            }
            let ptr = GlobalLock(memory.0);
            if ptr.is_null() {
                return None;
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr.cast::<u8>(), bytes.len());
            GlobalUnlock(memory.0);
            Some(memory)
        }
    }
    let wide: Vec<u16> = payload
        .text
        .replace('\0', " ")
        .replace("\r\n", "\n")
        .replace('\n', "\r\n")
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let text: Vec<u8> = wide.iter().flat_map(|x| x.to_ne_bytes()).collect();
    let Some(mut plain) = allocate(&text) else {
        return false;
    };
    let mut rich = match payload.html.as_deref() {
        Some(html) => match allocate(&html_clipboard_bytes(html)) {
            Some(memory) => Some(memory),
            None => return false,
        },
        None => None,
    };
    let name: Vec<u16> = "HTML Format".encode_utf16().chain(Some(0)).collect();
    unsafe {
        let format = if rich.is_some() {
            RegisterClipboardFormatW(name.as_ptr())
        } else {
            0
        };
        let owner = GetActiveWindow();
        if (rich.is_some() && format == 0) || owner.is_null() || OpenClipboard(owner) == 0 {
            return false;
        }
        struct Open;
        impl Drop for Open {
            fn drop(&mut self) {
                unsafe {
                    CloseClipboard();
                }
            }
        }
        let _open = Open;
        if EmptyClipboard() == 0 {
            return false;
        }
        if SetClipboardData(13, plain.0).is_null() {
            return false;
        }
        plain.0 = std::ptr::null_mut();
        if let Some(memory) = rich.as_mut() {
            if SetClipboardData(format, memory.0).is_null() {
                return false;
            }
            memory.0 = std::ptr::null_mut();
        }
        true
    }
}

/// Windows clipboard formats, read only in the editor's paste gesture.
pub fn read_rich_clipboard(executor: &BackgroundExecutor) -> Option<ClipboardPaste> {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStringExt;
    #[link(name = "user32")]
    unsafe extern "system" {
        fn OpenClipboard(owner: *mut c_void) -> i32;
        fn CloseClipboard() -> i32;
        fn GetClipboardData(format: u32) -> *mut c_void;
        fn RegisterClipboardFormatW(name: *const u16) -> u32;
    }
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn DragQueryFileW(drop: *mut c_void, index: u32, path: *mut u16, length: u32) -> u32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalLock(memory: *mut c_void) -> *mut c_void;
        fn GlobalUnlock(memory: *mut c_void) -> i32;
        fn GlobalSize(memory: *mut c_void) -> usize;
    }
    struct Open;
    impl Drop for Open {
        fn drop(&mut self) {
            unsafe {
                CloseClipboard();
            }
        }
    }
    fn bytes(format: u32, max: usize) -> Option<Vec<u8>> {
        if format == 0 {
            return None;
        }
        unsafe {
            let memory = GetClipboardData(format);
            if memory.is_null() {
                return None;
            }
            let length = GlobalSize(memory);
            // Clipboard HTML can contain the surrounding document. Do not copy
            // arbitrarily large buffers into the screen's retained draft.
            if length == 0 || length > max {
                return None;
            }
            let pointer = GlobalLock(memory);
            if pointer.is_null() {
                return None;
            }
            let result = std::slice::from_raw_parts(pointer.cast::<u8>(), length).to_vec();
            GlobalUnlock(memory);
            Some(result)
        }
    }
    if unsafe { OpenClipboard(std::ptr::null_mut()) } == 0 {
        return None;
    }
    let _open = Open;
    let mut files = Vec::new();
    let drop = unsafe { GetClipboardData(15) }; // CF_HDROP
    if !drop.is_null() {
        let count = unsafe { DragQueryFileW(drop, u32::MAX, std::ptr::null_mut(), 0) };
        for index in 0..count.min(21) {
            let length = unsafe { DragQueryFileW(drop, index, std::ptr::null_mut(), 0) };
            if length == 0 || length > 32767 {
                continue;
            }
            let mut path = vec![0u16; length as usize + 1];
            if unsafe { DragQueryFileW(drop, index, path.as_mut_ptr(), length + 1) } != length {
                continue;
            }
            let path = PathBuf::from(std::ffi::OsString::from_wide(&path[..length as usize]));
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| "clipboard file".into());
            let size = fs::metadata(&path)
                .ok()
                .filter(|metadata| metadata.is_file())
                .map_or(0, |metadata| metadata.len());
            files.push(selected_path_file(path, name, size, executor.clone()));
        }
    }
    if files.is_empty() {
        let png: Vec<u16> = "PNG\0".encode_utf16().collect();
        let format = unsafe { RegisterClipboardFormatW(png.as_ptr()) };
        let memory = unsafe { GetClipboardData(format) };
        if !memory.is_null() {
            let allocation = unsafe { GlobalSize(memory) } as u64;
            // Allow allocation padding, then use the actual IEND byte offset.
            // An oversize/unreadable image remains a rejected file selection;
            // it must not silently fall through to HTML or clipboard text.
            let data = bytes(format, 50 * 1024 * 1024 + 65536).and_then(|mut data| {
                let length = clipboard_png_length(&data)?;
                data.truncate(length);
                Some(data)
            });
            let size = data.as_ref().map_or(allocation, |data| data.len() as u64);
            let data = std::rc::Rc::new(data);
            files.push(SelectedFile::with_bounded_read(
                "image.png".into(),
                size,
                move |limit| {
                    let data = data.clone();
                    Box::pin(async move {
                        if size > limit {
                            return Err("Clipboard image is too large. Select it again.".into());
                        }
                        let data = data
                            .as_ref()
                            .as_ref()
                            .filter(|data| !data.is_empty())
                            .ok_or_else(|| {
                                "Could not read the clipboard image. Select it again.".to_owned()
                            })?;
                        Ok(data.clone())
                    })
                },
            ));
        }
    }
    let deferred_files: Option<std::rc::Rc<dyn Fn() -> FilePickFuture>> = if files.is_empty()
        && !unsafe { GetClipboardData(8) }.is_null()
    // CF_DIB
    {
        let data = std::sync::Arc::new(bytes(8, 512 * 1024 * 1024));
        let executor = executor.clone();
        Some(std::rc::Rc::new(move || {
            let data = data.clone();
            let work = executor.spawn(async move {
                let data = data.as_ref().as_ref().ok_or_else(|| {
                    "Could not read the clipboard image, or it is too large. Select it again."
                        .to_owned()
                })?;
                clipboard_dib_to_png(data)
            });
            Box::pin(async move {
                let png = work.await?;
                let size = png.len() as u64;
                let png = std::rc::Rc::new(png);
                Ok(Some(vec![SelectedFile::with_bounded_read(
                    "image.png".into(),
                    size,
                    move |limit| {
                        let png = png.clone();
                        Box::pin(async move {
                            if size > limit {
                                return Err("Clipboard image is too large. Select it again.".into());
                            }
                            Ok(png.as_ref().clone())
                        })
                    },
                )]))
            })
        }))
    } else {
        None
    };
    let format: Vec<u16> = "HTML Format\0".encode_utf16().collect();
    let html = bytes(
        unsafe { RegisterClipboardFormatW(format.as_ptr()) },
        8 * 1024 * 1024,
    )
    .and_then(|data| clipboard_html_fragment(&data));
    let text = bytes(13, 8 * 1024 * 1024).map(|data| {
        let units: Vec<u16> = data
            .as_chunks::<2>()
            .0
            .iter()
            .map(|bytes| u16::from_le_bytes([bytes[0], bytes[1]]))
            .take_while(|unit| *unit != 0)
            .collect();
        String::from_utf16_lossy(&units)
    });
    if html.is_none() && text.is_none() && files.is_empty() && deferred_files.is_none() {
        return None;
    }
    Some(ClipboardPaste {
        text: text.unwrap_or_default(),
        html,
        files,
        deferred_files,
    })
}

fn clipboard_dib_to_png(data: &[u8]) -> Result<Vec<u8>, String> {
    use image::{ImageDecoder, ImageEncoder};
    let failure = || "Could not read the clipboard image. Select it again.".to_owned();
    let mut decoder =
        image::codecs::bmp::BmpDecoder::new_without_file_header(std::io::Cursor::new(data))
            .map_err(|_| failure())?;
    decoder
        .set_limits(image::Limits::default())
        .map_err(|_| failure())?;
    let (width, height) = decoder.dimensions();
    if width == 0 || height == 0 || decoder.total_bytes() > 512 * 1024 * 1024 {
        return Err("Clipboard image is too large. Select it again.".into());
    }
    let color = decoder.color_type();
    let mut pixels = vec![0; usize::try_from(decoder.total_bytes()).map_err(|_| failure())?];
    decoder.read_image(&mut pixels).map_err(|_| failure())?;
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png)
        .write_image(&pixels, width, height, color.into())
        .map_err(|_| failure())?;
    if png.len() > 50 * 1024 * 1024 {
        return Err("Clipboard image is too large. Select it again.".into());
    }
    Ok(png)
}

fn clipboard_png_length(bytes: &[u8]) -> Option<usize> {
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return None;
    }
    let mut offset = 8usize;
    loop {
        let length = u32::from_be_bytes(bytes.get(offset..offset.checked_add(4)?)?.try_into().ok()?)
            as usize;
        let kind = bytes.get(offset.checked_add(4)?..offset.checked_add(8)?)?;
        let end = offset.checked_add(12)?.checked_add(length)?;
        if end > bytes.len() {
            return None;
        }
        if kind == b"IEND" {
            return (length == 0).then_some(end);
        }
        offset = end;
    }
}

fn clipboard_html_fragment(data: &[u8]) -> Option<String> {
    // CF_HTML's offsets count UTF-8 bytes from the beginning of the payload.
    let header = String::from_utf8_lossy(&data[..data.len().min(4096)]);
    let offset = |key: &str| -> Option<usize> {
        header
            .lines()
            .find_map(|line| line.strip_prefix(key))?
            .trim()
            .parse()
            .ok()
    };
    if let (Some(start), Some(end)) = (offset("StartFragment:"), offset("EndFragment:"))
        && let Some(fragment) = data.get(start..end)
    {
        return String::from_utf8(fragment.to_vec()).ok();
    }
    let document = std::str::from_utf8(data.split(|byte| *byte == 0).next()?).ok()?;
    let start = document.find("<!--StartFragment-->")? + "<!--StartFragment-->".len();
    let end = document[start..].find("<!--EndFragment-->")? + start;
    Some(document[start..end].to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipboard_html_offsets_address_utf8_fragment() {
        let fragment = "<b>é❤️</b>";
        let bytes = html_clipboard_bytes(fragment);
        let payload = std::str::from_utf8(&bytes).unwrap();
        let offset = |key: &str| -> usize {
            let start = payload.find(key).unwrap() + key.len();
            payload[start..start + 10].parse().unwrap()
        };
        let start = offset("StartFragment:");
        let end = offset("EndFragment:");
        assert_eq!(&bytes[start..end], fragment.as_bytes());
        assert_eq!(offset("EndHTML:"), bytes.len() - 1);
    }

    #[test]
    fn clipboard_dib_converts_a_pixel_and_rejects_invalid_data() {
        let mut dib = vec![0u8; 44];
        dib[0..4].copy_from_slice(&40u32.to_le_bytes());
        dib[4..8].copy_from_slice(&1i32.to_le_bytes());
        dib[8..12].copy_from_slice(&1i32.to_le_bytes());
        dib[12..14].copy_from_slice(&1u16.to_le_bytes());
        dib[14..16].copy_from_slice(&24u16.to_le_bytes());
        dib[40..44].copy_from_slice(&[0, 0, 255, 0]);
        let png = clipboard_dib_to_png(&dib).expect("valid one-pixel DIB");
        let decoded = image::load_from_memory_with_format(&png, image::ImageFormat::Png)
            .unwrap()
            .to_rgba8();
        assert_eq!(decoded.get_pixel(0, 0).0, [255, 0, 0, 255]);
        assert!(clipboard_dib_to_png(b"invalid").is_err());
    }

    #[test]
    fn clipboard_payloads_use_exact_lengths_and_reject_broken_fragments() {
        let png = include_bytes!("../../web/assets/boardcraft-icon.png");
        let mut padded = png.to_vec();
        padded.extend_from_slice(&[0; 32]);
        assert_eq!(clipboard_png_length(&padded), Some(png.len()));
        assert!(clipboard_png_length(&png[..png.len() - 1]).is_none());
        assert!(clipboard_png_length(b"not a PNG").is_none());
        let prefix = "<html>é<body><!--StartFragment-->";
        let fragment = "<strong>Bold ❤️</strong> normal";
        let suffix = "<!--EndFragment--></body></html>\0";
        let template = "Version:0.9\r\nStartFragment:0000000000\r\nEndFragment:0000000000\r\n";
        let start = template.len() + prefix.len();
        let header = format!(
            "Version:0.9\r\nStartFragment:{start:010}\r\nEndFragment:{:010}\r\n",
            start + fragment.len()
        );
        let payload = format!("{header}{prefix}{fragment}{suffix}");
        assert_eq!(
            clipboard_html_fragment(payload.as_bytes()).as_deref(),
            Some(fragment)
        );
        assert_eq!(
            clipboard_html_fragment(format!("{prefix}{fragment}{suffix}").as_bytes()).as_deref(),
            Some(fragment)
        );
        assert!(
            clipboard_html_fragment(
                b"StartFragment:99999\r\nEndFragment:999999\r\n<html>missing markers"
            )
            .is_none()
        );
        assert!(clipboard_html_fragment(b"StartFragment:9\r\nEndFragment:2\r\n").is_none());
    }
}

//! Windows file-dialog adapter. Product validation remains in the shared UI.
use boardcraft_ui::session::{FilePickFuture, FilePickOptions, native_selected_files};
use std::{ffi::c_void, os::windows::ffi::OsStringExt, path::PathBuf, ptr};

pub(super) fn pick(options: FilePickOptions, cx: &mut gpui_kit::App) -> FilePickFuture {
    let webp = options.accepted_mime_types == ["image/png", "image/jpeg", "image/webp"];
    if options.multiple || (!webp && options.accepted_mime_types != ["image/png", "image/jpeg"]) {
        return boardcraft_ui::session::native_file_picker(options, cx);
    }
    // Capture the invoking window while still inside the activation gesture.
    // The native modal loop runs away from GPUI's event thread, like its normal
    // path picker, so the owner continues processing Windows messages.
    let owner = unsafe { GetActiveWindow() } as usize;
    if owner == 0 {
        return Box::pin(async { Err(FAILED.to_owned()) });
    }
    let selection = cx.background_executor().spawn(async move {
        // A reused GPUI worker can already have an MTA apartment. Give
        // the Common Item dialog a fresh STA without changing that worker.
        std::thread::Builder::new()
            .name("boardcraft-image-picker".into())
            .spawn(move || image_path(owner, webp))
            .map_err(|_| FAILED.to_owned())?
            .join()
            .map_err(|_| "File selection was interrupted.".to_owned())?
    });
    let app = cx.to_async();
    Box::pin(async move {
        let Some(path) = selection.await? else {
            return Ok(None);
        };
        app.update(|cx| native_selected_files(vec![path], cx)).await
    })
}

const FAILED: &str = "Could not open the file picker.";

fn image_path(owner: usize, webp: bool) -> Result<Option<PathBuf>, String> {
    // The background worker has its own COM apartment for the native dialog.
    // Every successful CoInitializeEx call, including S_FALSE, is balanced.
    check(unsafe { CoInitializeEx(ptr::null_mut(), 2) })?;
    let _apartment = Apartment;
    let mut dialog = ptr::null_mut();
    check(unsafe {
        CoCreateInstance(
            &FILE_OPEN_DIALOG,
            ptr::null_mut(),
            1,
            &I_FILE_OPEN_DIALOG,
            &mut dialog,
        )
    })?;
    if dialog.is_null() {
        return Err(FAILED.to_owned());
    }
    let dialog = ComObject(dialog);
    // These vtables are the documented IFileDialog and IShellItem ABI. Only
    // methods used by this single-file OS adapter are typed here.
    let methods = unsafe { dialog.vtable::<FileDialogVtable>() };
    let (name, patterns) = if webp {
        (
            "PNG, JPEG or WebP images",
            "*.png;*.jpg;*.jpeg;*.jpe;*.jfif;*.webp",
        )
    } else {
        ("PNG or JPEG images", "*.png;*.jpg;*.jpeg;*.jpe;*.jfif")
    };
    let name: Vec<u16> = name.encode_utf16().chain([0]).collect();
    let patterns: Vec<u16> = patterns.encode_utf16().chain([0]).collect();
    let filter = FilterSpec {
        name: name.as_ptr(),
        patterns: patterns.as_ptr(),
    };
    check(unsafe { (methods.set_file_types)(dialog.0, 1, &filter) })?;
    // FOS_FILEMUSTEXIST | FOS_PATHMUSTEXIST | FOS_FORCEFILESYSTEM.
    check(unsafe { (methods.set_options)(dialog.0, 0x1000 | 0x800 | 0x40) })?;
    let shown = unsafe { (methods.show)(dialog.0, owner as *mut c_void) };
    if shown as u32 == 0x800704c7 {
        return Ok(None); // HRESULT_FROM_WIN32(ERROR_CANCELLED).
    }
    check(shown)?;
    let mut item = ptr::null_mut();
    check(unsafe { (methods.get_result)(dialog.0, &mut item) })?;
    if item.is_null() {
        return Err("The file name could not be read.".into());
    }
    let item = ComObject(item);
    let methods = unsafe { item.vtable::<ShellItemVtable>() };
    let mut path = ptr::null_mut();
    // SIGDN_FILESYSPATH returns a COM-allocated UTF-16 path, not a display label.
    check(unsafe { (methods.get_display_name)(item.0, 0x80058000, &mut path) })?;
    if path.is_null() {
        return Err("The file name could not be read.".into());
    }
    let path = TaskString(path);
    let mut length = 0;
    // GetDisplayName guarantees a NUL-terminated string until CoTaskMemFree.
    unsafe {
        while *path.0.add(length) != 0 {
            length += 1;
        }
    }
    let path = std::ffi::OsString::from_wide(unsafe { std::slice::from_raw_parts(path.0, length) });
    Ok(Some(PathBuf::from(path)))
}

fn check(result: i32) -> Result<(), String> {
    if result < 0 {
        Err(FAILED.to_owned())
    } else {
        Ok(())
    }
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

struct ComObject(*mut c_void);
impl ComObject {
    unsafe fn vtable<T>(&self) -> &T {
        unsafe { &**(self.0.cast::<*const T>()) }
    }
}
impl Drop for ComObject {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { (self.vtable::<UnknownVtable>().release)(self.0) };
        }
    }
}

struct TaskString(*mut u16);
impl Drop for TaskString {
    fn drop(&mut self) {
        unsafe { CoTaskMemFree(self.0.cast()) };
    }
}

#[repr(C)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}
const FILE_OPEN_DIALOG: Guid = Guid {
    data1: 0xdc1c5a9c,
    data2: 0xe88a,
    data3: 0x4dde,
    data4: [0xa5, 0xa1, 0x60, 0xf8, 0x2a, 0x20, 0xae, 0xf7],
};
const I_FILE_OPEN_DIALOG: Guid = Guid {
    data1: 0xd57c7288,
    data2: 0xd4ad,
    data3: 0x4768,
    data4: [0xbe, 0x02, 0x9d, 0x96, 0x95, 0x32, 0xd9, 0x60],
};

#[repr(C)]
struct UnknownVtable {
    _query_interface: usize,
    _add_ref: usize,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
}
#[repr(C)]
struct FileDialogVtable {
    unknown: UnknownVtable,
    show: unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32,
    set_file_types: unsafe extern "system" fn(*mut c_void, u32, *const FilterSpec) -> i32,
    _type_index_and_events: [usize; 4],
    set_options: unsafe extern "system" fn(*mut c_void, u32) -> i32,
    _folders_and_labels: [usize; 10],
    get_result: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32,
}
#[repr(C)]
struct ShellItemVtable {
    unknown: UnknownVtable,
    _binding_and_parent: [usize; 2],
    get_display_name: unsafe extern "system" fn(*mut c_void, u32, *mut *mut u16) -> i32,
}
#[repr(C)]
struct FilterSpec {
    name: *const u16,
    patterns: *const u16,
}

#[link(name = "ole32")]
unsafe extern "system" {
    fn CoInitializeEx(reserved: *mut c_void, mode: u32) -> i32;
    fn CoUninitialize();
    fn CoCreateInstance(
        class: *const Guid,
        outer: *mut c_void,
        context: u32,
        interface: *const Guid,
        object: *mut *mut c_void,
    ) -> i32;
    fn CoTaskMemFree(memory: *mut c_void);
}
#[link(name = "user32")]
unsafe extern "system" {
    fn GetActiveWindow() -> *mut c_void;
}

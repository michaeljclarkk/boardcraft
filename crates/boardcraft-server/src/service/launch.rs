//! Keep the setup capability out of MSI properties, logs and the elevation command.
//! Only the short-lived broker needs permission to read the service configuration.
use super::{Config, DotEnv, Host, URL_SAFE_NO_PAD};
use base64::Engine;
use std::{env, fs, net::SocketAddrV4, os::windows::ffi::OsStrExt, path::PathBuf, ptr::null_mut};
use windows_sys::{
    Win32::{
        Foundation::{CloseHandle, WAIT_OBJECT_0},
        System::Threading::{GetExitCodeProcess, WaitForSingleObject},
        UI::{
            Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW, ShellExecuteW},
            WindowsAndMessaging::{MB_ICONERROR, MessageBoxW, SW_SHOWNORMAL},
        },
    },
    core::w,
};

const OPEN: u32 = 1 << 16;
const SETUP: u32 = 2 << 16;

pub fn authorize(encoded: &str) -> Result<(), String> {
    let digest: [u8; 32] = URL_SAFE_NO_PAD
        .decode(encoded)
        .ok()
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or("invalid setup request")?;
    let root =
        PathBuf::from(env::var_os("ProgramData").ok_or("missing ProgramData")?).join("Boardcraft");
    env::set_current_dir(&root).map_err(|_| "cannot access service folder")?;
    let settings = DotEnv::load().0;
    let bind: SocketAddrV4 = settings
        .get("BOARDCRAFT_BIND")
        .map_or(crate::DEFAULT_BIND, String::as_str)
        .parse()
        .map_err(|_| "invalid service address")?;
    if !bind.ip().is_unspecified() && *bind.ip() != std::net::Ipv4Addr::LOCALHOST {
        return Err("setup requires the loopback listener".into());
    }
    let config = if let Some(url) = settings.get("BOARDCRAFT_DATABASE_URL") {
        url.parse::<Config>().map_err(|_| "invalid database URL")?
    } else {
        let password = fs::read_to_string(root.join("boardcraft.key"))
            .map_err(|_| "cannot read service configuration")?;
        super::application_config(55439, &password)
    };
    let pending = Host::authorize_setup(&config, &digest, || Ok(()))?;
    // Return only the listener port and whether to include the fragment.
    let mode = if pending { SETUP } else { OPEN };
    std::process::exit((mode | u32::from(bind.port())) as i32)
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

pub fn open_setup() -> Result<(), String> {
    if let Err(message) = launch() {
        // SAFETY: the null-terminated buffers live through the synchronous call.
        unsafe {
            MessageBoxW(
                null_mut(),
                wide(message).as_ptr(),
                w!("Boardcraft"),
                MB_ICONERROR,
            );
        }
        return Err(message.into());
    }
    Ok(())
}

fn launch() -> Result<(), &'static str> {
    let secret = Host::random_password().map_err(|_| "Cannot generate setup link.")?;
    let exe: Vec<_> = env::current_exe()
        .map_err(|_| "Cannot locate Boardcraft.")?
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect();
    let args = wide(&format!(
        "authorize-setup {}",
        URL_SAFE_NO_PAD.encode(Host::setup_digest(&secret))
    ));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("runas"),
        lpFile: exe.as_ptr(),
        lpParameters: args.as_ptr(),
        ..Default::default()
    };
    let mut code = 0;
    // SAFETY: application and argument buffers are live and NUL-terminated.
    // The process handle belongs to this caller and is closed exactly once.
    unsafe {
        if ShellExecuteExW(&mut info) == 0 || info.hProcess.is_null() {
            return Err(
                "Administrator approval is required. Open Boardcraft - Finish setup to try again.",
            );
        }
        if WaitForSingleObject(info.hProcess, 30000) == WAIT_OBJECT_0 {
            GetExitCodeProcess(info.hProcess, &mut code);
        }
        CloseHandle(info.hProcess);
    }
    let mut url = format!("http://127.0.0.1:{}/web/", code as u16);
    match code & 0xffff0000 {
        SETUP => url.push_str(&format!("#setup={secret}")),
        OPEN => (),
        _ => {
            return Err(
                "Check that the Boardcraft service is running on this PC, then open Finish setup again.",
            );
        }
    }
    // SAFETY: pass a fixed loopback URL directly to the Windows URL handler.
    let result = unsafe {
        ShellExecuteW(
            null_mut(),
            w!("open"),
            wide(&url).as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if result as isize <= 32 {
        return Err("Choose a default browser and reopen Finish setup.");
    }
    Ok(())
}

use boardcraft_client::ServerAddress;
use gpui_kit::{AssetSource, Result, SharedString, application, assets, init};
use std::path::PathBuf;
use uuid::Uuid;

#[cfg(windows)]
mod cli;
#[cfg(windows)]
mod clipboard;
mod connected;
mod draft_paths;
#[cfg(windows)]
mod file_picker;
mod file_saver;

assets::icon_assets!(
    MainTableIcons,
    [
        Archive,
        Trash,
        Copy,
        ArrowRight,
        ArrowRightLeft,
        Clock,
        Keyboard,
        File,
        Paperclip,
        Download,
        Close,
        Settings2,
        Search,
        ListFilter,
        Calendar,
        ChartPie,
        ListOrdered,
        Plus,
        Check,
        Asterisk,
        User,
        ChevronDown,
        ChevronLeft,
        ChevronRight,
        ChevronsUpDown,
        ArrowUp,
        ArrowDown,
        ExternalLink,
        Star,
        StarFill,
        Palette,
        Globe,
        Map,
        FileText,
        Box,
        Cake,
        Inbox,
        Key,
        Lock,
        LogOut,
        Mail,
        Ban,
        CircleMinus,
        CirclePlus,
        Cloud,
        Coffee,
        Heart,
        House,
        Monitor,
        Bell,
        MapPin,
        MessageCircle,
        MessageSquare,
        Ellipsis,
        ThumbsUp,
        Moon,
        PanelsTopLeft,
        Settings,
        Smartphone,
        Activity,
        Unplug,
        Rows3,
        SquareCheck,
        Hash,
        SquareKanban,
        Zap,
        Tag,
        Funnel,
        RefreshCw,
        X,
        Sparkles,
        UserRound,
        Users
    ]
);

struct DesktopAssets;

impl AssetSource for DesktopAssets {
    fn load(&self, path: &str) -> Result<Option<std::borrow::Cow<'static, [u8]>>> {
        if let Some(bytes) = MainTableIcons.load(path)? {
            return Ok(Some(bytes));
        }
        assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = assets::Assets.list(path)?;
        paths.extend(MainTableIcons.list(path)?);
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}

const DEFAULT_SERVER: &str = "http://127.0.0.1:5085";

fn stored_server_path() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|root| {
        PathBuf::from(root)
            .join(boardcraft_ui::DATA_DIRECTORY)
            .join("server-url.txt")
    })
}

/// The server most recently accepted in the window's connection entry.
pub(crate) fn stored_server() -> Option<ServerAddress> {
    let path = stored_server_path()?;
    let value = std::fs::read_to_string(path).ok()?;
    ServerAddress::parse_input(value.trim()).ok()
}

pub(crate) fn remember_server(address: ServerAddress) {
    let Some(path) = stored_server_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(path, address.origin());
}

/// Parse the desktop server contract: `http://host:port` (or bare `host:port`),
/// or a loopback port for the existing `connect <port>` form.
fn parse_address(value: &str) -> Option<ServerAddress> {
    let value = value.trim();
    if let Ok(port) = value.parse::<u16>() {
        return (port != 0).then(|| ServerAddress::loopback(port));
    }
    if value.contains("://") {
        ServerAddress::parse_input(value).ok()
    } else {
        ServerAddress::parse_input(&format!("http://{value}")).ok()
    }
}

fn configured_server() -> Option<ServerAddress> {
    match std::env::var("BOARDCRAFT_SERVER") {
        Ok(value) => parse_address(&value),
        Err(_) => stored_server().or_else(|| parse_address(DEFAULT_SERVER)),
    }
}

fn usage() -> ! {
    eprintln!(
        "Usage: boardcraft [<board-uuid> | connect <http://host:port|host:port|loopback-port> <board-uuid> | browse <http://host:port|host:port|loopback-port>]\
         \nNo arguments browse the remembered server (default {DEFAULT_SERVER}). Bare UUIDs use BOARDCRAFT_SERVER when set."
    );
    std::process::exit(2);
}

fn parse_board(value: &str) -> Uuid {
    value
        .parse()
        .ok()
        .filter(|id: &Uuid| !id.is_nil())
        .unwrap_or_else(|| usage())
}

fn main() {
    let mut args = std::env::args().skip(1).peekable();
    #[cfg(windows)]
    if args.peek().is_some_and(|first| {
        !matches!(first.as_str(), "browse" | "connect") && Uuid::parse_str(first).is_err()
    }) {
        cli::run(args.collect())
    }
    let launch = match args.next().as_deref() {
        Some("connect") => {
            let address =
                parse_address(&args.next().unwrap_or_else(|| usage())).unwrap_or_else(|| usage());
            let board = parse_board(&args.next().unwrap_or_else(|| usage()));
            if args.next().is_some() {
                usage();
            }
            (address, Some(board))
        }
        Some("browse") => {
            let address =
                parse_address(&args.next().unwrap_or_else(|| usage())).unwrap_or_else(|| usage());
            if args.next().is_some() {
                usage();
            }
            (address, None)
        }
        Some(value) => {
            let board = parse_board(value);
            let address = configured_server().unwrap_or_else(|| usage());
            if args.next().is_some() {
                usage();
            }
            (address, Some(board))
        }
        None => (configured_server().unwrap_or_else(|| usage()), None),
    };

    #[cfg(windows)]
    {
        // PowerShell waits for console executables. Detach only for GUI launches.
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn FreeConsole() -> i32;
        }
        unsafe {
            FreeConsole();
        }
        if let Err(e) = cli::start() {
            eprintln!("Desktop CLI unavailable: {e}");
        }
    }
    application().with_assets(DesktopAssets).run(move |cx| {
        init(cx);
        boardcraft_ui::apply_board_theme(None, cx);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        connected::open(launch.0, launch.1, cx);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    #[test]
    fn accepts_server_origin_and_address_forms() {
        let expected = ServerAddress::new(Ipv4Addr::LOCALHOST, 5085).unwrap();
        assert_eq!(parse_address("http://127.0.0.1:5085"), Some(expected));
        assert_eq!(parse_address("127.0.0.1:5085"), Some(expected));
        assert_eq!(parse_address("5085"), Some(expected));
    }

    #[test]
    fn rejects_invalid_or_unsafe_server_forms() {
        assert_eq!(parse_address("https://127.0.0.1:5085"), None);
        assert_eq!(parse_address("0.0.0.0:5085"), None);
        assert_eq!(parse_address("127.0.0.1:0"), None);
        assert_eq!(parse_address("-bad.example:5085"), None);
    }
}

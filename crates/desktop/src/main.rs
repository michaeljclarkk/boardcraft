use boardcraft_mobile_edit_client::ServerAddress;
use gpui_kit::{AssetSource, Result, SharedString, application, assets, init};
use std::net::Ipv4Addr;
use uuid::Uuid;

mod connected;
#[cfg(windows)]
mod file_picker;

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

/// Parse the desktop server contract: `http://IPv4:port`, `IPv4:port`, or a
/// loopback port for the historical `connect <port>` form.
fn parse_address(value: &str) -> Option<ServerAddress> {
    let value = value
        .strip_prefix("http://")
        .unwrap_or(value)
        .trim_end_matches('/');
    if let Some((host, port)) = value.rsplit_once(':') {
        let host = host.parse::<Ipv4Addr>().ok()?;
        let port = port.parse::<u16>().ok().filter(|port| *port != 0)?;
        return ServerAddress::new(host, port).ok();
    }
    value
        .parse::<u16>()
        .ok()
        .filter(|port| *port != 0)
        .map(ServerAddress::loopback)
}

fn configured_server() -> Option<ServerAddress> {
    let value = std::env::var("BOARDCRAFT_SERVER").unwrap_or_else(|_| DEFAULT_SERVER.to_owned());
    parse_address(&value)
}

fn usage() -> ! {
    eprintln!(
        "Usage: boardcraft-desktop <board-uuid> | connect <http://IPv4:port|IPv4:port|loopback-port> <board-uuid> | browse <http://IPv4:port|IPv4:port|loopback-port>\
         \nBare UUIDs use BOARDCRAFT_SERVER (default {DEFAULT_SERVER}); it accepts http://IPv4:port or IPv4:port."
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
    #[cfg(windows)]
    gpui_windows::enable_frame_timing_titles();

    let mut args = std::env::args().skip(1);
    let first = args.next().unwrap_or_else(|| usage());
    let launch = match first.as_str() {
        "connect" => {
            let address =
                parse_address(&args.next().unwrap_or_else(|| usage())).unwrap_or_else(|| usage());
            let board = parse_board(&args.next().unwrap_or_else(|| usage()));
            if args.next().is_some() {
                usage();
            }
            (address, Some(board))
        }
        "browse" => {
            let address =
                parse_address(&args.next().unwrap_or_else(|| usage())).unwrap_or_else(|| usage());
            if args.next().is_some() {
                usage();
            }
            (address, None)
        }
        value => {
            let board = parse_board(value);
            let address = configured_server().unwrap_or_else(|| usage());
            if args.next().is_some() {
                usage();
            }
            (address, Some(board))
        }
    };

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
        assert_eq!(parse_address("server.example:5085"), None);
    }
}

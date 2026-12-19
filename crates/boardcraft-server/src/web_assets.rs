//! A bounded snapshot of an explicitly supplied Trunk output directory. No
//! arbitrary paths, symlinks, source files or credentials can be requested.
use std::{
    collections::HashMap,
    io::{Cursor, Read},
    path::Path,
    sync::Arc,
};

use boardcraft_client::MY_WORK_WEB_PATH;
use tiny_http::{Header, Method, Request, Response};

const MAX_BUNDLE: u64 = 256 * 1024 * 1024;
const MAX_FILES: usize = 256;

pub(super) struct Assets(HashMap<String, (String, Arc<[u8]>)>);

impl Assets {
    pub(super) fn load(dist: &Path) -> Result<Self, &'static str> {
        let root = dist.canonicalize().map_err(|_| "web bundle unavailable")?;
        let mut assets = Self(HashMap::new());
        let mut remaining = MAX_BUNDLE;
        assets.read_directory(&root, &root, &mut remaining)?;
        if !assets.0.contains_key("/web/index.html")
            || !assets.0.keys().any(|key| key.ends_with(".wasm"))
            || !assets.0.keys().any(|key| key.ends_with(".js"))
        {
            return Err("expected a Trunk-built web bundle");
        }
        Ok(assets)
    }

    fn read_directory(
        &mut self,
        root: &Path,
        directory: &Path,
        remaining: &mut u64,
    ) -> Result<(), &'static str> {
        for entry in std::fs::read_dir(directory).map_err(|_| "web bundle unreadable")? {
            let entry = entry.map_err(|_| "web bundle unreadable")?;
            let kind = entry.file_type().map_err(|_| "web bundle unreadable")?;
            if kind.is_symlink() {
                return Err("web bundle must not contain symlinks");
            }
            let path = entry.path();
            let relative = path
                .strip_prefix(root)
                .map_err(|_| "invalid web bundle path")?;
            if relative.components().count() > 8 {
                return Err("web bundle directory too deep");
            }
            if relative == Path::new(".trunk-lock") {
                continue;
            }
            if kind.is_dir() {
                self.read_directory(root, &path, remaining)?;
                continue;
            }
            let mime = match path.extension().and_then(|value| value.to_str()) {
                Some("html") if relative == Path::new("index.html") => "text/html; charset=utf-8",
                Some("js") => "text/javascript; charset=utf-8",
                Some("wasm") => "application/wasm",
                Some("txt") if relative == Path::new("LICENSE.txt") => "text/plain; charset=utf-8",
                Some("png") if relative == Path::new("boardcraft-icon.png") => "image/png",
                _ => return Err("unexpected web bundle file"),
            };
            if !kind.is_file() || self.0.len() >= MAX_FILES {
                return Err("web bundle file limit exceeded");
            }
            let length = entry.metadata().map_err(|_| "web bundle unreadable")?.len();
            *remaining = remaining
                .checked_sub(length)
                .ok_or("web bundle size limit exceeded")?;
            let mut bytes = Vec::new();
            std::fs::File::open(&path)
                .map_err(|_| "web bundle unreadable")?
                .take(length + 1)
                .read_to_end(&mut bytes)
                .map_err(|_| "web bundle unreadable")?;
            if bytes.len() as u64 != length {
                return Err("web bundle changed during load");
            }
            let key = format!("/web/{}", relative.to_string_lossy().replace('\\', "/"));
            self.0.insert(key, (mime.into(), bytes.into()));
        }
        Ok(())
    }

    pub(super) fn response(&self, request: &Request) -> Option<Response<Cursor<Arc<[u8]>>>> {
        if request.method() != &Method::Get {
            return None;
        }
        let path = request.url().split('?').next()?;
        if path == "/" {
            let mut response = Response::new(
                302.into(),
                vec![],
                Cursor::new(Arc::<[u8]>::from(&b""[..])),
                Some(0),
                None,
            );
            for (name, value) in [
                ("Location", "/web/"),
                ("Cache-Control", "no-store"),
                ("X-Content-Type-Options", "nosniff"),
            ] {
                response
                    .add_header(Header::from_bytes(name, value).expect("static response header"));
            }
            return Some(response);
        }
        let path = if path == "/web/" || is_app_route(path) {
            "/web/index.html"
        } else {
            path
        };
        let (mime, bytes) = self.0.get(path)?;
        let mut response = Response::new(
            200.into(),
            vec![],
            Cursor::new(bytes.clone()),
            Some(bytes.len()),
            None,
        );
        for (name, value) in [
            ("Content-Type", mime.as_str()),
            ("Cache-Control", "no-store"),
            ("X-Content-Type-Options", "nosniff"),
            ("Cross-Origin-Opener-Policy", "same-origin"),
            ("Cross-Origin-Embedder-Policy", "require-corp"),
            ("Cross-Origin-Resource-Policy", "same-origin"),
            // Inline script is Trunk's generated module bootstrap only. No
            // application logic or user-provided content is in this page.
            (
                "Content-Security-Policy",
                "default-src 'none'; script-src 'self' 'unsafe-inline' 'wasm-unsafe-eval'; style-src 'unsafe-inline'; connect-src 'self'; img-src 'self' blob:; worker-src 'self' blob:; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
            ),
        ] {
            response.add_header(Header::from_bytes(name, value).expect("static response header"));
        }
        Some(response)
    }
}

/// Shared destinations are served the app shell so a reload or cold link can
/// reach the wasm client.
fn is_app_route(path: &str) -> bool {
    if path == MY_WORK_WEB_PATH
        || matches!(
            path,
            "/web/search" | "/web/chats" | "/web/notifications" | "/web/dont-miss"
        )
    {
        return true;
    }
    let valid = |segment: &str| {
        uuid::Uuid::parse_str(segment)
            .is_ok_and(|id| !id.is_nil() && id.to_string().eq_ignore_ascii_case(segment))
    };
    if path == "/web/admin/security/sessions"
        || path == "/web/admin/permissions/overview"
        || path == "/web/admin/directory/board-ownership"
        || matches!(
            path,
            "/web/settings"
                | "/web/settings/"
                | "/web/settings/profile"
                | "/web/settings/users"
                | "/web/settings/schedule"
                | "/web/settings/working-status"
                | "/web/settings/notifications"
                | "/web/settings/language-region"
                | "/web/settings/sidekick"
                | "/web/settings/password"
                | "/web/settings/sessions"
                | "/web/settings/api-keys"
        )
        || path
            .strip_prefix("/web/workspaces/")
            .is_some_and(|s| valid(s.strip_suffix("/home").unwrap_or(s)))
        || path == "/web/admin/directory/users"
        || path == "/web/teams"
        || path.strip_prefix("/web/notifications/").is_some_and(valid)
        || path.strip_prefix("/web/teams/").is_some_and(valid)
    {
        return true;
    }
    if let Some(id) = path.strip_prefix("/web/chats/workspaces/") {
        return valid(id);
    }
    let Some(rest) = path.strip_prefix("/web/boards/") else {
        return false;
    };
    let mut parts = rest.split('/');
    if !parts.next().is_some_and(valid) {
        return false;
    }
    match (
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
    ) {
        (None, None, None, None, None, None, None) => true,
        (Some("views"), Some(view), None, None, None, None, None) => valid(view),
        (Some("pulses"), Some(item), None, None, None, None, None) => valid(item),
        (Some("views"), Some(view), Some("pulses"), Some(item), None, None, None) => {
            valid(view) && valid(item)
        }
        (Some("pulses"), Some(item), Some("updates"), Some(post), None, None, None) => {
            valid(item) && valid(post)
        }
        (
            Some("views"),
            Some(view),
            Some("pulses"),
            Some(item),
            Some("updates"),
            Some(post),
            None,
        ) => valid(view) && valid(item) && valid(post),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::{Assets, is_app_route};
    use uuid::Uuid;

    #[test]
    fn board_view_and_my_work_routes_are_served_the_app_shell() {
        let board = Uuid::from_u128(201);
        let view = Uuid::from_u128(301);
        let item = Uuid::from_u128(401);
        assert!(is_app_route(&format!("/web/boards/{board}")));
        assert!(is_app_route(&format!("/web/boards/{board}/views/{view}")));
        assert!(is_app_route(&format!("/web/notifications/{item}")));
        assert!(!is_app_route("/web/notifications/invalid"));
        assert!(is_app_route(&format!("/web/boards/{board}/pulses/{item}")));
        assert!(is_app_route(&format!(
            "/web/boards/{board}/views/{view}/pulses/{item}"
        )));
        assert!(is_app_route("/web/my-work"));
        assert!(is_app_route("/web/search"));
        assert!(!is_app_route("/web/search/extra"));
        assert!(is_app_route("/web/admin/directory/board-ownership"));
        assert!(!is_app_route("/web/admin/directory/board-ownership/extra"));
        assert!(!is_app_route("/web/my-work/extra"));
        assert!(!is_app_route("/web/boards/not-a-uuid"));
        assert!(!is_app_route(&format!(
            "/web/boards/{board}/views/not-a-uuid"
        )));
        assert!(!is_app_route(&format!(
            "/web/boards/{board}/views/{view}/extra"
        )));
        assert!(!is_app_route(&format!("/web/boards/{board}/views")));
        assert!(!is_app_route(&format!(
            "/web/boards/{board}/pulses/{}",
            Uuid::nil()
        )));
        assert!(!is_app_route(&format!(
            "/web/boards/{board}/views/{view}/pulses/{item}/extra"
        )));
    }

    #[test]
    fn linked_update_cold_routes_match_the_shared_browser_destination() {
        let board = Uuid::from_u128(0xabcd);
        let view = Uuid::from_u128(0xbcde);
        let item = Uuid::from_u128(0xcdef);
        let post = Uuid::from_u128(0xdef0);
        for path in [
            format!("/web/boards/{board}/pulses/{item}/updates/{post}"),
            format!("/web/boards/{board}/views/{view}/pulses/{item}/updates/{post}"),
            format!(
                "/web/boards/{}/views/{}/pulses/{}/updates/{}",
                board.to_string().to_uppercase(),
                view.to_string().to_uppercase(),
                item.to_string().to_uppercase(),
                post.to_string().to_uppercase(),
            ),
        ] {
            assert!(is_app_route(&path), "{path}");
        }
        for invalid in ["not-an-id".to_owned(), Uuid::nil().to_string()] {
            for path in [
                format!("/web/boards/{board}/pulses/{item}/updates/{invalid}"),
                format!("/web/boards/{board}/views/{invalid}/pulses/{item}/updates/{post}"),
                format!("/web/boards/{board}/views/{view}/pulses/{invalid}/updates/{post}"),
            ] {
                assert!(!is_app_route(&path), "{path}");
            }
        }
        for suffix in ["", "/", "/extra", "/extra/more"] {
            let path = if suffix.is_empty() {
                format!("/web/boards/{board}/pulses/{item}/updates")
            } else {
                format!("/web/boards/{board}/pulses/{item}/updates/{post}{suffix}")
            };
            assert!(!is_app_route(&path), "{path}");
        }
    }

    #[test]
    fn bundle_snapshot_cannot_serve_later_filesystem_edits() {
        let directory = tempfile::tempdir().unwrap();
        for (name, bytes) in [
            ("index.html", "Review"),
            ("shell.js", ""),
            ("shell.wasm", ""),
            (".trunk-lock", ""),
        ] {
            std::fs::write(directory.path().join(name), bytes).unwrap();
        }
        let assets = Assets::load(directory.path()).unwrap();
        std::fs::write(directory.path().join("index.html"), "Ink").unwrap();
        std::fs::write(directory.path().join("credentials.json"), "Quartz").unwrap();
        assert_eq!(assets.0["/web/index.html"].1.as_ref(), b"Review");
        assert!(!assets.0.contains_key("/web/credentials.json"));
        assert!(Assets::load(directory.path()).is_err());
    }
}

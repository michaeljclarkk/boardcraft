//! Receive signed item mail on the application host only. No relay or outbound delivery.
use crate::realtime::Hub;
use base64::{Engine, engine::general_purpose::STANDARD};
use boardcraft_board::{
    BoardId, ItemId,
    store::{
        self,
        conversations::{self as posts, ConversationError},
    },
};
use mail_parser::{MessageParser, MimeHeaders};
use postgres::{Config, NoTls, Transaction};
use ring::hmac;
use rustls::{
    ServerConfig, ServerConnection, StreamOwned,
    pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
};
use sha2::{Digest, Sha256};
use std::{
    env,
    io::{self, BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use uuid::Uuid;

const MAX: usize = 5 * 1024 * 1024;
pub(crate) struct Addresses {
    domain: String,
    key: hmac::Key,
}
impl Addresses {
    pub(crate) fn address(&self, item: Uuid) -> String {
        let payload = item.simple();
        let signed = hmac::sign(
            &self.key,
            format!("item-mail-v2\n{}\n{payload}", self.domain).as_bytes(),
        );
        let tag = u128::from_be_bytes(signed.as_ref()[..16].try_into().unwrap());
        format!("{payload}{tag:032x}@{}", self.domain)
    }
    fn resolve(&self, address: &str) -> Option<Uuid> {
        let normalized = address.to_ascii_lowercase();
        let item = Uuid::parse_str(normalized.get(..32)?).ok()?;
        let expected = self.address(item);
        // Compare keyed digests without disclosing a matching tag prefix.
        let mac = hmac::sign(&self.key, expected.as_bytes());
        hmac::verify(&self.key, normalized.as_bytes(), mac.as_ref()).ok()?;
        Some(item)
    }
}

pub(crate) struct Listener(Arc<AtomicBool>, Option<thread::JoinHandle<()>>);
impl Drop for Listener {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
        if let Some(worker) = self.1.take() {
            worker.thread().unpark();
            let _ = worker.join();
        }
    }
}

impl Addresses {
    pub(crate) fn configured() -> Result<Option<(SocketAddr, Self)>, &'static str> {
        let Ok(bind) = env::var("BOARDCRAFT_SMTP_BIND") else {
            return Ok(None);
        };
        let bind: SocketAddr = bind.parse().map_err(|_| "invalid SMTP listener address")?;
        let domain = env::var("BOARDCRAFT_SMTP_DOMAIN")
            .unwrap_or_else(|_| match bind.ip() {
                std::net::IpAddr::V4(ip) => format!("[{ip}]"),
                std::net::IpAddr::V6(ip) => format!("[IPv6:{ip}]"),
            })
            .to_ascii_lowercase();
        if domain.len() > 188
            || !domain.contains(['.', ':'])
            || !domain
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-[]:".contains(&b))
            || (bind.ip().is_unspecified() && domain.starts_with('['))
        {
            return Err("invalid SMTP domain");
        }
        let key = STANDARD
            .decode(
                env::var("BOARDCRAFT_SMTP_SIGNING_KEY")
                    .unwrap_or_default()
                    .trim(),
            )
            .map_err(|_| "invalid SMTP signing key")?;
        if key.len() < 32 {
            return Err("SMTP signing key must contain at least 32 bytes");
        }
        Ok(Some((
            bind,
            Self {
                domain,
                key: hmac::Key::new(hmac::HMAC_SHA256, &key),
            },
        )))
    }
}
impl Listener {
    pub(crate) fn start(db: &Config, hub: &mut Hub) -> Result<Option<Self>, &'static str> {
        let Some((bind, addresses)) = Addresses::configured()? else {
            return Ok(None);
        };
        let certificates = CertificateDer::pem_file_iter(
            env::var("BOARDCRAFT_SMTP_CERT").map_err(|_| "missing SMTP certificate")?,
        )
        .map_err(|_| "cannot open SMTP certificate")?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| "invalid SMTP certificate")?;
        let private = PrivateKeyDer::from_pem_file(
            env::var("BOARDCRAFT_SMTP_KEY").map_err(|_| "missing SMTP key")?,
        )
        .map_err(|_| "invalid SMTP private key")?;
        let tls = Arc::new(
            ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
                .with_safe_default_protocol_versions()
                .map_err(|_| "invalid SMTP TLS configuration")?
                .with_no_client_auth()
                .with_single_cert(certificates, private)
                .map_err(|_| "invalid SMTP certificate pair")?,
        );
        let listener = TcpListener::bind(bind).map_err(|_| "SMTP bind failed")?;
        listener
            .set_nonblocking(true)
            .map_err(|_| "SMTP listener setup failed")?;
        eprintln!(
            "Inbound email listening on {}",
            listener
                .local_addr()
                .map_err(|_| "SMTP listener unavailable")?
        );
        let addresses = Arc::new(addresses);
        hub.mail = Some(addresses.clone());
        let db = db.clone();
        let hub = hub.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = stop.clone();
        let worker = thread::spawn(move || {
            let mut clients: Vec<thread::JoinHandle<()>> = Vec::new();
            while !stopping.load(Ordering::Acquire) {
                clients.retain(|c| !c.is_finished());
                match listener.accept() {
                    Ok((socket, _)) if clients.len() < 12 => {
                        let (db, hub, tls, addresses) =
                            (db.clone(), hub.clone(), tls.clone(), addresses.clone());
                        clients.push(thread::spawn(move || {
                            let timeout = Some(Duration::from_secs(30));
                            // Winsock inherits the listener's nonblocking mode on accept.
                            if socket.set_nonblocking(false).is_ok()
                                && socket.set_read_timeout(timeout).is_ok()
                                && socket.set_write_timeout(timeout).is_ok()
                            {
                                if let Err(error) = session(socket, &addresses, tls, &db, &hub) {
                                    eprintln!("SMTP connection ended with {:?}", error.kind());
                                }
                            }
                        }));
                    }
                    Ok((mut socket, _)) => {
                        let _ = socket.write_all(b"421 Busy\r\n");
                    }
                    Err(_) => thread::park_timeout(Duration::from_millis(100)),
                }
            }
            for client in clients {
                let _ = client.join();
            }
        });
        Ok(Some(Self(stop, Some(worker))))
    }
}

fn line(reader: &mut impl BufRead, deadline: Instant) -> io::Result<Vec<u8>> {
    if Instant::now() > deadline {
        return Err(io::ErrorKind::TimedOut.into());
    }
    let mut buf = Vec::new();
    reader.take(1002).read_until(b'\n', &mut buf)?;
    if !buf.ends_with(b"\r\n") {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(buf)
}
fn reply<S: Read + Write>(reader: &mut BufReader<S>, text: &str) -> io::Result<()> {
    reader
        .get_mut()
        .write_all(format!("{text}\r\n").as_bytes())?;
    reader.get_mut().flush()
}
fn session(
    socket: TcpStream,
    addresses: &Addresses,
    tls: Arc<ServerConfig>,
    db: &Config,
    hub: &Hub,
) -> io::Result<()> {
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut reader = BufReader::new(socket);
    reply(&mut reader, &format!("220 {} ESMTP", addresses.domain))?;
    if commands(&mut reader, addresses, deadline, db, hub, false)? {
        let conn = ServerConnection::new(tls).map_err(io::Error::other)?;
        let mut secure = BufReader::new(StreamOwned::new(conn, reader.into_inner()));
        commands(&mut secure, addresses, deadline, db, hub, true)?;
    }
    Ok(())
}
fn commands<S: Read + Write>(
    r: &mut BufReader<S>,
    addresses: &Addresses,
    deadline: Instant,
    db: &Config,
    hub: &Hub,
    secure: bool,
) -> io::Result<bool> {
    let (mut hello, mut from, mut target) = (false, false, None);
    let mut failures = 0;
    while failures < 3 {
        let bytes = line(r, deadline)?;
        let cmd = String::from_utf8_lossy(&bytes).trim().to_ascii_lowercase();
        let response = if cmd.starts_with("ehlo ") || cmd.starts_with("helo ") {
            hello = true;
            from = false;
            target = None;
            reply(
                r,
                &format!(
                    "250-{}\r\n250-SIZE {MAX}\r\n{}250 8BITMIME",
                    addresses.domain,
                    if secure { "" } else { "250-STARTTLS\r\n" }
                ),
            )?;
            continue;
        } else if cmd == "quit" {
            reply(r, "221 Bye")?;
            return Ok(false);
        } else if cmd == "starttls" && !secure && hello {
            reply(r, "220 Ready to start TLS")?;
            return Ok(true);
        } else if cmd == "noop" {
            "250 OK"
        } else if cmd == "rset" {
            from = false;
            target = None;
            "250 OK"
        } else if let Some(sender) = cmd.strip_prefix("mail from:").filter(|_| hello && !from) {
            let (path, opts) = sender.trim().split_once('>').unwrap_or_default();
            if !path
                .strip_prefix('<')
                .and_then(|p| p.split_once('@'))
                .is_some_and(|(a, b)| !a.is_empty() && !b.is_empty())
            {
                "553 Invalid sender"
            } else if opts
                .split_whitespace()
                .filter_map(|o| o.strip_prefix("size="))
                .any(|s| s.parse::<usize>().unwrap_or(usize::MAX) > MAX)
            {
                "552 Message too large"
            } else {
                from = true;
                "250 OK"
            }
        } else if let Some(recipient) = cmd.strip_prefix("rcpt to:").filter(|_| from) {
            if target.is_some() {
                "452 Only one recipient allowed"
            } else if let Some(item) = recipient
                .trim()
                .strip_prefix('<')
                .and_then(|v| v.strip_suffix('>'))
                .and_then(|v| addresses.resolve(v))
            {
                target = Some(item);
                "250 OK"
            } else {
                "550 Mailbox unavailable"
            }
        } else if cmd == "data" && target.is_some() {
            let item = target.take().unwrap();
            from = false;
            reply(r, "354 End with <CRLF>.<CRLF>")?;
            let mut data = Vec::new();
            loop {
                let part = line(r, deadline)?;
                if part == b".\r\n" {
                    break;
                }
                data.extend_from_slice(part.strip_prefix(b".").unwrap_or(&part));
                if data.len() > MAX {
                    reply(r, "552 Message too large")?;
                    return Ok(false);
                }
            }
            match deliver(db, hub, item, &data) {
                Ok(()) => "250 Accepted",
                Err(ConversationError::Database(_) | ConversationError::Conflict) => {
                    "451 Unable to save; try again later"
                }
                Err(ConversationError::Missing | ConversationError::Forbidden) => {
                    "550 Mailbox unavailable"
                }
                Err(_) => "554 Invalid message",
            }
        } else {
            "503 Bad command sequence"
        };
        if !response.starts_with('2') {
            failures += 1
        }
        reply(r, response)?;
    }
    Ok(false)
}

pub(crate) fn destination(
    tx: &mut Transaction<'_>,
    item: Uuid,
) -> Result<(BoardId, Uuid, i64), ConversationError> {
    // A signed address grants posting only while the item remains public.
    // Reject ambiguous item identities rather than picking a board by order.
    let rows = tx.query(
        "SELECT i.board_id,coalesce(i.created_by,b.creator_id),i.revision,
        b.active AND b.kind='main' AND w.active AND w.is_open AND i.state=0 AND g.active
        FROM board_items i JOIN board_groups g ON (i.board_id,i.group_id)=(g.board_id,g.id)
        JOIN board_policies b ON b.board_id=i.board_id JOIN workspaces w ON w.id=b.workspace_id
        WHERE i.id=$1 FOR UPDATE OF i FOR SHARE OF b,w,g",
        &[&item],
    )?;
    let [row] = rows.as_slice() else {
        return Err(ConversationError::Missing);
    };
    if !row.get::<_, bool>(3) {
        return Err(ConversationError::Forbidden);
    }
    Ok((
        BoardId::new(row.get(0)).ok_or(ConversationError::Missing)?,
        row.get(1),
        row.get(2),
    ))
}

fn escape(value: &str) -> String {
    value
        .trim()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn parse(item: Uuid, data: &[u8]) -> Result<posts::SavePost, ConversationError> {
    let message = MessageParser::default()
        .parse(data)
        .ok_or(ConversationError::Invalid)?;
    let message_id = message
        .message_id()
        .filter(|id| !id.trim().is_empty() && id.len() <= 512)
        .ok_or(ConversationError::Invalid)?;
    if message
        .header_raw("Auto-Submitted")
        .is_some_and(|s| !s.trim().eq_ignore_ascii_case("no"))
    {
        return Err(ConversationError::Invalid);
    }
    let digest = Sha256::digest(format!("inbound-mail-v2:{}:{message_id}", item.simple()));
    let id = Uuid::from_bytes_le(digest[..16].try_into().unwrap());
    let mut body = String::new();
    if let Some(subject) = message.subject().filter(|s| !s.trim().is_empty()) {
        body = format!("<p><strong>{}</strong></p>", escape(subject));
    }
    let mut attachments = Vec::new();
    let mut images = std::collections::HashMap::new();
    if let Some(html) = message
        .html_part(0)
        .filter(|part| matches!(part.body, mail_parser::PartType::Html(_)))
        .and_then(|part| part.text_contents())
        .filter(|s| !s.trim().is_empty())
    {
        body.push_str(
            &posts::content::inbound_html(html, |cid| {
                let cid = percent_encoding::percent_decode_str(cid)
                    .decode_utf8()
                    .ok()?
                    .to_ascii_lowercase();
                if let Some(id) = images.get(&cid) {
                    return Some(*id);
                }
                if attachments.len() >= boardcraft_client::MAX_POST_ATTACHMENTS {
                    return None;
                }
                let part = message.attachments().find(|part| {
                    part.content_id()
                        .is_some_and(|id| id.eq_ignore_ascii_case(&cid))
                        && part
                            .content_type()
                            .is_some_and(|kind| kind.ctype().eq_ignore_ascii_case("image"))
                })?;
                let bytes = part.contents();
                let extension = store::content_type(bytes).strip_prefix("image/")?;
                let id = Uuid::new_v4();
                attachments.push(posts::PostAttachment {
                    id,
                    name: format!("Email image {}.{extension}", attachments.len() + 1),
                    content: bytes.to_vec(),
                });
                images.insert(cid, id);
                Some(id)
            })
            .map_err(ConversationError::Content)?,
        );
    } else if let Some(text) = message.body_text(0) {
        body.push_str(&format!(
            "<p>{}</p>",
            escape(&text)
                .replace("\r\n", "\n")
                .replace(['\r', '\n'], "<br>")
        ));
    }
    Ok(posts::SavePost {
        id,
        parent_id: None,
        item_revision: 0,
        body,
        body_format: "html".into(),
        attachments,
    })
}

fn deliver(db: &Config, hub: &Hub, item: Uuid, data: &[u8]) -> Result<(), ConversationError> {
    let mut post = parse(item, data)?;
    let mut db = db.connect(NoTls)?;
    let mut tx = db.transaction()?;
    let (board, actor, revision) = destination(&mut tx, item)?;
    post.item_revision = revision;
    if let Some(row) = tx.query_opt(
        "SELECT item_id,source_id FROM item_updates WHERE id=$1",
        &[&post.id],
    )? {
        return if row.get::<_, Uuid>(0) == item
            && row.get::<_, Option<String>>(1).as_deref() == Some("inbound-email")
        {
            Ok(())
        } else {
            Err(ConversationError::Invalid)
        };
    }
    posts::save(
        &mut tx,
        board,
        ItemId::new(item).ok_or(ConversationError::Missing)?,
        actor,
        false,
        &post,
    )?;
    tx.execute(
        "UPDATE item_updates SET source_id='inbound-email' WHERE id=$1",
        &[&post.id],
    )?;
    tx.commit()?;
    hub.publish_board(
        &mut db,
        boardcraft_client::ChangeKind::CellChanged,
        board.as_uuid(),
        item,
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signed_mailbox_is_bound_to_domain_and_item() {
        let addresses = Addresses {
            domain: "updates.example".into(),
            key: hmac::Key::new(hmac::HMAC_SHA256, &[7; 32]),
        };
        let item = Uuid::new_v4();
        let address = addresses.address(item);
        assert_eq!(addresses.resolve(&address.to_uppercase()), Some(item));
        assert_eq!(
            addresses.resolve(&address.replace("updates", "other")),
            None
        );
        assert_eq!(
            addresses.resolve(&address.replace(
                &item.simple().to_string(),
                &Uuid::new_v4().simple().to_string()
            )),
            None
        );
    }

    #[test]
    fn mime_update_escapes_text_rejects_robots_and_preserves_retry_identity() {
        let item = Uuid::new_v4();
        let raw=b"Message-ID: <test@example.com>\r\nSubject: A & B\r\nContent-Type: text/plain\r\n\r\nOne\r\n<two>";
        let post = parse(item, raw).unwrap();
        assert_eq!(
            post.body,
            "<p><strong>A &amp; B</strong></p><p>One<br>&lt;two&gt;</p>"
        );
        assert_eq!(post.id, parse(item, raw).unwrap().id);
        assert_ne!(post.id, parse(Uuid::new_v4(), raw).unwrap().id);
        assert!(parse(item, b"Subject: Missing identifier\r\n\r\nNo").is_err());
        assert!(
            parse(
                item,
                b"Message-ID: <a@example.com>\r\nAuto-Submitted: auto-replied\r\n\r\nNo"
            )
            .is_err()
        );
    }

    #[test]
    fn inline_images_are_matched_by_content_id_and_stored_once() {
        let raw = concat!(
            "Message-ID: <cid@example.com>\r\nContent-Type: multipart/related; boundary=part\r\n\r\n",
            "--part\r\nContent-Type: text/html\r\n\r\n",
            "<p>Image<img src=\"CID:Logo%40test\"><img src=\"cid:logo@test\"></p>\r\n",
            "--part\r\nContent-Type: image/png\r\nContent-ID: <logo@test>\r\n",
            "Content-Transfer-Encoding: base64\r\n\r\niVBORw0KGgo=\r\n--part--\r\n"
        );
        let post = parse(Uuid::new_v4(), raw.as_bytes()).unwrap();
        assert_eq!(post.attachments.len(), 1);
        assert_eq!(
            post.body
                .matches(&post.attachments[0].id.to_string())
                .count(),
            2
        );
    }

    #[test]
    fn inbound_html_cannot_forge_mentions_or_fetch_external_images() {
        let post=parse(Uuid::new_v4(),b"Message-ID: <a@example.com>\r\nContent-Type: text/html\r\n\r\n<p><span data-type=\"mention\" data-id=\"user\">hello</span><img src=\"https://example.com/a\"><strong>world</strong></p>").unwrap();
        assert!(!post.body.contains("data-") && !post.body.contains("img"));
        assert!(post.body.contains("<strong>world</strong>"));
    }
}

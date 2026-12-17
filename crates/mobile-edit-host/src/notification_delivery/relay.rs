//! Authenticated STARTTLS submission. Only an explicitly configured relay
//! receives mail. No credentials or server response text are logged.
use super::Delivery;
use base64::{Engine, engine::general_purpose::STANDARD};
use rustls::{
    ClientConfig, ClientConnection, RootCertStore, StreamOwned,
    pki_types::{CertificateDer, ServerName, pem::PemObject},
};
use std::{
    env,
    io::{self, BufRead, BufReader, Read, Write},
    net::{TcpStream, ToSocketAddrs},
    sync::Arc,
    time::Duration,
};

pub(crate) struct Relay {
    host: String,
    port: u16,
    username: String,
    password: String,
    from: String,
    tls: Arc<ClientConfig>,
}

#[cfg(test)]
pub(super) fn local_test_relay(port: u16, ca: &std::path::Path) -> Relay {
    let mut roots = RootCertStore::empty();
    roots
        .add(CertificateDer::from_pem_file(ca).unwrap())
        .unwrap();
    Relay {
        host: "127.0.0.1".into(),
        port,
        username: "test".into(),
        password: "local".into(),
        from: "updates@example.test".into(),
        tls: Arc::new(
            ClientConfig::builder()
                .with_root_certificates(roots)
                .with_no_client_auth(),
        ),
    }
}
impl Relay {
    pub(crate) fn port() -> u16 {
        env::var("BOARDCRAFT_RELAY_PORT").map_or(587, |v| v.parse().unwrap_or(0))
    }
    pub(crate) fn configured() -> Option<Self> {
        let setting = |key| {
            env::var(key)
                .ok()
                .filter(|v| !v.trim().is_empty() && !v.contains('\0'))
        };
        let host = setting("BOARDCRAFT_RELAY_HOST")?;
        ServerName::try_from(host.as_str()).ok()?;
        let port = Self::port();
        if matches!(port, 0 | 25) {
            return None;
        }
        let mut roots = RootCertStore::empty();
        for cert in CertificateDer::pem_file_iter(setting("BOARDCRAFT_RELAY_CA")?).ok()? {
            roots.add(cert.ok()?).ok()?;
        }
        if roots.is_empty() {
            return None;
        }
        let tls = ClientConfig::builder()
            .with_root_certificates(roots)
            .with_no_client_auth();
        Some(Self {
            host,
            port,
            username: setting("BOARDCRAFT_RELAY_USERNAME")?,
            password: match env::var_os("BOARDCRAFT_RELAY_PASSWORD_FILE") {
                Some(path) => {
                    let value = std::fs::read_to_string(path).ok()?;
                    let password = value.trim_end_matches(['\r', '\n']);
                    if password.trim().is_empty() || password.contains(['\r', '\n', '\0']) {
                        return None;
                    }
                    password.to_owned()
                }
                None => setting("BOARDCRAFT_RELAY_PASSWORD")?,
            },
            from: crate::settings::email(setting("BOARDCRAFT_RELAY_FROM")).ok()??,
            tls: Arc::new(tls),
        })
    }
    pub(crate) fn status() -> String {
        let text = if Self::configured().is_some() {
            "The outbound relay is configured. Enable email to receive eligible notifications at your account address."
        } else {
            "The outbound relay is not configured."
        };
        if crate::conversations::mail::Addresses::configured()
            .ok()
            .flatten()
            .is_some()
        {
            format!(
                "{text} Replying by email adds a new item update when the message includes a reply address."
            )
        } else {
            format!("{text} Incoming email is not configured.")
        }
    }

    pub(super) fn submit(&self, to: &str, d: &Delivery, reply_to: Option<&str>) -> io::Result<()> {
        let timeout = Duration::from_secs(15);
        let address = (self.host.as_str(), self.port)
            .to_socket_addrs()?
            .next()
            .ok_or(io::ErrorKind::AddrNotAvailable)?;
        let stream = TcpStream::connect_timeout(&address, timeout)?;
        stream.set_read_timeout(Some(timeout))?;
        stream.set_write_timeout(Some(timeout))?;
        let mut plain = BufReader::new(stream);
        response(&mut plain, 220)?;
        command(&mut plain, "EHLO boardcraft.local", 250)?;
        command(&mut plain, "STARTTLS", 220)?;
        if !plain.buffer().is_empty() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let name =
            ServerName::try_from(self.host.clone()).map_err(|_| io::ErrorKind::InvalidInput)?;
        let tls = ClientConnection::new(self.tls.clone(), name)
            .map_err(|_| io::ErrorKind::InvalidInput)?;
        let mut channel = BufReader::new(StreamOwned::new(tls, plain.into_inner()));
        command(&mut channel, "EHLO boardcraft.local", 250)?;
        let credentials = STANDARD.encode(format!("\0{}\0{}", self.username, self.password));
        command(&mut channel, &format!("AUTH PLAIN {credentials}"), 235)?;
        command(&mut channel, &format!("MAIL FROM:<{}>", self.from), 250)?;
        command(&mut channel, &format!("RCPT TO:<{to}>"), 250)?;
        command(&mut channel, "DATA", 354)?;
        let domain = self
            .from
            .split_once('@')
            .ok_or(io::ErrorKind::InvalidInput)?
            .1;
        let subject = d.title.replace(['\r', '\n'], " ");
        let mut mail = format!(
            "From: {}\r\nTo: {to}\r\nMessage-ID: <boardcraft-{}@{domain}>\r\nSubject:",
            self.from,
            d.id.simple()
        );
        let mut rest = subject.as_str();
        while !rest.is_empty() {
            let mut end = rest.len().min(42);
            while !rest.is_char_boundary(end) {
                end -= 1;
            }
            mail.push_str(&format!(
                "\r\n =?UTF-8?B?{}?=",
                STANDARD.encode(&rest[..end])
            ));
            rest = &rest[end..];
        }
        if let Some(address) = reply_to {
            mail.push_str(&format!("\r\nReply-To: {address}"));
        }
        mail.push_str("\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: base64\r\n\r\n");
        for chunk in d.message.as_bytes().chunks(57) {
            mail.push_str(&STANDARD.encode(chunk));
            mail.push_str("\r\n");
        }
        mail.push('.');
        command(&mut channel, &mail, 250)?;
        let _ = channel.get_mut().write_all(b"QUIT\r\n");
        Ok(())
    }
}

fn command<S: Read + Write>(io: &mut BufReader<S>, text: &str, code: u16) -> io::Result<()> {
    write!(io.get_mut(), "{text}\r\n")?;
    io.get_mut().flush()?;
    response(io, code)
}
fn response(stream: &mut impl BufRead, code: u16) -> io::Result<()> {
    let code = code.to_string();
    for _ in 0..64 {
        let mut line = String::new();
        stream.by_ref().take(4096).read_line(&mut line)?;
        if !line.ends_with("\r\n") || !line.starts_with(&code) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        match line.as_bytes().get(3) {
            Some(b' ' | b'\r') => return Ok(()),
            Some(b'-') => {}
            _ => break,
        }
    }
    Err(io::ErrorKind::InvalidData.into())
}

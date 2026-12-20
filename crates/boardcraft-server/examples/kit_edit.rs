#[path = "../tests/fixture/mod.rs"]
mod fixture;
#[path = "../tests/fixture/peer.rs"]
mod peer;
#[path = "../tests/fixture/selection.rs"]
mod selection;
#[path = "../tests/fixture/stored_session.rs"]
mod stored_session;

use boardcraft_account::Role;
use boardcraft_client::{Credentials, SavedItem};
use fixture::{FIRST, Fixture, SECOND};
use std::io::{self, BufRead, Read, Write};
use stored_session::{StoredSession, assert_no_session};

fn main() -> io::Result<()> {
    let mut input = io::stdin().lock();
    let f = Fixture::with_titles(["Review sketch", "Ink"]);
    let login = {
        let mut line = String::new();
        input.by_ref().take(1027).read_line(&mut line)?;
        let password = line
            .strip_suffix('\n')
            .map(|s| s.trim_end_matches('\r'))
            .filter(|s| {
                !s.is_empty()
                    && s.len() <= 1024
                    && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            })
            .ok_or_else(|| io::Error::other("expected fixture credential on stdin"))?;
        Credentials {
            new_password: None,
            identifier: "boardmember".into(),
            password: password.into(),
        }
    };
    let member = f.seed_account(&login.identifier, &login.password, Role::Member);
    if std::env::args().nth(1).as_deref() == Some("--browse") {
        return browse(&f, member, input);
    }
    f.set_creator(member);
    let mut credentials = Some(login);
    let mut peer = None;
    let mut remembered: Option<StoredSession> = None;
    let mut output = io::stdout().lock();
    writeln!(
        output,
        "{}",
        serde_json::json!({"board": f.board, "port": f.host.port, "schema": f.schema.name})
    )?;
    output.flush()?;
    for command in input.lines() {
        let command = command?;
        let (title, revision) = match command.as_str() {
            "original" => ("Ink", 1),
            state @ ("rejected" | "signed-in") => {
                let count: i64 = f
                    .connect()
                    .query_one("SELECT count(*) FROM account_sessions", &[])
                    .unwrap()
                    .get(0);
                assert_eq!(count, i64::from(state == "signed-in"));
                ("Ink", 1)
            }
            "saved" => ("Coral", 2),
            "remember" => {
                let current = StoredSession::only(&f, member);
                assert!(
                    remembered.as_ref() != Some(&current),
                    "expected a new session"
                );
                remembered = Some(current);
                ("Coral", 2)
            }
            "same-session" => {
                let current = StoredSession::only(&f, member);
                assert!(
                    remembered.as_ref() == Some(&current),
                    "original session changed"
                );
                ("Coral", 2)
            }
            "revoke-original" => {
                remembered
                    .as_ref()
                    .expect("remember the session first")
                    .revoke(&f);
                ("Coral", 2)
            }
            "no-session" => {
                assert_no_session(&f);
                ("Coral", 2)
            }
            "peer" => {
                peer = Some(peer::Peer::sign_in(
                    &f,
                    member,
                    credentials.take().expect("peer already signed in"),
                ));
                ("Coral", 2)
            }
            "logout-failed" | "still-signed-in" | "logged-out" => {
                peer.as_ref()
                    .expect("peer must sign in first")
                    .check(&f, command != "logged-out");
                if command == "logout-failed" {
                    ("Coral", 2)
                } else {
                    ("Jade", 3)
                }
            }
            _ => return Err(io::Error::other("unknown fixture state")),
        };
        let rows = [
            SavedItem {
                parent_item_id: None,
                group_id: None,
                update_count: 0,
                id: FIRST,
                title: "Review sketch".into(),
                revision: 1,
            },
            SavedItem {
                parent_item_id: None,
                group_id: None,
                update_count: 0,
                id: SECOND,
                title: title.into(),
                revision,
            },
        ];
        f.check_store(&rows);
        if command == "logged-out" {
            let client = &peer.as_ref().unwrap().client;
            client.resolve().unwrap();
            assert_eq!(client.read(f.board).unwrap(), rows);
        }
        writeln!(output, "ok")?;
        output.flush()?;
    }
    Ok(())
}

fn browse(f: &Fixture, member: uuid::Uuid, input: impl BufRead) -> io::Result<()> {
    let catalog = selection::Catalog::new(f, member);
    let host = boardcraft_server::Host::start_with_navigation(
        &f.schema.config,
        boardcraft_board::BoardId::new(f.board).unwrap(),
    )
    .unwrap();
    let mut output = io::stdout().lock();
    writeln!(
        output,
        "{}",
        serde_json::json!({"board":f.board,"port":host.port,"schema":f.schema.name})
    )?;
    output.flush()?;
    let mut original = None;
    for command in input.lines() {
        let joined = match command?.as_str() {
            "remember" if original.is_none() => {
                original = Some(StoredSession::only(f, member));
                true
            }
            "revoke-membership" => {
                catalog.membership(f, false);
                false
            }
            "restore-membership" => {
                catalog.membership(f, true);
                true
            }
            "joined" => true,
            "outside" => false,
            _ => return Err(io::Error::other("unexpected navigation checkpoint")),
        };
        assert!(original.as_ref() == Some(&StoredSession::only(f, member)));
        catalog.check(f, joined);
        writeln!(output, "ok")?;
        output.flush()?;
    }
    Ok(())
}

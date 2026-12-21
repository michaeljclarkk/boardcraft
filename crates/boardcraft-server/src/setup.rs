//! An installation is claimed by a single transaction. Reissuing a link replaces
//! the old digest, and completed installations can never return to pending.
use super::{Client, Config, Host, NoTls, Token, Uuid};
use boardcraft_api::WorkspaceSetup;
use sha2::{Digest, Sha256};

impl Host {
    pub fn setup_digest(secret: &str) -> [u8; 32] {
        Sha256::digest(secret.as_bytes()).into()
    }

    /// The elevated Windows broker receives only a digest. The unelevated
    /// process keeps the original capability and opens the default browser.
    pub fn authorize_setup(
        config: &Config,
        digest: &[u8; 32],
        deliver: impl FnOnce() -> Result<(), String>,
    ) -> Result<bool, String> {
        let mut db = config
            .connect(NoTls)
            .map_err(|_| "database connection failed")?;
        grant(&mut db, digest, deliver)
    }
}

pub(super) fn grant(
    db: &mut Client,
    digest: &[u8; 32],
    deliver: impl FnOnce() -> Result<(), String>,
) -> Result<bool, String> {
    let mut tx = db.transaction().map_err(|_| "cannot start setup")?;
    if tx
        .execute(
            "UPDATE boardcraft_installation SET setup_digest=$1,
         setup_expires=clock_timestamp()+interval '15 minutes' WHERE NOT provisioned",
            &[&&digest[..]],
        )
        .map_err(|_| "cannot issue setup link")?
        == 0
    {
        return Ok(false);
    }
    deliver()?;
    tx.commit().map_err(|_| "cannot commit setup link")?;
    Ok(true)
}

pub(super) fn complete(
    db: &mut Client,
    request: WorkspaceSetup,
    session: &Token,
) -> Result<Uuid, u16> {
    request.validate().map_err(|_| 400u16)?;
    let digest = Host::setup_digest(&request.token);
    let mut tx = db.transaction().map_err(|_| 503u16)?;
    // Concurrent requests wait on this row and recheck the predicate after
    // the winner commits. Any failure below rolls the claim back.
    if tx.execute(
        "UPDATE boardcraft_installation SET provisioned=true, setup_digest=NULL, setup_expires=NULL
         WHERE NOT provisioned AND setup_digest=$1 AND setup_expires > clock_timestamp()",
        &[&&digest[..]],
    ).map_err(|_| 503u16)? != 1 {
        return Err(401);
    }
    let owner = boardcraft_account::create_initial_owner(
        &mut tx,
        &request.name,
        &request.email,
        &request.password,
        session,
    )
    .map_err(super::access::account_status)?;
    let board = boardcraft_board::welcome::create(&mut tx, owner, request.workspace.trim())
        .map_err(|_| 503u16)?;
    tx.commit().map_err(|_| 503u16)?;
    Ok(board)
}

use crate::access::Actor;
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use boardcraft_account::{Account, Role};
use boardcraft_client::teams::{KeyOperation as Op, KeyStatus};
use postgres::Transaction;
use ring::{
    aead,
    rand::{SecureRandom, SystemRandom},
};
use sha2::{Digest, Sha256};
use std::sync::OnceLock;
use uuid::Uuid;

static PROTECTION: OnceLock<aead::LessSafeKey> = OnceLock::new();

pub(super) fn protect_provider(account: Uuid, provider: &str, secret: &str) -> Option<Vec<u8>> {
    let mut nonce = [0; 12];
    SystemRandom::new().fill(&mut nonce).ok()?;
    let mut bytes = secret.as_bytes().to_vec();
    let aad = aead::Aad::from(format!("pal:{account}:{provider}"));
    PROTECTION
        .get()?
        .seal_in_place_append_tag(aead::Nonce::assume_unique_for_key(nonce), aad, &mut bytes)
        .ok()?;
    Some([nonce.as_slice(), &bytes].concat())
}

pub(super) fn open_provider(account: Uuid, provider: &str, bytes: &mut [u8]) -> Option<String> {
    let (nonce, data) = bytes.split_at_mut_checked(12)?;
    let aad = aead::Aad::from(format!("pal:{account}:{provider}"));
    let secret = PROTECTION
        .get()?
        .open_in_place(
            aead::Nonce::try_assume_unique_for_key(nonce).ok()?,
            aad,
            data,
        )
        .ok()?;
    std::str::from_utf8(secret).ok().map(str::to_owned)
}
const STORAGE: &str = "Secure key storage is unavailable. Check the server protection key.";
pub fn configure_protection(encoded: &str) -> Result<(), String> {
    let bytes = STANDARD.decode(encoded).map_err(|_| STORAGE)?;
    let key = aead::UnboundKey::new(&aead::AES_256_GCM, &bytes).map_err(|_| STORAGE)?;
    PROTECTION
        .set(aead::LessSafeKey::new(key))
        .map_err(|_| STORAGE.to_string())
}

pub(super) fn authenticate(
    req: &dyn crate::wire::WireRequest,
    session: Result<Actor, u16>,
) -> Result<Actor, u16> {
    let mut headers = req
        .headers()
        .iter()
        .filter(|h| h.field.equiv("Authorization"));
    let Some(header) = headers.next() else {
        return session;
    };
    if headers.next().is_some() || req.headers().iter().any(|h| h.field.equiv("Upgrade")) {
        return Err(401);
    }
    let token = match header.value.as_str().split_once(' ') {
        Some((scheme, raw)) if scheme.eq_ignore_ascii_case("Bearer") => raw,
        None if req.url() != "/mcp" => header.value.as_str(),
        _ => return Err(401),
    };
    // An opaque 43-character session may coincidentally begin with the key prefix.
    if token.len() == 79 && token.starts_with("bc_") {
        return Ok(Actor::PersonalKey(Sha256::digest(token).to_vec()));
    }
    session
}

pub(super) fn resolve(tx: &mut Transaction<'_>, digest: &[u8]) -> Result<Account, u16> {
    let row=tx.query_opt("SELECT a.id,a.role FROM personal_api_keys k JOIN accounts a ON a.id=k.account_id WHERE k.verifier=$1 AND a.active FOR SHARE OF a,k",&[&digest]).map_err(|_|503u16)?.ok_or(401u16)?;
    let role = match row.get::<_, &str>(1) {
        "owner" => Role::Owner,
        "viewer" => Role::Viewer,
        "member" => Role::Member,
        "guest" => Role::Guest,
        _ => return Err(403),
    };
    Ok(Account {
        id: row.get(0),
        role,
    })
}

pub(super) fn manage(
    tx: &mut Transaction<'_>,
    owner: Uuid,
    op: Op,
    revision: i32,
) -> super::teams::Result<KeyStatus> {
    let current=tx.query_opt("SELECT id,revision,prefix,ciphertext,verifier FROM personal_api_keys WHERE account_id=$1 FOR UPDATE",&[&owner])?;
    let rev = current.as_ref().map_or(0, |r| r.get::<_, i32>(1));
    if op != Op::Status && (revision != rev || rev == i32::MAX) {
        return Err(
            "Your API key changed elsewhere. Reload its current state before trying again.".into(),
        );
    }
    let exists = current
        .as_ref()
        .is_some_and(|r| r.get::<_, Option<String>>(2).is_some());
    let id = current.as_ref().map_or_else(Uuid::new_v4, |r| r.get(0));
    let aad = aead::Aad::from([*owner.as_bytes(), *id.as_bytes()].concat());
    let mut secret = None;
    match op {
        Op::Status => {}
        Op::Revoke => {
            tx.execute("UPDATE personal_api_keys SET revision=revision+1,verifier=NULL,ciphertext=NULL,prefix=NULL,created_at=NULL,last_used_at=NULL WHERE account_id=$1 AND verifier IS NOT NULL",&[&owner])?;
        }
        Op::Create if exists => {
            return Err("An API key already exists. Reload before regenerating it.".into());
        }
        Op::Reveal | Op::Regenerate if !exists => {
            return Err("Create a personal API key first.".into());
        }
        Op::Create | Op::Regenerate => {
            let key = PROTECTION.get().ok_or(STORAGE)?;
            let rng = SystemRandom::new();
            let mut bytes = [0; 32];
            let mut nonce = [0; 12];
            rng.fill(&mut bytes).map_err(|_| STORAGE)?;
            rng.fill(&mut nonce).map_err(|_| STORAGE)?;
            let token = format!("bc_{}_{}", id.simple(), URL_SAFE_NO_PAD.encode(bytes));
            let mut data = token.as_bytes().to_vec();
            key.seal_in_place_append_tag(aead::Nonce::assume_unique_for_key(nonce), aad, &mut data)
                .map_err(|_| STORAGE)?;
            let encrypted = [nonce.as_slice(), &data].concat();
            tx.execute("INSERT INTO personal_api_keys(account_id,id,revision,verifier,ciphertext,prefix,created_at) VALUES($1,$2,1,$3,$4,$5,now()) ON CONFLICT(account_id) DO UPDATE SET revision=personal_api_keys.revision+1,verifier=excluded.verifier,ciphertext=excluded.ciphertext,prefix=excluded.prefix,created_at=now(),last_used_at=NULL",&[&owner,&id,&Sha256::digest(&token).to_vec(),&encrypted,&&token[..13]])?;
            secret = Some(token);
        }
        Op::Reveal => {
            let row = current.as_ref().ok_or(STORAGE)?;
            let mut data = row.get::<_, Option<Vec<u8>>>(3).ok_or(STORAGE)?;
            let (nonce, rest) = data.split_at_mut_checked(12).ok_or(STORAGE)?;
            let token = PROTECTION
                .get()
                .ok_or(STORAGE)?
                .open_in_place(
                    aead::Nonce::try_assume_unique_for_key(nonce).map_err(|_| STORAGE)?,
                    aad,
                    rest,
                )
                .map_err(|_| STORAGE)?;
            if Some(Sha256::digest(&*token).to_vec()) != row.get(4) {
                return Err(STORAGE.into());
            }
            secret = Some(String::from_utf8(token.to_vec()).map_err(|_| STORAGE)?);
        }
    }
    Ok(tx.query_opt("SELECT revision,prefix,to_char(created_at AT TIME ZONE 'UTC','YYYY-MM-DD HH24:MI UTC'),to_char(last_used_at AT TIME ZONE 'UTC','YYYY-MM-DD HH24:MI UTC') FROM personal_api_keys WHERE account_id=$1",&[&owner])?.map(|r|KeyStatus{revision:r.get(0),prefix:r.get(1),created:r.get(2),used:r.get(3),secret}).unwrap_or_default())
}

pub(super) fn admit(tx: &mut Transaction<'_>, actor: &Actor) -> Result<Account, u16> {
    if let Actor::PersonalKey(digest) = actor {
        tx.execute(
            "UPDATE personal_api_keys SET last_used_at=now() WHERE verifier=$1",
            &[digest],
        )
        .map_err(|_| 503u16)?;
    }
    actor.resolve(tx)
}

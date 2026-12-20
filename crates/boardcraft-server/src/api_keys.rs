use crate::access::Actor;
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use boardcraft_account::Account;
use boardcraft_account::api_keys as account_keys;
use boardcraft_api::teams::{KeyOperation as Op, KeyStatus};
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

fn failure(error: account_keys::Error) -> super::teams::Failure {
    use super::teams::Failure;
    match error {
        account_keys::Error::Conflict => {
            "Your API key changed elsewhere. Reload its current state before trying again.".into()
        }
        account_keys::Error::AlreadyExists => {
            "An API key already exists. Reload before regenerating it.".into()
        }
        account_keys::Error::Missing => "Create a personal API key first.".into(),
        account_keys::Error::Unavailable => Failure::Database,
        account_keys::Error::Rejected | account_keys::Error::UnsupportedRole => Failure::Database,
    }
}

fn operation(op: Op) -> account_keys::Operation {
    match op {
        Op::Status => account_keys::Operation::Status,
        Op::Create => account_keys::Operation::Create,
        Op::Reveal => account_keys::Operation::Reveal,
        Op::Regenerate => account_keys::Operation::Regenerate,
        Op::Revoke => account_keys::Operation::Revoke,
    }
}

pub(super) fn resolve(tx: &mut Transaction<'_>, digest: &[u8]) -> Result<Account, u16> {
    account_keys::resolve(tx, digest).map_err(|error| match error {
        account_keys::Error::Rejected => 401,
        account_keys::Error::UnsupportedRole => 403,
        account_keys::Error::Unavailable => 503,
        account_keys::Error::Conflict
        | account_keys::Error::AlreadyExists
        | account_keys::Error::Missing => 503,
    })
}

pub(super) fn manage(
    tx: &mut Transaction<'_>,
    owner: Uuid,
    op: Op,
    revision: i32,
) -> super::teams::Result<KeyStatus> {
    let operation = operation(op);
    let plan = account_keys::lock(tx, owner, operation, revision).map_err(failure)?;
    let id = plan.id;
    let aad = aead::Aad::from([*owner.as_bytes(), *id.as_bytes()].concat());
    let mut secret = None;
    match operation {
        account_keys::Operation::Status => {}
        account_keys::Operation::Revoke => {
            account_keys::revoke(tx, owner).map_err(failure)?;
        }
        account_keys::Operation::Create | account_keys::Operation::Regenerate => {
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
            let verifier = Sha256::digest(&token).to_vec();
            account_keys::store(tx, owner, id, &verifier, &encrypted, &token[..13])
                .map_err(failure)?;
            secret = Some(token);
        }
        account_keys::Operation::Reveal => {
            let current = plan.current.as_ref().ok_or(STORAGE)?;
            let mut data = current.ciphertext.clone().ok_or(STORAGE)?;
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
            if Some(Sha256::digest(&*token).to_vec()) != current.verifier {
                return Err(STORAGE.into());
            }
            secret = Some(String::from_utf8(token.to_vec()).map_err(|_| STORAGE)?);
        }
    }
    let status = account_keys::status(tx, owner).map_err(failure)?;
    Ok(KeyStatus {
        revision: status.revision,
        prefix: status.prefix,
        created: status.created,
        used: status.used,
        secret,
    })
}

pub(super) fn admit(tx: &mut Transaction<'_>, actor: &Actor) -> Result<Account, u16> {
    if let Actor::PersonalKey(digest) = actor {
        account_keys::mark_used(tx, digest).map_err(|_| 503u16)?;
    }
    actor.resolve(tx)
}

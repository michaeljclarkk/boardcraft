//! Account-scoped Pal preferences. API keys never leave the host after storage.
use super::*;
use juniper::{GraphQLEnum, GraphQLInputObject, GraphQLObject, GraphQLScalar};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, time::Duration};

#[derive(GraphQLScalar)]
#[graphql(transparent)]
#[derive(serde::Deserialize)]
pub(super) struct Long(pub i32);

#[derive(GraphQLEnum, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum SidekickProvider {
    OpenAi,
    DeepSeek,
    Anthropic,
}
use SidekickProvider::*;
const PROVIDERS: [SidekickProvider; 3] = [OpenAi, DeepSeek, Anthropic];
impl SidekickProvider {
    fn code(self) -> &'static str {
        match self {
            OpenAi => "OPEN_AI",
            DeepSeek => "DEEP_SEEK",
            Anthropic => "ANTHROPIC",
        }
    }
    fn default_model(self) -> &'static str {
        match self {
            OpenAi => "gpt-4.1-mini",
            DeepSeek => "deepseek-chat",
            Anthropic => "claude-sonnet-4-5",
        }
    }
}
#[derive(GraphQLInputObject)]
pub(super) struct SavePersonalSidekickInput {
    name: String,
    personality: String,
    provider: SidekickProvider,
    model: String,
    reasoning: Option<String>,
    tools: Vec<String>,
    expected_revision: Long,
}
#[derive(GraphQLObject)]
struct PersonalSidekick {
    id: String,
    owner_id: String,
    name: String,
    personality: String,
    default_personality: String,
    provider: SidekickProvider,
    model: String,
    reasoning: Option<String>,
    tools: Vec<String>,
    revision: Long,
}
#[derive(GraphQLObject)]
struct SidekickToolPermission {
    id: String,
    name: String,
    description: String,
}
const PERMISSIONS: [(&str, &str, &str); 5] = [
    (
        "read_work",
        "Read Boardcraft work",
        "Discover and read shared boards, items and conversations.",
    ),
    (
        "write_work",
        "Change Boardcraft work",
        "Make changes allowed by the requesting user's role.",
    ),
    (
        "attachments",
        "Read attachments",
        "Read selected private files and shared file previews, including images.",
    ),
    (
        "slack",
        "Slack Skill",
        "Use the explicitly selected connected Slack account in private chat.",
    ),
    (
        "calendar",
        "Calendar Skill",
        "Use the explicitly selected connected calendar in private chat.",
    ),
];
#[derive(GraphQLObject)]
struct SidekickProviderSetting {
    provider: SidekickProvider,
    model: String,
    has_key: bool,
    revision: Long,
    updated_at: Option<String>,
    models_error: Option<String>,
    models_checked_at: Option<String>,
    #[graphql(name = "usesOAuth")]
    uses_oauth: bool,
    account_label: Option<String>,
    connection_error: Option<String>,
}
#[derive(GraphQLObject, Serialize, Deserialize, Clone)]
struct SidekickModel {
    provider: SidekickProvider,
    id: String,
    name: String,
    capabilities: String,
    reasoning_levels: Vec<String>,
    default_reasoning: Option<String>,
    supports_images: bool,
    context_window: Option<i32>,
    provider_default_reasoning: Option<String>,
}
#[derive(GraphQLObject)]
struct SidekickModelSelection {
    provider: SidekickProvider,
    model: String,
    reasoning: Option<String>,
}
#[derive(GraphQLObject)]
pub(super) struct SidekickSettings {
    providers: Vec<SidekickProviderSetting>,
    models: Vec<SidekickModel>,
    recent_models: Vec<SidekickModelSelection>,
    personal: PersonalSidekick,
    available_tools: Vec<SidekickToolPermission>,
    allow_sidekick_to_sidekick_mentions: bool,
    allow_users_to_mention_other_sidekicks: bool,
    connection_notice: Option<String>,
}
pub(super) enum Edit {
    Read(bool),
    Personal(SavePersonalSidekickInput),
    Provider(SidekickProvider, i32, Option<String>, Option<String>),
}

fn error(code: &str, message: &str) -> FieldError {
    FieldError::new(message, graphql_value!({"code":code}))
}
fn valid_model(s: &str) -> bool {
    (1..=160).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.:/".contains(&b))
}
fn describe(provider: SidekickProvider, id: &str, entry: &Value) -> SidekickModel {
    let (name, caps, levels, images, default) = match (provider, id) {
        (OpenAi, "gpt-4.1-mini") => ("GPT-4.1 mini", "Text · images · tools", "", true, None),
        (OpenAi, "gpt-4.1") => ("GPT-4.1", "Text · images · tools", "", true, None),
        (OpenAi, "gpt-5.4-mini") => (
            "GPT-5.4 mini",
            "Text · images · tools · reasoning",
            "none low medium high xhigh",
            true,
            Some("none"),
        ),
        (DeepSeek, "deepseek-flash") => (
            "DeepSeek V4.1 Flash",
            "Text · images · tools · reasoning",
            "none low high max",
            true,
            Some("high"),
        ),
        (DeepSeek, "deepseek-v4-pro") => (
            "DeepSeek V4 Pro",
            "Text · tools · reasoning",
            "none low high max",
            false,
            Some("high"),
        ),
        (DeepSeek, "deepseek-chat") => (
            "DeepSeek Chat",
            "Text · tools · provider alias",
            "",
            false,
            None,
        ),
        (DeepSeek, "deepseek-reasoner") => (
            "DeepSeek Reasoner",
            "Text · tools · thinking",
            "none high",
            false,
            Some("high"),
        ),
        (Anthropic, "claude-sonnet-4-5" | "claude-haiku-4-5") => (
            if id.contains("sonnet") {
                "Claude Sonnet 4.5"
            } else {
                "Claude Haiku 4.5"
            },
            "Text · images · tools · thinking budgets 1K / 4K / 8K",
            "none low medium high",
            true,
            Some("none"),
        ),
        _ => (
            id,
            "Configured model · capabilities unverified",
            "",
            false,
            None,
        ),
    };
    let mut reasoning_levels: Vec<String> = levels.split_whitespace().map(str::to_owned).collect();
    let mut default = default;
    if provider == DeepSeek
        && let Some(supported) = entry["effort"]["supported_levels"].as_array()
    {
        reasoning_levels = vec!["none".into()];
        for level in supported.iter().filter_map(Value::as_str) {
            if matches!(level, "low" | "high" | "max")
                && !reasoning_levels.iter().any(|x| x == level)
            {
                reasoning_levels.push(level.into());
            }
        }
        default = entry["effort"]["default_level"].as_str().or_else(|| {
            reasoning_levels
                .iter()
                .any(|s| s == "high")
                .then_some("high")
        });
    }
    let default_reasoning = if reasoning_levels.iter().any(|x| x == "medium") {
        Some("medium")
    } else {
        default.filter(|d| reasoning_levels.iter().any(|x| x == d))
    };
    SidekickModel {
        provider,
        id: id.into(),
        name: entry["display_name"]
            .as_str()
            .or(entry["name"].as_str())
            .unwrap_or(name)
            .into(),
        capabilities: caps.into(),
        supports_images: entry["input_modalities"]
            .as_array()
            .map_or(images, |a| a.iter().any(|v| v == "image")),
        context_window: entry["context_window"]
            .as_i64()
            .and_then(|n| i32::try_from(n).ok())
            .filter(|n| *n > 0),
        reasoning_levels,
        default_reasoning: default_reasoning.map(str::to_owned),
        provider_default_reasoning: default.map(str::to_owned),
    }
}

fn discover(provider: SidekickProvider, key: &str) -> Option<Vec<SidekickModel>> {
    let base = match provider {
        OpenAi => "https://api.openai.com/v1/models",
        DeepSeek => "https://api.deepseek.com/models",
        Anthropic => "https://api.anthropic.com/v1/models?limit=100",
    };
    let agent = ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .max_redirects(0)
            .timeout_global(Some(Duration::from_secs(15)))
            .build(),
    );
    let mut url = base.to_owned();
    let mut models = Vec::new();
    let mut seen = HashSet::new();
    for _ in 0..10 {
        let request = agent.get(&url);
        let mut response = match provider {
            Anthropic => request
                .header("x-api-key", key)
                .header("anthropic-version", "2023-06-01"),
            _ => request.header("Authorization", format!("Bearer {key}")),
        }
        .call()
        .ok()?;
        if !response.status().is_success() {
            return None;
        }
        let body: Value = serde_json::from_slice(
            &response
                .body_mut()
                .with_config()
                .limit(2 * 1024 * 1024)
                .read_to_vec()
                .ok()?,
        )
        .ok()?;
        for entry in body["data"].as_array()? {
            let id = entry["id"].as_str()?;
            if !valid_model(id) {
                return None;
            }
            if provider == OpenAi
                && (["embedding", "image", "audio", "realtime", "moderation"]
                    .iter()
                    .any(|x| id.contains(x))
                    || ["tts-", "whisper-", "dall-e-"]
                        .iter()
                        .any(|x| id.starts_with(x)))
            {
                continue;
            }
            if seen.insert(id.to_owned()) {
                models.push(describe(provider, id, entry));
            }
            if models.len() > 1000 {
                return None;
            }
        }
        if body["has_more"] != true {
            return Some(models);
        }
        if provider != Anthropic {
            return None;
        }
        url = format!(
            "{base}&after_id={}",
            percent_encoding::utf8_percent_encode(
                body["last_id"].as_str()?,
                percent_encoding::NON_ALPHANUMERIC
            )
        );
    }
    None
}

pub(super) fn settings(c: &GraphqlContext, edit: Edit) -> FieldResult<SidekickSettings> {
    if c.mode == Mode::Scoped || !matches!(c.actor, access::Actor::Session(_)) {
        return Err(error("ACCESS", "Log in to manage personal settings."));
    }
    let mut db = c.db.lock().map_err(|_| internal())?;
    let mut tx = db.transaction().map_err(|_| internal())?;
    let account = c
        .actor
        .resolve(&mut tx)
        .map_err(|s| status_error(s.into()))?;
    let id = account.id;
    let force = matches!(edit, Edit::Read(true));
    if !matches!(edit, Edit::Read(_)) {
        tx.query_one(
            "SELECT pg_advisory_xact_lock(hashtextextended($1,0))",
            &[&format!("pal.settings:{id}")],
        )
        .map_err(|_| internal())?;
    }
    match edit {
        Edit::Read(_) => {}
        Edit::Personal(input) => {
            let name = input.name.trim();
            let personality = input.personality.trim();
            let model = input.model.trim();
            if !valid_model(model) {
                return Err(invalid());
            }
            if !(1..=100).contains(&name.encode_utf16().count())
                || name.chars().any(char::is_control)
                || !(1..=8000).contains(&personality.encode_utf16().count())
                || personality.contains('\0')
                || input.tools.len() > PERMISSIONS.len()
                || input.tools.iter().collect::<HashSet<_>>().len() != input.tools.len()
                || input
                    .tools
                    .iter()
                    .any(|t| !PERMISSIONS.iter().any(|p| p.0 == t))
            {
                return Err(error(
                    "VALIDATION",
                    "Choose a name (1–100 characters), personality (1–8000 characters) and known tool permissions without duplicates.",
                ));
            }
            let provider = input.provider.code();
            let models=tx.query_opt("SELECT models::text FROM personal_pal_providers WHERE account_id=$1 AND provider=$2",&[&id,&provider]).map_err(|_|internal())?
 .and_then(|r|r.get::<_,Option<String>>(0)).and_then(|s|serde_json::from_str::<Vec<SidekickModel>>(&s).ok()).unwrap_or_default();
            let desc = models
                .into_iter()
                .find(|m| m.id == model)
                .unwrap_or_else(|| describe(input.provider, model, &Value::Null));
            if input
                .reasoning
                .as_ref()
                .is_some_and(|level| !desc.reasoning_levels.contains(level))
            {
                return Err(error(
                    "VALIDATION",
                    "This model does not support the selected reasoning level. Choose a supported level or provider defaults.",
                ));
            }
            let reasoning = input.reasoning.or(desc.default_reasoning);
            let current = tx
                .query_opt(
                    "SELECT revision FROM personal_pal_settings WHERE account_id=$1 FOR UPDATE",
                    &[&id],
                )
                .map_err(|_| internal())?
                .map_or(0, |r| r.get::<_, i32>(0));
            if input.expected_revision.0 != current || current == i32::MAX {
                return Err(error(
                    "CONFLICT",
                    "My Pal changed elsewhere. Reload and review your draft before saving.",
                ));
            }
            tx.execute("INSERT INTO personal_pal_settings(account_id,name,personality,provider,model,reasoning,tools)
 VALUES($1,$2,$3,$4,$5,$6,$7) ON CONFLICT(account_id) DO UPDATE SET name=$2,personality=$3,
 provider=$4,model=$5,reasoning=$6,tools=$7,revision=personal_pal_settings.revision+1",
 &[&id,&name,&personality,&provider,&model,&reasoning,&input.tools]).map_err(|_|internal())?;
        }
        Edit::Provider(provider, expected, model, key) => {
            save_provider(&mut tx, id, provider, expected, model, key)?;
        }
    }
    tx.commit().map_err(|_| internal())?;
    // Do not hold row locks while waiting for a model catalogue. A stale response
    // cannot replace data for a key that has since been rotated or removed.
    let pending=db.query("SELECT provider,ciphertext,revision FROM personal_pal_providers WHERE account_id=$1 AND ciphertext IS NOT NULL
 AND ($2 OR models_checked_at IS NULL OR models_checked_at<=now()-interval '15 minutes')",&[&id,&force]).map_err(|_|internal())?;
    for row in pending {
        let code: &str = row.get(0);
        let provider = PROVIDERS
            .into_iter()
            .find(|p| p.code() == code)
            .ok_or_else(internal)?;
        let mut bytes: Vec<u8> = row.get(1);
        let models = crate::api_keys::open_provider(id, code, &mut bytes)
            .and_then(|key| discover(provider, &key));
        let message=models.is_none().then_some("Model discovery failed. Check this provider key and retry Refresh models. Any retained list is from its last successful discovery.");
        let json = models
            .map(|m| serde_json::to_string(&m))
            .transpose()
            .map_err(|_| internal())?;
        db.execute("UPDATE personal_pal_providers SET models=coalesce($4::text::jsonb,models),models_checked_at=now(),models_error=$5
 WHERE account_id=$1 AND provider=$2 AND revision=$3",&[&id,&code,&row.get::<_,i32>(2),&json,&message]).map_err(|_|internal())?;
    }
    let mut tx = db.transaction().map_err(|_| internal())?;
    c.actor
        .resolve(&mut tx)
        .map_err(|s| status_error(s.into()))?;
    let settings = read(&mut tx, id)?;
    tx.commit().map_err(|_| internal())?;
    Ok(settings)
}

fn invalid() -> FieldError {
    error(
        "VALIDATION",
        "Use a valid provider model ID (up to 160 characters).",
    )
}

fn save_provider(
    tx: &mut Transaction<'_>,
    id: Uuid,
    provider: SidekickProvider,
    expected: i32,
    model: Option<String>,
    key: Option<String>,
) -> FieldResult<()> {
    let code = provider.code();
    let supplied = key.as_deref().map(str::trim).filter(|s| !s.is_empty());
    if supplied.is_some_and(|s| {
        !(8..=4096).contains(&s.encode_utf16().count()) || s.chars().any(char::is_control)
    }) {
        return Err(error(
            "VALIDATION",
            "Use a valid provider API key, without control characters.",
        ));
    }
    if model.as_ref().is_some_and(|s| !valid_model(s.trim())) {
        return Err(invalid());
    }
    let old=tx.query_opt("SELECT revision,model,ciphertext FROM personal_pal_providers WHERE account_id=$1 AND provider=$2 FOR UPDATE",&[&id,&code]).map_err(|_|internal())?;
    if expected != old.as_ref().map_or(0, |r| r.get::<_, i32>(0)) || expected == i32::MAX {
        return Err(error(
            "CONFLICT",
            "Provider settings changed elsewhere. Reload before saving.",
        ));
    }
    let reset = model.is_none() || supplied.is_some();
    let ciphertext = if model.is_none() {
        None
    } else if let Some(k) = supplied {
        Some(
            crate::api_keys::protect_provider(id, code, k)
                .ok_or_else(|| error("KEY_UNAVAILABLE", "Secure key storage is unavailable."))?,
        )
    } else {
        Some(old.as_ref().and_then(|r|r.get::<_,Option<Vec<u8>>>(2)).ok_or_else(||error("KEY_REQUIRED","Enter your provider API key. A ChatGPT subscription is not an OpenAI API key."))?)
    };
    let model = model
        .as_deref()
        .map(str::trim)
        .unwrap_or_else(|| old.as_ref().map_or(provider.default_model(), |r| r.get(1)));
    tx.execute("INSERT INTO personal_pal_providers(account_id,provider,model,ciphertext) VALUES($1,$2,$3,$4)
 ON CONFLICT(account_id,provider) DO UPDATE SET model=$3,ciphertext=$4,revision=personal_pal_providers.revision+1,updated_at=now(),
 models=CASE WHEN NOT $5 THEN personal_pal_providers.models END,
 models_checked_at=CASE WHEN NOT $5 THEN personal_pal_providers.models_checked_at END,
 models_error=CASE WHEN NOT $5 THEN personal_pal_providers.models_error END",
 &[&id,&code,&model,&ciphertext,&reset]).map_err(|_|internal())?;
    Ok(())
}

#[test]
fn provider_keys_are_bound_to_account_and_provider_and_can_be_rotated_and_removed() {
    use base64::Engine;
    let url = std::env::var("BOARDCRAFT_TEST_DATABASE_URL").unwrap();
    let mut db = postgres::Client::connect(&url, postgres::NoTls).unwrap();
    let mut tx = db.transaction().unwrap();
    let id = Uuid::new_v4();
    tx.batch_execute(&format!("CREATE SCHEMA pal_{}; SET LOCAL search_path TO pal_{}; CREATE TABLE accounts (id uuid PRIMARY KEY);", id.simple(), id.simple())).unwrap();
    tx.batch_execute(include_str!("../migrations/0026_pal_settings.sql"))
        .unwrap();
    tx.execute("INSERT INTO accounts VALUES ($1)", &[&id])
        .unwrap();
    crate::configure_protection(&base64::engine::general_purpose::STANDARD.encode([27; 32]))
        .unwrap();
    for (rev, key) in [(0, "local-original"), (1, "local-replacement")] {
        save_provider(
            &mut tx,
            id,
            OpenAi,
            rev,
            Some("gpt-4.1".into()),
            Some(key.into()),
        )
        .unwrap();
        let mut data: Vec<u8> = tx
            .query_one(
                "SELECT ciphertext FROM personal_pal_providers WHERE account_id=$1",
                &[&id],
            )
            .unwrap()
            .get(0);
        assert!(!data.windows(key.len()).any(|part| part == key.as_bytes()));
        assert!(
            crate::api_keys::open_provider(Uuid::new_v4(), OpenAi.code(), &mut data.clone())
                .is_none()
        );
        assert!(crate::api_keys::open_provider(id, DeepSeek.code(), &mut data.clone()).is_none());
        assert_eq!(
            crate::api_keys::open_provider(id, OpenAi.code(), &mut data).as_deref(),
            Some(key)
        );
    }
    assert!(save_provider(&mut tx, id, OpenAi, 1, None, None).is_err());
    save_provider(&mut tx, id, OpenAi, 2, None, None).unwrap();
    assert!(tx.query_one("SELECT ciphertext IS NULL AND revision=3 FROM personal_pal_providers WHERE account_id=$1",&[&id]).unwrap().get::<_,bool>(0));
    tx.rollback().unwrap();
}

fn read(tx: &mut Transaction<'_>, id: Uuid) -> FieldResult<SidekickSettings> {
    let name:String=tx.query_one("SELECT coalesce(p.display_name,a.username) FROM accounts a LEFT JOIN personal_profiles p ON p.account_id=a.id WHERE a.id=$1",&[&id]).map_err(|_|internal())?.get(0);
    let first = name.split_whitespace().next().unwrap_or("Your");
    let defaults = format!(
        "You are {first}'s Pal, their personal assistant within Boardcraft. Be practical, clear and collaborative. Help them understand their work and complete requested tasks."
    );
    let rows=tx.query(r#"SELECT provider,model,ciphertext IS NOT NULL,revision,
 to_char(updated_at AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'),
 to_char(models_checked_at AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'),models_error,models::text
 FROM personal_pal_providers WHERE account_id=$1"#,&[&id]).map_err(|_|internal())?;
    let mut providers = Vec::new();
    let mut models = Vec::<SidekickModel>::new();
    for provider in PROVIDERS {
        let row = rows.iter().find(|r| r.get::<_, &str>(0) == provider.code());
        if let Some(data) = row.and_then(|r| r.get::<_, Option<&str>>(7)) {
            models
                .extend(serde_json::from_str::<Vec<SidekickModel>>(data).map_err(|_| internal())?);
        }
        providers.push(SidekickProviderSetting {
            provider,
            model: row.map_or_else(|| provider.default_model().into(), |r| r.get(1)),
            has_key: row.is_some_and(|r| r.get(2)),
            revision: Long(row.map_or(0, |r| r.get(3))),
            updated_at: row.and_then(|r| r.get(4)),
            models_checked_at: row.and_then(|r| r.get(5)),
            models_error: row.and_then(|r| r.get(6)),
            uses_oauth: false,
            account_label: None,
            connection_error: None,
        });
    }
    let saved=tx.query_opt("SELECT name,personality,provider,model,reasoning,tools,revision FROM personal_pal_settings WHERE account_id=$1",&[&id]).map_err(|_|internal())?;
    let saved = saved.as_ref();
    let selected = saved
        .and_then(|r| {
            providers
                .iter()
                .find(|p| p.provider.code() == r.get::<_, &str>(2))
        })
        .or_else(|| providers.iter().find(|p| p.has_key))
        .unwrap_or(&providers[0]);
    let provider = selected.provider;
    let model = saved.map_or_else(|| selected.model.clone(), |r| r.get(3));
    let reasoning = saved.and_then(|r| r.get(4)).or_else(|| {
        models
            .iter()
            .find(|m| m.provider == provider && m.id == model)
            .cloned()
            .unwrap_or_else(|| describe(provider, &model, &Value::Null))
            .default_reasoning
    });
    let personal = PersonalSidekick {
        id: format!("sidekick:{id}"),
        owner_id: id.to_string(),
        name: saved.map_or_else(|| format!("{first}'s Pal"), |r| r.get(0)),
        personality: saved.map_or_else(|| defaults.clone(), |r| r.get(1)),
        default_personality: defaults,
        provider,
        model,
        reasoning,
        tools: saved.map_or_else(
            || PERMISSIONS.iter().map(|t| t.0.into()).collect(),
            |r| r.get(5),
        ),
        revision: Long(saved.map_or(0, |r| r.get(6))),
    };
    Ok(SidekickSettings {
        personal,
        providers,
        models,
        recent_models: vec![],
        available_tools: PERMISSIONS
            .iter()
            .map(|&(id, name, description)| SidekickToolPermission {
                id: id.into(),
                name: name.into(),
                description: description.into(),
            })
            .collect(),
        allow_sidekick_to_sidekick_mentions: true,
        allow_users_to_mention_other_sidekicks: false,
        connection_notice: None,
    })
}

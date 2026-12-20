use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use boardcraft_account::api_keys;
use boardcraft_account::profile::{
    self, AddTimeOffEdit, MyWorkPreferencesEdit, MyWorkPreferencesRecord, ProfileEdit,
    RegionalEdit, RemoveTimeOffEdit, WorkingStatus, WorkingStatusEdit,
};
use boardcraft_account::settings::{
    self, AccountDefaultsEdit, AccountDefaultsRecord, AccountNameRecord, NotificationChannels,
    NotificationEdit, NotificationPreferences,
};
use boardcraft_account::theme;
use boardcraft_account::{self as account, Account, Role, Token};
use boardcraft_account::{search_history, search_profile};
use postgres::{Client, Config, NoTls};
use std::time::Duration;
use uuid::Uuid;

// Do not print database diagnostics or stored values from fixture failures.
#[track_caller]
fn checked<T, E>(result: Result<T, E>) -> T {
    result.ok().expect("account fixture operation failed")
}

struct Fixture {
    config: Config,
    schema: String,
    id: Uuid,
    username: String,
    email: String,
}

impl Fixture {
    fn new() -> Self {
        let url = std::env::var("BOARDCRAFT_TEST_DATABASE_URL")
            .expect("BOARDCRAFT_TEST_DATABASE_URL is required");
        let mut config: Config = checked(url.parse());
        assert_eq!(config.get_dbname(), Some("boardcraft_test"));
        let schema = format!("account_personal_test_{}", Uuid::new_v4().simple());
        config
            .connect_timeout(Duration::from_secs(5))
            .options(&format!(
                "-csearch_path={schema} -cstatement_timeout=10000 -clock_timeout=5000"
            ));
        let mut db = checked(config.connect(NoTls));
        checked(db.batch_execute(&format!("CREATE SCHEMA {schema}")));
        let fixture = Self {
            config,
            schema,
            id: Uuid::new_v4(),
            username: "Personal Owner".into(),
            email: "owner@example.test".into(),
        };
        checked(account::migrate(&fixture.config));
        let mut db = fixture.db();
        checked(db.batch_execute(concat!(
            include_str!("../../boardcraft-server/migrations/0004_theme.sql"),
            "\n",
            include_str!("../../boardcraft-server/migrations/0006_personal_settings.sql"),
            "\n",
            // The server migration also adds board columns. Stub only the unrelated
            // board tables it references so the personal-profile changes run as-is.
            "CREATE TABLE status_labels (column_id uuid, key text, label text, color text, position int, is_done boolean NOT NULL DEFAULT false);
             CREATE TABLE status_choices (id uuid, key text, label text, color text, position int);
             CREATE TABLE board_columns (kind text);
             CREATE TABLE board_items (board_id uuid NOT NULL, id uuid NOT NULL, PRIMARY KEY(board_id,id));
            ",
            include_str!("../../boardcraft-server/migrations/0007_my_work.sql"),
            "\n",
            include_str!("../../board/migrations/0027_personal_date_presentation.sql"),
            "\n",
            "CREATE TABLE workspaces (id uuid);
            ",
            include_str!("../../boardcraft-server/migrations/0018_account_access.sql"),
            "\n",
            "CREATE TABLE notification_deliveries (id uuid);
            ",
            include_str!("../../boardcraft-server/migrations/0025_notification_channels.sql"),
            "\n",
            "CREATE TABLE boards (id uuid PRIMARY KEY);
            ",
            include_str!("../../boardcraft-server/migrations/0023_account_defaults.sql"),
            "\n",
            include_str!("../../boardcraft-server/migrations/0005_quick_search.sql"),
            "\n",
            include_str!("../../boardcraft-server/migrations/0009_global_search.sql"),
        )));
        checked(db.execute(
            "INSERT INTO accounts(id, username, email, role, active) VALUES($1,$2,$3,'member',true)",
            &[&fixture.id, &fixture.username, &fixture.email],
        ));
        fixture
    }

    fn db(&self) -> Client {
        checked(self.config.connect(NoTls))
    }

    fn sql(&self, sql: &str) {
        checked(self.db().batch_execute(sql));
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let result = self
            .config
            .connect(NoTls)
            .and_then(|mut db| db.batch_execute(&format!("DROP SCHEMA {} CASCADE", self.schema)));
        if result.is_err() && std::thread::panicking() {
            eprintln!("also failed to clean up account fixture");
        } else {
            checked(result);
        }
    }
}

fn empty_profile_edit(expected_revision: i64, name: &str) -> ProfileEdit {
    ProfileEdit {
        expected_revision,
        name: name.into(),
        email: None,
        title: None,
        phone: None,
        mobile_phone: None,
        location: None,
        birthday: None,
        work_anniversary: None,
        avatar_data_url: None,
    }
}

#[test]
fn profile_title_and_notification_settings_keep_revision_and_nullable_fields() {
    let f = Fixture::new();
    let mut db = f.db();
    let missing = Uuid::new_v4();
    assert_eq!(
        settings::profile(&mut db, missing).unwrap_err(),
        settings::Error::NotFound
    );
    assert_eq!(
        settings::notification_settings(&mut db, missing).unwrap_err(),
        settings::Error::NotFound
    );

    let profile = checked(settings::profile(&mut db, f.id));
    assert_eq!(profile.id, f.id);
    assert_eq!(profile.name, f.username);
    assert_eq!(profile.email, f.email);
    assert_eq!(profile.role, Role::Member);
    assert_eq!(profile.title, None);
    assert_eq!(profile.phone, None);
    assert_eq!(profile.mobile_phone, None);
    assert_eq!(profile.location, None);
    assert_eq!(profile.birthday, None);
    assert_eq!(profile.work_anniversary, None);
    assert_eq!(profile.avatar_data_url, None);
    assert_eq!(profile.revision, 0);

    let mut tx = checked(db.transaction());
    let saved = checked(settings::save_profile_title(
        &mut tx,
        f.id,
        0,
        Some("  Lead  ".into()),
    ));
    assert_eq!(saved.title.as_deref(), Some("Lead"));
    assert_eq!(saved.revision, 1);
    assert_eq!(saved.phone, None);
    checked(tx.commit());

    let mut tx = checked(db.transaction());
    assert_eq!(
        settings::save_profile_title(&mut tx, f.id, 0, Some("Stale".into())).unwrap_err(),
        settings::Error::Conflict
    );
    drop(tx);
    let current = checked(settings::profile(&mut db, f.id));
    assert_eq!(current.title.as_deref(), Some("Lead"));
    assert_eq!(current.revision, 1);

    let mut tx = checked(db.transaction());
    for (revision, title) in [
        (-1, "Negative revision"),
        (i32::MAX as i64, "Out of range"),
        (1, "control\tcharacters"),
    ] {
        assert_eq!(
            settings::save_profile_title(&mut tx, f.id, revision, Some(title.into())).unwrap_err(),
            settings::Error::Invalid
        );
    }
    assert_eq!(
        settings::save_profile_title(&mut tx, f.id, 1, Some("x".repeat(161))).unwrap_err(),
        settings::Error::Invalid
    );
    drop(tx);

    let mut tx = checked(db.transaction());
    let cleared = checked(settings::save_profile_title(
        &mut tx,
        f.id,
        1,
        Some("   ".into()),
    ));
    assert_eq!(cleared.title, None);
    assert_eq!(cleared.revision, 2);
    checked(tx.commit());

    let mut tx = checked(db.transaction());
    checked(settings::save_profile_title(
        &mut tx,
        f.id,
        2,
        Some("Rolled back".into()),
    ));
    drop(tx);
    let current = checked(settings::profile(&mut db, f.id));
    assert_eq!(current.title, None);
    assert_eq!(current.revision, 2);

    let notifications = checked(settings::notification_settings(&mut db, f.id));
    assert_eq!(notifications.revision, 0);
    assert_eq!(notifications.email.as_deref(), Some(f.email.as_str()));
    assert_eq!(
        notifications.preferences,
        NotificationPreferences::default()
    );
    // Reading again does not create a second baseline or move the revision.
    assert_eq!(
        checked(settings::notification_settings(&mut db, f.id)),
        notifications
    );

    let chosen = NotificationPreferences {
        push_enabled: false,
        email_enabled: true,
        mentions: false,
        assignments: true,
        replies: false,
        reactions: true,
        automations: false,
    };
    let mut tx = checked(db.transaction());
    let saved = checked(settings::save_notification_settings(
        &mut tx,
        f.id,
        NotificationEdit {
            expected_revision: 0,
            email: Some(" owner@example.test ".into()),
            preferences: chosen.clone(),
        },
    ));
    assert_eq!(saved.revision, 1);
    assert_eq!(saved.email.as_deref(), Some("owner@example.test"));
    assert_eq!(saved.preferences, chosen);
    checked(tx.commit());

    let mut tx = checked(db.transaction());
    assert_eq!(
        settings::save_notification_settings(
            &mut tx,
            f.id,
            NotificationEdit {
                expected_revision: 0,
                email: Some("stale@example.test".into()),
                preferences: NotificationPreferences::default(),
            },
        )
        .unwrap_err(),
        settings::Error::Conflict
    );
    for (revision, email) in [
        (1, Some("Owner <owner@example.test>".into())),
        (1, Some("owner@example.test, other@example.test".into())),
        (1, Some("owner@localhost".into())),
        (1, Some("owner example@test.test".into())),
        (-1, Some("valid@example.test".into())),
    ] {
        assert_eq!(
            settings::save_notification_settings(
                &mut tx,
                f.id,
                NotificationEdit {
                    expected_revision: revision,
                    email,
                    preferences: chosen.clone(),
                },
            )
            .unwrap_err(),
            settings::Error::Invalid
        );
    }
    drop(tx);
    let current = checked(settings::notification_settings(&mut db, f.id));
    assert_eq!(current.revision, 1);
    assert_eq!(current.preferences, chosen);

    let mut tx = checked(db.transaction());
    let cleared = checked(settings::save_notification_settings(
        &mut tx,
        f.id,
        NotificationEdit {
            expected_revision: 1,
            email: None,
            preferences: NotificationPreferences::default(),
        },
    ));
    assert_eq!(cleared.revision, 2);
    assert_eq!(cleared.email, None);
    checked(tx.commit());

    let mut tx = checked(db.transaction());
    checked(settings::save_notification_settings(
        &mut tx,
        f.id,
        NotificationEdit {
            expected_revision: 2,
            email: Some("rolled-back@example.test".into()),
            preferences: chosen.clone(),
        },
    ));
    drop(tx);
    let current = checked(settings::notification_settings(&mut db, f.id));
    assert_eq!(current.revision, 2);
    assert_eq!(current.email, None);
    assert_eq!(current.preferences, NotificationPreferences::default());
}

#[test]
fn notification_channels_apply_defaults_and_reject_unavailable_switches() {
    let f = Fixture::new();
    let mut db = f.db();
    checked(settings::notification_settings(&mut db, f.id));
    let defaults = checked(settings::notification_channels(&mut db, f.id));
    assert_eq!(defaults, NotificationChannels::default());
    assert!(defaults.mention_in_app);
    assert!(defaults.reply_email);
    assert!(!defaults.reaction_email);
    assert!(!defaults.owned_item_update_in_app);

    assert_eq!(
        settings::email(Some(" owner@example.test ".into())),
        Ok(Some("owner@example.test".into()))
    );
    assert_eq!(settings::email(Some("   ".into())), Ok(None));
    assert_eq!(settings::email(None), Ok(None));
    for invalid in [
        "Owner <owner@example.test>",
        "owner@example.test, other@example.test",
        "owner@localhost",
        "@example.test",
        "owner@",
        "owner example@test.test",
    ] {
        assert_eq!(
            settings::email(Some(invalid.into())),
            Err(settings::Error::Invalid),
            "{invalid}"
        );
    }

    let mut changed = defaults.clone();
    changed.assignment_in_app = false;
    changed.assignment_email = false;
    changed.reply_email = false;
    changed.automation_email = false;
    changed.owned_item_update_in_app = true;
    changed.owned_item_update_email = true;
    let mut tx = checked(db.transaction());
    checked(settings::save_notification_channels(
        &mut tx, f.id, &changed,
    ));
    checked(tx.commit());
    assert_eq!(
        checked(settings::notification_channels(&mut db, f.id)),
        changed
    );
    // Saving channels alone does not advance the notification revision.
    assert_eq!(
        checked(settings::notification_settings(&mut db, f.id)).revision,
        0
    );

    let mut invalid = changed.clone();
    invalid.reaction_email = true;
    assert_eq!(
        settings::save_notification_channels(&mut db, f.id, &invalid).unwrap_err(),
        settings::Error::Invalid
    );
    let mut invalid = changed.clone();
    invalid.mention_in_app = false;
    assert_eq!(
        settings::save_notification_channels(&mut db, f.id, &invalid).unwrap_err(),
        settings::Error::Invalid
    );
    assert_eq!(
        checked(settings::notification_channels(&mut db, f.id)),
        changed
    );

    let missing = Uuid::new_v4();
    assert_eq!(
        settings::notification_channels(&mut db, missing).unwrap_err(),
        settings::Error::NotFound
    );
    assert_eq!(
        settings::save_notification_channels(&mut db, missing, &changed).unwrap_err(),
        settings::Error::NotFound
    );

    let mut tx = checked(db.transaction());
    let mut rolled = changed.clone();
    rolled.mention_email = false;
    checked(settings::save_notification_channels(&mut tx, f.id, &rolled));
    drop(tx);
    assert_eq!(
        checked(settings::notification_channels(&mut db, f.id)),
        changed
    );

    // Older rows stored only the switches they knew about. Absent switches keep
    // the defaults the reader last saw, including the fixed ones.
    checked(db.execute(
        "UPDATE account_notification_preferences SET channels='{\"reply_email\":false}'::jsonb WHERE account_id=$1",
        &[&f.id],
    ));
    let partial = checked(settings::notification_channels(&mut db, f.id));
    let expected = NotificationChannels {
        reply_email: false,
        ..Default::default()
    };
    assert_eq!(partial, expected);
}

#[test]
fn theme_preferences_are_independent_per_surface_and_ignore_absent_rows() {
    let f = Fixture::new();
    let mut db = f.db();
    assert_eq!(checked(theme::preference(&mut db, f.id, "app")), "system");
    assert_eq!(checked(theme::preference(&mut db, f.id, "web")), "system");
    checked(theme::set_preference(&mut db, f.id, "app", "dark"));
    assert_eq!(checked(theme::preference(&mut db, f.id, "app")), "dark");
    assert_eq!(checked(theme::preference(&mut db, f.id, "web")), "system");

    let mut tx = checked(db.transaction());
    checked(theme::set_preference(&mut tx, f.id, "web", "light"));
    checked(tx.commit());
    assert_eq!(checked(theme::preference(&mut db, f.id, "web")), "light");

    checked(theme::set_preference(&mut db, f.id, "app", "night"));
    assert_eq!(checked(theme::preference(&mut db, f.id, "app")), "night");

    for surface in ["mobile", "", "APP"] {
        assert_eq!(
            theme::set_preference(&mut db, f.id, surface, "light").unwrap_err(),
            theme::Error::Invalid
        );
    }
    for preference in ["contrast", "", "DARK"] {
        assert_eq!(
            theme::set_preference(&mut db, f.id, "app", preference).unwrap_err(),
            theme::Error::Invalid
        );
    }
    assert_eq!(checked(theme::preference(&mut db, f.id, "app")), "night");
    assert_eq!(checked(theme::preference(&mut db, f.id, "web")), "light");

    let mut tx = checked(db.transaction());
    checked(theme::set_preference(&mut tx, f.id, "app", "light"));
    drop(tx);
    assert_eq!(checked(theme::preference(&mut db, f.id, "app")), "night");
}

#[test]
fn personal_profile_regional_status_and_time_off_share_the_combined_revision() {
    let f = Fixture::new();
    let mut db = f.db();

    let mut tx = checked(db.transaction());
    let baseline = checked(profile::lock(&mut tx, f.id));
    assert_eq!(baseline.profile.id, f.id);
    assert_eq!(baseline.profile.name, f.username);
    assert_eq!(baseline.profile.revision, 0);
    assert_eq!(baseline.notification.revision, 0);
    assert_eq!(
        baseline.notification.email.as_deref(),
        Some(f.email.as_str())
    );
    assert_eq!(
        baseline.notification.preferences,
        NotificationPreferences::default()
    );
    assert_eq!(baseline.display_name, None);
    assert_eq!(baseline.time_zone, "Australia/Brisbane");
    assert_eq!(baseline.week_start, "monday");
    assert_eq!(baseline.date_format, "DAY_FIRST");
    assert_eq!(baseline.time_format, "TWENTY_FOUR_HOUR");
    assert!(baseline.time_off.is_empty());
    assert_eq!(baseline.working_status, WorkingStatus::default());
    assert_eq!(baseline.channels, NotificationChannels::default());
    assert_eq!(baseline.today.len(), 10);
    assert!(
        baseline
            .time_zones
            .iter()
            .any(|zone| zone.name == "Australia/Brisbane")
    );
    checked(tx.rollback());

    // Dropping the transaction above rolled back the baseline rows; the next
    // lock materialises them again from the same revision-zero defaults.
    let mut tx = checked(db.transaction());
    let baseline = checked(profile::lock(&mut tx, f.id));
    assert_eq!(baseline.profile.revision, 0);
    assert_eq!(baseline.notification.revision, 0);
    assert_eq!(
        profile::require_revision(&mut tx, f.id, 1).unwrap_err(),
        profile::Error::Conflict
    );
    checked(profile::require_revision(&mut tx, f.id, 0));

    checked(profile::save_profile(
        &mut tx,
        f.id,
        ProfileEdit {
            expected_revision: 0,
            name: "  Local Alias  ".into(),
            email: Some(" alias@example.test ".into()),
            title: Some(" Lead ".into()),
            phone: Some(" 123 ".into()),
            mobile_phone: Some("   ".into()),
            location: None,
            birthday: Some("1990-02-03".into()),
            work_anniversary: Some("2020-01-02".into()),
            avatar_data_url: None,
        },
    ));
    checked(tx.commit());
    let loaded = checked(profile::load(&mut db, f.id));
    assert_eq!(loaded.display_name.as_deref(), Some("Local Alias"));
    // The account's own username is unchanged; the alias is a profile field.
    assert_eq!(loaded.profile.name, f.username);
    assert_eq!(
        loaded.notification.email.as_deref(),
        Some("alias@example.test")
    );
    // Updating the notification address through the profile form does not move
    // the notification revision; the profile revision carries the combined one.
    assert_eq!(loaded.notification.revision, 0);
    assert_eq!(loaded.profile.revision, 1);
    assert_eq!(loaded.profile.title.as_deref(), Some("Lead"));
    assert_eq!(loaded.profile.phone.as_deref(), Some("123"));
    assert_eq!(loaded.profile.mobile_phone, None);
    assert_eq!(loaded.profile.location, None);
    assert_eq!(loaded.profile.birthday.as_deref(), Some("1990-02-03"));
    assert_eq!(
        loaded.profile.work_anniversary.as_deref(),
        Some("2020-01-02")
    );
    assert_eq!(loaded.profile.avatar_data_url, None);

    let mut tx = checked(db.transaction());
    assert_eq!(
        profile::save_profile(
            &mut tx,
            f.id,
            ProfileEdit {
                expected_revision: 0,
                name: "Stale".into(),
                ..empty_profile_edit(0, "Stale")
            }
        )
        .unwrap_err(),
        profile::Error::Conflict
    );
    let mut invalid = empty_profile_edit(1, "Valid");
    assert_eq!(
        profile::save_profile(
            &mut tx,
            f.id,
            ProfileEdit {
                name: "  ".into(),
                ..invalid.clone()
            }
        )
        .unwrap_err(),
        profile::Error::Invalid
    );
    for edit in [
        ProfileEdit {
            name: "Bad\tName".into(),
            ..invalid.clone()
        },
        ProfileEdit {
            name: "x".repeat(161),
            ..invalid.clone()
        },
        ProfileEdit {
            email: Some("Owner <owner@example.test>".into()),
            ..invalid.clone()
        },
        ProfileEdit {
            title: Some("Bad\nTitle".into()),
            ..invalid.clone()
        },
        ProfileEdit {
            birthday: Some("1990-2-3".into()),
            ..invalid.clone()
        },
        ProfileEdit {
            birthday: Some("2026-02-30".into()),
            ..invalid.clone()
        },
    ] {
        assert_eq!(
            profile::save_profile(&mut tx, f.id, edit).unwrap_err(),
            profile::Error::Invalid
        );
    }
    invalid.name = "Valid".into();
    invalid.location = Some("x".repeat(501));
    assert_eq!(
        profile::save_profile(&mut tx, f.id, invalid).unwrap_err(),
        profile::Error::Invalid
    );
    drop(tx);
    let current = checked(profile::load(&mut db, f.id));
    assert_eq!(current.display_name.as_deref(), Some("Local Alias"));
    assert_eq!(current.profile.revision, 1);
    assert_eq!(current.profile.title.as_deref(), Some("Lead"));
    assert_eq!(
        current.notification.email.as_deref(),
        Some("alias@example.test")
    );

    let mut tx = checked(db.transaction());
    checked(profile::save_profile(
        &mut tx,
        f.id,
        ProfileEdit {
            expected_revision: 1,
            name: "Alias".into(),
            email: None,
            title: None,
            phone: None,
            mobile_phone: Some("555".into()),
            location: None,
            birthday: None,
            work_anniversary: None,
            avatar_data_url: None,
        },
    ));
    checked(tx.commit());
    let loaded = checked(profile::load(&mut db, f.id));
    assert_eq!(loaded.display_name.as_deref(), Some("Alias"));
    assert_eq!(loaded.notification.email, None);
    assert_eq!(loaded.profile.mobile_phone.as_deref(), Some("555"));
    assert_eq!(loaded.profile.title, None);
    assert_eq!(loaded.profile.birthday, None);
    assert_eq!(loaded.profile.revision, 2);

    let mut tx = checked(db.transaction());
    checked(profile::save_profile(
        &mut tx,
        f.id,
        empty_profile_edit(2, "Rolled back"),
    ));
    drop(tx);
    let current = checked(profile::load(&mut db, f.id));
    assert_eq!(current.display_name.as_deref(), Some("Alias"));
    assert_eq!(current.profile.revision, 2);

    // Regional preferences compare the combined revision and project date/time
    // presentation into personal_users with lower-case stored values.
    let mut tx = checked(db.transaction());
    for edit in [
        RegionalEdit {
            expected_revision: 2,
            time_zone: "Mars/Olympus".into(),
            date_format: "DAY_FIRST".into(),
            time_format: "TWENTY_FOUR_HOUR".into(),
            week_start: "monday".into(),
        },
        RegionalEdit {
            expected_revision: 2,
            time_zone: "UTC".into(),
            date_format: "day_first".into(),
            time_format: "TWENTY_FOUR_HOUR".into(),
            week_start: "monday".into(),
        },
        RegionalEdit {
            expected_revision: 2,
            time_zone: "UTC".into(),
            date_format: "DAY_FIRST".into(),
            time_format: "TWENTY_FOUR_HOUR".into(),
            week_start: "Monday".into(),
        },
    ] {
        assert_eq!(
            profile::save_regional(&mut tx, f.id, edit).unwrap_err(),
            profile::Error::Invalid
        );
    }
    assert_eq!(
        profile::save_regional(
            &mut tx,
            f.id,
            RegionalEdit {
                expected_revision: 1,
                time_zone: "UTC".into(),
                date_format: "DAY_FIRST".into(),
                time_format: "TWENTY_FOUR_HOUR".into(),
                week_start: "monday".into(),
            }
        )
        .unwrap_err(),
        profile::Error::Conflict
    );
    drop(tx);
    let row = checked(db.query_one("SELECT count(*) FROM personal_users", &[]));
    assert_eq!(row.get::<_, i64>(0), 0);

    let mut tx = checked(db.transaction());
    checked(profile::save_regional(
        &mut tx,
        f.id,
        RegionalEdit {
            expected_revision: 2,
            time_zone: "America/Los_Angeles".into(),
            date_format: "MONTH_FIRST".into(),
            time_format: "TWELVE_HOUR".into(),
            week_start: "sunday".into(),
        },
    ));
    checked(tx.commit());
    let loaded = checked(profile::load(&mut db, f.id));
    assert_eq!(loaded.time_zone, "America/Los_Angeles");
    assert_eq!(loaded.week_start, "sunday");
    assert_eq!(loaded.date_format, "MONTH_FIRST");
    assert_eq!(loaded.time_format, "TWELVE_HOUR");
    assert_eq!(loaded.profile.revision, 3);
    assert_eq!(loaded.notification.revision, 0);
    let projection = checked(db.query_one(
        "SELECT revision,date_format,time_format FROM personal_users WHERE id=$1",
        &[&f.id],
    ));
    assert_eq!(projection.get::<_, i32>(0), 1);
    assert_eq!(projection.get::<_, String>(1), "month_first");
    assert_eq!(projection.get::<_, String>(2), "twelve_hour");

    let mut tx = checked(db.transaction());
    assert_eq!(
        profile::save_regional(
            &mut tx,
            f.id,
            RegionalEdit {
                expected_revision: 2,
                time_zone: "UTC".into(),
                date_format: "DAY_FIRST".into(),
                time_format: "TWENTY_FOUR_HOUR".into(),
                week_start: "monday".into(),
            }
        )
        .unwrap_err(),
        profile::Error::Conflict
    );
    checked(profile::save_regional(
        &mut tx,
        f.id,
        RegionalEdit {
            expected_revision: 3,
            time_zone: "UTC".into(),
            date_format: "DAY_FIRST".into(),
            time_format: "TWENTY_FOUR_HOUR".into(),
            week_start: "monday".into(),
        },
    ));
    checked(tx.commit());
    let loaded = checked(profile::load(&mut db, f.id));
    assert_eq!(loaded.time_zone, "UTC");
    assert_eq!(loaded.date_format, "DAY_FIRST");
    assert_eq!(loaded.time_format, "TWENTY_FOUR_HOUR");
    assert_eq!(loaded.profile.revision, 4);
    let projection = checked(db.query_one(
        "SELECT revision,date_format,time_format FROM personal_users WHERE id=$1",
        &[&f.id],
    ));
    assert_eq!(projection.get::<_, i32>(0), 2);
    assert_eq!(projection.get::<_, String>(1), "day_first");
    assert_eq!(projection.get::<_, String>(2), "twenty_four_hour");

    // Working status validates its dates and normalises the default status.
    let away = WorkingStatus {
        kind: "OUT_OF_OFFICE".into(),
        start_date: Some("2026-12-18".into()),
        end_date: Some("2026-12-21".into()),
        disable_notifications_while_away: true,
        disable_online_indication: false,
    };
    let mut tx = checked(db.transaction());
    assert_eq!(
        profile::save_working_status(
            &mut tx,
            f.id,
            WorkingStatusEdit {
                expected_revision: 4,
                working_status: WorkingStatus {
                    disable_online_indication: true,
                    ..away.clone()
                },
            }
        )
        .unwrap_err(),
        profile::Error::Invalid
    );
    assert_eq!(
        profile::save_working_status(
            &mut tx,
            f.id,
            WorkingStatusEdit {
                expected_revision: 4,
                working_status: WorkingStatus {
                    kind: "IN_OFFICE".into(),
                    start_date: Some("2026-12-18".into()),
                    end_date: None,
                    disable_notifications_while_away: false,
                    disable_online_indication: false,
                },
            }
        )
        .unwrap_err(),
        profile::Error::Invalid
    );
    for (start, end) in [
        ("2026-12-21", "2026-12-18"),
        ("2026-13-01", "2026-13-02"),
        ("2025-01-01", "2026-01-02"),
    ] {
        assert_eq!(
            profile::save_working_status(
                &mut tx,
                f.id,
                WorkingStatusEdit {
                    expected_revision: 4,
                    working_status: WorkingStatus {
                        start_date: Some(start.into()),
                        end_date: Some(end.into()),
                        ..away.clone()
                    },
                },
            )
            .unwrap_err(),
            profile::Error::Invalid
        );
    }
    assert_eq!(
        profile::save_working_status(
            &mut tx,
            f.id,
            WorkingStatusEdit {
                expected_revision: 4,
                working_status: WorkingStatus {
                    kind: "NOT_A_KIND".into(),
                    ..away.clone()
                },
            }
        )
        .unwrap_err(),
        profile::Error::Invalid
    );
    assert_eq!(
        profile::save_working_status(
            &mut tx,
            f.id,
            WorkingStatusEdit {
                expected_revision: 3,
                working_status: away.clone(),
            }
        )
        .unwrap_err(),
        profile::Error::Conflict
    );
    checked(profile::save_working_status(
        &mut tx,
        f.id,
        WorkingStatusEdit {
            expected_revision: 4,
            working_status: away.clone(),
        },
    ));
    checked(tx.commit());
    let loaded = checked(profile::load(&mut db, f.id));
    assert_eq!(loaded.working_status, away);
    assert_eq!(loaded.profile.revision, 5);

    let mut tx = checked(db.transaction());
    checked(profile::save_working_status(
        &mut tx,
        f.id,
        WorkingStatusEdit {
            expected_revision: 5,
            working_status: WorkingStatus {
                kind: "IN_OFFICE".into(),
                start_date: Some("2026-12-18".into()),
                end_date: Some("2026-12-21".into()),
                disable_notifications_while_away: true,
                disable_online_indication: false,
            },
        },
    ));
    checked(tx.commit());
    let loaded = checked(profile::load(&mut db, f.id));
    assert_eq!(loaded.working_status, WorkingStatus::default());
    assert_eq!(loaded.profile.revision, 6);

    let mut tx = checked(db.transaction());
    checked(profile::save_working_status(
        &mut tx,
        f.id,
        WorkingStatusEdit {
            expected_revision: 6,
            working_status: away.clone(),
        },
    ));
    drop(tx);
    let loaded = checked(profile::load(&mut db, f.id));
    assert_eq!(loaded.working_status, WorkingStatus::default());
    assert_eq!(loaded.profile.revision, 6);

    let mut db2 = f.db();
    assert_eq!(
        profile::weekdays(&mut db2, "2026-12-18", "2026-12-21").unwrap(),
        2
    );
    for (start, end) in [
        ("2026-12-21", "2026-12-18"),
        ("2026-13-01", "2026-13-02"),
        ("2025-01-01", "2026-01-02"),
        ("1899-12-31", "1900-01-02"),
        ("2100-12-30", "2101-01-02"),
    ] {
        assert_eq!(
            profile::weekdays(&mut db2, start, end).unwrap_err(),
            profile::Error::Invalid
        );
    }

    // Time off is an ordered JSON array with idempotent duplicate add/remove.
    let entry = Uuid::new_v4();
    let mut tx = checked(db.transaction());
    assert_eq!(
        profile::add_time_off(
            &mut tx,
            f.id,
            AddTimeOffEdit {
                expected_revision: 6,
                id: Uuid::nil(),
                start_date: "2026-12-18".into(),
                end_date: "2026-12-21".into(),
            }
        )
        .unwrap_err(),
        profile::Error::Invalid
    );
    assert_eq!(
        profile::add_time_off(
            &mut tx,
            f.id,
            AddTimeOffEdit {
                expected_revision: 5,
                id: entry,
                start_date: "2026-12-18".into(),
                end_date: "2026-12-21".into(),
            }
        )
        .unwrap_err(),
        profile::Error::Conflict
    );
    assert_eq!(
        profile::add_time_off(
            &mut tx,
            f.id,
            AddTimeOffEdit {
                expected_revision: 6,
                id: entry,
                start_date: "2026-12-21".into(),
                end_date: "2026-12-18".into(),
            }
        )
        .unwrap_err(),
        profile::Error::Invalid
    );
    checked(profile::add_time_off(
        &mut tx,
        f.id,
        AddTimeOffEdit {
            expected_revision: 6,
            id: entry,
            start_date: "2026-12-18".into(),
            end_date: "2026-12-21".into(),
        },
    ));
    checked(tx.commit());
    let loaded = checked(profile::load(&mut db, f.id));
    assert_eq!(loaded.time_off.len(), 1);
    assert_eq!(loaded.time_off[0].id, entry);
    assert_eq!(loaded.time_off[0].start_date, "2026-12-18");
    assert_eq!(loaded.time_off[0].end_date, "2026-12-21");
    assert_eq!(loaded.time_off[0].days, 2);
    assert!(!loaded.time_off[0].removed);
    assert_eq!(loaded.profile.revision, 7);

    let mut tx = checked(db.transaction());
    checked(profile::add_time_off(
        &mut tx,
        f.id,
        AddTimeOffEdit {
            expected_revision: 0,
            id: entry,
            start_date: "2026-12-18".into(),
            end_date: "2026-12-21".into(),
        },
    ));
    checked(tx.commit());
    let loaded = checked(profile::load(&mut db, f.id));
    assert_eq!(loaded.time_off.len(), 1);
    assert_eq!(loaded.profile.revision, 7);

    let mut tx = checked(db.transaction());
    assert_eq!(
        profile::add_time_off(
            &mut tx,
            f.id,
            AddTimeOffEdit {
                expected_revision: 7,
                id: entry,
                start_date: "2026-12-19".into(),
                end_date: "2026-12-21".into(),
            }
        )
        .unwrap_err(),
        profile::Error::TimeOffConflict
    );
    let second = Uuid::new_v4();
    checked(profile::add_time_off(
        &mut tx,
        f.id,
        AddTimeOffEdit {
            expected_revision: 7,
            id: second,
            start_date: "2026-12-24".into(),
            end_date: "2026-12-25".into(),
        },
    ));
    checked(tx.commit());
    let loaded = checked(profile::load(&mut db, f.id));
    assert_eq!(loaded.time_off.len(), 2);
    assert_eq!(loaded.time_off[0].id, entry);
    assert_eq!(loaded.time_off[1].id, second);
    assert!(loaded.time_off[1].days > 0);
    assert_eq!(loaded.profile.revision, 8);

    let mut tx = checked(db.transaction());
    let missing = Uuid::new_v4();
    assert_eq!(
        profile::remove_time_off(
            &mut tx,
            f.id,
            RemoveTimeOffEdit {
                expected_revision: 8,
                id: missing,
            }
        )
        .unwrap_err(),
        profile::Error::NotFound
    );
    assert_eq!(
        profile::remove_time_off(
            &mut tx,
            f.id,
            RemoveTimeOffEdit {
                expected_revision: 7,
                id: entry,
            }
        )
        .unwrap_err(),
        profile::Error::Conflict
    );
    checked(profile::remove_time_off(
        &mut tx,
        f.id,
        RemoveTimeOffEdit {
            expected_revision: 8,
            id: entry,
        },
    ));
    checked(tx.commit());
    let loaded = checked(profile::load(&mut db, f.id));
    assert!(loaded.time_off[0].removed);
    assert!(!loaded.time_off[1].removed);
    assert_eq!(loaded.profile.revision, 9);

    let mut tx = checked(db.transaction());
    checked(profile::remove_time_off(
        &mut tx,
        f.id,
        RemoveTimeOffEdit {
            expected_revision: 0,
            id: entry,
        },
    ));
    checked(tx.commit());
    let loaded = checked(profile::load(&mut db, f.id));
    assert_eq!(loaded.profile.revision, 9);
    assert!(loaded.time_off[0].removed);

    let mut tx = checked(db.transaction());
    checked(profile::add_time_off(
        &mut tx,
        f.id,
        AddTimeOffEdit {
            expected_revision: 9,
            id: Uuid::new_v4(),
            start_date: "2026-12-28".into(),
            end_date: "2026-12-29".into(),
        },
    ));
    drop(tx);
    let loaded = checked(profile::load(&mut db, f.id));
    assert_eq!(loaded.time_off.len(), 2);
    assert_eq!(loaded.profile.revision, 9);

    // GraphQL's combined check followed by a notification save advances only
    // the notification revision; the profile revision stays where it was.
    let mut tx = checked(db.transaction());
    checked(profile::require_revision(&mut tx, f.id, 9));
    assert_eq!(
        profile::require_revision(&mut tx, f.id, 8).unwrap_err(),
        profile::Error::Conflict
    );
    let mut channels = checked(settings::notification_channels(&mut tx, f.id));
    channels.assignment_in_app = false;
    checked(settings::save_notification_channels(
        &mut tx, f.id, &channels,
    ));
    let chosen = NotificationPreferences {
        push_enabled: false,
        email_enabled: true,
        mentions: false,
        assignments: true,
        replies: false,
        reactions: true,
        automations: false,
    };
    let saved = checked(settings::save_notification_settings(
        &mut tx,
        f.id,
        NotificationEdit {
            expected_revision: 0,
            email: Some("prefs@example.test".into()),
            preferences: chosen.clone(),
        },
    ));
    assert_eq!(saved.revision, 1);
    checked(tx.commit());
    let loaded = checked(profile::load(&mut db, f.id));
    assert!(!loaded.channels.assignment_in_app);
    assert_eq!(loaded.notification.revision, 1);
    assert_eq!(loaded.profile.revision, 9);
    assert_eq!(
        loaded.notification.email.as_deref(),
        Some("prefs@example.test")
    );
    assert_eq!(loaded.notification.preferences, chosen);

    let mut tx = checked(db.transaction());
    assert_eq!(
        profile::require_revision(&mut tx, f.id, 9).unwrap_err(),
        profile::Error::Conflict
    );
    assert_eq!(
        settings::save_notification_settings(
            &mut tx,
            f.id,
            NotificationEdit {
                expected_revision: 0,
                email: None,
                preferences: NotificationPreferences::default(),
            },
        )
        .unwrap_err(),
        settings::Error::Conflict
    );
    drop(tx);
    let current = checked(profile::load(&mut db, f.id));
    assert_eq!(current.notification.revision, 1);
    assert_eq!(current.notification.preferences, chosen);
}

#[test]
fn personal_api_keys_are_revision_checked_persisted_and_resolvable() {
    let f = Fixture::new();
    let mut db = f.db();
    assert_eq!(
        checked(api_keys::status(&mut db, f.id)),
        api_keys::KeyStatusRecord::default()
    );

    let mut tx = checked(db.transaction());
    let plan = checked(api_keys::lock(
        &mut tx,
        f.id,
        api_keys::Operation::Status,
        -5,
    ));
    assert_eq!(plan.revision, 0);
    assert!(plan.current.is_none());
    assert!(!plan.id.is_nil());
    assert_eq!(
        api_keys::lock(&mut tx, f.id, api_keys::Operation::Create, 1).unwrap_err(),
        api_keys::Error::Conflict
    );
    assert_eq!(
        api_keys::lock(&mut tx, f.id, api_keys::Operation::Reveal, 0).unwrap_err(),
        api_keys::Error::Missing
    );
    assert_eq!(
        api_keys::lock(&mut tx, f.id, api_keys::Operation::Regenerate, 0).unwrap_err(),
        api_keys::Error::Missing
    );
    assert_eq!(
        api_keys::lock(&mut tx, f.id, api_keys::Operation::Revoke, 1).unwrap_err(),
        api_keys::Error::Conflict
    );
    let rolled_back = checked(api_keys::lock(
        &mut tx,
        f.id,
        api_keys::Operation::Create,
        0,
    ));
    let rolled_back_id = rolled_back.id;
    assert!(!rolled_back_id.is_nil());
    assert!(rolled_back.current.is_none());
    checked(api_keys::store(
        &mut tx,
        f.id,
        rolled_back_id,
        b"rolled-back-verifier",
        b"rolled-back-ciphertext",
        "bc_rolledback1",
    ));
    drop(tx);
    assert_eq!(
        checked(api_keys::status(&mut db, f.id)),
        api_keys::KeyStatusRecord::default()
    );
    assert_eq!(
        api_keys::resolve(&mut db, b"rolled-back-verifier").unwrap_err(),
        api_keys::Error::Rejected
    );

    let verifier = b"verifier-digest-1".to_vec();
    let ciphertext = b"protected-bytes-1".to_vec();
    let mut tx = checked(db.transaction());
    let plan = checked(api_keys::lock(
        &mut tx,
        f.id,
        api_keys::Operation::Create,
        0,
    ));
    let key_id = plan.id;
    assert!(!key_id.is_nil());
    assert_ne!(key_id, rolled_back_id);
    checked(api_keys::store(
        &mut tx,
        f.id,
        key_id,
        &verifier,
        &ciphertext,
        "bc_1234567890",
    ));
    checked(tx.commit());

    let status = checked(api_keys::status(&mut db, f.id));
    assert_eq!(status.revision, 1);
    assert_eq!(status.prefix.as_deref(), Some("bc_1234567890"));
    assert!(status.created.is_some());
    assert_eq!(status.used, None);
    assert_eq!(
        checked(api_keys::resolve(&mut db, &verifier)),
        Account {
            id: f.id,
            role: Role::Member,
        }
    );
    assert_eq!(
        api_keys::resolve(&mut db, b"unknown-verifier").unwrap_err(),
        api_keys::Error::Rejected
    );
    checked(api_keys::mark_used(&mut db, &verifier));
    let status = checked(api_keys::status(&mut db, f.id));
    assert!(status.used.is_some());

    f.sql("UPDATE accounts SET active=false");
    assert_eq!(
        api_keys::resolve(&mut db, &verifier).unwrap_err(),
        api_keys::Error::Rejected
    );
    f.sql("UPDATE accounts SET active=true");

    let mut tx = checked(db.transaction());
    assert_eq!(
        api_keys::lock(&mut tx, f.id, api_keys::Operation::Create, 1).unwrap_err(),
        api_keys::Error::AlreadyExists
    );
    assert_eq!(
        api_keys::lock(&mut tx, f.id, api_keys::Operation::Create, 0).unwrap_err(),
        api_keys::Error::Conflict
    );
    let reveal = checked(api_keys::lock(
        &mut tx,
        f.id,
        api_keys::Operation::Reveal,
        1,
    ));
    assert_eq!(reveal.id, key_id);
    let current = reveal.current.as_ref().unwrap();
    assert_eq!(current.ciphertext.as_deref(), Some(ciphertext.as_slice()));
    assert_eq!(current.verifier.as_deref(), Some(verifier.as_slice()));

    let rotated = checked(api_keys::lock(
        &mut tx,
        f.id,
        api_keys::Operation::Regenerate,
        1,
    ));
    assert_eq!(rotated.id, key_id);
    let verifier2 = b"verifier-digest-2".to_vec();
    let ciphertext2 = b"protected-bytes-2".to_vec();
    checked(api_keys::store(
        &mut tx,
        f.id,
        key_id,
        &verifier2,
        &ciphertext2,
        "bc_abcdefghij",
    ));
    checked(tx.commit());
    let status = checked(api_keys::status(&mut db, f.id));
    assert_eq!(status.revision, 2);
    assert_eq!(status.prefix.as_deref(), Some("bc_abcdefghij"));
    assert_eq!(status.used, None);
    assert!(status.created.is_some());
    assert_eq!(
        api_keys::resolve(&mut db, &verifier).unwrap_err(),
        api_keys::Error::Rejected
    );
    assert_eq!(checked(api_keys::resolve(&mut db, &verifier2)).id, f.id);

    let mut tx = checked(db.transaction());
    let revoked = checked(api_keys::lock(
        &mut tx,
        f.id,
        api_keys::Operation::Revoke,
        2,
    ));
    assert_eq!(revoked.id, key_id);
    checked(api_keys::revoke(&mut tx, f.id));
    checked(tx.commit());
    let status = checked(api_keys::status(&mut db, f.id));
    assert_eq!(status.revision, 3);
    assert_eq!(status.prefix, None);
    assert_eq!(status.created, None);
    assert_eq!(status.used, None);
    assert_eq!(
        api_keys::resolve(&mut db, &verifier2).unwrap_err(),
        api_keys::Error::Rejected
    );
    // Marking an unknown or revoked verifier is a no-op.
    checked(api_keys::mark_used(&mut db, &verifier2));

    let mut tx = checked(db.transaction());
    assert_eq!(
        api_keys::lock(&mut tx, f.id, api_keys::Operation::Reveal, 3).unwrap_err(),
        api_keys::Error::Missing
    );
    assert_eq!(
        api_keys::lock(&mut tx, f.id, api_keys::Operation::Regenerate, 3).unwrap_err(),
        api_keys::Error::Missing
    );
    let recreated = checked(api_keys::lock(
        &mut tx,
        f.id,
        api_keys::Operation::Create,
        3,
    ));
    assert_eq!(recreated.id, key_id);
    assert!(recreated.current.as_ref().unwrap().prefix.is_none());
    let verifier3 = b"verifier-digest-3".to_vec();
    checked(api_keys::store(
        &mut tx,
        f.id,
        key_id,
        &verifier3,
        b"protected-bytes-3",
        "bc_zzzzzzzzzz",
    ));
    checked(tx.commit());
    let status = checked(api_keys::status(&mut db, f.id));
    assert_eq!(status.revision, 4);
    assert_eq!(status.prefix.as_deref(), Some("bc_zzzzzzzzzz"));
    assert_eq!(checked(api_keys::resolve(&mut db, &verifier3)).id, f.id);

    let mut tx = checked(db.transaction());
    checked(api_keys::lock(
        &mut tx,
        f.id,
        api_keys::Operation::Revoke,
        4,
    ));
    checked(api_keys::revoke(&mut tx, f.id));
    drop(tx);
    let status = checked(api_keys::status(&mut db, f.id));
    assert_eq!(status.revision, 4);
    assert_eq!(status.prefix.as_deref(), Some("bc_zzzzzzzzzz"));
    assert_eq!(checked(api_keys::resolve(&mut db, &verifier3)).id, f.id);

    f.sql(&format!(
        "UPDATE personal_api_keys SET revision={} WHERE account_id='{}'",
        i32::MAX,
        f.id
    ));
    let mut tx = checked(db.transaction());
    for operation in [
        api_keys::Operation::Revoke,
        api_keys::Operation::Reveal,
        api_keys::Operation::Regenerate,
        api_keys::Operation::Create,
    ] {
        assert_eq!(
            api_keys::lock(&mut tx, f.id, operation, i32::MAX).unwrap_err(),
            api_keys::Error::Conflict,
            "{operation:?}"
        );
    }
    let status = checked(api_keys::lock(
        &mut tx,
        f.id,
        api_keys::Operation::Status,
        0,
    ));
    assert_eq!(status.revision, i32::MAX);
    assert_eq!(status.current.as_ref().unwrap().id, key_id);
}

#[test]
fn account_defaults_and_name_compare_and_set_without_noop_revision_bumps() {
    let f = Fixture::new();
    let mut db = f.db();
    let initial_defaults = AccountDefaultsRecord {
        revision: 1,
        my_work: false,
        mentions: true,
        assignments: true,
        replies: true,
        reactions: true,
        automations: true,
        push_enabled: true,
    };
    assert_eq!(
        checked(settings::account_defaults(&mut db)),
        initial_defaults
    );
    let initial_name = AccountNameRecord {
        display_name: "Boardcraft".into(),
        revision: 1,
    };
    assert_eq!(checked(settings::account_name(&mut db)), initial_name);

    // Saving identical switches matches the revision but does not advance it.
    let mut tx = checked(db.transaction());
    let unchanged = checked(settings::save_account_defaults(
        &mut tx,
        AccountDefaultsEdit {
            expected_revision: 1,
            my_work: false,
            mentions: true,
            assignments: true,
            replies: true,
            reactions: true,
            automations: true,
            push_enabled: true,
        },
    ));
    assert_eq!(unchanged, initial_defaults);
    checked(tx.commit());

    let changed = AccountDefaultsEdit {
        expected_revision: 1,
        my_work: true,
        mentions: false,
        assignments: false,
        replies: false,
        reactions: false,
        automations: false,
        push_enabled: false,
    };
    let mut tx = checked(db.transaction());
    let saved = checked(settings::save_account_defaults(&mut tx, changed.clone()));
    assert_eq!(saved.revision, 2);
    assert!(saved.my_work);
    assert!(
        !saved.mentions
            && !saved.assignments
            && !saved.replies
            && !saved.reactions
            && !saved.automations
            && !saved.push_enabled
    );
    checked(tx.commit());
    assert_eq!(checked(settings::account_defaults(&mut db)), saved);
    // The defaults revision and the workspace name revision are independent.
    assert_eq!(checked(settings::account_name(&mut db)), initial_name);

    let mut tx = checked(db.transaction());
    let unchanged = checked(settings::save_account_defaults(
        &mut tx,
        AccountDefaultsEdit {
            expected_revision: 2,
            ..changed.clone()
        },
    ));
    assert_eq!(unchanged, saved);
    checked(tx.commit());

    let mut tx = checked(db.transaction());
    assert_eq!(
        settings::save_account_defaults(
            &mut tx,
            AccountDefaultsEdit {
                expected_revision: 1,
                mentions: true,
                ..changed.clone()
            },
        )
        .unwrap_err(),
        settings::Error::Conflict
    );
    drop(tx);
    assert_eq!(checked(settings::account_defaults(&mut db)), saved);

    let mut tx = checked(db.transaction());
    let rolled = checked(settings::save_account_defaults(
        &mut tx,
        AccountDefaultsEdit {
            expected_revision: 2,
            mentions: true,
            ..changed.clone()
        },
    ));
    assert_eq!(rolled.revision, 3);
    assert!(rolled.mentions);
    drop(tx);
    assert_eq!(checked(settings::account_defaults(&mut db)), saved);

    let mut tx = checked(db.transaction());
    assert_eq!(
        checked(settings::save_account_name(&mut tx, 1, "Boardcraft")),
        initial_name
    );
    checked(tx.commit());
    let mut tx = checked(db.transaction());
    let renamed = checked(settings::save_account_name(&mut tx, 1, "  New Account  "));
    assert_eq!(
        renamed,
        AccountNameRecord {
            display_name: "New Account".into(),
            revision: 2,
        }
    );
    checked(tx.commit());
    assert_eq!(checked(settings::account_name(&mut db)), renamed);
    assert_eq!(checked(settings::account_defaults(&mut db)), saved);

    let mut tx = checked(db.transaction());
    assert_eq!(
        checked(settings::save_account_name(&mut tx, 2, "New Account")),
        renamed
    );
    drop(tx);
    let too_long = "x".repeat(101);
    let mut tx = checked(db.transaction());
    for name in ["", "   ", "control\tname", too_long.as_str()] {
        assert_eq!(
            settings::save_account_name(&mut tx, 2, name).unwrap_err(),
            settings::Error::Invalid
        );
    }
    assert_eq!(
        settings::save_account_name(&mut tx, 1, "Stale Name").unwrap_err(),
        settings::Error::Conflict
    );
    drop(tx);
    assert_eq!(checked(settings::account_name(&mut db)), renamed);

    let mut tx = checked(db.transaction());
    let rolled = checked(settings::save_account_name(&mut tx, 2, "Rolled back"));
    assert_eq!(rolled.revision, 3);
    drop(tx);
    assert_eq!(checked(settings::account_name(&mut db)), renamed);
}

#[test]
fn personal_api_key_metadata_projects_id_and_iso_timestamps() {
    let f = Fixture::new();
    let mut db = f.db();
    assert_eq!(checked(api_keys::metadata(&mut db, f.id)), None);

    let mut tx = checked(db.transaction());
    let plan = checked(api_keys::lock(
        &mut tx,
        f.id,
        api_keys::Operation::Create,
        0,
    ));
    checked(api_keys::store(
        &mut tx,
        f.id,
        plan.id,
        b"metadata-rolled-verifier",
        b"metadata-rolled-ciphertext",
        "bc_metadata00",
    ));
    assert!(checked(api_keys::metadata(&mut tx, f.id)).is_some());
    drop(tx);
    assert_eq!(checked(api_keys::metadata(&mut db, f.id)), None);

    let verifier = b"metadata-verifier".to_vec();
    let mut tx = checked(db.transaction());
    let plan = checked(api_keys::lock(
        &mut tx,
        f.id,
        api_keys::Operation::Create,
        0,
    ));
    let key_id = plan.id;
    checked(api_keys::store(
        &mut tx,
        f.id,
        key_id,
        &verifier,
        b"metadata-ciphertext",
        "bc_metadata01",
    ));
    checked(tx.commit());

    let metadata = checked(api_keys::metadata(&mut db, f.id)).unwrap();
    assert_eq!(metadata.id, key_id);
    let direct = checked(db.query_one(
        r#"SELECT to_char(created_at AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.US"Z"'),
                  to_char(last_used_at AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.US"Z"')
           FROM personal_api_keys WHERE account_id=$1"#,
        &[&f.id],
    ));
    assert_eq!(metadata.created_at, direct.get::<_, Option<String>>(0));
    assert_eq!(metadata.last_used_at, None);
    let created = metadata.created_at.as_deref().unwrap();
    assert_eq!(created.len(), 27);
    assert!(created.contains('T') && created.ends_with('Z'));

    checked(api_keys::mark_used(&mut db, &verifier));
    let used = checked(api_keys::metadata(&mut db, f.id)).unwrap();
    assert_eq!(used.id, key_id);
    assert_eq!(used.created_at, metadata.created_at);
    let direct = checked(db.query_one(
        r#"SELECT to_char(last_used_at AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.US"Z"')
           FROM personal_api_keys WHERE account_id=$1"#,
        &[&f.id],
    ));
    assert_eq!(used.last_used_at, direct.get::<_, Option<String>>(0));
    let last_used = used.last_used_at.as_deref().unwrap();
    assert_eq!(last_used.len(), 27);
    assert!(last_used.contains('T') && last_used.ends_with('Z'));

    let mut tx = checked(db.transaction());
    checked(api_keys::lock(
        &mut tx,
        f.id,
        api_keys::Operation::Revoke,
        1,
    ));
    checked(api_keys::revoke(&mut tx, f.id));
    checked(tx.commit());
    let revoked = checked(api_keys::metadata(&mut db, f.id)).unwrap();
    assert_eq!(revoked.id, key_id);
    assert_eq!(revoked.created_at, None);
    assert_eq!(revoked.last_used_at, None);
}

#[test]
fn person_profile_reads_nullable_title_and_avatar() {
    let f = Fixture::new();
    let mut db = f.db();
    assert_eq!(checked(profile::person(&mut db, Uuid::new_v4())), None);
    let initial = checked(profile::person(&mut db, f.id)).unwrap();
    assert_eq!(initial.username, f.username);
    assert_eq!(initial.title, None);
    assert_eq!(initial.avatar_data_url, None);

    checked(db.execute(
        "INSERT INTO personal_profiles(account_id,title,avatar_data_url) VALUES($1,'',$2)",
        &[&f.id, &"data:image/png;base64,AAAA".to_string()],
    ));
    let empty_title = checked(profile::person(&mut db, f.id)).unwrap();
    assert_eq!(empty_title.username, f.username);
    assert_eq!(empty_title.title, None);
    assert_eq!(
        empty_title.avatar_data_url.as_deref(),
        Some("data:image/png;base64,AAAA")
    );

    checked(db.execute(
        "UPDATE personal_profiles SET title='Design lead' WHERE account_id=$1",
        &[&f.id],
    ));
    let titled = checked(profile::person(&mut db, f.id)).unwrap();
    assert_eq!(titled.title.as_deref(), Some("Design lead"));
    assert_eq!(
        titled.avatar_data_url.as_deref(),
        Some("data:image/png;base64,AAAA")
    );
}

fn row_count(db: &mut Client, table: &str, account: Uuid) -> i64 {
    checked(db.query_one(
        &format!("SELECT count(*) FROM {table} WHERE account_id=$1"),
        &[&account],
    ))
    .get(0)
}

#[test]
fn my_work_preferences_revision_conflict_and_rollback() {
    let f = Fixture::new();
    let mut db = f.db();
    assert_eq!(
        checked(profile::my_work_preferences(&mut db, f.id)),
        MyWorkPreferencesRecord::default()
    );

    // The first lock materialises the revision-zero default row; locking it
    // again must not reset the stored revision or selections.
    let mut tx = checked(db.transaction());
    let locked = checked(profile::lock_my_work_preferences(&mut tx, f.id));
    assert_eq!(locked, MyWorkPreferencesRecord::default());
    checked(tx.commit());
    assert_eq!(
        checked(profile::my_work_preferences(&mut db, f.id)),
        MyWorkPreferencesRecord::default()
    );

    let board = Uuid::new_v4();
    let edit = MyWorkPreferencesEdit {
        expected_revision: 0,
        board_ids: vec![board],
        person_ids: vec!["member-1".into()],
        hide_done: true,
    };
    let mut tx = checked(db.transaction());
    let saved = checked(profile::save_my_work_preferences(
        &mut tx,
        f.id,
        edit.clone(),
    ));
    assert_eq!(saved.revision, 1);
    assert_eq!(saved.board_ids, vec![board]);
    assert_eq!(saved.person_ids, vec!["member-1".to_string()]);
    assert!(saved.hide_done);
    checked(tx.commit());
    assert_eq!(checked(profile::my_work_preferences(&mut db, f.id)), saved);

    let mut tx = checked(db.transaction());
    assert_eq!(
        profile::save_my_work_preferences(&mut tx, f.id, edit.clone()).unwrap_err(),
        profile::Error::Conflict
    );
    drop(tx);
    assert_eq!(checked(profile::my_work_preferences(&mut db, f.id)), saved);

    // A matching-revision save always advances the revision, even when the
    // submitted selections equal the stored ones.
    let mut tx = checked(db.transaction());
    let same = checked(profile::save_my_work_preferences(
        &mut tx,
        f.id,
        MyWorkPreferencesEdit {
            expected_revision: 1,
            ..edit.clone()
        },
    ));
    assert_eq!(same.revision, 2);
    assert_eq!(same.board_ids, saved.board_ids);
    assert_eq!(same.person_ids, saved.person_ids);
    assert_eq!(same.hide_done, saved.hide_done);
    checked(tx.commit());

    let mut tx = checked(db.transaction());
    assert_eq!(
        checked(profile::lock_my_work_preferences(&mut tx, f.id)),
        same
    );
    drop(tx);

    let mut tx = checked(db.transaction());
    let rolled = checked(profile::save_my_work_preferences(
        &mut tx,
        f.id,
        MyWorkPreferencesEdit {
            expected_revision: 2,
            board_ids: vec![Uuid::new_v4()],
            person_ids: Vec::new(),
            hide_done: false,
        },
    ));
    assert_eq!(rolled.revision, 3);
    drop(tx);
    assert_eq!(checked(profile::my_work_preferences(&mut db, f.id)), same);
}

#[test]
fn quick_search_history_is_owned_trimmed_and_rollback_safe() {
    let f = Fixture::new();
    let mut db = f.db();
    let other = Uuid::new_v4();
    checked(db.execute(
        "INSERT INTO accounts(id,username,email,role,active)
         VALUES($1,'Other Person','other@example.test','member',true)",
        &[&other],
    ));
    assert!(checked(search_history::recent_queries(&mut db, f.id)).is_empty());

    let mut tx = checked(db.transaction());
    checked(search_history::record_query(&mut tx, f.id, "  ab  "));
    checked(search_history::record_query(&mut tx, f.id, "hello"));
    checked(search_history::record_query(&mut tx, f.id, "hello"));
    assert_eq!(
        search_history::record_query(&mut tx, f.id, "bad\tquery").unwrap_err(),
        search_history::Error::Invalid
    );
    let too_long = "x".repeat(241);
    assert_eq!(
        search_history::record_query(&mut tx, f.id, &too_long).unwrap_err(),
        search_history::Error::Invalid
    );
    checked(tx.commit());
    assert_eq!(
        checked(search_history::recent_queries(&mut db, f.id)),
        vec!["hello".to_string()]
    );
    assert_eq!(row_count(&mut db, "quick_search_queries", f.id), 1);

    let mut tx = checked(db.transaction());
    for index in 0..25 {
        checked(search_history::record_query(
            &mut tx,
            f.id,
            &format!("query-{index:02}"),
        ));
    }
    checked(search_history::record_query(&mut tx, other, "other query"));
    checked(tx.commit());
    assert_eq!(row_count(&mut db, "quick_search_queries", f.id), 20);
    assert_eq!(row_count(&mut db, "quick_search_queries", other), 1);
    let recents = checked(search_history::recent_queries(&mut db, f.id));
    assert_eq!(recents.len(), 8);
    assert!(
        recents
            .iter()
            .all(|query| query.starts_with("query-") || query == "hello")
    );
    assert_eq!(
        checked(search_history::recent_queries(&mut db, other)),
        vec!["other query".to_string()]
    );

    let item = Uuid::new_v4();
    let workspace = Uuid::new_v4();
    let mut tx = checked(db.transaction());
    assert_eq!(
        search_history::record_visit(&mut tx, f.id, "board", item).unwrap_err(),
        search_history::Error::Invalid
    );
    checked(search_history::record_visit(&mut tx, f.id, "item", item));
    checked(search_history::record_visit(&mut tx, f.id, "item", item));
    checked(search_history::record_visit(
        &mut tx,
        f.id,
        "workspace",
        workspace,
    ));
    checked(search_history::record_visit(&mut tx, other, "item", item));
    checked(tx.commit());
    assert_eq!(row_count(&mut db, "quick_search_visits", f.id), 2);
    assert_eq!(row_count(&mut db, "quick_search_visits", other), 1);
    let owned: i64 = checked(db.query_one(
        "SELECT count(*) FROM quick_search_visits
         WHERE account_id=$1 AND kind='item' AND target_id=$2",
        &[&f.id, &item],
    ))
    .get(0);
    assert_eq!(owned, 1);

    // Retention is bounded and scoped to the visiting account.
    let mut tx = checked(db.transaction());
    for index in 0..105u128 {
        checked(search_history::record_visit(
            &mut tx,
            f.id,
            "item",
            Uuid::from_u128(index + 1),
        ));
    }
    checked(tx.commit());
    assert_eq!(row_count(&mut db, "quick_search_visits", f.id), 100);
    assert_eq!(row_count(&mut db, "quick_search_visits", other), 1);
    let other_item: i64 = checked(db.query_one(
        "SELECT count(*) FROM quick_search_visits
         WHERE account_id=$1 AND kind='item' AND target_id=$2",
        &[&other, &item],
    ))
    .get(0);
    assert_eq!(other_item, 1);

    let rolled_visit = Uuid::new_v4();
    let mut tx = checked(db.transaction());
    checked(search_history::record_visit(
        &mut tx,
        f.id,
        "item",
        rolled_visit,
    ));
    checked(search_history::record_query(
        &mut tx,
        f.id,
        "rolled back query",
    ));
    drop(tx);
    assert_eq!(row_count(&mut db, "quick_search_visits", f.id), 100);
    assert_eq!(row_count(&mut db, "quick_search_queries", f.id), 20);
    let rolled: i64 = checked(db.query_one(
        "SELECT count(*) FROM quick_search_visits WHERE account_id=$1 AND target_id=$2",
        &[&f.id, &rolled_visit],
    ))
    .get(0);
    assert_eq!(rolled, 0);
    let rolled_query: i64 = checked(db.query_one(
        "SELECT count(*) FROM quick_search_queries WHERE account_id=$1 AND query=$2",
        &[&f.id, &"rolled back query"],
    ))
    .get(0);
    assert_eq!(rolled_query, 0);
}

#[test]
fn global_search_profile_upserts_and_rolls_back() {
    let f = Fixture::new();
    let mut db = f.db();
    assert_eq!(checked(search_profile::read(&mut db, f.id)), None);

    let mut tx = checked(db.transaction());
    assert_eq!(
        checked(search_profile::lock(&mut tx, f.id)),
        Some("{}".to_string())
    );
    drop(tx);
    assert_eq!(checked(search_profile::read(&mut db, f.id)), None);

    let mut tx = checked(db.transaction());
    assert_eq!(
        checked(search_profile::lock(&mut tx, f.id)),
        Some("{}".to_string())
    );
    checked(tx.commit());
    assert_eq!(
        checked(search_profile::read(&mut db, f.id)),
        Some("{}".to_string())
    );

    let first = r#"{"use_quick_search_for_toolbar":true,"saved_searches":[],"recent_searches":[]}"#;
    let mut tx = checked(db.transaction());
    assert_eq!(
        checked(search_profile::lock(&mut tx, f.id)),
        Some("{}".to_string())
    );
    checked(search_profile::save(&mut tx, f.id, first));
    checked(tx.commit());
    let stored = checked(search_profile::read(&mut db, f.id)).unwrap();
    let flag: String = checked(db.query_one(
        "SELECT data->>'use_quick_search_for_toolbar'
         FROM global_search_profiles WHERE account_id=$1",
        &[&f.id],
    ))
    .get(0);
    assert_eq!(flag, "true");
    assert_eq!(row_count(&mut db, "global_search_profiles", f.id), 1);

    let mut tx = checked(db.transaction());
    assert_eq!(
        checked(search_profile::lock(&mut tx, f.id)).as_deref(),
        Some(stored.as_str())
    );
    drop(tx);

    let mut tx = checked(db.transaction());
    checked(search_profile::lock(&mut tx, f.id));
    checked(search_profile::save(
        &mut tx,
        f.id,
        r#"{"use_quick_search_for_toolbar":false}"#,
    ));
    drop(tx);
    assert_eq!(
        checked(search_profile::read(&mut db, f.id)),
        Some(stored.clone())
    );

    let second = r#"{"use_quick_search_for_toolbar":false,"saved_searches":[{"id":"x"}],"recent_searches":[]}"#;
    let mut tx = checked(db.transaction());
    checked(search_profile::lock(&mut tx, f.id));
    checked(search_profile::save(&mut tx, f.id, second));
    checked(tx.commit());
    let flag: String = checked(db.query_one(
        "SELECT data->>'use_quick_search_for_toolbar'
         FROM global_search_profiles WHERE account_id=$1",
        &[&f.id],
    ))
    .get(0);
    assert_eq!(flag, "false");
    let saved_id: String = checked(db.query_one(
        "SELECT data->'saved_searches'->0->>'id'
         FROM global_search_profiles WHERE account_id=$1",
        &[&f.id],
    ))
    .get(0);
    assert_eq!(saved_id, "x");
}

fn test_token(byte: u8) -> Token {
    checked(Token::from_encoded(&URL_SAFE_NO_PAD.encode([byte; 32])))
}

#[test]
fn session_token_rotation_moves_one_session_digest_atomically() {
    let f = Fixture::new();
    let mut db = f.db();
    let issued = test_token(11);
    let browser = test_token(22);
    checked(db.execute(
        "INSERT INTO account_sessions(account_id,token_digest) VALUES($1,$2)",
        &[&f.id, &issued.digest_bytes()],
    ));
    assert_eq!(
        checked(account::resolve_on(&mut db, &issued)),
        Account {
            id: f.id,
            role: Role::Member,
        }
    );
    assert_eq!(
        account::resolve_on(&mut db, &browser).unwrap_err(),
        account::Error::Rejected
    );

    let mut tx = checked(db.transaction());
    assert!(checked(account::rotate_token(&mut tx, &issued, &browser)));
    drop(tx);
    assert_eq!(checked(account::resolve_on(&mut db, &issued)).id, f.id);
    assert_eq!(
        account::resolve_on(&mut db, &browser).unwrap_err(),
        account::Error::Rejected
    );

    let mut tx = checked(db.transaction());
    assert!(checked(account::rotate_token(&mut tx, &issued, &browser)));
    checked(tx.commit());
    assert_eq!(
        account::resolve_on(&mut db, &issued).unwrap_err(),
        account::Error::Rejected
    );
    assert_eq!(checked(account::resolve_on(&mut db, &browser)).id, f.id);

    // Replaying the same rotation does not remove the rotated session.
    assert!(!checked(account::rotate_token(&mut db, &issued, &browser)));
    assert_eq!(checked(account::resolve_on(&mut db, &browser)).id, f.id);
    assert!(!checked(account::rotate_token(
        &mut db,
        &test_token(33),
        &test_token(44),
    )));
}

#[test]
fn seed_passwordless_owner_inserts_an_active_review_owner() {
    let f = Fixture::new();
    let mut db = f.db();
    let id = Uuid::new_v4();
    checked(account::seed_passwordless_owner(
        &mut db,
        id,
        "Review",
        "review@example.invalid",
    ));
    let row = checked(db.query_one(
        "SELECT username,email,role,active,password_salt,password_verifier
         FROM accounts WHERE id=$1",
        &[&id],
    ));
    assert_eq!(row.get::<_, String>(0), "Review");
    assert_eq!(row.get::<_, String>(1), "review@example.invalid");
    assert_eq!(row.get::<_, String>(2), "owner");
    assert!(row.get::<_, bool>(3));
    assert_eq!(row.get::<_, Option<Vec<u8>>>(4), None);
    assert_eq!(row.get::<_, Option<Vec<u8>>>(5), None);
    assert_eq!(
        account::seed_passwordless_owner(&mut db, id, "Review", "review@example.invalid")
            .unwrap_err(),
        account::Error::Unavailable
    );
}

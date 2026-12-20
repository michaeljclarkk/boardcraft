//! Isolated PostgreSQL schema for the board ownership tests.

use boardcraft_board::store;
use postgres::{Client, Config, NoTls};
use uuid::Uuid;

fn test_config() -> Config {
    let url = std::env::var("BOARDCRAFT_TEST_DATABASE_URL")
        .expect("BOARDCRAFT_TEST_DATABASE_URL must name a disposable boardcraft test database");
    let config: Config = url.parse().expect("invalid PostgreSQL connection settings");
    assert_eq!(config.get_dbname(), Some("boardcraft_test"));
    config
}

/// One schema migrated with the board storage plus the server migrations that
/// own workspaces, favorites, visits and board ownership.
pub struct Database {
    schema: String,
    pub client: Client,
}

impl Database {
    pub fn new() -> Self {
        let base = test_config();
        let schema = format!("board_persistence_{}", Uuid::new_v4().simple());
        let mut public = base.connect(NoTls).unwrap();
        public
            .batch_execute(&format!("CREATE SCHEMA {schema}"))
            .unwrap();
        let mut config = base;
        config.options(&format!("-c search_path={schema}"));
        let mut client = config.connect(NoTls).unwrap();
        store::migrate(&mut client).unwrap();
        for migration in [
            include_str!("../../../account/migrations/0001_account_session.sql"),
            include_str!("../../../account/migrations/0002_owner.sql"),
            include_str!("../../../account/migrations/0003_teams.sql"),
            include_str!("../../../account/migrations/0004_directory.sql"),
            include_str!("../../../boardcraft-server/migrations/0001_private_board_access.sql"),
            include_str!("../../../boardcraft-server/migrations/0002_navigation.sql"),
            include_str!("../../../boardcraft-server/migrations/0003_home.sql"),
            include_str!("../../../boardcraft-server/migrations/0008_workspace_details.sql"),
            include_str!("../../../boardcraft-server/migrations/0013_board_state.sql"),
            include_str!("../../../boardcraft-server/migrations/0017_team_boards.sql"),
            include_str!("../../../boardcraft-server/migrations/0018_account_access.sql"),
            include_str!("../../../boardcraft-server/migrations/0021_workspace_archive.sql"),
            include_str!("../../../boardcraft-server/migrations/0023_account_defaults.sql"),
        ] {
            client.batch_execute(migration).unwrap();
        }
        Self { schema, client }
    }

    /// Insert an enabled account with the given role and return its identity.
    pub fn account(&mut self, role: &str) -> Uuid {
        let id = Uuid::new_v4();
        self.client
            .execute(
                "INSERT INTO accounts(id,username,email,role,active) VALUES($1,$2,$3,$4,true)",
                &[
                    &id,
                    &format!("account-{}", id.simple()),
                    &format!("{id}@example.test"),
                    &role,
                ],
            )
            .unwrap();
        id
    }
}

impl Drop for Database {
    fn drop(&mut self) {
        if let Ok(mut db) = test_config().connect(NoTls) {
            let _ = db.batch_execute(&format!("DROP SCHEMA {} CASCADE", self.schema));
        }
    }
}

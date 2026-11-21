//! SQLite connection setup and schema migrations.

use std::path::Path;

use rusqlite::Connection;
use rusqlite_migration::{M, Migrations};

use crate::Result;

/// Schema migrations, applied in order. Never edit a released migration — add a new one.
const MIGRATIONS: &[&str] = &[
    include_str!("../migrations/0001_init.sql"),
    include_str!("../migrations/0002_scan.sql"),
    include_str!("../migrations/0003_apply.sql"),
];

fn migrations() -> Migrations<'static> {
    Migrations::new(MIGRATIONS.iter().map(|sql| M::up(sql)).collect())
}

/// Open (or create) the database at `path` and bring the schema up to date.
pub fn open(path: &Path) -> Result<Connection> {
    let conn = Connection::open(path)?;
    // WAL lets the UI read while the indexer writes.
    conn.pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get::<_, String>(0))?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    prepare(conn)
}

/// In-memory database, for tests.
pub fn open_in_memory() -> Result<Connection> {
    prepare(Connection::open_in_memory()?)
}

fn prepare(mut conn: Connection) -> Result<Connection> {
    conn.pragma_update(None, "foreign_keys", "ON")?;
    // Scan, Apply and the API use separate connections; wait instead of failing on a lock.
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    migrations().to_latest(&mut conn)?;
    Ok(conn)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrations_are_valid() {
        migrations().validate().unwrap();
    }

    #[test]
    fn schema_has_expected_tables() {
        let conn = open_in_memory().unwrap();
        let mut stmt = conn
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
            .unwrap();
        let tables: Vec<String> = stmt
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        for t in [
            "assets",
            "decision_log",
            "decisions",
            "files",
            "group_members",
            "groups",
            "ops",
            "roots",
        ] {
            assert!(tables.iter().any(|x| x == t), "missing table {t}");
        }
    }

    #[test]
    fn decision_state_check_constraint_matches_enum() {
        use crate::model::DecisionState;
        let conn = open_in_memory().unwrap();
        conn.execute("INSERT INTO assets (id, created_at) VALUES (1, 0)", [])
            .unwrap();
        for &s in DecisionState::ALL {
            conn.execute(
                "INSERT OR REPLACE INTO decisions (asset_id, state, updated_at) VALUES (1, ?1, 0)",
                [s.as_str()],
            )
            .unwrap();
        }
        assert!(
            conn.execute(
                "INSERT OR REPLACE INTO decisions (asset_id, state, updated_at) VALUES (1, 'maybe', 0)",
                [],
            )
            .is_err()
        );
    }
}

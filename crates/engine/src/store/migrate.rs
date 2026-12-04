//! Plain SQL migrations counted by `PRAGMA user_version` (plan DP5).

use rusqlite::Connection;
use tracing::info;

use crate::error::EngineError;

const MIGRATIONS: &[&str] = &[
    include_str!("sql/0001_init.sql"),
    include_str!("sql/0002_name_locked.sql"),
    include_str!("sql/0003_streams.sql"),
];

/// Schema version this build writes.
pub const MIGRATION_COUNT: u32 = MIGRATIONS.len() as u32;

/// Applies the missing migrations, each in its own transaction that also sets
/// `user_version`. A database from a newer build is refused, never downgraded.
pub(super) fn run(conn: &mut Connection) -> Result<(), EngineError> {
    let current: u32 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if current > MIGRATION_COUNT {
        return Err(EngineError::DatabaseTooNew {
            found: current,
            known: MIGRATION_COUNT,
        });
    }
    for (index, sql) in MIGRATIONS.iter().enumerate().skip(current as usize) {
        let version = u32::try_from(index + 1).expect("fewer than 2^32 migrations");
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", version)?;
        tx.commit()?;
        info!(version, "database migrated");
    }
    Ok(())
}

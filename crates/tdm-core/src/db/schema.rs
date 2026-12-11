use rusqlite::{Connection, Result};

use crate::db::migrations::{migrate_database, MigrationOptions, LATEST_SCHEMA_VERSION};

/// Latest Download System V2 foundation schema version (re-exported for backward compatibility).
pub const SCHEMA_VERSION: i32 = LATEST_SCHEMA_VERSION;

/// Initializes or migrates an in-memory or already-opened SQLite connection using the
/// transactional additive migration engine (`v1 -> v2`).
pub fn initialize_database(conn: &mut Connection) -> Result<()> {
    let opts = MigrationOptions {
        create_snapshot_on_upgrade: false,
        forbid_production_appdata: true,
        fail_after_version_ddl_for_test: None,
    };
    migrate_database(conn, None, &opts)
        .map(|_| ())
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))
}

// Copyright 2026 Tuxzilla (https://tuxzilla.com)
// SPDX-License-Identifier: Apache-2.0

use complite::Database;

// safe to run every startup, the tables use IF NOT EXISTS
pub async fn migrate(db: &Database) -> Result<(), complite::Error> {
    db.execute_batch(include_str!("../migrations/20261209_init_schema.sql"))
        .await
}

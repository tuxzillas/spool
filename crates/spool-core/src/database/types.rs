use crate::Database;
use complite::Database as CompliteDatabase;

impl TryFrom<Database> for CompliteDatabase {
    type Error = Database;

    fn try_from(database: Database) -> Result<Self, Self::Error> {
        let Database::Sqlite(pool) = database;
        Ok(pool)
    }
}

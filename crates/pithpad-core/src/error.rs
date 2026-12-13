use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("note {0} not found")]
    NotFound(i64),
    #[error("note {0} is in the trash; restore it to edit it")]
    InTrash(i64),
    #[error("version {0} not found")]
    VersionNotFound(i64),
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("database was created by a newer Pithpad (schema {found}, this build knows {known})")]
    SchemaTooNew { found: i64, known: i64 },
}

pub type Result<T> = std::result::Result<T, Error>;

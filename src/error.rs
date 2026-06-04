use thiserror::Error;

/// Unified error type for the mini database engine.
#[derive(Debug, Error)]
pub enum DbError {
    #[error("Syntax error: {0}")]
    Syntax(String),

    #[error("Parse error: {0}")]
    Parse(String),

    #[error("Execution error: {0}")]
    Execution(String),

    #[error("Storage error: {0}")]
    Storage(String),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Table not found: '{0}'")]
    TableNotFound(String),

    #[error("Column not found: '{0}'")]
    ColumnNotFound(String),

    #[error("Table already exists: '{0}'")]
    DuplicateTable(String),

    #[error("Type mismatch: expected {expected}, got {got}")]
    TypeMismatch { expected: String, got: String },

    #[error("Primary key violation: duplicate key in table '{table}'")]
    PrimaryKeyViolation { table: String },

    #[error("Internal error: {0}")]
    Internal(String),
}

/// Convenience Result alias used throughout the crate.
pub type Result<T> = std::result::Result<T, DbError>;

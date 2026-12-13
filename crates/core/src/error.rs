use serde::{Serialize, Serializer};

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),

    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("not found: {0}")]
    NotFound(String),

    #[error("invalid input: {0}")]
    Invalid(String),

    /// Authentication failures: bad credentials, a dead session, or an internal
    /// password-hashing error. Maps to HTTP 401 in the server adapter.
    #[error("auth error: {0}")]
    Auth(String),

    #[error("nothing to undo")]
    NothingToUndo,

    #[error("nothing to redo")]
    NothingToRedo,

    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    /// Failures from the AI features: no API key configured, the Anthropic API
    /// being unreachable/unauthorized, or returning output we can't parse.
    #[error("AI service error: {0}")]
    Ai(String),

    /// Backup destination failures (e.g. the Dropbox API, or a snapshot upload).
    #[error("backup error: {0}")]
    Backup(String),

    /// Exchange-rate sync failures: CoinGecko unreachable, rate-limited, or
    /// returning output we can't parse.
    #[error("exchange-rate error: {0}")]
    Rates(String),

    /// Wallet-sync failures: the blockchain explorer unreachable, erroring, or
    /// returning output we can't parse.
    #[error("wallet sync error: {0}")]
    WalletSync(String),
}

impl Serialize for AppError {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_string())
    }
}

pub type AppResult<T> = Result<T, AppError>;

use super::BuildErrors;

/// What `main` returns. Every variant prints a readable message (also through `Debug`, which is
/// what Rust prints when `main` returns an error).
pub enum Error {
    Build(BuildErrors),
    Database(sqlx::Error),
    Io(std::io::Error),
    /// A missing or invalid environment variable or configuration value.
    Config(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Build(e) => write!(f, "{e}"),
            Error::Database(e) => write!(f, "database error: {e}"),
            Error::Io(e) => write!(f, "io error: {e}"),
            Error::Config(message) => write!(f, "configuration error: {message}"),
        }
    }
}

impl std::fmt::Debug for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self}")
    }
}

impl std::error::Error for Error {}

impl From<BuildErrors> for Error {
    fn from(e: BuildErrors) -> Self {
        Error::Build(e)
    }
}

impl From<sqlx::Error> for Error {
    fn from(e: sqlx::Error) -> Self {
        Error::Database(e)
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

impl From<std::num::ParseIntError> for Error {
    fn from(e: std::num::ParseIntError) -> Self {
        Error::Config(format!("not a number: {e}"))
    }
}

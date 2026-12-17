/// One inconsistency found by `Api::build()`.
///
/// Displayed as:
/// ```text
/// error[KERVAN-E010] v1 · users · insert
///   fillable: posts.title does not belong to table users.
///   fix: use a column of users.
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildError {
    /// Stable code, e.g. `KERVAN-E010`.
    pub code: &'static str,
    /// Where: `v1 · users · insert`.
    pub at: String,
    pub message: String,
    pub fix: String,
}

impl BuildError {
    pub fn new(code: &'static str, at: impl Into<String>, message: impl Into<String>, fix: impl Into<String>) -> Self {
        Self { code, at: at.into(), message: message.into(), fix: fix.into() }
    }
}

impl std::fmt::Display for BuildError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln!(f, "error[{}] {}", self.code, self.at)?;
        writeln!(f, "  {}", self.message)?;
        write!(f, "  fix: {}", self.fix)
    }
}

/// All problems found by `Api::build()`, reported together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildErrors(pub Vec<BuildError>);

impl BuildErrors {
    pub fn codes(&self) -> Vec<&'static str> {
        self.0.iter().map(|e| e.code).collect()
    }
}

impl std::fmt::Display for BuildErrors {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln!(f, "Api::build() found {} problem(s):", self.0.len())?;
        for error in &self.0 {
            writeln!(f)?;
            writeln!(f, "{error}")?;
        }
        Ok(())
    }
}

impl std::error::Error for BuildErrors {}

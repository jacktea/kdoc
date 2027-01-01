use std::fmt;

use serde::{Deserialize, Serialize};

/// Verdict values used by the shared fixture matrix.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    Valid,
    Invalid,
}

impl Verdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Verdict::Valid => "valid",
            Verdict::Invalid => "invalid",
        }
    }
}

/// One validation finding. `path` is a JSON Pointer (`""` is the root).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Issue {
    pub path: String,
    pub code: String,
    pub message: String,
}

impl Issue {
    pub fn new(
        path: impl Into<String>,
        code: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            path: path.into(),
            code: code.into(),
            message: message.into(),
        }
    }
}

/// Combined verdict and sorted issues returned by validator entrypoints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidationResult {
    pub verdict: Verdict,
    pub issues: Vec<Issue>,
}

/// Errors raised while compiling a JSON Schema resource.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SchemaError {
    UnsupportedRef(String),
    UnresolvableRef(String),
}

impl fmt::Display for SchemaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SchemaError::UnsupportedRef(r) => write!(f, "kdoc: unsupported $ref \"{r}\""),
            SchemaError::UnresolvableRef(r) => write!(f, "kdoc: unresolvable $ref \"{r}\""),
        }
    }
}

impl std::error::Error for SchemaError {}

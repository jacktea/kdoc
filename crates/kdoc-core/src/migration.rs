use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{Issue, Verdict};
use crate::formal_schema_resource;
use crate::json_util::positive_safe_integer;
use crate::validator::Validator;

/// Current formal KDoc schema version (must match `schema.json` and TS/Go).
pub const CURRENT_VERSION: u64 = 1;

/// Outcome status returned by [`Migrator::migrate`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MigrationStatus {
    Current,
    Invalid,
    UnsupportedVersion,
}

/// Migration output. `document` serializes as JSON `null` on every non-`current` result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MigrationResult {
    pub status: MigrationStatus,
    pub document: Option<Value>,
    pub issues: Vec<Issue>,
}

/// Version-checked KDoc document migrator bound to one formal schema.
#[derive(Debug)]
pub struct Migrator {
    validator: Validator,
}

impl Migrator {
    /// Creates a migrator and fails closed if `schema.properties.version.const != CURRENT_VERSION`.
    pub fn new(schema: &Value) -> Result<Self, String> {
        let version_const = schema
            .as_object()
            .and_then(|o| o.get("properties"))
            .and_then(Value::as_object)
            .and_then(|p| p.get("version"))
            .and_then(Value::as_object)
            .and_then(|v| v.get("const"));
        if version_const.and_then(positive_safe_integer) != Some(CURRENT_VERSION) {
            return Err("KDoc migration current version disagrees with schema.json".to_string());
        }
        let validator = Validator::new(schema).map_err(|e| e.to_string())?;
        Ok(Self { validator })
    }

    /// Returns the lazily-initialized formal KDoc V1 migrator.
    pub fn formal() -> &'static Migrator {
        static FORMAL: OnceLock<Migrator> = OnceLock::new();
        FORMAL.get_or_init(|| {
            Migrator::new(formal_schema_resource()).expect("embedded KDoc schema must compile")
        })
    }

    /// Dispatches version validation and returns an independent clone on success.
    /// Mirrors `kdoc/migration.go` and `scripts/kdoc-migration.mjs` exactly.
    pub fn migrate(&self, input: &Value) -> MigrationResult {
        let fail = |status: MigrationStatus, path: &str, code: &str, message: String| {
            MigrationResult {
                status,
                document: None,
                issues: vec![Issue::new(path, code, message)],
            }
        };
        let Some(object) = input.as_object() else {
            return fail(
                MigrationStatus::Invalid,
                "",
                "invalid_kdoc",
                "expected KDoc document object".to_string(),
            );
        };
        if object.get("schema").and_then(Value::as_str) != Some("kdoc") {
            return fail(
                MigrationStatus::Invalid,
                "/schema",
                "invalid_kdoc",
                "expected KDoc schema 'kdoc'".to_string(),
            );
        }
        let Some(version) = object.get("version").and_then(positive_safe_integer) else {
            return fail(
                MigrationStatus::Invalid,
                "/version",
                "invalid_version",
                "version must be a positive safe integer".to_string(),
            );
        };
        if version != CURRENT_VERSION {
            return fail(
                MigrationStatus::UnsupportedVersion,
                "/version",
                "unsupported_version",
                format!("unsupported KDoc version; current version is {CURRENT_VERSION}"),
            );
        }
        let result = self.validator.validate(input);
        if result.verdict != Verdict::Valid {
            return MigrationResult {
                status: MigrationStatus::Invalid,
                document: None,
                issues: result.issues,
            };
        }
        MigrationResult {
            status: MigrationStatus::Current,
            document: Some(input.clone()),
            issues: Vec::new(),
        }
    }
}

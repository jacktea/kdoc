//! OpenAPI 3.x specification importer, `$ref` resolver, `ExportResolver`
//! adapter, and KDoc V1 reference generator mirroring `transfer/openapi/openapi.go`.

mod kdoc_gen;
mod parse;

use std::fmt;

pub use kdoc_gen::{CombinedResolver, GenerateOptions, Registry, generate_kdoc};
pub use parse::{
    DEFAULT_MAX_INPUT_BYTES, Operation, Parameter, ParseOptions, Response, Spec, parse,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenApiError {
    InvalidSpec(String),
}

impl fmt::Display for OpenApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidSpec(msg) => write!(f, "openapi: invalid specification: {msg}"),
        }
    }
}

impl std::error::Error for OpenApiError {}

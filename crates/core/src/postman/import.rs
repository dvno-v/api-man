//! Reads a Postman Collection v2.0/v2.1 export into our model.

use crate::model::{Collection, Environment};

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct ImportError(pub String);

#[derive(Clone, Debug)]
pub struct ImportResult {
    /// `root_dir`, ids, and file paths are placeholders; the caller assigns real ones.
    pub collection: Collection,
    pub warnings: Vec<String>,
    pub request_count: usize,
}

pub fn import_collection(json: &str) -> Result<ImportResult, ImportError> {
    let _ = json;
    todo!("postman: import_collection")
}

pub fn import_environment(json: &str) -> Result<Environment, ImportError> {
    let _ = json;
    todo!("postman: import_environment")
}

/// True when the JSON looks like an environment rather than a collection.
pub fn looks_like_environment(json: &str) -> bool {
    let _ = json;
    todo!("postman: looks_like_environment")
}

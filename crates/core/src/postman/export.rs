//! Writes our model back out as a Postman Collection v2.1 export.

use crate::model::{Collection, Environment};

pub fn export_collection(collection: &Collection) -> String {
    let _ = collection;
    todo!("postman: export_collection")
}

pub fn export_environment(env: &Environment) -> String {
    let _ = env;
    todo!("postman: export_environment")
}

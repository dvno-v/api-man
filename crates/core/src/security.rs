//! Local grants are separate from the collection and bound to its executable content.
use crate::{Collection, RequestNode, RequestSettings, Scripts, TreeNode};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Profile {
    pub settings: RequestSettings,
    pub protected: bool,
    pub approved_scripts: Option<String>,
    pub script_secrets: bool,
    pub script_network: bool,
    pub origins: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Access {
    pub scripts: bool,
    pub script_secrets: bool,
    pub script_network: bool,
    /// The low-level HTTP client can also be used without a workspace.
    pub origins: Option<Vec<String>>,
    pub require_origin: bool,
}

impl Profile {
    pub fn execution(&self, digest: &str) -> RequestSettings {
        let scripts = self.approved_scripts.as_deref() == Some(digest);
        RequestSettings {
            access: Access {
                scripts,
                script_secrets: scripts && self.script_secrets,
                script_network: scripts && self.script_network,
                origins: Some(self.origins.clone()),
                require_origin: false,
            },
            ..self.settings.clone()
        }
    }
}

pub fn parse_origin(value: &str) -> Option<String> {
    let url = url::Url::parse(value.trim()).ok()?;
    (matches!(url.scheme(), "http" | "https")
        && url.username().is_empty()
        && url.password().is_none()
        && url.path() == "/"
        && url.query().is_none()
        && url.fragment().is_none())
    .then(|| url.origin().ascii_serialization())
}

pub fn fingerprint(data: &impl Serialize) -> String {
    use base64::Engine;
    // An unrepresentable path (e.g. non-UTF-8 on Unix) must never make
    // two different confirmation snapshots look the same.
    let Ok(bytes) = serde_json::to_vec(data) else {
        return uuid::Uuid::new_v4().to_string();
    };
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(bytes))
}

/// Include every script and assertion, including unsaved edits. Order and path
/// matter. A script moved into a wider scope requires another approval.
pub fn scripts_digest(collection: &Collection, drafts: &HashMap<String, RequestNode>) -> String {
    type Entry<'a> = (&'a str, &'a Scripts, &'a [String]);
    fn walk<'a>(nodes: &'a [TreeNode], drafts: &'a HashMap<String, RequestNode>, out: &mut Vec<Entry<'a>>) {
        for node in nodes {
            match node {
                TreeNode::Request(r) => {
                    let r = drafts.get(&r.id).unwrap_or(r);
                    if !r.scripts.is_empty() || !r.asserts.is_empty() {
                        out.push((&r.id, &r.scripts, &r.asserts));
                    }
                }
                TreeNode::Folder(f) => {
                    if !f.scripts.is_empty() {
                        out.push((&f.id, &f.scripts, &[]));
                    }
                    walk(&f.children, drafts, out);
                }
            }
        }
    }
    let mut entries = Vec::new();
    walk(&collection.children, drafts, &mut entries);
    // A dirty tab can survive deletion of its backing file on a reload.
    let mut detached: Vec<_> = drafts
        .values()
        .filter(|r| (!r.scripts.is_empty() || !r.asserts.is_empty()) && collection.find_request(&r.id).is_none())
        .collect();
    detached.sort_by_key(|r| &r.id);
    for r in detached {
        entries.push((&r.id, &r.scripts, &r.asserts));
    }
    fingerprint(&(&collection.scripts, entries))
}

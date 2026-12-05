//! Code snippets for a built request, and importing a pasted cURL command.

use crate::model::{RequestNode, SentRequest};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SnippetLang {
    Curl,
    Fetch,
    PythonRequests,
    HttPie,
    Wget,
}

impl SnippetLang {
    pub const ALL: [SnippetLang; 5] = [
        SnippetLang::Curl,
        SnippetLang::Fetch,
        SnippetLang::PythonRequests,
        SnippetLang::HttPie,
        SnippetLang::Wget,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SnippetLang::Curl => "cURL",
            SnippetLang::Fetch => "JavaScript fetch",
            SnippetLang::PythonRequests => "Python requests",
            SnippetLang::HttPie => "HTTPie",
            SnippetLang::Wget => "wget",
        }
    }
}

/// Renders `sent` (fully resolved) as a runnable snippet.
pub fn snippet(lang: SnippetLang, sent: &SentRequest) -> String {
    let _ = (lang, sent);
    todo!("codegen: snippet")
}

/// True when `text` looks like a pasted cURL command (`curl ...`).
pub fn looks_like_curl(text: &str) -> bool {
    let _ = text;
    todo!("codegen: looks_like_curl")
}

/// Parses a cURL command into a request. `id`, `name`, and `file_path` are left
/// for the caller; everything else (method, url, params, headers, body, auth)
/// is filled in.
pub fn parse_curl(command: &str) -> Result<RequestNode, String> {
    let _ = command;
    todo!("codegen: parse_curl")
}

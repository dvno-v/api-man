//! The collection store: a directory tree on disk, one YAML file per request.
//!
//! ```text
//! my-api/
//!   collection.yaml            collection name, vars, shared headers/auth/scripts
//!   users/
//!     folder.yaml              optional: display name, order, folder auth/scripts
//!     get-user.yaml
//!   environments/
//!     dev.yaml                 committed
//!     dev.local.yaml           gitignored, holds secrets
//! ```
//!
//! Nothing is cached. Every load re-reads the tree, so edits made in an editor
//! or pulled from git show up on the next refresh.

pub mod schema;
pub mod yaml;

use std::fs;
use std::path::{Path, PathBuf};

use crate::model::{Collection, Environment, FolderNode, RequestNode, TreeNode};
use schema::{CollectionMeta, FolderMeta};

pub const COLLECTION_FILE: &str = "collection.yaml";
pub const FOLDER_FILE: &str = "folder.yaml";
pub const ENV_DIR: &str = "environments";
const GITIGNORE_LINE: &str = "environments/*.local.yaml\n";
/// Request file names (without `.yaml`) the tree reads as something else.
const RESERVED_FILES: [&str; 2] = ["collection", "folder"];
/// Directory names the tree skips, so a folder can't be called that.
const SKIPPED_DIRS: [&str; 3] = [ENV_DIR, "node_modules", "target"];

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct StoreError(pub String);

pub type Result<T> = std::result::Result<T, StoreError>;

fn io_err(action: &str, path: &Path, err: std::io::Error) -> StoreError {
    StoreError(format!("Could not {action} {}: {err}", path.display()))
}

fn read_text(path: &Path) -> Result<String> {
    fs::read_to_string(path).map_err(|e| io_err("read", path, e))
}

fn write_text(path: &Path, text: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| io_err("create", parent, e))?;
    }
    // Write-then-rename so a crash mid-save never leaves a half-written file.
    let tmp = path.with_extension("yaml.tmp");
    fs::write(&tmp, text).map_err(|e| io_err("write", &tmp, e))?;
    fs::rename(&tmp, path).map_err(|e| io_err("write", path, e))
}

fn is_yaml(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".yaml") || lower.ends_with(".yml")
}

fn strip_yaml(name: &str) -> &str {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".yaml") {
        &name[..name.len() - 5]
    } else if lower.ends_with(".yml") {
        &name[..name.len() - 4]
    } else {
        name
    }
}

/// Turns a display name into a filesystem-safe basename.
pub fn slugify(name: &str) -> String {
    let mut slug = String::new();
    let mut dash = false;
    for c in name.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            if dash && !slug.is_empty() {
                slug.push('-');
            }
            dash = false;
            slug.push(c);
        } else {
            dash = true;
        }
    }
    let slug: String = slug.chars().take(60).collect();
    let slug = slug.trim_end_matches('-').to_string();
    if slug.is_empty() { "untitled".to_string() } else { slug }
}

/// `dir/base.ext`, or `dir/base-2.ext`, `-3`, ... until the path is free.
fn unique_path(dir: &Path, base: &str, ext: &str) -> PathBuf {
    let mut candidate = dir.join(format!("{base}{ext}"));
    let mut n = 2;
    while candidate.exists() {
        candidate = dir.join(format!("{base}-{n}{ext}"));
        n += 1;
    }
    candidate
}

/// A free path for a request called `name` in `dir`: `slug.yaml`, else
/// `slug-2.yaml`, `-3`, ... never a name the tree reserves. `current`, the
/// request's own path, counts as free, so renaming to an equivalent name
/// keeps the file where it is.
fn request_path(dir: &Path, name: &str, current: Option<&Path>) -> PathBuf {
    let base = slugify(name);
    let mut n = 1;
    loop {
        let stem = if n == 1 { base.clone() } else { format!("{base}-{n}") };
        let candidate = dir.join(format!("{stem}.yaml"));
        if !RESERVED_FILES.contains(&stem.as_str()) && (current == Some(candidate.as_path()) || !candidate.exists()) {
            return candidate;
        }
        n += 1;
    }
}

/// Folders first, then explicit `seq`, then name.
pub fn sort_nodes(nodes: &mut [TreeNode]) {
    nodes.sort_by(|a, b| {
        b.is_folder()
            .cmp(&a.is_folder())
            .then(a.seq().cmp(&b.seq()))
            .then_with(|| a.name().to_lowercase().cmp(&b.name().to_lowercase()))
    });
}

fn unreadable_stub(path: &Path, fallback: &str, file_name: &str, err: &str) -> RequestNode {
    let mut stub = RequestNode::new(format!("{fallback} (unreadable)"), path.to_path_buf());
    stub.docs = format!("Failed to parse {file_name}: {err}");
    stub
}

fn read_tree(dir: &Path) -> Result<Vec<TreeNode>> {
    let entries = fs::read_dir(dir).map_err(|e| io_err("read", dir, e))?;
    let mut nodes = Vec::new();

    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let Ok(kind) = entry.file_type() else { continue };

        if kind.is_dir() {
            if name.starts_with('.') || SKIPPED_DIRS.contains(&name.as_str()) {
                continue;
            }
            nodes.push(TreeNode::Folder(read_folder(&path)?));
            continue;
        }

        if !kind.is_file() || !is_yaml(&name) || name == COLLECTION_FILE || name == FOLDER_FILE {
            continue;
        }

        let fallback = strip_yaml(&name);
        // A malformed file must not sink the whole tree; it shows up as a stub.
        let node = match read_text(&path) {
            Ok(text) => schema::request_from_yaml(&text, &path, fallback)
                .unwrap_or_else(|err| unreadable_stub(&path, fallback, &name, &err)),
            Err(err) => unreadable_stub(&path, fallback, &name, &err.0),
        };
        nodes.push(TreeNode::Request(node));
    }

    sort_nodes(&mut nodes);
    Ok(nodes)
}

fn read_folder(dir: &Path) -> Result<FolderNode> {
    let dir_name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let meta_path = dir.join(FOLDER_FILE);
    let meta = if meta_path.exists() {
        read_text(&meta_path).ok().and_then(|t| schema::folder_meta_from_yaml(&t).ok()).unwrap_or_default()
    } else {
        FolderMeta::default()
    };

    let mut folder = FolderNode::new(meta.name.clone().unwrap_or(dir_name), dir.to_path_buf());
    folder.seq = meta.seq;
    folder.auth = meta.auth;
    folder.scripts = meta.scripts;
    folder.docs = meta.docs;
    folder.children = read_tree(dir)?;
    Ok(folder)
}

pub fn load_collection(root: &Path) -> Result<Collection> {
    if !root.is_dir() {
        return Err(StoreError(format!("{} is not a folder", root.display())));
    }
    let fallback = root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Collection".into());
    let meta_path = root.join(COLLECTION_FILE);
    let meta = if meta_path.exists() {
        schema::collection_meta_from_yaml(&read_text(&meta_path)?, &fallback)
            .map_err(|e| StoreError(format!("{COLLECTION_FILE} is not valid YAML: {e}")))?
    } else {
        CollectionMeta::named(fallback)
    };

    let mut collection = Collection::new(meta.name, root.to_path_buf());
    collection.headers = meta.headers;
    collection.auth = meta.auth;
    collection.variables = meta.variables;
    collection.scripts = meta.scripts;
    collection.docs = meta.docs;
    collection.children = read_tree(root)?;
    Ok(collection)
}

/// Every environment file as written, `*.local.yaml` included (unmerged).
pub fn load_environments(root: &Path) -> Result<Vec<Environment>> {
    let dir = root.join(ENV_DIR);
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut envs = Vec::new();
    for entry in fs::read_dir(&dir).map_err(|e| io_err("read", &dir, e))?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !entry.file_type().is_ok_and(|t| t.is_file()) || !is_yaml(&name) {
            continue;
        }
        let base = strip_yaml(&name);
        let local = base.ends_with(".local");
        let fallback = base.strip_suffix(".local").unwrap_or(base);
        let path = entry.path();
        // A broken environment file is skipped rather than failing the whole workspace.
        if let Ok(env) = schema::environment_from_yaml(&read_text(&path)?, &path, fallback, local) {
            envs.push(env);
        }
    }
    envs.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then(a.local.cmp(&b.local)));
    Ok(envs)
}

/// Merges `name.yaml` with `name.local.yaml`: the local file wins and its
/// values are marked secret, so a team commits variable names without values.
pub fn merge_local_environments(envs: Vec<Environment>) -> Vec<Environment> {
    let (locals, shared): (Vec<_>, Vec<_>) = envs.into_iter().partition(|e| e.local);
    let mut merged: Vec<Environment> = shared;

    for local in locals {
        match merged.iter_mut().find(|e| e.name == local.name) {
            Some(base) => {
                for value in local.values {
                    let value = value.secret();
                    match base.values.iter_mut().find(|v| v.name == value.name) {
                        Some(slot) => *slot = value,
                        None => base.values.push(value),
                    }
                }
            }
            None => merged.push(Environment {
                values: local.values.into_iter().map(|v| v.secret()).collect(),
                ..local
            }),
        }
    }

    merged.sort_by_key(|a| a.name.to_lowercase());
    merged
}

/// The collection and its merged environments, as the UI wants them.
pub fn load_workspace(root: &Path) -> Result<(Collection, Vec<Environment>)> {
    Ok((load_collection(root)?, merge_local_environments(load_environments(root)?)))
}

pub fn save_request(request: &RequestNode) -> Result<()> {
    write_text(&request.file_path, &schema::request_to_yaml(request))
}

pub fn save_collection_meta(root: &Path, meta: &CollectionMeta) -> Result<()> {
    write_text(&root.join(COLLECTION_FILE), &schema::collection_meta_to_yaml(meta))
}

/// Writes `folder.yaml`, or removes it when it would say nothing new.
pub fn save_folder_meta(dir: &Path, meta: &FolderMeta) -> Result<()> {
    let path = dir.join(FOLDER_FILE);
    let dir_name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if meta.is_redundant(&dir_name) {
        if path.exists() {
            fs::remove_file(&path).map_err(|e| io_err("remove", &path, e))?;
        }
        return Ok(());
    }
    write_text(&path, &schema::folder_meta_to_yaml(meta))
}

/// Where a new environment called `name` would be written.
pub fn new_environment_path(root: &Path, name: &str) -> PathBuf {
    unique_path(&root.join(ENV_DIR), &slugify(name), ".yaml")
}

fn env_paths(env: &Environment) -> (PathBuf, PathBuf) {
    let dir = env.file_path.parent().map(Path::to_path_buf).unwrap_or_default();
    let file = env.file_path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let base = strip_yaml(&file);
    let base = base.strip_suffix(".local").unwrap_or(base);
    let base = if base.is_empty() { slugify(&env.name) } else { base.to_string() };
    (dir.join(format!("{base}.yaml")), dir.join(format!("{base}.local.yaml")))
}

/// Writes an environment, splitting secrets out.
///
/// The committed `name.yaml` gets every variable, with secret values blanked;
/// the gitignored `name.local.yaml` gets the secret values. With no secrets
/// left, a stale local file is removed so it cannot resurrect old values.
pub fn save_environment(env: &Environment) -> Result<Vec<PathBuf>> {
    let (shared_path, local_path) = env_paths(env);
    let mut written = Vec::new();

    let shared_values = env
        .values
        .iter()
        .map(|v| if v.secret { crate::model::KeyValue { value: String::new(), ..v.clone() } } else { v.clone() })
        .collect();
    let shared = Environment { values: shared_values, file_path: shared_path.clone(), local: false, ..env.clone() };
    write_text(&shared_path, &schema::environment_to_yaml(&shared))?;
    written.push(shared_path);

    let secrets: Vec<_> = env.values.iter().filter(|v| v.secret).cloned().collect();
    if secrets.is_empty() {
        if local_path.exists() {
            fs::remove_file(&local_path).map_err(|e| io_err("remove", &local_path, e))?;
        }
    } else {
        let local = Environment { values: secrets, file_path: local_path.clone(), local: true, ..env.clone() };
        write_text(&local_path, &schema::environment_to_yaml(&local))?;
        written.push(local_path);
    }
    Ok(written)
}

/// Deletes both halves of an environment.
pub fn remove_environment(env: &Environment) -> Result<()> {
    let (shared, local) = env_paths(env);
    for path in [shared, local] {
        if path.exists() {
            fs::remove_file(&path).map_err(|e| io_err("remove", &path, e))?;
        }
    }
    Ok(())
}

/// Renames an environment, moving its files to match.
pub fn rename_environment(root: &Path, env: &Environment, name: &str) -> Result<Environment> {
    let mut renamed = env.clone();
    renamed.name = name.to_string();
    let (old_shared, _) = env_paths(env);
    let desired = root.join(ENV_DIR).join(format!("{}.yaml", slugify(name)));
    if desired != old_shared {
        remove_environment(env)?;
        renamed.file_path = new_environment_path(root, name);
    }
    save_environment(&renamed)?;
    Ok(renamed)
}

pub fn create_request(dir: &Path, name: &str) -> Result<RequestNode> {
    let path = request_path(dir, name, None);
    let request = RequestNode::new(name, path);
    save_request(&request)?;
    Ok(request)
}

/// Saves `request` as a new file next to the original, named "<name> copy".
pub fn duplicate_request(request: &RequestNode) -> Result<RequestNode> {
    let dir = request.file_path.parent().map(Path::to_path_buf).unwrap_or_default();
    let name = format!("{} copy", request.name);
    let mut copy = request.clone();
    copy.name = name.clone();
    copy.set_path(request_path(&dir, &name, None));
    copy.seq = request.seq;
    save_request(&copy)?;
    Ok(copy)
}

pub fn create_folder(parent: &Path, name: &str) -> Result<PathBuf> {
    let base = slugify(name);
    let mut dir = parent.join(&base);
    let mut n = 2;
    while dir.exists() || SKIPPED_DIRS.contains(&dir.file_name().unwrap_or_default().to_string_lossy().as_ref()) {
        dir = parent.join(format!("{base}-{n}"));
        n += 1;
    }
    fs::create_dir_all(&dir).map_err(|e| io_err("create", &dir, e))?;
    save_folder_meta(&dir, &FolderMeta { name: Some(name.to_string()), ..FolderMeta::default() })?;
    Ok(dir)
}

/// Removes a request file, or a folder and everything under it.
pub fn delete_node(target: &Path) -> Result<()> {
    let result = if target.is_dir() { fs::remove_dir_all(target) } else { fs::remove_file(target) };
    match result {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(io_err("delete", target, e)),
    }
}

/// Renames a request, moving it to a new file when the slug changes.
pub fn rename_request(request: &RequestNode, new_name: &str) -> Result<RequestNode> {
    let dir = request.file_path.parent().map(Path::to_path_buf).unwrap_or_default();
    let mut renamed = request.clone();
    renamed.name = new_name.to_string();
    renamed.set_path(request_path(&dir, new_name, Some(&request.file_path)));
    save_request(&renamed)?;
    if renamed.file_path != request.file_path {
        delete_node(&request.file_path)?;
    }
    Ok(renamed)
}

/// Renames a folder's display name. The directory keeps its name, so ids of
/// everything inside stay stable; `folder.yaml` carries the new name.
pub fn rename_folder(folder: &FolderNode, new_name: &str) -> Result<()> {
    let mut meta = FolderMeta::of(folder);
    meta.name = Some(new_name.to_string());
    save_folder_meta(&folder.dir_path, &meta)
}

/// Moves a request file into `dir`. Returns the request at its new path.
pub fn move_request(request: &RequestNode, dir: &Path) -> Result<RequestNode> {
    if request.file_path.parent() == Some(dir) {
        return Ok(request.clone());
    }
    let mut moved = request.clone();
    moved.set_path(request_path(dir, &request.name, None));
    save_request(&moved)?;
    delete_node(&request.file_path)?;
    Ok(moved)
}

fn ensure_gitignore(root: &Path) -> Result<()> {
    let path = root.join(".gitignore");
    if !path.exists() {
        write_plain(&path, GITIGNORE_LINE)?;
    }
    Ok(())
}

fn write_plain(path: &Path, text: &str) -> Result<()> {
    fs::write(path, text).map_err(|e| io_err("write", path, e))
}

/// Creates the skeleton of a brand-new collection directory.
pub fn init_collection(root: &Path, name: &str) -> Result<()> {
    fs::create_dir_all(root.join(ENV_DIR)).map_err(|e| io_err("create", root, e))?;
    save_collection_meta(root, &CollectionMeta::named(name))?;
    ensure_gitignore(root)
}

// ---------------------------------------------------------------------------
// Materialising an in-memory collection (fresh from an import)
// ---------------------------------------------------------------------------

/// Hands back a basename unique within `taken` and not in `reserved`,
/// appending -2, -3, ... as needed.
fn unique_name(base: &str, taken: &mut Vec<String>, reserved: &[&str]) -> String {
    let mut candidate = base.to_string();
    let mut n = 2;
    while taken.contains(&candidate) || reserved.contains(&candidate.as_str()) {
        candidate = format!("{base}-{n}");
        n += 1;
    }
    taken.push(candidate.clone());
    candidate
}

fn write_nodes(dir: &Path, nodes: &[TreeNode]) -> Result<usize> {
    fs::create_dir_all(dir).map_err(|e| io_err("create", dir, e))?;
    let mut taken = Vec::new();
    let mut written = 0;

    for (index, node) in nodes.iter().enumerate() {
        let reserved: &[&str] = if node.is_folder() { &SKIPPED_DIRS } else { &RESERVED_FILES };
        let base = unique_name(&slugify(node.name()), &mut taken, reserved);
        match node {
            TreeNode::Folder(folder) => {
                let child = dir.join(&base);
                written += write_nodes(&child, &folder.children)?;
                let meta = FolderMeta {
                    name: Some(folder.name.clone()),
                    seq: index as i64,
                    auth: folder.auth.clone(),
                    scripts: folder.scripts.clone(),
                    docs: folder.docs.clone(),
                };
                save_folder_meta(&child, &meta)?;
            }
            TreeNode::Request(request) => {
                let mut request = request.clone();
                request.set_path(dir.join(format!("{base}.yaml")));
                request.seq = index as i64;
                save_request(&request)?;
                written += 1;
            }
        }
    }
    Ok(written)
}

/// Writes a whole collection under `root`. Returns the number of requests written.
pub fn write_collection(root: &Path, collection: &Collection) -> Result<usize> {
    fs::create_dir_all(root).map_err(|e| io_err("create", root, e))?;
    save_collection_meta(root, &CollectionMeta::of(collection))?;
    let written = write_nodes(root, &collection.children)?;
    fs::create_dir_all(root.join(ENV_DIR)).map_err(|e| io_err("create", root, e))?;
    ensure_gitignore(root)?;
    Ok(written)
}

/// Writes an environment into a collection under a fresh file name.
pub fn write_environment(root: &Path, env: &Environment) -> Result<Vec<PathBuf>> {
    let mut env = env.clone();
    env.file_path = new_environment_path(root, &env.name);
    save_environment(&env)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Auth, HttpMethod, KeyValue};

    fn root() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    #[test]
    fn slugify_makes_safe_names() {
        assert_eq!(slugify("Get User / By ID!"), "get-user-by-id");
        assert_eq!(slugify("  "), "untitled");
        assert_eq!(slugify("已经"), "untitled");
        assert_eq!(slugify("--a--b--"), "a-b");
    }

    #[test]
    fn init_writes_a_gitignore_for_local_envs() {
        let dir = root();
        init_collection(dir.path(), "My API").unwrap();
        assert!(fs::read_to_string(dir.path().join(".gitignore")).unwrap().contains("environments/*.local.yaml"));
        let c = load_collection(dir.path()).unwrap();
        assert_eq!(c.name, "My API");
        assert!(c.children.is_empty());
    }

    #[test]
    fn request_round_trips_through_disk() {
        let dir = root();
        init_collection(dir.path(), "API").unwrap();
        let mut created = create_request(dir.path(), "Get User").unwrap();
        created.url = "https://api.test/users".into();
        created.method = HttpMethod::Post;
        created.headers = vec![KeyValue::new("Accept", "application/json")];
        save_request(&created).unwrap();

        let c = load_collection(dir.path()).unwrap();
        let TreeNode::Request(loaded) = &c.children[0] else { panic!() };
        assert_eq!(loaded, &created);
        assert_eq!(loaded.file_path.file_name().unwrap(), "get-user.yaml");
        assert_eq!(loaded.auth, Auth::inherit());
    }

    #[test]
    fn same_slug_gets_a_new_file() {
        let dir = root();
        init_collection(dir.path(), "API").unwrap();
        let a = create_request(dir.path(), "Ping").unwrap();
        let b = create_request(dir.path(), "Ping").unwrap();
        assert_ne!(a.file_path, b.file_path);
        assert_eq!(load_collection(dir.path()).unwrap().children.len(), 2);
    }

    #[test]
    fn rename_moves_the_file() {
        let dir = root();
        init_collection(dir.path(), "API").unwrap();
        let created = create_request(dir.path(), "Old Name").unwrap();
        let renamed = rename_request(&created, "New Name").unwrap();
        assert_eq!(renamed.file_path.file_name().unwrap(), "new-name.yaml");
        assert!(!created.file_path.exists());
        let c = load_collection(dir.path()).unwrap();
        assert_eq!(c.children.len(), 1);
        assert_eq!(c.children[0].name(), "New Name");
    }

    #[test]
    fn requests_never_take_a_reserved_file_name() {
        let dir = root();
        init_collection(dir.path(), "API").unwrap();
        let sub = create_folder(dir.path(), "Sub").unwrap();
        // collection.yaml and folder.yaml are read as settings, never as requests.
        let a = create_request(dir.path(), "Collection").unwrap();
        let b = create_request(dir.path(), "Folder").unwrap();
        let c = create_request(&sub, "collection").unwrap();
        let d = rename_request(&create_request(&sub, "Other").unwrap(), "Folder").unwrap();
        let e = duplicate_request(&RequestNode::new("Folder", sub.join("x.yaml"))).unwrap();
        let f = move_request(&create_request(&sub, "Folder").unwrap(), dir.path()).unwrap();
        let names: Vec<_> = [&a, &b, &c, &d, &e, &f].iter().map(|r| r.file_path.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["collection-2.yaml", "folder-2.yaml", "collection-2.yaml", "folder-2.yaml", "folder-copy.yaml", "folder-3.yaml"]);
        let tree = load_collection(dir.path()).unwrap();
        assert_eq!(tree.name, "API", "collection.yaml is untouched");
        let mut loaded: Vec<_> = tree.requests().iter().map(|r| r.name.clone()).collect();
        loaded.sort();
        assert_eq!(loaded, ["Collection", "Folder", "Folder", "Folder", "Folder copy", "collection"]);
    }

    #[test]
    fn renaming_to_an_equivalent_name_keeps_the_file() {
        let dir = root();
        init_collection(dir.path(), "API").unwrap();
        create_request(dir.path(), "Ping").unwrap();
        let second = create_request(dir.path(), "Ping").unwrap();
        assert_eq!(second.file_path.file_name().unwrap(), "ping-2.yaml");
        let renamed = rename_request(&second, "PING").unwrap();
        assert_eq!(renamed.file_path, second.file_path, "no churn to ping-3.yaml");
        assert_eq!(load_collection(dir.path()).unwrap().requests().len(), 2);
    }

    #[test]
    fn folders_never_take_a_name_the_tree_skips() {
        let dir = root();
        init_collection(dir.path(), "API").unwrap();
        for name in ["Environments", "Target"] {
            let made = create_folder(dir.path(), name).unwrap();
            assert!(made.file_name().unwrap().to_string_lossy().ends_with("-2"), "{name} -> {}", made.display());
        }
        let tree = load_collection(dir.path()).unwrap();
        let mut names: Vec<_> = tree.children.iter().map(|n| n.name().to_string()).collect();
        names.sort();
        assert_eq!(names, ["Environments", "Target"]);
        assert!(load_environments(dir.path()).unwrap().is_empty(), "no folder.yaml read as an environment");
    }

    #[test]
    fn an_import_with_reserved_names_keeps_everything() {
        let dir = root();
        let mut c = Collection::new("Imported", dir.path().to_path_buf());
        let mut env_folder = FolderNode::new("Environments", PathBuf::new());
        env_folder.children.push(TreeNode::Request(RequestNode::new("Folder", PathBuf::new())));
        c.children.push(TreeNode::Folder(env_folder));
        c.children.push(TreeNode::Request(RequestNode::new("Collection", PathBuf::new())));
        assert_eq!(write_collection(dir.path(), &c).unwrap(), 2);

        let tree = load_collection(dir.path()).unwrap();
        assert_eq!(tree.name, "Imported", "the request didn't overwrite collection.yaml");
        let mut names: Vec<_> = tree.requests().iter().map(|r| r.name.clone()).collect();
        names.sort();
        assert_eq!(names, ["Collection", "Folder"]);
        assert!(tree.children.iter().any(|n| n.name() == "Environments"));
        assert!(load_environments(dir.path()).unwrap().is_empty());
    }

    #[test]
    fn duplicate_and_move() {
        let dir = root();
        init_collection(dir.path(), "API").unwrap();
        let original = create_request(dir.path(), "Ping").unwrap();
        let copy = duplicate_request(&original).unwrap();
        assert_eq!(copy.name, "Ping copy");
        let folder = create_folder(dir.path(), "Health").unwrap();
        let moved = move_request(&copy, &folder).unwrap();
        assert!(!copy.file_path.exists());
        assert!(moved.file_path.starts_with(&folder));
        let c = load_collection(dir.path()).unwrap();
        assert_eq!(c.requests().len(), 2);
    }

    #[test]
    fn reads_nested_folders_and_folder_meta() {
        let dir = root();
        init_collection(dir.path(), "API").unwrap();
        let users = create_folder(dir.path(), "users").unwrap();
        create_request(&users, "List").unwrap();
        create_request(&users, "Create").unwrap();
        assert!(!users.join(FOLDER_FILE).exists(), "redundant folder.yaml should not be written");
        let c = load_collection(dir.path()).unwrap();
        let TreeNode::Folder(users_node) = &c.children[0] else { panic!() };
        assert_eq!(users_node.children.len(), 2);

        let admin = create_folder(dir.path(), "Admin Area").unwrap();
        let c = load_collection(dir.path()).unwrap();
        let TreeNode::Folder(folder) = c.find(&crate::model::path_id(&admin)).unwrap() else { panic!() };
        assert_eq!(folder.name, "Admin Area");

        let mut f = folder.clone();
        f.auth = Auth::bearer("{{adminToken}}");
        save_folder_meta(&f.dir_path, &FolderMeta::of(&f)).unwrap();
        rename_folder(&f, "Admins").unwrap();
        let c = load_collection(dir.path()).unwrap();
        let TreeNode::Folder(folder) = c.find(&f.id).unwrap() else { panic!() };
        assert_eq!(folder.name, "Admins");
        assert_eq!(folder.auth, Auth::bearer("{{adminToken}}"));
    }

    #[test]
    fn skips_env_dir_and_dotfiles() {
        let dir = root();
        init_collection(dir.path(), "API").unwrap();
        fs::create_dir_all(dir.path().join(".hidden")).unwrap();
        fs::write(dir.path().join(ENV_DIR).join("dev.yaml"), "name: dev\n").unwrap();
        assert!(load_collection(dir.path()).unwrap().children.is_empty());
    }

    #[test]
    fn a_malformed_file_becomes_a_stub() {
        let dir = root();
        init_collection(dir.path(), "API").unwrap();
        fs::write(dir.path().join("broken.yaml"), "name: [unclosed\n").unwrap();
        create_request(dir.path(), "Fine").unwrap();
        let c = load_collection(dir.path()).unwrap();
        assert_eq!(c.children.len(), 2);
        assert!(c.children.iter().any(|n| n.name().contains("unreadable")));
    }

    #[test]
    fn deletes_a_folder_and_its_contents() {
        let dir = root();
        init_collection(dir.path(), "API").unwrap();
        let temp = create_folder(dir.path(), "Temp").unwrap();
        create_request(&temp, "X").unwrap();
        delete_node(&temp).unwrap();
        assert!(load_collection(dir.path()).unwrap().children.is_empty());
    }

    #[test]
    fn merges_local_env_over_committed_and_marks_secret() {
        let dir = root();
        init_collection(dir.path(), "API").unwrap();
        let env_dir = dir.path().join(ENV_DIR);
        fs::write(env_dir.join("dev.yaml"), "name: dev\nvalues:\n  baseUrl: http://localhost\n  token: \"\"\n").unwrap();
        fs::write(env_dir.join("dev.local.yaml"), "name: dev\nvalues:\n  token: real-secret\n").unwrap();

        let merged = merge_local_environments(load_environments(dir.path()).unwrap());
        assert_eq!(merged.len(), 1);
        let token = merged[0].values.iter().find(|v| v.name == "token").unwrap();
        assert_eq!(token.value, "real-secret");
        assert!(token.secret);
        assert_eq!(merged[0].values.iter().find(|v| v.name == "baseUrl").unwrap().value, "http://localhost");
        assert!(!merged[0].local);
    }

    #[test]
    fn saving_an_env_keeps_secrets_out_of_the_committed_file() {
        let dir = root();
        init_collection(dir.path(), "API").unwrap();
        let env = Environment {
            name: "Prod".into(),
            file_path: PathBuf::new(),
            local: false,
            values: vec![KeyValue::new("baseUrl", "https://api.test"), KeyValue::new("apiKey", "sk-live-secret").secret()],
        };
        let written = write_environment(dir.path(), &env).unwrap();
        assert_eq!(written.len(), 2);
        let shared = fs::read_to_string(dir.path().join(ENV_DIR).join("prod.yaml")).unwrap();
        assert!(shared.contains("baseUrl") && shared.contains("apiKey"));
        assert!(!shared.contains("sk-live-secret"));
        let local = fs::read_to_string(dir.path().join(ENV_DIR).join("prod.local.yaml")).unwrap();
        assert!(local.contains("sk-live-secret"));

        // Editing the merged env (as the UI does) must keep the split.
        let mut merged = merge_local_environments(load_environments(dir.path()).unwrap()).remove(0);
        assert_eq!(merged.values.iter().find(|v| v.name == "apiKey").unwrap().value, "sk-live-secret");
        merged.values.push(KeyValue::new("region", "eu"));
        save_environment(&merged).unwrap();
        let shared = fs::read_to_string(dir.path().join(ENV_DIR).join("prod.yaml")).unwrap();
        assert!(!shared.contains("sk-live-secret"));
        assert!(shared.contains("region"));

        // Un-marking the secret removes the local file, value moves to the shared one.
        for v in &mut merged.values {
            v.secret = false;
        }
        save_environment(&merged).unwrap();
        assert!(!dir.path().join(ENV_DIR).join("prod.local.yaml").exists());

        let renamed = rename_environment(dir.path(), &merged, "Production").unwrap();
        assert!(renamed.file_path.ends_with("production.yaml"));
        assert!(!dir.path().join(ENV_DIR).join("prod.yaml").exists());
        remove_environment(&renamed).unwrap();
        assert!(load_environments(dir.path()).unwrap().is_empty());
    }

    #[test]
    fn write_collection_dedupes_names_and_keeps_order() {
        let dir = root();
        let mut c = Collection::new("Imported API", PathBuf::new());
        c.variables = vec![KeyValue::new("baseUrl", "https://api.test")];
        let mut folder = FolderNode::new("Users / Admin", PathBuf::new());
        let mut list = RequestNode::new("List", PathBuf::new());
        list.url = "{{baseUrl}}/users".into();
        let mut create = list.clone();
        create.method = HttpMethod::Post;
        folder.children = vec![TreeNode::Request(list), TreeNode::Request(create)];
        let health = RequestNode::new("Health", PathBuf::new());
        c.children = vec![TreeNode::Folder(folder), TreeNode::Request(health)];

        assert_eq!(write_collection(dir.path(), &c).unwrap(), 3);
        let loaded = load_collection(dir.path()).unwrap();
        assert_eq!(loaded.name, "Imported API");
        assert_eq!(loaded.variables, c.variables);
        let TreeNode::Folder(f) = &loaded.children[0] else { panic!() };
        assert_eq!(f.name, "Users / Admin");
        assert_eq!(f.children.iter().map(TreeNode::name).collect::<Vec<_>>(), ["List", "List"]);
        let TreeNode::Request(first) = &f.children[0] else { panic!() };
        assert_eq!(first.method, HttpMethod::Get);
        let mut files: Vec<String> = fs::read_dir(dir.path().join("users-admin"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n != FOLDER_FILE)
            .collect();
        files.sort();
        assert_eq!(files, ["list-2.yaml", "list.yaml"]);
    }
}

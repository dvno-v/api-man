//! Watches a collection directory so edits made outside the app (an editor
//! save, a `git pull`, a branch switch) show up without a manual refresh.
//!
//! Events are debounced: one save often produces several, a checkout a burst.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use notify::{RecursiveMode, Watcher as _};

const DEBOUNCE: Duration = Duration::from_millis(250);

/// Stops watching when dropped.
pub struct Watcher {
    _inner: notify::RecommendedWatcher,
    pub root: PathBuf,
}

/// Changes not worth a reload. Only the part of the path inside the
/// collection counts: a collection kept under some `target/` folder still
/// reloads.
fn is_noise(root: &Path, path: &Path) -> bool {
    let inside = path.strip_prefix(root).unwrap_or(path);
    let text = path.to_string_lossy();
    inside.components().any(|c| matches!(c.as_os_str().to_str(), Some(".git" | "node_modules" | "target")))
        || text.ends_with('~')
        || text.ends_with(".swp")
        || text.ends_with(".tmp")
        || text.ends_with(".apiman-tmp")
}

/// Calls `on_change` (from a background thread) after changes under `root` settle.
pub fn watch(root: &Path, on_change: impl Fn() + Send + 'static) -> Result<Watcher, String> {
    let (tx, rx) = mpsc::channel::<()>();
    let base = root.to_path_buf();
    let handler = move |event: notify::Result<notify::Event>| {
        if let Ok(event) = event {
            if event.kind.is_access() {
                return;
            }
            if event.paths.iter().all(|p| is_noise(&base, p)) && !event.paths.is_empty() {
                return;
            }
            let _ = tx.send(());
        }
    };
    // Links aren't followed: the tree doesn't read through them either, and
    // one could point the watch at a whole home folder.
    let config = notify::Config::default().with_follow_symlinks(false);
    let mut inner = notify::RecommendedWatcher::new(handler, config).map_err(|e| e.to_string())?;
    inner.watch(root, RecursiveMode::Recursive).map_err(|e| e.to_string())?;

    std::thread::Builder::new()
        .name("apiman-watch".into())
        .spawn(move || {
            // Ends when the watcher (and with it the sender) is dropped.
            while rx.recv().is_ok() {
                while rx.recv_timeout(DEBOUNCE).is_ok() {}
                on_change();
            }
        })
        .map_err(|e| e.to_string())?;

    Ok(Watcher { _inner: inner, root: root.to_path_buf() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    #[test]
    fn reports_a_change_once_per_burst() {
        let dir = tempfile::tempdir().unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let counter = hits.clone();
        let _w = watch(dir.path(), move || {
            counter.fetch_add(1, Ordering::SeqCst);
        })
        .unwrap();
        for i in 0..5 {
            std::fs::write(dir.path().join(format!("r{i}.yaml")), "url: x").unwrap();
        }
        std::thread::sleep(Duration::from_millis(900));
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        assert!(is_noise(Path::new("/c"), Path::new("/c/.git/index")));
        assert!(!is_noise(Path::new("/c"), Path::new("/c/users/list.yaml")));
        // Above the collection, `target` is just a folder name.
        assert!(!is_noise(Path::new("/w/target/c"), Path::new("/w/target/c/list.yaml")));
        assert!(is_noise(Path::new("/w/target/c"), Path::new("/w/target/c/target/x.yaml")));
    }
}

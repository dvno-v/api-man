//! End-to-end: drives the app's actions against a real HTTP server on
//! localhost, through the same runtime, channel, and store the UI uses.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::time::{Duration, Instant};

use apiman_core::model::*;
use apiman_core::store;

use crate::app::{Action, App, Prefs};

/// A tiny server: POST /login returns a token; GET /me needs it; /slow
/// answers like /login after 400 ms.
pub(crate) fn serve() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let mut headers = Vec::new();
                let mut length = 0;
                loop {
                    let mut h = String::new();
                    reader.read_line(&mut h).unwrap();
                    let h = h.trim_end().to_string();
                    if h.is_empty() {
                        break;
                    }
                    if let Some((k, v)) = h.split_once(':') {
                        if k.eq_ignore_ascii_case("content-length") {
                            length = v.trim().parse().unwrap_or(0);
                        }
                        headers.push((k.to_lowercase(), v.trim().to_string()));
                    }
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                let path = line.split_whitespace().nth(1).unwrap_or("/").to_string();
                let auth = headers.iter().find(|(k, _)| k == "authorization").map(|(_, v)| v.clone());
                if path == "/slow" {
                    std::thread::sleep(Duration::from_millis(400));
                }
                let (status, text) = match path.as_str() {
                    "/login" | "/slow" => (200, r#"{"token":"abc123"}"#.to_string()),
                    "/me" if auth.as_deref() == Some("Bearer abc123") => (200, r#"{"name":"Ada"}"#.to_string()),
                    "/me" => (401, r#"{"error":"unauthorized"}"#.to_string()),
                    _ => (404, "{}".to_string()),
                };
                let reason = match status {
                    200 => "OK",
                    401 => "Unauthorized",
                    _ => "Not Found",
                };
                let cookie = if path == "/cookie" { "Set-Cookie: sid=sample; Path=/\r\n" } else { "" };
                let response = format!(
                    "HTTP/1.1 {status} {reason}\r\n{cookie}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
                    text.len()
                );
                let _ = stream.write_all(response.as_bytes());
            });
        }
    });
    format!("http://{addr}")
}

fn wait(app: &mut App, what: &str, done: impl Fn(&App) -> bool) {
    let start = Instant::now();
    while !done(app) {
        assert!(start.elapsed() < Duration::from_secs(15), "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
        app.drain_messages();
        app.apply_actions();
    }
}

fn find(app: &App, name: &str) -> RequestNode {
    app.ws.as_ref().unwrap().collection.requests().into_iter().find(|r| r.name == name).cloned().unwrap_or_else(|| panic!("no request {name}"))
}

pub fn trust_fixture(app: &mut App) {
    let ws = app.ws.as_ref().unwrap();
    let mut profile = app.profile();
    profile.approved_scripts = Some(ws.scripts_digest());
    profile.script_secrets = true;
    app.apply(Action::SetProfile(ws.scope_key(), profile));
}

fn setup(root: &Path, base: &str) -> App {
    store::init_collection(root, "E2E").unwrap();
    let env = Environment { name: "Local".into(), file_path: store::new_environment_path(root, "Local"), values: vec![KeyValue::new("base_url", base)], local: false };
    store::save_environment(&env).unwrap();
    let mut app = App::new(egui::Context::default(), Prefs::default(), None);
    app.load_workspace(root.to_path_buf());
    app
}

#[test]
fn send_to_different_servers_with_a_session_token_and_no_setup() {
    let base = serve();
    let other = serve();
    let dir = tempfile::tempdir().unwrap();
    let mut app = setup(dir.path(), &base);
    app.apply(Action::CreateRequest(dir.path().into(), "Profile".into()));
    let id = find(&app, "Profile").id;
    let ws = app.ws.as_mut().unwrap();
    ws.runtime.insert("token".into(), "abc123".into());
    ws.session_secrets.insert("token".into());
    ws.drafts.get_mut(&id).unwrap().auth = Auth::bearer("{{token}}");

    for server in [base, other] {
        app.ws.as_mut().unwrap().drafts.get_mut(&id).unwrap().url = format!("{server}/me");
        app.apply(Action::Send(id.clone()));
        wait(&mut app, "authenticated request", |a| a.ws.as_ref().unwrap().sending.is_empty());
        let result = &app.ws.as_ref().unwrap().results[&id];
        assert_eq!(result.error, None);
        assert_eq!(result.response.as_ref().unwrap().status, 200);
        let sent = result.sent.as_ref().unwrap();
        assert_eq!(sent.url, format!("{server}/me"));
        assert_eq!(sent.header("Authorization"), Some(apiman_core::credentials::MASK));
    }
}

#[test]
fn create_send_chain_save_rename_run_delete() {
    let base = serve();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("e2e");
    let mut app = setup(&root, &base);
    assert_eq!(app.ws.as_ref().unwrap().active_env, "Local");

    // Create and edit "Login", then save it.
    app.apply(Action::CreateRequest(root.clone(), "Login".into()));
    app.apply_actions();
    let login = find(&app, "Login").id;
    assert_eq!(app.ws.as_ref().unwrap().active.as_deref(), Some(login.as_str()));
    {
        let draft = app.ws.as_mut().unwrap().drafts.get_mut(&login).unwrap();
        draft.method = HttpMethod::Post;
        draft.url = "{{base_url}}/login".into();
        draft.body = Body::text(BodyType::Json, "{\"user\":\"ada\"}");
        draft.scripts.post = "pm.test('logged in', () => pm.response.to.have.status(200));\npm.variables.set('token', pm.response.json().token);".into();
    }
    assert!(app.ws.as_ref().unwrap().is_dirty(&login));
    app.apply(Action::Save(login.clone()));
    assert!(!app.ws.as_ref().unwrap().is_dirty(&login));
    let yaml = std::fs::read_to_string(&login).unwrap();
    assert!(yaml.contains("method: POST"), "{yaml}");
    assert!(yaml.contains("url: \"{{base_url}}/login\"") || yaml.contains("url: '{{base_url}}/login'") || yaml.contains("{{base_url}}/login"), "{yaml}");

    trust_fixture(&mut app);
    // Send it: the script's token lands in the session scope.
    app.apply(Action::Send(login.clone()));
    assert!(app.ws.as_ref().unwrap().sending.contains_key(&login));
    wait(&mut app, "login response", |a| a.ws.as_ref().unwrap().results.contains_key(&login));
    let result = app.ws.as_ref().unwrap().results[&login].clone();
    assert_eq!(result.error, None);
    assert_eq!(result.response.as_ref().unwrap().status, 200);
    assert_eq!(result.tests, vec![TestResult::pass("logged in")]);
    assert_eq!(app.ws.as_ref().unwrap().runtime.get("token").map(String::as_str), Some("abc123"));

    // A second request uses the token through bearer auth.
    app.apply(Action::CreateRequest(root.clone(), "Me".into()));
    let me = find(&app, "Me").id;
    app.ws.as_mut().unwrap().drafts.get_mut(&me).unwrap().url = "{{base_url}}/me".into();
    app.ws.as_mut().unwrap().drafts.get_mut(&me).unwrap().auth = Auth::bearer("{{token}}");
    app.apply(Action::Send(me.clone()));
    wait(&mut app, "me response", |a| a.ws.as_ref().unwrap().results.contains_key(&me));
    assert_eq!(app.ws.as_ref().unwrap().results[&me].response.as_ref().unwrap().status, 200);
    app.apply(Action::Save(me.clone()));

    // Renaming through the name field renames the file on save, keeping the tab.
    app.ws.as_mut().unwrap().drafts.get_mut(&me).unwrap().name = "Who am I".into();
    app.apply(Action::Save(me.clone()));
    let renamed = find(&app, "Who am I");
    assert_ne!(renamed.id, me);
    assert!(!Path::new(&me).exists());
    assert!(renamed.file_path.exists());
    assert!(app.ws.as_ref().unwrap().tabs.contains(&renamed.id));
    assert_eq!(app.ws.as_ref().unwrap().active.as_deref(), Some(renamed.id.as_str()));
    assert!(app.ws.as_ref().unwrap().results.contains_key(&renamed.id), "the response follows the rename");

    // Run the whole collection with a fresh session: Login first sets the token Me needs.
    app.ws.as_mut().unwrap().runtime.clear();
    let options = apiman_core::http::runner::RunOptions { iterations: 2, delay_ms: 0, stop_on_failure: false };
    app.apply(Action::StartRun(root.clone(), options));
    wait(&mut app, "run", |a| a.ws.as_ref().unwrap().run.as_ref().is_some_and(|r| r.summary.is_some()));
    let run = app.ws.as_ref().unwrap().run.as_ref().unwrap();
    assert_eq!(run.rows.len(), 4);
    let statuses: Vec<u16> = run.rows.iter().map(|r| r.result.response.as_ref().unwrap().status).collect();
    assert_eq!(statuses, vec![200, 200, 200, 200], "Login runs before Who am I (sidebar order)");
    assert!(run.rows.iter().all(|r| r.result.response.as_ref().unwrap().body.is_empty()), "rows keep no bodies");
    assert!(run.rows.iter().all(|r| r.result.sent.as_ref().unwrap().body.is_none()));
    let latest = &app.ws.as_ref().unwrap().results[&renamed.id];
    assert!(!latest.response.as_ref().unwrap().body.is_empty(), "the latest response keeps its body for the tab");
    assert_eq!(app.ws.as_ref().unwrap().active.as_deref(), Some(crate::app::RUNNER_TAB));

    // Delete closes the tab and removes the file.
    app.apply(Action::Delete(renamed.file_path.clone()));
    assert!(!renamed.file_path.exists());
    assert!(!app.ws.as_ref().unwrap().tabs.contains(&renamed.id));
}

#[test]
fn closing_a_dirty_tab_asks_first_and_cancel_aborts_a_send() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("c");
    let mut app = setup(&root, "http://10.255.255.1:9");
    app.prefs.auto_save = false;
    app.apply(Action::CreateRequest(root.clone(), "Slow".into()));
    let id = find(&app, "Slow").id;
    app.ws.as_mut().unwrap().drafts.get_mut(&id).unwrap().url = "{{base_url}}/".into();

    app.apply(Action::CloseTab(id.clone()));
    assert!(matches!(app.modal, Some(crate::app::Modal::Confirm { .. })), "dirty tab asks before closing");
    assert!(app.ws.as_ref().unwrap().tabs.contains(&id));
    app.modal = None;

    app.apply(Action::Send(id.clone()));
    app.apply(Action::Cancel(id.clone()));
    let ws = app.ws.as_ref().unwrap();
    assert!(!ws.sending.contains_key(&id));
    assert_eq!(ws.results[&id].error.as_deref(), Some("Request cancelled"));
}

#[test]
fn external_edits_reload_and_keep_unsaved_drafts() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("w");
    let mut app = setup(&root, "http://localhost");
    app.apply(Action::CreateRequest(root.clone(), "A".into()));
    app.apply(Action::CreateRequest(root.clone(), "B".into()));
    let a = find(&app, "A").id;
    let b = find(&app, "B").id;
    app.apply(Action::OpenRequest(a.clone()));
    app.ws.as_mut().unwrap().drafts.get_mut(&a).unwrap().url = "https://unsaved.example".into();

    // Someone edits B on disk (a git pull, an editor) and adds C.
    let mut on_disk = find(&app, "B");
    on_disk.url = "https://changed.example".into();
    store::save_request(&on_disk).unwrap();
    store::create_request(&root, "C").unwrap();
    app.refresh();

    let ws = app.ws.as_ref().unwrap();
    assert_eq!(ws.drafts[&a].url, "https://unsaved.example", "unsaved edit survives");
    assert_eq!(ws.drafts[&b].url, "https://changed.example", "clean tab picks up the change");
    assert!(ws.collection.requests().iter().any(|r| r.name == "C"));

    // Deleting an open request's file closes its tab.
    std::fs::remove_file(&b).unwrap();
    app.refresh();
    assert!(!app.ws.as_ref().unwrap().tabs.contains(&b));
}

#[test]
fn open_tabs_come_back_and_quit_lists_unsaved_requests() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("t");
    let mut app = setup(&root, "http://localhost");
    app.apply(Action::CreateRequest(root.clone(), "One".into()));
    app.apply(Action::CreateRequest(root.clone(), "Two".into()));
    let one = find(&app, "One").id;
    app.apply(Action::SetActive(one.clone()));
    app.ws.as_mut().unwrap().drafts.get_mut(&one).unwrap().url = "https://edited".into();
    assert_eq!(app.dirty_names(), vec!["One".to_string()]);

    app.remember_tabs();
    let prefs = app.prefs.clone();
    let mut reopened = App::new(egui::Context::default(), prefs, None);
    reopened.app_state = app.app_state.clone();
    reopened.load_workspace(root.clone());
    let ws = reopened.ws.as_ref().unwrap();
    assert_eq!(ws.tabs.len(), 2);
    assert_eq!(ws.active.as_deref(), Some(one.as_str()));

    app.apply(Action::SaveAll);
    assert!(app.dirty_names().is_empty());
}

#[test]
fn renaming_keeps_unsaved_edits_and_a_response_in_flight() {
    let base = serve();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("r");
    let mut app = setup(&root, &base);
    app.apply(Action::CreateRequest(root.clone(), "Get users".into()));
    let id = find(&app, "Get users").id;

    // Same file name ("Get Users" is still get-users.yaml): the edit survives.
    app.ws.as_mut().unwrap().drafts.get_mut(&id).unwrap().url = "{{base_url}}/slow".into();
    app.apply(Action::RenameRequest(id.clone(), "Get Users".into()));
    let ws = app.ws.as_ref().unwrap();
    assert_eq!(ws.drafts[&id].url, "{{base_url}}/slow", "unsaved edit kept");
    assert_eq!(ws.drafts[&id].name, "Get Users");
    assert!(ws.is_dirty(&id), "and still unsaved");
    assert!(std::fs::read_to_string(&id).unwrap().contains("name: Get Users"));

    // Rename while the send is in flight: the response follows the request.
    app.apply(Action::Send(id.clone()));
    app.apply(Action::RenameRequest(id.clone(), "List users".into()));
    let new_id = find(&app, "List users").id;
    assert_ne!(new_id, id);
    let ws = app.ws.as_ref().unwrap();
    assert!(ws.sending.contains_key(&new_id), "still shown as sending");
    assert_eq!(ws.active.as_deref(), Some(new_id.as_str()));
    wait(&mut app, "the slow response", |a| a.ws.as_ref().unwrap().results.contains_key(&new_id));
    let ws = app.ws.as_ref().unwrap();
    assert!(!ws.results.contains_key(&id));
    assert!(ws.sending.is_empty());
    assert_eq!(ws.results[&new_id].response.as_ref().unwrap().status, 200);
    assert_eq!(ws.drafts[&new_id].url, "{{base_url}}/slow");

    // Moving it into a folder, unsaved edits and all, keeps its tab in place.
    app.apply(Action::CreateFolder(root.clone(), "Users".into()));
    app.apply(Action::OpenRequest(new_id.clone()));
    let tabs_before = app.ws.as_ref().unwrap().tabs.len();
    app.apply(Action::MoveRequest(new_id.clone(), root.join("users")));
    let moved = find(&app, "List users").id;
    assert_eq!(Path::new(&moved).parent(), Some(root.join("users").as_path()));
    let ws = app.ws.as_ref().unwrap();
    assert_eq!(ws.tabs.len(), tabs_before);
    assert_eq!(ws.drafts[&moved].url, "{{base_url}}/slow", "the unsaved edit moved with it");
    assert!(ws.results.contains_key(&moved));
}

#[test]
fn leaving_a_collection_with_unsaved_edits_asks_first() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("a");
    let other = dir.path().join("b");
    store::init_collection(&other, "B").unwrap();
    let mut app = setup(&root, "http://localhost");
    app.prefs.auto_save = false;
    app.apply(Action::CreateRequest(root.clone(), "One".into()));
    let one = find(&app, "One").id;
    app.ws.as_mut().unwrap().drafts.get_mut(&one).unwrap().url = "https://edited".into();

    for leave in [Action::LoadWorkspace(other.clone()), Action::CloseWorkspace, Action::ImportPostman, Action::CreateCollection("C".into())] {
        app.apply(leave);
        assert!(matches!(app.modal, Some(crate::app::Modal::Leave { .. })), "asks first");
        assert_eq!(app.ws.as_ref().unwrap().root(), root.as_path(), "and stays put");
        app.modal = None;
    }

    // Discard: the switch happens, and the edit is gone from disk and screen.
    app.apply(Action::DiscardAll);
    app.apply(Action::LoadWorkspace(other.clone()));
    assert_eq!(app.ws.as_ref().unwrap().root(), other.as_path());
    app.apply(Action::LoadWorkspace(root.clone()));
    assert_eq!(app.ws.as_ref().unwrap().drafts[&one].url, "");
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

#[cfg(unix)]
#[test]
fn save_all_and_quit_stays_open_when_a_save_fails() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("q");
    let mut app = setup(&root, "http://localhost");
    app.apply(Action::CreateFolder(root.clone(), "Locked".into()));
    app.apply(Action::CreateRequest(root.join("locked"), "One".into()));
    let one = find(&app, "One").id;
    app.ws.as_mut().unwrap().drafts.get_mut(&one).unwrap().url = "https://edited".into();
    set_mode(&root.join("locked"), 0o500);
    app.apply(Action::Quit { save: true });
    set_mode(&root.join("locked"), 0o755);
    assert!(!app.quit_confirmed, "still open");
    assert_eq!(app.dirty_names(), vec!["One".to_string()]);
    app.apply(Action::Quit { save: true });
    assert!(app.quit_confirmed, "quits once saving works");
}

#[test]
fn unsaved_work_survives_its_file_being_deleted_outside() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("d");
    let mut app = setup(&root, "http://localhost");
    app.apply(Action::CreateRequest(root.clone(), "Draft".into()));
    let id = find(&app, "Draft").id;
    app.ws.as_mut().unwrap().drafts.get_mut(&id).unwrap().url = "https://unsaved".into();
    std::fs::remove_file(&id).unwrap();
    app.refresh();
    let ws = app.ws.as_ref().unwrap();
    assert!(ws.tabs.contains(&id), "the tab stays");
    assert_eq!(ws.drafts[&id].url, "https://unsaved");
    assert_eq!(app.dirty_names(), vec!["Draft".to_string()]);
    app.apply(Action::Save(id.clone()));
    assert!(std::fs::read_to_string(&id).unwrap().contains("https://unsaved"), "saving writes it back");
    assert_eq!(find(&app, "Draft").id, id);
}

#[test]
fn closing_a_collection_stops_its_sends_and_run() {
    let base = serve();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("s");
    let mut app = setup(&root, &base);
    for name in ["A", "B", "C"] {
        app.apply(Action::CreateRequest(root.clone(), name.into()));
        let id = find(&app, name).id;
        app.ws.as_mut().unwrap().drafts.get_mut(&id).unwrap().url = "{{base_url}}/slow".into();
        app.apply(Action::Save(id));
    }
    let a = find(&app, "A").id;
    app.apply(Action::Send(a.clone()));
    let send = app.ws.as_ref().unwrap().sending[&a].handle.clone();
    let options = apiman_core::http::runner::RunOptions { iterations: 5, delay_ms: 0, stop_on_failure: false };
    app.apply(Action::StartRun(root.clone(), options));
    let run = app.ws.as_ref().unwrap().run.as_ref().unwrap().abort.clone().unwrap();
    app.apply(Action::CloseWorkspace);
    assert!(app.ws.is_none());
    let start = Instant::now();
    while !(send.is_finished() && run.is_finished()) {
        assert!(start.elapsed() < Duration::from_secs(5), "the send and the run stop");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(unix)]
#[test]
fn a_failed_autosave_stays_pending_and_is_retried() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("m");
    let mut app = setup(&root, "http://localhost");
    {
        let ws = app.ws.as_mut().unwrap();
        ws.collection.variables.push(KeyValue::new("edited", "1"));
        ws.meta_save_at = Some(Instant::now() - Duration::from_secs(1));
    }
    set_mode(&root, 0o500);
    app.flush_debounced();
    let ws = app.ws.as_ref().unwrap();
    assert!(ws.meta_save_at.is_some() && ws.meta_save_failed);
    app.refresh();
    assert!(app.ws.as_ref().unwrap().collection.variables.iter().any(|v| v.name == "edited"), "a reload keeps the edit");
    assert_eq!(app.dirty_names(), vec!["Collection settings".to_string()]);
    app.apply(Action::CloseWorkspace);
    assert!(matches!(app.modal, Some(crate::app::Modal::Leave { .. })), "leaving asks");
    app.modal = None;
    set_mode(&root, 0o755);
    app.flush_now();
    let ws = app.ws.as_ref().unwrap();
    assert!(ws.meta_save_at.is_none() && !ws.meta_save_failed);
    assert!(std::fs::read_to_string(root.join("collection.yaml")).unwrap().contains("edited"));
}

#[test]
fn a_new_request_at_a_renamed_requests_old_path_gets_its_own_response() {
    let base = serve();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("t");
    let mut app = setup(&root, &base);
    app.apply(Action::CreateRequest(root.clone(), "Original".into()));
    let original = find(&app, "Original").id;
    app.apply(Action::RenameRequest(original.clone(), "Renamed".into()));
    let renamed = find(&app, "Renamed").id;
    app.apply(Action::CreateRequest(root.clone(), "Original".into()));
    assert_eq!(find(&app, "Original").id, original, "the old path is reused");
    app.ws.as_mut().unwrap().drafts.get_mut(&original).unwrap().url = "{{base_url}}/login".into();
    app.apply(Action::Send(original.clone()));
    wait(&mut app, "the response", |a| a.ws.as_ref().unwrap().sending.is_empty());
    let ws = app.ws.as_ref().unwrap();
    assert!(ws.results.contains_key(&original));
    assert!(!ws.results.contains_key(&renamed));
}

#[test]
fn a_script_unset_hides_an_environment_value_for_later_sends() {
    let base = serve();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("u");
    let mut app = setup(&root, &base);
    app.apply(Action::CreateRequest(root.clone(), "Forget".into()));
    let id = find(&app, "Forget").id;
    {
        let draft = app.ws.as_mut().unwrap().drafts.get_mut(&id).unwrap();
        draft.url = "{{base_url}}/login".into();
        draft.scripts.post = "pm.environment.unset('base_url')".into();
    }
    trust_fixture(&mut app);
    app.apply(Action::Send(id.clone()));
    wait(&mut app, "the first send", |a| a.ws.as_ref().unwrap().sending.is_empty());
    let ws = app.ws.as_ref().unwrap();
    assert_eq!(ws.results[&id].error, None);
    assert!(ws.hidden.contains("base_url"));
    assert!(!ws.var_lookup().values.contains_key("base_url"), "highlighting agrees");
    app.apply(Action::Send(id.clone()));
    wait(&mut app, "the second send", |a| a.ws.as_ref().unwrap().sending.is_empty());
    assert_eq!(app.ws.as_ref().unwrap().results[&id].error.as_deref(), Some("URL has unresolved variable: {{base_url}}"));
}

#[test]
fn a_replaced_image_response_is_forgotten() {
    use std::sync::Arc;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("i");
    let mut app = setup(&root, "http://localhost");
    app.apply(Action::CreateRequest(root.clone(), "Pic".into()));
    let id = find(&app, "Pic").id;
    let body = Arc::new(vec![1u8, 2, 3]);
    let result = |body: &Arc<Vec<u8>>| ExecResult { response: Some(HttpResponse { body: Arc::clone(body), ..HttpResponse::default() }), ..ExecResult::default() };
    let uri = "bytes://test-image.png";
    app.ctx.include_bytes(uri, vec![1u8, 2, 3]);
    {
        let ws = app.ws.as_mut().unwrap();
        ws.results.insert(id.clone(), result(&body));
        ws.ui.images.insert(id.clone(), crate::app::ImageCache { body: Arc::downgrade(&body), shown: Ok(uri.into()) });
    }
    app.drain_messages();
    assert!(app.ws.as_ref().unwrap().ui.images.contains_key(&id), "still shown");
    assert!(app.ctx.try_load_bytes(uri).is_ok());
    app.ws.as_mut().unwrap().results.insert(id.clone(), result(&Arc::new(vec![4u8])));
    app.drain_messages();
    assert!(app.ws.as_ref().unwrap().ui.images.is_empty());
    assert!(app.ctx.try_load_bytes(uri).is_err(), "egui let go of the bytes");
}

#[test]
fn the_cached_snippet_follows_the_request_and_variables() {
    use apiman_core::codegen::SnippetLang;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("n");
    let mut app = setup(&root, "http://one.test");
    app.apply(Action::CreateRequest(root.clone(), "Snip".into()));
    let id = find(&app, "Snip").id;
    let ctx = app.ctx.clone();
    let code = |app: &App, lang| {
        let ws = app.ws.as_ref().unwrap();
        crate::ui::modals::snippet_code(&ctx, ws, &ws.drafts[&id], lang).unwrap()
    };
    app.ws.as_mut().unwrap().drafts.get_mut(&id).unwrap().url = "{{base_url}}/a".into();
    assert!(code(&app, SnippetLang::Curl).contains("http://one.test/a"));
    app.ws.as_mut().unwrap().drafts.get_mut(&id).unwrap().url = "{{base_url}}/b".into();
    assert!(code(&app, SnippetLang::Curl).contains("http://one.test/b"), "an edit rebuilds it");
    app.ws.as_mut().unwrap().runtime.insert("base_url".into(), "http://two.test".into());
    assert!(code(&app, SnippetLang::Curl).contains("http://two.test/b"), "a variable change rebuilds it");
    assert!(code(&app, SnippetLang::PythonRequests).contains("requests"), "so does the language");
    app.ws.as_mut().unwrap().drafts.get_mut(&id).unwrap().body = Body {
        kind: BodyType::Binary, file: "does-not-exist.txt".into(), ..Default::default()
    };
    assert!(code(&app, SnippetLang::Curl).contains("[upload omitted]"));
}

#[test]
fn editing_one_environment_leaves_the_other_files_alone() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("envs");
    store::init_collection(&root, "E").unwrap();
    let hand = "# kept by hand\nname: Staging\nvalues:\n  base_url: \"https://staging\"   # comment\n";
    std::fs::write(root.join("environments/staging.yaml"), hand).unwrap();
    let mut app = setup(&root, "http://localhost");
    {
        let ws = app.ws.as_mut().unwrap();
        let local = ws.environments.iter_mut().find(|e| e.name == "Local").unwrap();
        local.values.push(KeyValue::new("added", "1"));
        ws.env_save_at = Some(Instant::now() - Duration::from_secs(1));
    }
    app.flush_debounced();
    assert!(std::fs::read_to_string(root.join("environments/local.yaml")).unwrap().contains("added"));
    assert_eq!(std::fs::read_to_string(root.join("environments/staging.yaml")).unwrap(), hand, "untouched");
}

/// Enter on a focused button clicks it, and Enter is also the dialog's
/// shortcut for confirming: Enter on a focused Cancel ran the Delete.
#[test]
fn enter_on_a_focused_cancel_cancels() {
    use crate::app::Modal;
    let ctx = egui::Context::default();
    let mut app = App::new(ctx.clone(), Prefs::default(), None);
    let frame = |app: &mut App, key: Option<egui::Key>| -> Vec<String> {
        let mut input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0))), ..Default::default() };
        if let Some(key) = key {
            for pressed in [true, false] {
                input.events.push(egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE });
            }
        }
        let mut output = ctx.run_ui(input, |ui| crate::ui::modals::show(app, ui.ctx()));
        output.textures_delta.clear();
        output
            .platform_output
            .events
            .iter()
            .filter_map(|e| match e {
                egui::output::OutputEvent::FocusGained(info) => info.label.clone(),
                _ => None,
            })
            .collect()
    };
    let confirm = || Modal::Confirm {
        title: "Delete?".into(),
        message: "Gone for good.".into(),
        confirm: "Delete".into(),
        danger: true,
        then: Box::new(Action::Delete("/nowhere".into())),
    };

    // With nothing focused, Enter confirms.
    app.modal = Some(confirm());
    frame(&mut app, None);
    frame(&mut app, Some(egui::Key::Enter));
    assert!(app.modal.is_none() && matches!(app.actions.as_slice(), [Action::Delete(_)]), "Enter confirms");

    // Tab to Cancel, then Enter.
    app.actions.clear();
    app.modal = Some(confirm());
    frame(&mut app, None);
    let mut on_cancel = false;
    for _ in 0..6 {
        if frame(&mut app, Some(egui::Key::Tab)).iter().any(|label| label == "Cancel") {
            on_cancel = true;
            break;
        }
    }
    assert!(on_cancel, "Tab reaches Cancel");
    frame(&mut app, Some(egui::Key::Enter));
    assert!(app.modal.is_none(), "closed");
    assert!(app.actions.is_empty(), "and nothing was deleted: {:?}", app.actions.len());
}

/// A token from logging in to one environment must not be sent to another
/// after a switch, even when the login finishes after it.
#[test]
fn each_environment_keeps_its_own_session_variables() {
    let base = serve();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("t");
    let mut app = setup(&root, &base);
    let prod = Environment { name: "Prod".into(), file_path: store::new_environment_path(&root, "Prod"), values: vec![KeyValue::new("base_url", &base), KeyValue::new("which", "Prod")], local: false };
    store::save_environment(&prod).unwrap();
    app.refresh();
    app.apply(Action::CreateRequest(root.clone(), "Login".into()));
    let login = find(&app, "Login").id;
    {
        let draft = app.ws.as_mut().unwrap().drafts.get_mut(&login).unwrap();
        draft.url = "{{base_url}}/slow".into();
        draft.scripts.post = "pm.variables.set('token', (pm.environment.get('which') || 'Local') + '-' + pm.response.json().token)".into();
    }

    trust_fixture(&mut app);
    // Logged in under Local; switching away puts the token away with it.
    app.apply(Action::Send(login.clone()));
    wait(&mut app, "login", |a| a.ws.as_ref().unwrap().sending.is_empty());
    let token = |app: &App| app.ws.as_ref().unwrap().runtime.get("token").cloned();
    assert_eq!(token(&app).as_deref(), Some("Local-abc123"));
    app.apply(Action::SetEnv("Prod".into()));
    assert_eq!(token(&app), None, "Prod doesn't see Local's token");
    app.apply(Action::SetEnv("Local".into()));
    assert_eq!(token(&app).as_deref(), Some("Local-abc123"), "Local's comes back");

    // A login under Prod that finishes after switching back to Local
    // lands in Prod's session, not Local's.
    app.apply(Action::SetEnv("Prod".into()));
    trust_fixture(&mut app);
    app.apply(Action::Send(login.clone()));
    app.apply(Action::SetEnv("Local".into()));
    wait(&mut app, "login", |a| a.ws.as_ref().unwrap().sending.is_empty());
    assert_eq!(token(&app).as_deref(), Some("Local-abc123"), "Local's session untouched");
    app.apply(Action::SetEnv("Prod".into()));
    assert_eq!(token(&app).as_deref(), Some("Prod-abc123"));
}

#[test]
fn session_aliases_keep_their_privacy_and_stay_with_the_environment_file() {
    let base = serve();
    let dir = tempfile::tempdir().unwrap();
    let mut app = setup(dir.path(), &base);
    app.apply(Action::CreateRequest(dir.path().into(), "Login".into()));
    let id = find(&app, "Login").id;
    let draft = app.ws.as_mut().unwrap().drafts.get_mut(&id).unwrap();
    draft.url = "{{base_url}}/login".into();
    draft.scripts.post = "pm.variables.set('alias', pm.response.json().token)".into();
    trust_fixture(&mut app);
    app.apply(Action::Send(id.clone()));
    wait(&mut app, "login", |a| a.ws.as_ref().unwrap().sending.is_empty());
    let ws = app.ws.as_mut().unwrap();
    assert_eq!(ws.runtime["alias"], "abc123");
    assert_eq!(ws.display_vars()["alias"], apiman_core::credentials::MASK);
    let original = ws.active_environment().unwrap().file_path.clone();
    ws.drafts.get_mut(&id).unwrap().scripts.post =
        "pm.variables.set('seen', String(!!pm.variables.get('alias')))".into();
    trust_fixture(&mut app);
    let profile = apiman_core::security::Profile { script_secrets: false, ..app.profile() };
    app.apply(Action::SetProfile(app.ws.as_ref().unwrap().scope_key(), profile));
    app.apply(Action::Send(id));
    wait(&mut app, "restricted script", |a| a.ws.as_ref().unwrap().sending.is_empty());
    assert_eq!(app.ws.as_ref().unwrap().runtime["seen"], "false");

    // The label in untrusted YAML may stay the same as the file changes.
    let replacement = original.with_file_name("other.yaml");
    std::fs::rename(&original, &replacement).unwrap();
    app.refresh();
    let ws = app.ws.as_ref().unwrap();
    assert_eq!(ws.active_env, "Local");
    assert!(ws.runtime.is_empty());
    assert!(ws.session_secrets.is_empty());
    assert!(!app.execution_settings().access.scripts);
}

#[test]
fn a_deleted_requests_send_doesnt_reach_a_new_one_at_its_path() {
    let base = serve();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("t");
    let mut app = setup(&root, &base);
    app.apply(Action::CreateRequest(root.clone(), "Slow".into()));
    let slow = find(&app, "Slow");
    app.ws.as_mut().unwrap().drafts.get_mut(&slow.id).unwrap().url = "{{base_url}}/slow".into();
    app.apply(Action::Send(slow.id.clone()));
    app.apply(Action::Delete(slow.file_path.clone()));
    app.apply_actions();
    app.apply(Action::CreateRequest(root.clone(), "Slow".into()));
    app.apply_actions();
    assert_eq!(find(&app, "Slow").id, slow.id, "the same path");
    let started = Instant::now();
    while started.elapsed() < Duration::from_millis(800) {
        std::thread::sleep(Duration::from_millis(20));
        app.drain_messages();
    }
    let ws = app.ws.as_ref().unwrap();
    assert!(!ws.sending.contains_key(&slow.id));
    assert!(!ws.results.contains_key(&slow.id), "the new request has no response yet");
}

#[test]
fn auto_save_writes_edits_once_typing_pauses() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("a");
    let mut app = setup(&root, "http://localhost");
    assert!(app.prefs.auto_save, "on by default");
    app.apply(Action::CreateRequest(root.clone(), "Auto".into()));
    let id = find(&app, "Auto").id;
    app.ws.as_mut().unwrap().drafts.get_mut(&id).unwrap().url = "https://first".into();

    // The first frame after an edit starts the pause; nothing is written yet.
    app.flush_debounced();
    let ws = app.ws.as_ref().unwrap();
    assert!(ws.is_dirty(&id));
    assert!(ws.drafts_save_at.is_some_and(|at| at > Instant::now()));
    assert!(!std::fs::read_to_string(&id).unwrap().contains("https://first"));

    // Once the pause is over, the edit is on disk.
    app.ws.as_mut().unwrap().drafts_save_at = Some(Instant::now() - Duration::from_millis(1));
    app.flush_debounced();
    assert!(!app.ws.as_ref().unwrap().is_dirty(&id));
    assert!(app.ws.as_ref().unwrap().drafts_save_at.is_none());
    assert!(std::fs::read_to_string(&id).unwrap().contains("https://first"));

    // A name still being typed waits, since saving it renames the file.
    let name_field = crate::ui::request::name_id(&id);
    app.ctx.memory_mut(|m| m.request_focus(name_field));
    app.ws.as_mut().unwrap().drafts.get_mut(&id).unwrap().name = "Renam".into();
    app.flush_debounced();
    app.ws.as_mut().unwrap().drafts_save_at = Some(Instant::now() - Duration::from_millis(1));
    app.flush_debounced();
    assert!(app.ws.as_ref().unwrap().is_dirty(&id), "not renamed mid-word");
    assert!(Path::new(&id).exists());

    // Once typed, the file is renamed with it.
    app.ctx.memory_mut(|m| m.surrender_focus(name_field));
    app.ws.as_mut().unwrap().drafts.get_mut(&id).unwrap().name = "Renamed".into();
    app.ws.as_mut().unwrap().drafts_save_at = Some(Instant::now() - Duration::from_millis(1));
    app.flush_debounced();
    let renamed = find(&app, "Renamed").id;
    assert_ne!(renamed, id);
    assert!(!Path::new(&id).exists());
    assert_eq!(app.ws.as_ref().unwrap().active.as_deref(), Some(renamed.as_str()));
    assert!(app.dirty_names().is_empty());

    // Closing a tab with edits saves them instead of asking.
    app.ws.as_mut().unwrap().drafts.get_mut(&renamed).unwrap().url = "https://second".into();
    app.apply(Action::CloseTab(renamed.clone()));
    assert!(app.modal.is_none(), "no discard prompt");
    assert!(!app.ws.as_ref().unwrap().tabs.contains(&renamed));
    assert!(std::fs::read_to_string(&renamed).unwrap().contains("https://second"));

    // Leaving the collection saves too, with no prompt.
    app.apply(Action::OpenRequest(renamed.clone()));
    app.ws.as_mut().unwrap().drafts.get_mut(&renamed).unwrap().url = "https://third".into();
    app.apply(Action::CloseWorkspace);
    assert!(app.ws.is_none() && app.modal.is_none());
    assert!(std::fs::read_to_string(&renamed).unwrap().contains("https://third"));

    // Off: edits wait for Ctrl+S, and leaving asks.
    app.load_workspace(root.clone());
    app.prefs.auto_save = false;
    app.apply(Action::OpenRequest(renamed.clone()));
    app.ws.as_mut().unwrap().drafts.get_mut(&renamed).unwrap().url = "https://fourth".into();
    app.flush_now();
    assert_eq!(app.dirty_names(), vec!["Renamed".to_string()]);
    app.apply(Action::CloseWorkspace);
    assert!(matches!(app.modal, Some(crate::app::Modal::Leave { .. })));
}

#[cfg(unix)]
#[test]
fn a_failed_auto_save_is_reported_once_and_retried() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("f");
    let mut app = setup(&root, "http://localhost");
    app.apply(Action::CreateFolder(root.clone(), "Locked".into()));
    app.apply(Action::CreateRequest(root.join("locked"), "One".into()));
    let one = find(&app, "One").id;
    app.ws.as_mut().unwrap().drafts.get_mut(&one).unwrap().url = "https://edited".into();
    let toasts = app.toasts.len();
    set_mode(&root.join("locked"), 0o500);
    app.flush_now();
    assert_eq!(app.toasts.len(), toasts + 1, "reported");
    assert!(app.ws.as_ref().unwrap().drafts_save_at.is_some_and(|at| at > Instant::now()), "retried later");
    app.flush_now();
    assert_eq!(app.toasts.len(), toasts + 1, "once");
    assert_eq!(app.dirty_names(), vec!["One".to_string()], "still unsaved, so quitting asks");
    set_mode(&root.join("locked"), 0o755);
    app.ws.as_mut().unwrap().drafts_save_at = Some(Instant::now() - Duration::from_millis(1));
    app.flush_debounced();
    assert!(app.dirty_names().is_empty());
    assert!(std::fs::read_to_string(&one).unwrap().contains("https://edited"));
}

#[test]
fn paste_protects_before_autosave_and_masks_previews_and_clipboard() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = setup(dir.path(), "https://api.test");
    app.apply(Action::CreateRequest(dir.path().into(), "Paste".into()));
    let id = find(&app, "Paste").id;
    app.apply(Action::ImportCurl(id.clone(), "curl https://api.test -H 'Authorization: Bearer dummy-bearer' -b 'session=dummy-cookie'".into()));
    let ws = app.ws.as_mut().unwrap();
    assert_eq!(ws.collection.variables.len(), 2);
    assert!(ws.collection.variables.iter().all(|v| v.secret));
    assert!(!serde_json::to_string(&ws.drafts[&id]).unwrap().contains("dummy-"));
    ws.environments[0].values.push(KeyValue::new("hidden", "dummy-value").secret());
    let r = ws.drafts.get_mut(&id).unwrap();
    r.url = "https://api.test/{{hidden}}".into();
    r.body = Body::text(BodyType::Text, "{{hidden}}");
    r.headers.push(KeyValue::new("X-Example", "{{hidden}}"));
    assert_eq!(ws.var_lookup().values["hidden"], apiman_core::credentials::MASK);
    for lang in apiman_core::codegen::SnippetLang::ALL {
        let snippet = crate::ui::modals::snippet_code(&app.ctx, ws, &ws.drafts[&id], lang).unwrap();
        assert!(!snippet.contains("dummy-"), "{snippet}");
    }
    let ctx = app.ctx.clone();
    let mut output = ctx.run_ui(Default::default(), |_| app.apply(Action::Copy("private dummy-value".into())));
    output.textures_delta.clear();
    assert!(output.platform_output.commands.iter().any(|cmd| matches!(cmd,
        egui::OutputCommand::CopyText(text) if text == "private [REDACTED]")));
}

#[test]
fn protected_sends_are_bound_to_the_reviewed_snapshot_and_runs_always_prompt() {
    use crate::app::Modal;
    let base = serve();
    let dir = tempfile::tempdir().unwrap();
    let mut app = setup(dir.path(), &base);
    app.apply(Action::CreateRequest(dir.path().into(), "Update".into()));
    let id = find(&app, "Update").id;
    let ws = app.ws.as_mut().unwrap();
    let draft = ws.drafts.get_mut(&id).unwrap();
    draft.url = "{{base_url}}/login".into();
    draft.method = HttpMethod::Post;
    let key = ws.scope_key();
    let mut profile = app.profile();
    profile.protected = true;
    app.apply(Action::SetProfile(key, profile));
    app.apply(Action::SendActive);
    let Some(Modal::Confirm { then, .. }) = app.modal.take() else { panic!("no confirmation") };
    assert!(app.ws.as_ref().unwrap().sending.is_empty());
    app.ws.as_mut().unwrap().drafts.get_mut(&id).unwrap().method = HttpMethod::Delete;
    app.apply(*then);
    let Some(Modal::Confirm { then, .. }) = app.modal.take() else { panic!("stale approval accepted") };
    assert!(app.ws.as_ref().unwrap().sending.is_empty());
    app.apply(*then);
    wait(&mut app, "confirmed request", |a| a.ws.as_ref().unwrap().results.contains_key(&id));
    assert_eq!(app.ws.as_ref().unwrap().results[&id].response.as_ref().unwrap().status, 200);
    app.ws.as_mut().unwrap().drafts.get_mut(&id).unwrap().method = HttpMethod::Get;
    app.apply(Action::StartRun(dir.path().into(), Default::default()));
    assert!(matches!(app.modal, Some(Modal::Confirm { .. })));
    assert!(app.ws.as_ref().unwrap().run.is_none());
}

#[test]
fn script_approval_expires_on_reload_and_unsaved_edits() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = setup(dir.path(), "https://api.test");
    app.apply(Action::CreateRequest(dir.path().into(), "Test".into()));
    let mut r = find(&app, "Test");
    r.scripts.pre = "pm.execution.skipRequest()".into();
    store::save_request(&r).unwrap();
    app.refresh();
    assert!(!app.execution_settings().access.scripts);
    trust_fixture(&mut app);
    assert!(app.execution_settings().access.scripts);
    r.scripts.post = "console.log(1)".into();
    store::save_request(&r).unwrap();
    app.refresh();
    let access = app.execution_settings().access;
    assert!(!access.scripts && !access.script_secrets && !access.script_network);
    trust_fixture(&mut app);
    app.ws.as_mut().unwrap().drafts.get_mut(&r.id).unwrap().asserts.push("true".into());
    assert!(!app.execution_settings().access.scripts);
}

#[test]
fn scoped_settings_and_cookie_jars_survive_switching_without_crossing_scopes() {
    let dir = tempfile::tempdir().unwrap();
    let base = serve();
    let mut app = setup(dir.path(), &base);
    let mut profile = app.profile();
    profile.settings.validate_tls = false;
    profile.settings.allowed_files.push("/chosen".into());
    profile.protected = true;
    let key = app.ws.as_ref().unwrap().scope_key();
    app.apply(Action::SetProfile(key, profile.clone()));
    let mut sent = SentRequest { method: "GET".into(), url: format!("{base}/cookie"), ..Default::default() };
    app.rt.block_on(app.engine.execute(&mut sent, &app.execution_settings())).unwrap();
    assert_eq!(app.engine.cookies().len(), 1);
    app.apply(Action::CreateEnvironment("Other".into()));
    app.apply(Action::SetEnv("Other".into()));
    assert!(app.engine.cookies().is_empty());
    assert_eq!(app.profile(), Default::default());
    app.apply(Action::SetEnv("Local".into()));
    assert_eq!(app.engine.cookies().len(), 1);
    assert_eq!(app.profile(), profile);
    let other = dir.path().join("another");
    store::init_collection(&other, "Other").unwrap();
    app.load_workspace(other);
    assert!(app.engine.cookies().is_empty());
    assert_eq!(app.profile(), Default::default());
}

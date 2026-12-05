//! Drives the UI the way a person would: clicks, typing, and shortcuts,
//! found through the accessibility tree, against a local HTTP server.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use egui::{Key, Modifiers, Role, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{Queryable, by};

use apiman_core::model::*;
use apiman_core::store;

use crate::app::{App, Prefs};

struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
}

fn fixture(base: &str) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("ui");
    store::init_collection(&root, "UI").unwrap();
    let env = Environment { name: "Local".into(), file_path: store::new_environment_path(&root, "Local"), values: vec![KeyValue::new("base_url", base)], local: false };
    store::save_environment(&env).unwrap();
    let mut login = store::create_request(&root, "Login").unwrap();
    login.method = HttpMethod::Post;
    login.url = "{{base_url}}/login".into();
    login.scripts.post = "pm.variables.set('token', pm.response.json().token);".into();
    store::save_request(&login).unwrap();
    let mut me = store::create_request(&root, "Who am I").unwrap();
    me.url = "{{base_url}}/me".into();
    me.auth = Auth::bearer("{{token}}");
    store::save_request(&me).unwrap();
    Fixture { _dir: dir, root }
}

fn harness(root: &Path) -> Harness<'static, App> {
    let mut app = App::new(egui::Context::default(), Prefs::default(), None);
    app.load_workspace(root.to_path_buf());
    let mut h = Harness::builder()
        .with_size(vec2(1440.0, 900.0))
        .with_context_setup(crate::theme::install)
        .build_ui_state(
            |ui, app: &mut App| {
                app.drain_messages();
                crate::ui::draw(app, ui);
                app.apply_actions();
            },
            app,
        );
    h.state_mut().ctx = h.ctx.clone();
    h.run_steps(3);
    h
}

fn step(h: &mut Harness<'_, App>) {
    h.run_steps(3);
}

fn id_of(h: &Harness<'_, App>, name: &str) -> String {
    h.state().ws.as_ref().unwrap().collection.requests().into_iter().find(|r| r.name == name).unwrap().id.clone()
}

fn wait_for(h: &mut Harness<'_, App>, what: &str, done: impl Fn(&App) -> bool) {
    let start = Instant::now();
    while !done(h.state()) {
        assert!(start.elapsed() < Duration::from_secs(15), "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
        h.run_steps(1);
    }
}

fn type_into(h: &mut Harness<'_, App>, id: egui::Id, text: &str) {
    h.ctx.memory_mut(|m| m.request_focus(id));
    step(h);
    h.event(egui::Event::Text(text.to_string()));
    step(h);
}

#[test]
fn open_from_sidebar_send_with_button_and_shortcut() {
    let base = crate::e2e::serve();
    let fx = fixture(&base);
    let mut h = harness(&fx.root);
    let login = id_of(&h, "Login");
    let me = id_of(&h, "Who am I");

    // Clicking a request in the tree opens it in a tab.
    h.get_by_role_and_label(Role::TreeItem, "Login").click();
    step(&mut h);
    assert_eq!(h.state().ws.as_ref().unwrap().active.as_deref(), Some(login.as_str()));

    // The Send button sends; the script stores the token for the session.
    h.get_by_role_and_label(Role::Button, "Send").click();
    step(&mut h);
    wait_for(&mut h, "login", |a| a.ws.as_ref().unwrap().results.contains_key(&login));
    assert_eq!(h.state().ws.as_ref().unwrap().runtime.get("token").map(String::as_str), Some("abc123"));
    assert_eq!(h.state().ws.as_ref().unwrap().results[&login].response.as_ref().unwrap().status, 200);

    // Ctrl+Enter sends the active request.
    h.get_by_role_and_label(Role::TreeItem, "Who am I").click();
    step(&mut h);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Enter);
    step(&mut h);
    wait_for(&mut h, "me", |a| a.ws.as_ref().unwrap().results.contains_key(&me));
    assert_eq!(h.state().ws.as_ref().unwrap().results[&me].response.as_ref().unwrap().status, 200);

    // Two tabs are open; the tab strip switches between them.
    h.get_by_role_and_label(Role::Tab, "Login").click();
    step(&mut h);
    assert_eq!(h.state().ws.as_ref().unwrap().active.as_deref(), Some(login.as_str()));
}

#[test]
fn typing_edits_the_url_params_and_method() {
    let fx = fixture("http://localhost:1");
    let mut h = harness(&fx.root);
    let me = id_of(&h, "Who am I");
    h.get_by_role_and_label(Role::TreeItem, "Who am I").click();
    step(&mut h);

    // Typing in the URL edits the draft and marks the tab unsaved.
    type_into(&mut h, crate::ui::request::url_id(&me), "?page=2");
    assert_eq!(h.state().ws.as_ref().unwrap().drafts[&me].url, "{{base_url}}/me?page=2");
    assert!(h.state().ws.as_ref().unwrap().is_dirty(&me));

    // Leaving the field moves the query into Params.
    h.ctx.memory_mut(|m| m.surrender_focus(crate::ui::request::url_id(&me)));
    h.key_press(Key::Tab);
    step(&mut h);
    let draft = &h.state().ws.as_ref().unwrap().drafts[&me];
    assert_eq!(draft.url, "{{base_url}}/me");
    assert_eq!(draft.params, vec![KeyValue::new("page", "2")]);

    // Typing into the blank last row adds a parameter, and focus stays put.
    let ghost = egui::Id::unique(("kv", me.as_str(), "params")).with(("k", 1usize));
    type_into(&mut h, ghost, "q");
    h.event(egui::Event::Text("uery".into()));
    step(&mut h);
    let params = &h.state().ws.as_ref().unwrap().drafts[&me].params;
    assert_eq!(params.len(), 2);
    assert_eq!(params[1].name, "query");

    // The method picker changes the method.
    h.get_by_role_and_label(Role::ComboBox, "Method GET").click();
    step(&mut h);
    h.get_by_label("PATCH").click();
    step(&mut h);
    assert_eq!(h.state().ws.as_ref().unwrap().drafts[&me].method, HttpMethod::Patch);

    // The Body tab's type buttons switch the body type.
    h.get_by_role_and_label(Role::Tab, "Body").click();
    step(&mut h);
    h.get_by_role_and_label(Role::RadioButton, "JSON").click();
    step(&mut h);
    assert_eq!(h.state().ws.as_ref().unwrap().drafts[&me].body.kind, BodyType::Json);

    // Ctrl+S saves it to disk.
    h.key_press_modifiers(Modifiers::COMMAND, Key::S);
    step(&mut h);
    assert!(!h.state().ws.as_ref().unwrap().is_dirty(&me));
    let yaml = std::fs::read_to_string(&me).unwrap();
    assert!(yaml.contains("method: PATCH") && yaml.contains("query"), "{yaml}");
}

#[test]
fn palette_dialogs_and_context_menu() {
    let fx = fixture("http://localhost:1");
    let mut h = harness(&fx.root);
    let me = id_of(&h, "Who am I");

    // Ctrl+K, type, Enter opens the best match.
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    step(&mut h);
    assert!(h.state().palette.is_some());
    h.event(egui::Event::Text("who".into()));
    step(&mut h);
    h.key_press(Key::Enter);
    step(&mut h);
    assert!(h.state().palette.is_none());
    assert_eq!(h.state().ws.as_ref().unwrap().active.as_deref(), Some(me.as_str()));

    // Settings opens with Ctrl+, and Esc closes it.
    h.key_press_modifiers(Modifiers::COMMAND, Key::Comma);
    step(&mut h);
    assert!(matches!(h.state().modal, Some(crate::app::Modal::Settings)));
    h.key_press(Key::Escape);
    step(&mut h);
    assert!(h.state().modal.is_none());

    // The environment menu switches environments.
    h.get_by_role_and_label(Role::ComboBox, &format!("{}  Local", crate::widgets::icon::GLOBE_SIMPLE)).click();
    step(&mut h);
    h.get_by_label("No environment").click();
    step(&mut h);
    assert_eq!(h.state().ws.as_ref().unwrap().active_env, "");

    // Right-click → Delete → confirm removes the file and the tab.
    h.get_by_role_and_label(Role::TreeItem, "Who am I").click_secondary();
    step(&mut h);
    h.get(by().label_contains("Delete").role(Role::Button)).click();
    step(&mut h);
    assert!(matches!(h.state().modal, Some(crate::app::Modal::Confirm { .. })));
    h.get_by_role_and_label(Role::Button, "Delete").click();
    step(&mut h);
    assert!(!Path::new(&me).exists());
    assert!(!h.state().ws.as_ref().unwrap().tabs.contains(&me));
}

#[test]
fn palette_new_request_makes_a_new_one_even_beside_a_default_named_request() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("fresh");
    store::init_collection(&root, "My API").unwrap();
    let mut h = harness(&root);
    // The + button's default name is "New Request", which the palette used to
    // pick over the "New request" command, reopening the current request.
    h.get_by_role_and_label(Role::Button, "New request (Ctrl+N)").click();
    step(&mut h);
    h.key_press(Key::Enter);
    step(&mut h);
    let first = h.state().ws.as_ref().unwrap().active.clone().unwrap();

    for (n, query) in ["new request", "new req", "new"].into_iter().enumerate() {
        h.key_press_modifiers(Modifiers::COMMAND, Key::K);
        step(&mut h);
        h.event(egui::Event::Text(query.into()));
        step(&mut h);
        h.key_press(Key::Enter);
        step(&mut h);
        assert!(matches!(&h.state().modal, Some(crate::app::Modal::Prompt { title, .. }) if title == "New request"), "{query:?}");
        h.event(egui::Event::Text(format!("Made {n}")));
        h.key_press(Key::Enter);
        step(&mut h);
        let ws = h.state().ws.as_ref().unwrap();
        let active = ws.active.clone().unwrap();
        assert_ne!(active, first, "{query:?}");
        assert_eq!(ws.drafts[&active].name, format!("Made {n}"));
    }
}

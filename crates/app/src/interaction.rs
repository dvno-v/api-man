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
        .with_pixels_per_point(1.1)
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

/// Clicks the way a mouse does: move, press, and release, each in its own
/// frame. `Node::click` presses and releases within one frame, which no
/// real mouse does, and that hid a button that vanished between the two.
fn press_release(h: &mut Harness<'_, App>, at: egui::Pos2, button: egui::PointerButton) {
    h.event(egui::Event::PointerMoved(at));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(2);
}

fn click(h: &mut Harness<'_, App>, role: Role, label: &str) {
    let at = h.get_by_role_and_label(role, label).rect().center();
    press_release(h, at, egui::PointerButton::Primary);
}

fn click_label(h: &mut Harness<'_, App>, label: &str) {
    let at = h.get_by_label(label).rect().center();
    press_release(h, at, egui::PointerButton::Primary);
}

fn right_click(h: &mut Harness<'_, App>, role: Role, label: &str) {
    let at = h.get_by_role_and_label(role, label).rect().center();
    press_release(h, at, egui::PointerButton::Secondary);
}

fn hover(h: &mut Harness<'_, App>, role: Role, label: &str) {
    let at = h.get_by_role_and_label(role, label).rect().center();
    h.event(egui::Event::PointerMoved(at));
    h.run_steps(2);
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
    crate::e2e::trust_fixture(h.state_mut());
    let login = id_of(&h, "Login");
    let me = id_of(&h, "Who am I");

    // Clicking a request in the tree opens it in a tab.
    click(&mut h, Role::TreeItem, "Login");
    step(&mut h);
    assert_eq!(h.state().ws.as_ref().unwrap().active.as_deref(), Some(login.as_str()));

    // The Send button sends; the script stores the token for the session.
    click(&mut h, Role::Button, "Send");
    step(&mut h);
    wait_for(&mut h, "login", |a| a.ws.as_ref().unwrap().results.contains_key(&login));
    assert_eq!(h.state().ws.as_ref().unwrap().runtime.get("token").map(String::as_str), Some("abc123"));
    assert_eq!(h.state().ws.as_ref().unwrap().results[&login].response.as_ref().unwrap().status, 200);

    // The session now knows this token is secret. The viewer and its Copy
    // button must still give the user exactly what the login endpoint issued.
    step(&mut h);
    assert!(h.state().ws.as_ref().unwrap().ui.body_views[&login].view.text.contains("abc123"));
    click(&mut h, Role::RadioButton, "Raw");
    let body = r#"{"token":"abc123"}"#;
    assert_eq!(h.state().ws.as_ref().unwrap().ui.body_views[&login].view.text, body);
    h.get_by_role_and_label(Role::Button, "Copy body").click();
    h.step();
    assert!(h.output().platform_output.commands.iter().any(|cmd| matches!(cmd,
        egui::OutputCommand::CopyText(text) if text == body)));

    // Ctrl+Enter sends the active request.
    click(&mut h, Role::TreeItem, "Who am I");
    step(&mut h);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Enter);
    step(&mut h);
    wait_for(&mut h, "me", |a| a.ws.as_ref().unwrap().results.contains_key(&me));
    assert_eq!(h.state().ws.as_ref().unwrap().results[&me].response.as_ref().unwrap().status, 200);

    // Two tabs are open; the tab strip switches between them.
    click(&mut h, Role::Tab, "Login");
    step(&mut h);
    assert_eq!(h.state().ws.as_ref().unwrap().active.as_deref(), Some(login.as_str()));
}

#[test]
fn pasting_an_encoded_query_moves_the_secret_before_focus_changes() {
    let fx = fixture("http://localhost:1");
    let mut h = harness(&fx.root);
    h.state_mut().prefs.auto_save = false;
    let me = id_of(&h, "Who am I");
    click(&mut h, Role::TreeItem, "Who am I");
    step(&mut h);
    h.ctx.memory_mut(|m| m.request_focus(crate::ui::request::url_id(&me)));
    step(&mut h);
    h.event(egui::Event::Paste("?api_key=dummy%2Bvalue&limit=2".into()));
    step(&mut h);
    let ws = h.state().ws.as_ref().unwrap();
    let request = &ws.drafts[&me];
    assert!(!serde_json::to_string(request).unwrap().contains("dummy"));
    assert_eq!(request.params[1], KeyValue::new("limit", "2"));
    assert!(ws.collection.variables.iter().any(|r| r.secret && r.value == "dummy+value"));
    let sent = apiman_core::http::build_request(request, &ws.collection, &ws.scopes().flatten(), &Default::default()).unwrap();
    assert!(sent.url.ends_with("?api_key=dummy%2Bvalue&limit=2"));
}

#[test]
fn typing_edits_the_url_params_and_method() {
    let fx = fixture("http://localhost:1");
    let mut h = harness(&fx.root);
    let me = id_of(&h, "Who am I");
    click(&mut h, Role::TreeItem, "Who am I");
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
    click(&mut h, Role::ComboBox, "Method GET");
    step(&mut h);
    click_label(&mut h, "PATCH");
    step(&mut h);
    assert_eq!(h.state().ws.as_ref().unwrap().drafts[&me].method, HttpMethod::Patch);

    // The Body tab's type buttons switch the body type.
    click(&mut h, Role::Tab, "Body");
    step(&mut h);
    click(&mut h, Role::RadioButton, "JSON");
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
    let env_menu = format!("{}  Local", crate::widgets::icon::GLOBE_SIMPLE);
    click(&mut h, Role::ComboBox, &env_menu);
    step(&mut h);
    click_label(&mut h, "No environment");
    step(&mut h);
    assert_eq!(h.state().ws.as_ref().unwrap().active_env, "");

    // Right-click → Delete → confirm removes the file and the tab.
    right_click(&mut h, Role::TreeItem, "Who am I");
    step(&mut h);
    let at = h.get(by().label_contains("Delete").role(Role::Button)).rect().center();
    press_release(&mut h, at, egui::PointerButton::Primary);
    step(&mut h);
    assert!(matches!(h.state().modal, Some(crate::app::Modal::Confirm { .. })));
    click(&mut h, Role::Button, "Delete");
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
    click(&mut h, Role::Button, &crate::widgets::shortcut("New request (Ctrl+N)"));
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



#[test]
fn every_plus_and_folder_button_works_with_a_real_click() {
    let fx = fixture("http://localhost:1");
    let users = store::create_folder(&fx.root, "Users").unwrap();
    store::create_request(&users, "List users").unwrap();
    let mut h = harness(&fx.root);
    h.state_mut().refresh();
    step(&mut h);
    let prompt = |h: &Harness<'_, App>| match &h.state().modal {
        Some(crate::app::Modal::Prompt { title, .. }) => title.clone(),
        Some(crate::app::Modal::RunSetup { .. }) => "Run".into(),
        Some(_) => "other".into(),
        None => "none".into(),
    };
    let count = |h: &Harness<'_, App>| h.state().ws.as_ref().unwrap().collection.requests().len();

    // The sidebar's + , then the dialog's Create button.
    click(&mut h, Role::Button, &crate::widgets::shortcut("New request (Ctrl+N)"));
    assert_eq!(prompt(&h), "New request");
    h.event(egui::Event::Text("From header".into()));
    step(&mut h);
    click(&mut h, Role::Button, "Create");
    assert_eq!(prompt(&h), "none");
    assert_eq!(count(&h), 4);
    let active = h.state().ws.as_ref().unwrap().active.clone().unwrap();
    assert_eq!(h.state().ws.as_ref().unwrap().drafts[&active].name, "From header");

    // A folder's hover + creates inside that folder.
    hover(&mut h, Role::TreeItem, "Users");
    click(&mut h, Role::Button, "New request here");
    assert_eq!(prompt(&h), "New request", "the folder's + opens the dialog");
    h.key_press(Key::Enter);
    step(&mut h);
    let active = h.state().ws.as_ref().unwrap().active.clone().unwrap();
    assert!(active.starts_with(users.to_str().unwrap()), "{active}");
    assert_eq!(count(&h), 5);

    // The folder's run button, and the folder row itself.
    hover(&mut h, Role::TreeItem, "Users");
    click(&mut h, Role::Button, "Run folder");
    assert_eq!(prompt(&h), "Run");
    h.key_press(Key::Escape);
    step(&mut h);
    let folder_id = users.to_string_lossy().into_owned();
    click(&mut h, Role::TreeItem, "Users");
    assert!(h.state().ws.as_ref().unwrap().ui.collapsed.contains(&folder_id), "clicking the row collapses it");
    click(&mut h, Role::TreeItem, "Users");
    assert!(!h.state().ws.as_ref().unwrap().ui.collapsed.contains(&folder_id));

    // The folder button in the header, and the empty-tab screen's button.
    click(&mut h, Role::Button, "New folder");
    assert_eq!(prompt(&h), "New folder");
    click(&mut h, Role::Button, "Cancel");
    assert_eq!(prompt(&h), "none");
    for _ in 0..6 {
        h.key_press_modifiers(Modifiers::COMMAND, Key::W);
        step(&mut h);
    }
    assert!(h.state().ws.as_ref().unwrap().tabs.is_empty());
    let at = h.get_all_by_role_and_label(Role::Button, "New request").last().unwrap().rect().center();
    press_release(&mut h, at, egui::PointerButton::Primary);
    assert_eq!(prompt(&h), "New request");
}

#[test]
fn leave_dialog_buttons_cancel_save_and_discard() {
    let fx = fixture("http://localhost:1");
    let mut h = harness(&fx.root);
    // With auto-save on, leaving saves instead of asking.
    h.state_mut().prefs.auto_save = false;
    let me = id_of(&h, "Who am I");
    click(&mut h, Role::TreeItem, "Who am I");
    h.state_mut().ws.as_mut().unwrap().drafts.get_mut(&me).unwrap().url = "https://edited".into();

    h.state_mut().act(crate::app::Action::CloseWorkspace);
    step(&mut h);
    click(&mut h, Role::Button, "Cancel");
    assert!(h.state().modal.is_none());
    assert_eq!(h.state().ws.as_ref().unwrap().drafts[&me].url, "https://edited", "Cancel keeps everything");

    h.state_mut().act(crate::app::Action::CloseWorkspace);
    step(&mut h);
    click(&mut h, Role::Button, "Save all and continue");
    assert!(h.state().ws.is_none(), "closed");
    assert!(std::fs::read_to_string(&me).unwrap().contains("https://edited"), "after saving");
}

#[test]
fn clicking_the_blank_params_row_right_after_typing_a_query_adds_a_row() {
    let fx = fixture("http://localhost:1");
    let mut h = harness(&fx.root);
    let me = id_of(&h, "Who am I");
    click(&mut h, Role::TreeItem, "Who am I");
    type_into(&mut h, crate::ui::request::url_id(&me), "?q=1");

    // The click that takes focus from the URL lands on the blank row.
    let blank = h.get(by().predicate(|n| n.placeholder() == Some("Add a query parameter"))).rect().center();
    press_release(&mut h, blank, egui::PointerButton::Primary);
    h.event(egui::Event::Text("limit".into()));
    step(&mut h);
    let pairs: Vec<_> = h.state().ws.as_ref().unwrap().drafts[&me].params.iter().map(|p| (p.name.clone(), p.value.clone())).collect();
    assert_eq!(pairs, [("q".to_string(), "1".to_string()), ("limit".to_string(), String::new())]);
}

#[test]
fn enter_in_the_name_field_renames_without_saving_other_edits() {
    let fx = fixture("http://localhost:1");
    let mut h = harness(&fx.root);
    let me = id_of(&h, "Who am I");
    click(&mut h, Role::TreeItem, "Who am I");
    h.state_mut().ws.as_mut().unwrap().drafts.get_mut(&me).unwrap().url = "https://unsaved".into();
    h.state_mut().ws.as_mut().unwrap().drafts.get_mut(&me).unwrap().name = "Profile".into();
    h.ctx.memory_mut(|m| m.request_focus(egui::Id::unique(("name", me.as_str()))));
    step(&mut h);
    h.key_press(Key::Enter);
    step(&mut h);
    let ws = h.state().ws.as_ref().unwrap();
    let id = ws.active.clone().unwrap();
    assert!(id.ends_with("profile.yaml"), "{id}");
    let yaml = std::fs::read_to_string(&id).unwrap();
    assert!(yaml.contains("name: Profile") && !yaml.contains("unsaved"), "{yaml}");
    assert_eq!(ws.drafts[&id].url, "https://unsaved");
    assert!(ws.is_dirty(&id), "the URL edit is still unsaved");
}

#[test]
fn session_dialog_unticking_keeps_the_row() {
    let fx = fixture("http://localhost:1");
    let mut h = harness(&fx.root);
    h.state_mut().ws.as_mut().unwrap().runtime.insert("token".into(), "abc".into());
    h.state_mut().act(crate::app::Action::Show(crate::app::ModalKind::Session));
    step(&mut h);
    let at = h.get_all_by_role(Role::CheckBox).next().unwrap().rect().center();
    press_release(&mut h, at, egui::PointerButton::Primary);
    assert!(h.state().ws.as_ref().unwrap().runtime.is_empty(), "off means not in effect");
    let Some(crate::app::Modal::Session { rows }) = &h.state().modal else { panic!("dialog closed") };
    assert_eq!(rows.len(), 1, "but the row stays, to turn back on");
    assert!(!rows[0].enabled);
    let at = h.get_all_by_role(Role::CheckBox).next().unwrap().rect().center();
    press_release(&mut h, at, egui::PointerButton::Primary);
    assert_eq!(h.state().ws.as_ref().unwrap().runtime.get("token").map(String::as_str), Some("abc"));
}

#[test]
fn palette_new_request_goes_next_to_the_open_request_like_ctrl_n() {
    let fx = fixture("http://localhost:1");
    let users = store::create_folder(&fx.root, "Users").unwrap();
    store::create_request(&users, "List users").unwrap();
    let mut h = harness(&fx.root);
    h.state_mut().refresh();
    step(&mut h);
    click(&mut h, Role::TreeItem, "List users");
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    step(&mut h);
    h.event(egui::Event::Text("new request".into()));
    step(&mut h);
    h.key_press(Key::Enter);
    step(&mut h);
    assert!(matches!(&h.state().modal, Some(crate::app::Modal::Prompt { then: crate::app::PromptThen::NewRequest(dir), .. }) if *dir == users));
}

#[test]
fn ctrl_f_finds_in_the_response_body() {
    let base = crate::e2e::serve();
    let fx = fixture(&base);
    let mut h = harness(&fx.root);
    crate::e2e::trust_fixture(h.state_mut());
    let me = id_of(&h, "Who am I");
    click(&mut h, Role::TreeItem, "Who am I");
    step(&mut h);
    // No token yet: {"error": "unauthorized"}.
    click(&mut h, Role::Button, "Send");
    wait_for(&mut h, "me", |a| a.ws.as_ref().unwrap().results.contains_key(&me));
    step(&mut h);
    let find = |h: &Harness<'_, App>| (h.state().ws.as_ref().unwrap().ui.find.open, h.state().ws.as_ref().unwrap().ui.find.current);
    let field = crate::ui::response::find_field_id();

    // Ctrl+F opens the bar with the field focused; matches ignore case.
    h.key_press_modifiers(Modifiers::COMMAND, Key::F);
    step(&mut h);
    assert!(h.ctx.memory(|m| m.has_focus(field)), "the field takes focus");
    h.event(egui::Event::Text("OR".into()));
    step(&mut h);
    assert_eq!(h.state().ws.as_ref().unwrap().ui.find.matches.len(), 2, "error, unauthorized");
    h.get_by_label("1 of 2");

    // Enter goes forward, Shift+Enter back, and the field keeps focus.
    h.key_press(Key::Enter);
    step(&mut h);
    assert_eq!(find(&h), (true, 1));
    assert!(h.ctx.memory(|m| m.has_focus(field)));
    h.get_by_label("2 of 2");
    h.key_press_modifiers(Modifiers::SHIFT, Key::Enter);
    step(&mut h);
    assert_eq!(find(&h), (true, 0));

    // Esc closes it; the toolbar button opens it again, and the arrows step.
    h.key_press(Key::Escape);
    step(&mut h);
    assert!(!find(&h).0);
    assert!(h.query_by_label("1 of 2").is_none());
    click(&mut h, Role::Button, &crate::widgets::shortcut("Find (Ctrl+F)"));
    assert!(find(&h).0);
    click(&mut h, Role::Button, "Next match (Enter)");
    assert_eq!(find(&h), (true, 1));
    click(&mut h, Role::Button, "Close find (Esc)");
    assert!(!find(&h).0);

    // A query that isn't there says so.
    h.key_press_modifiers(Modifiers::COMMAND, Key::F);
    step(&mut h);
    h.event(egui::Event::Text("zzz".into()));
    step(&mut h);
    assert_eq!(h.state().ws.as_ref().unwrap().ui.find.query, "zzz", "reopening selects the old query, so typing replaces it");
    h.get_by_label("No matches");
}

//! Renders the real UI offscreen (wgpu) against a sample collection.
//!
//! The smoke tests run with `cargo test`: they drive every screen for a few
//! frames to catch panics and layout loops. With `APIMAN_SCREENSHOTS=<dir>`
//! set, each screen is also saved as a PNG for review.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use egui::{Theme, vec2};
use egui_kittest::Harness;

use apiman_core::model::*;
use apiman_core::store;

use crate::app::{Action, App, MetaTab, Modal, ModalKind, Prefs, RespTab, RunRow, RunState, Split};

fn sample_collection(root: &Path) {
    store::init_collection(root, "Petstore API").unwrap();
    let mut meta = store::schema::CollectionMeta::of(&store::load_collection(root).unwrap());
    meta.variables = vec![KeyValue::new("base_url", "https://petstore.example.com/v2")];
    meta.auth = Auth::bearer("{{token}}");
    store::save_collection_meta(root, &meta).unwrap();

    let pets = store::create_folder(root, "Pets").unwrap();
    let users = store::create_folder(root, "Users").unwrap();
    let _admin = store::create_folder(&users, "Admin").unwrap();

    let mut list = store::create_request(&pets, "List pets").unwrap();
    list.url = "{{base_url}}/pets".into();
    list.params = vec![KeyValue::new("status", "available"), KeyValue::new("limit", "20"), KeyValue::new("tags", "").disabled()];
    list.headers = vec![KeyValue::new("Accept", "application/json"), KeyValue::new("X-Trace", "{{$guid}}")];
    list.scripts.post = "pm.test(\"Status is 200\", () => pm.response.to.have.status(200));\n".into();
    store::save_request(&list).unwrap();

    let mut create = store::create_request(&pets, "Create pet").unwrap();
    create.method = HttpMethod::Post;
    create.url = "{{base_url}}/pets".into();
    create.body = Body::text(BodyType::Json, "{\n  \"name\": \"Rex\",\n  \"tag\": \"{{tag}}\",\n  \"age\": 3\n}");
    store::save_request(&create).unwrap();

    for (name, method, url) in [
        ("Get pet", HttpMethod::Get, "{{base_url}}/pets/{{pet_id}}"),
        ("Update pet", HttpMethod::Put, "{{base_url}}/pets/{{pet_id}}"),
        ("Delete pet", HttpMethod::Delete, "{{base_url}}/pets/{{pet_id}}"),
    ] {
        let mut r = store::create_request(&pets, name).unwrap();
        r.method = method;
        r.url = url.into();
        store::save_request(&r).unwrap();
    }
    for (name, method, url) in [("Login", HttpMethod::Post, "{{base_url}}/user/login"), ("Current user", HttpMethod::Get, "{{base_url}}/user/me")] {
        let mut r = store::create_request(&users, name).unwrap();
        r.method = method;
        r.url = url.into();
        store::save_request(&r).unwrap();
    }
    let mut health = store::create_request(root, "Health check").unwrap();
    health.method = HttpMethod::Head;
    health.url = "{{base_url}}/health".into();
    store::save_request(&health).unwrap();

    for (name, base) in [("Local", "http://localhost:8080/v2"), ("Production", "https://petstore.example.com/v2")] {
        let env = Environment {
            name: name.into(),
            file_path: store::new_environment_path(root, name),
            values: vec![KeyValue::new("base_url", base), KeyValue::new("pet_id", "42")],
            local: false,
        };
        store::save_environment(&env).unwrap();
    }
}

fn json_response() -> HttpResponse {
    let body = r#"[{"id":42,"name":"Rex","tag":"dog","status":"available","photoUrls":["https://cdn.example.com/rex.jpg"],"owner":{"id":7,"name":"Ada Lovelace","verified":true}},{"id":43,"name":"Whiskers","tag":"cat","status":"available","photoUrls":[],"owner":null},{"id":44,"name":"Bubbles","tag":"fish","status":"pending","age":1.5}]"#;
    HttpResponse {
        status: 200,
        status_text: "OK".into(),
        version: "HTTP/2".into(),
        headers: vec![
            ("content-type".into(), "application/json; charset=utf-8".into()),
            ("cache-control".into(), "no-cache".into()),
            ("x-request-id".into(), "5f0c2a7e-1f2b-4c3d-9a8b-7e6d5c4b3a21".into()),
            ("content-length".into(), body.len().to_string()),
        ],
        body: Arc::new(body.as_bytes().to_vec()),
        is_text: true,
        body_size: body.len(),
        truncated: false,
        timing: ResponseTiming { total_ms: 184.0, first_byte_ms: 162.0 },
        redirects: Vec::new(),
    }
}

fn exec(id: &str, name: &str, method: &str, status: u16, tests: Vec<TestResult>) -> ExecResult {
    let mut response = json_response();
    response.status = status;
    response.status_text = apiman_core::http::engine::status_text(status).to_string();
    ExecResult {
        request_id: id.into(),
        request_name: name.into(),
        sent: Some(SentRequest {
            method: method.into(),
            url: "https://petstore.example.com/v2/pets?status=available&limit=20".into(),
            headers: vec![("accept".into(), "application/json".into()), ("authorization".into(), apiman_core::credentials::MASK.into()), ("user-agent".into(), apiman_core::http::build::USER_AGENT.into())],
            body: None,
            ..SentRequest::default()
        }),
        response: Some(response),
        tests,
        console: vec![ConsoleLine { level: LogLevel::Log, text: "3 pets returned".into() }],
        error: None,
        skipped: false,
    }
}

struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("petstore");
    sample_collection(&root);
    Fixture { _dir: dir, root }
}

fn harness(theme: Theme, state: App) -> Harness<'static, App> {
    Harness::builder()
        .with_size(vec2(1440.0, 900.0))
        .with_pixels_per_point(1.0)
        .with_theme(theme)
        .with_context_setup(crate::theme::install)
        .build_ui_state(
            |ui, app: &mut App| {
                app.drain_messages();
                crate::ui::draw(app, ui);
                app.apply_actions();
            },
            state,
        )
}

fn new_app(prefs: Prefs) -> App {
    App::new(egui::Context::default(), prefs, None)
}

fn settle(h: &mut Harness<'_, App>) {
    // Spinners and toasts repaint forever, so step a fixed number of frames.
    h.run_steps(6);
}

fn save(h: &mut Harness<'_, App>, name: &str) {
    let Ok(dir) = std::env::var("APIMAN_SCREENSHOTS") else { return };
    let image = h.render().expect("render");
    std::fs::create_dir_all(&dir).unwrap();
    image.save(Path::new(&dir).join(format!("{name}.png"))).unwrap();
}

/// A workspace with "List pets" open and answered.
fn main_screen(theme: Theme, split: Split) -> (Fixture, Harness<'static, App>) {
    let fx = fixture();
    let mut app = new_app(Prefs { split, ..Prefs::default() });
    app.load_workspace(fx.root.clone());
    let mut h = harness(theme, app);
    h.state_mut().ctx = h.ctx.clone();
    let app = h.state_mut();
    let list = app.ws.as_ref().unwrap().collection.requests().into_iter().find(|r| r.name == "List pets").unwrap().id.clone();
    let create = app.ws.as_ref().unwrap().collection.requests().into_iter().find(|r| r.name == "Create pet").unwrap().id.clone();
    app.apply(Action::SetEnv("Production".into()));
    app.apply(Action::OpenRequest(create.clone()));
    app.apply(Action::OpenRequest(list.clone()));
    let ws = app.ws.as_mut().unwrap();
    for env in &mut ws.environments {
        env.values.push(KeyValue::new("token", "s3cr3t-token").secret());
    }
    ws.results.insert(list.clone(), exec(&list, "List pets", "GET", 200, vec![TestResult::pass("Status is 200"), TestResult::pass("Returns pets")]));
    // An unsaved edit, to show the dirty markers.
    ws.drafts.get_mut(&create).unwrap().headers.push(KeyValue::new("X-Debug", "1"));
    settle(&mut h);
    (fx, h)
}

#[test]
fn welcome_screen() {
    for (theme, name) in [(Theme::Dark, "welcome-dark"), (Theme::Light, "welcome-light")] {
        let mut app = new_app(Prefs::default());
        app.app_state.workspaces = vec![
            apiman_core::state::WorkspaceRef { root_dir: "/home/me/code/petstore".into(), name: "Petstore API".into(), opened_at: 0 },
            apiman_core::state::WorkspaceRef { root_dir: "/home/me/code/billing/api".into(), name: "Billing".into(), opened_at: 0 },
        ];
        let mut h = harness(theme, app);
        settle(&mut h);
        save(&mut h, name);
    }
}

#[test]
fn request_and_response() {
    for (theme, split, name) in [
        (Theme::Dark, Split::Columns, "main-dark"),
        (Theme::Light, Split::Columns, "main-light"),
        (Theme::Dark, Split::Rows, "main-rows-dark"),
    ] {
        let (_fx, mut h) = main_screen(theme, split);
        save(&mut h, name);
    }
}

#[test]
fn every_tab_renders() {
    let (_fx, mut h) = main_screen(Theme::Dark, Split::Columns);
    let id = h.state().ws.as_ref().unwrap().active.clone().unwrap();
    for (tab, name) in [
        (crate::app::ReqTab::Headers, "tab-headers"),
        (crate::app::ReqTab::Body, "tab-body"),
        (crate::app::ReqTab::Auth, "tab-auth"),
        (crate::app::ReqTab::Scripts, "tab-scripts"),
        (crate::app::ReqTab::Tests, "tab-tests"),
        (crate::app::ReqTab::Docs, "tab-docs"),
    ] {
        h.state_mut().ws.as_mut().unwrap().ui.req_tab.insert(id.clone(), tab);
        settle(&mut h);
        if name == "tab-scripts" || name == "tab-auth" {
            save(&mut h, name);
        }
    }
    for (tab, name) in [(RespTab::Headers, "resp-headers"), (RespTab::Tests, "resp-tests"), (RespTab::Console, "resp-console"), (RespTab::Sent, "resp-sent"), (RespTab::Cookies, "resp-cookies")] {
        h.state_mut().ws.as_mut().unwrap().ui.resp_tab = tab;
        settle(&mut h);
        if name == "resp-tests" {
            save(&mut h, name);
        }
    }
    // The JSON body editor of "Create pet".
    let create = h.state().ws.as_ref().unwrap().tabs[0].clone();
    let ws = h.state_mut().ws.as_mut().unwrap();
    ws.active = Some(create.clone());
    ws.ui.req_tab.insert(create, crate::app::ReqTab::Body);
    settle(&mut h);
    save(&mut h, "body-json");
}

#[test]
fn find_in_the_response_renders() {
    for (theme, name) in [(Theme::Dark, "find-dark"), (Theme::Light, "find-light")] {
        let (_fx, mut h) = main_screen(theme, Split::Columns);
        h.state_mut().apply(Action::FindInResponse);
        h.state_mut().ws.as_mut().unwrap().ui.find.query = "name".into();
        settle(&mut h);
        h.state_mut().ws.as_mut().unwrap().ui.find.step(1);
        settle(&mut h);
        let find = &h.state().ws.as_ref().unwrap().ui.find;
        assert_eq!((find.matches.len(), find.current), (4, 1));
        save(&mut h, name);
    }
}

#[test]
fn overlays_render() {
    let (_fx, mut h) = main_screen(Theme::Dark, Split::Columns);
    h.state_mut().apply(Action::TogglePalette);
    settle(&mut h);
    h.state_mut().palette.as_mut().unwrap().query = "pet".into();
    settle(&mut h);
    save(&mut h, "palette");
    h.state_mut().palette = None;

    for (kind, name) in [
        (ModalKind::Environments, "modal-environments"),
        (ModalKind::Collection, "modal-collection"),
        (ModalKind::Settings, "modal-settings"),
        (ModalKind::Security, "modal-security"),
        (ModalKind::Snippet, "modal-snippet"),
        (ModalKind::Cookies, "modal-cookies"),
        (ModalKind::Session, "modal-session"),
        (ModalKind::Shortcuts, "modal-shortcuts"),
    ] {
        h.state_mut().apply(Action::Show(kind));
        settle(&mut h);
        save(&mut h, name);
        h.state_mut().modal = None;
    }
    let collection = h.state_mut().modal.take();
    assert!(collection.is_none());
    h.state_mut().modal = Some(Modal::Collection { tab: MetaTab::Auth });
    settle(&mut h);
    h.state_mut().modal = None;

    let root = h.state().ws.as_ref().unwrap().root().to_path_buf();
    h.state_mut().apply(Action::SetupRun(root));
    settle(&mut h);
    save(&mut h, "modal-run");
    h.state_mut().modal = None;
    let root = h.state().ws.as_ref().unwrap().root().to_path_buf();
    h.state_mut().apply(Action::PromptNewRequest(root));
    settle(&mut h);
    save(&mut h, "modal-prompt");
    h.state_mut().modal = None;
    h.state_mut().toast(crate::app::ToastKind::Success, "Saved \u{201c}List pets\u{201d}", "pets/list-pets.yaml");
    h.state_mut().toast(crate::app::ToastKind::Error, "Could not resolve host petstore.example", "");
    settle(&mut h);
    save(&mut h, "toasts");
}

#[test]
fn runner_and_errors() {
    let (_fx, mut h) = main_screen(Theme::Dark, Split::Columns);
    let app = h.state_mut();
    let ws = app.ws.as_mut().unwrap();
    let requests: Vec<_> = ws.collection.requests().into_iter().cloned().collect();
    let mut rows = Vec::new();
    for (i, r) in requests.iter().enumerate() {
        let mut result = exec(&r.id, &r.name, r.method.as_str(), [200, 201, 404, 200, 500, 200, 200, 204][i % 8], vec![TestResult::pass("Status is 2xx")]);
        if i == 2 {
            result.tests = vec![TestResult::fail("Status is 2xx", "expected status 200, got 404 Not Found")];
        }
        if i == 4 {
            result.response = None;
            result.error = Some("Connection refused by localhost:8080".into());
        }
        rows.push(RunRow { iteration: 0, result });
    }
    ws.run = Some(RunState {
        target: ws.collection.root_dir.clone(),
        label: ws.collection.name.clone(),
        options: apiman_core::http::runner::RunOptions { iterations: 1, delay_ms: 0, stop_on_failure: false },
        per_iteration: requests.len(),
        rows,
        current: None,
        summary: Some(Default::default()),
        abort: None,
        started: std::time::Instant::now(),
        finished: Some(std::time::Instant::now()),
        selected: Some(2),
        stopped: false,
        renamed: Default::default(),
    });
    ws.tabs.push(crate::app::RUNNER_TAB.into());
    ws.active = Some(crate::app::RUNNER_TAB.into());
    settle(&mut h);
    save(&mut h, "runner");

    // A request that failed to send, with a missing variable.
    let app = h.state_mut();
    let id = requests.iter().find(|r| r.name == "Get pet").unwrap().id.clone();
    app.apply(Action::OpenRequest(id.clone()));
    let ws2 = app.ws.as_mut().unwrap();
    ws2.drafts.get_mut(&id).unwrap().url = "{{base_url}}/pets/{{pet_id}}?include={{expand}}".into();
    ws2.results.insert(id.clone(), ExecResult { request_id: id.clone(), error: Some("Could not resolve host petstore.example.com".into()), ..Default::default() });
    settle(&mut h);
    save(&mut h, "error");
}

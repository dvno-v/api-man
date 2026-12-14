//! Application state and everything that changes it.
//!
//! The collection on disk is the source of truth. This holds the loaded copy
//! plus what only exists while the app is open: open tabs, unsaved edits, the
//! last response per request, session variables, and runs in flight.
//!
//! Drawing code never mutates state directly in the middle of a frame where
//! that would fight the borrow checker; it queues an [`Action`] instead, and
//! [`App::apply`] runs them after the frame is drawn.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};

use apiman_core::http::engine::Engine;
use apiman_core::http::runner::{self, RunEvent, RunOptions, RunSummary};
use apiman_core::model::*;
use apiman_core::scripting::ScriptInfo;
use apiman_core::state::AppState;
use apiman_core::store::{self, schema::CollectionMeta, schema::FolderMeta};
use apiman_core::{codegen, credentials, postman, watcher};

use crate::theme::ThemeChoice;

/// The tab id of the collection runner, which lives in the tab strip.
pub const RUNNER_TAB: &str = "::runner";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Split {
    #[default]
    Columns,
    Rows,
}

/// Per-machine preferences, stored by eframe, never in a collection.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub theme: ThemeChoice,
    pub split: Split,
    pub wrap_response: bool,
    /// Save request edits by themselves once typing pauses.
    pub auto_save: bool,
    /// Open tabs per collection folder, restored when it is opened again.
    pub open_tabs: std::collections::BTreeMap<String, OpenTabs>,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct OpenTabs {
    pub tabs: Vec<String>,
    pub active: Option<String>,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs { theme: ThemeChoice::System, split: Split::Columns, wrap_response: true, auto_save: true, open_tabs: Default::default() }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ReqTab {
    #[default]
    Params,
    Headers,
    Body,
    Auth,
    Scripts,
    Tests,
    Docs,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RespTab {
    #[default]
    Body,
    Headers,
    Cookies,
    Tests,
    Console,
    Sent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Success,
    Error,
}

pub struct Toast {
    pub id: u64,
    pub kind: ToastKind,
    pub text: String,
    pub detail: String,
    pub born: Instant,
}

/// What a confirmed text prompt does with the entered value.
#[derive(Clone, Debug)]
pub enum PromptThen {
    NewRequest(PathBuf),
    NewFolder(PathBuf),
    RenameRequest(String),
    RenameFolder(String),
    NewEnvironment,
    RenameEnvironment(usize),
    NewCollection,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MetaTab {
    #[default]
    Variables,
    Headers,
    Auth,
    Scripts,
    Docs,
}

/// The one overlay on screen, if any.
pub enum Modal {
    Prompt { title: String, message: String, value: String, confirm: String, then: PromptThen },
    Confirm { title: String, message: String, confirm: String, danger: bool, then: Box<Action> },
    Environments { selected: usize },
    Collection { tab: MetaTab },
    Folder { tab: MetaTab, draft: Box<FolderNode> },
    Settings,
    Security { review: String },
    Snippet { request_id: String, lang: codegen::SnippetLang },
    Cookies,
    /// The dialog's own rows, so unticking or clearing one doesn't make it
    /// vanish: only enabled, named rows are in effect.
    Session { rows: Vec<KeyValue> },
    RunSetup { target: PathBuf, label: String, count: usize, iterations: String, delay: String, stop_on_failure: bool },
    ImportReport { title: String, lines: Vec<String> },
    Shortcuts,
    Quit { names: Vec<String> },
    /// Unsaved edits would be lost by `then` (switching or closing the
    /// collection): save them, discard them, or stay.
    Leave { names: Vec<String>, then: Box<Action> },
}

/// One finished row in the runner.
pub struct RunRow {
    pub iteration: usize,
    pub result: ExecResult,
}

pub struct RunState {
    pub target: PathBuf,
    pub label: String,
    pub options: RunOptions,
    /// Requests per iteration, for the progress bar.
    pub per_iteration: usize,
    pub rows: Vec<RunRow>,
    pub current: Option<String>,
    pub summary: Option<RunSummary>,
    pub abort: Option<tokio::task::AbortHandle>,
    pub started: Instant,
    pub finished: Option<Instant>,
    pub selected: Option<usize>,
    pub stopped: bool,
    /// Old id -> new id for requests renamed or moved while this run is
    /// going, so their rows land on them. Scoped to the run: a request
    /// created later at an old path is a different request.
    pub renamed: HashMap<String, String>,
}

impl RunState {
    pub fn running(&self) -> bool {
        self.summary.is_none() && !self.stopped
    }
}

/// UI state that belongs to an open workspace but not to the files.
#[derive(Default)]
pub struct WorkspaceUi {
    pub filter: String,
    pub collapsed: HashSet<String>,
    pub req_tab: HashMap<String, ReqTab>,
    pub resp_tab: RespTab,
    pub raw: bool,
    /// Request whose URL field should take focus next frame (just created).
    pub focus_url: Option<String>,
    /// A request whose URL lost focus to a click: its query moves into
    /// Params next frame, once the click has landed.
    pub move_query: Option<String>,
    /// Display form of each response body, computed once per response.
    pub body_views: HashMap<String, BodyViewCache>,
    /// Image responses handed to egui, by request.
    pub images: HashMap<String, ImageCache>,
    pub send_started: HashMap<String, Instant>,
    /// Find in the response body (Ctrl+F).
    pub find: crate::find::FindState,
}

/// Caches name their body weakly: a raw address could be reused by a later
/// response, which would then show the old one; a weak reference keeps the
/// address taken without keeping the body.
pub struct BodyViewCache {
    pub body: std::sync::Weak<Vec<u8>>,
    pub raw: bool,
    pub view: std::sync::Arc<crate::body_view::BodyView>,
}

/// egui keeps an image's bytes, pixels, and texture until its URI is
/// forgotten, so each response gets its own URI, forgotten once replaced.
pub struct ImageCache {
    pub body: std::sync::Weak<Vec<u8>>,
    /// The URI egui shows it under, or why it isn't shown.
    pub shown: Result<String, String>,
}

impl ImageCache {
    pub fn is_of(&self, body: &std::sync::Arc<Vec<u8>>) -> bool {
        std::ptr::eq(self.body.as_ptr(), std::sync::Arc::as_ptr(body))
    }
}

/// Variables scripts set or unset under one environment.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Session {
    pub runtime: VarMap,
    pub hidden: std::collections::BTreeSet<String>,
    pub secrets: std::collections::BTreeSet<String>,
}

pub struct Workspace {
    pub collection: Collection,
    pub environments: Vec<Environment>,
    /// The environments as last read or written. Only those that differ are
    /// saved: rewriting every file on each edit would drop comments and
    /// formatting from files nobody touched.
    pub env_disk: Vec<Environment>,
    /// Secret files already checked against git this session.
    pub secrets_checked: HashSet<PathBuf>,
    pub active_env: String,
    /// Variables set by scripts. Session only: a token pulled from a login
    /// response is exactly what must never land in a committed file.
    pub runtime: VarMap,
    /// Names scripts unset this session, hidden from every scope until set
    /// again or cleared in the Session variables dialog.
    pub hidden: std::collections::BTreeSet<String>,
    pub session_secrets: std::collections::BTreeSet<String>,
    /// Use the same file identity as HTTP settings, even after a Git reload.
    pub other_sessions: HashMap<String, Session>,
    pub tabs: Vec<String>,
    pub active: Option<String>,
    pub drafts: HashMap<String, RequestNode>,
    pub saved: HashMap<String, RequestNode>,
    pub results: HashMap<String, ExecResult>,
    /// Sends in flight, by the id the request has now.
    pub sending: HashMap<String, Sending>,
    pub run: Option<RunState>,
    /// Kept alive for its side effect: dropping it stops watching.
    pub _watcher: Option<watcher::Watcher>,
    pub ui: WorkspaceUi,
    /// Collection metadata edited in the settings modal, saved after a pause.
    pub meta_save_at: Option<Instant>,
    /// Environments edited in the modal, saved after a pause.
    pub env_save_at: Option<Instant>,
    /// The last autosave of collection settings failed; it is retried, and
    /// leaving or quitting asks first.
    pub meta_save_failed: bool,
    pub env_save_failed: bool,
    /// When edited requests are next saved, with auto-save on.
    pub drafts_save_at: Option<Instant>,
    /// Requests whose last auto-save failed: reported once, then retried.
    pub drafts_save_failed: HashSet<String>,
}

/// A send in flight. Its response comes back tagged with `token`, which
/// stays valid when the request is renamed, unlike a path.
pub struct Sending {
    pub token: u64,
    pub handle: tokio::task::AbortHandle,
}

impl Workspace {
    pub fn root(&self) -> &Path {
        &self.collection.root_dir
    }

    fn take_session(&mut self) -> Session {
        Session {
            runtime: std::mem::take(&mut self.runtime),
            hidden: std::mem::take(&mut self.hidden),
            secrets: std::mem::take(&mut self.session_secrets),
        }
    }

    fn restore_session(&mut self, session: Session) {
        self.runtime = session.runtime;
        self.hidden = session.hidden;
        self.session_secrets = session.secrets;
    }

    fn switch_session(&mut self, old: String) {
        let next_key = self.scope_key();
        if old == next_key { return; }
        let current = self.take_session();
        if !current.runtime.is_empty() || !current.hidden.is_empty() {
            self.other_sessions.insert(old, current);
        }
        let next = self.other_sessions.remove(&next_key).unwrap_or_default();
        self.restore_session(next);
    }

    pub fn switch_env(&mut self, name: &str) {
        let old_key = self.scope_key();
        self.active_env = name.to_string();
        self.switch_session(old_key);
    }

    /// Moves everything kept under a request's id to its new id after a rename.
    pub fn rekey(&mut self, old: &str, new: &str) {
        if old == new {
            return;
        }
        for tab in self.tabs.iter_mut() {
            if tab == old {
                *tab = new.to_string();
            }
        }
        if self.active.as_deref() == Some(old) {
            self.active = Some(new.to_string());
        }
        fn rename_key<V>(map: &mut HashMap<String, V>, old: &str, new: &str) {
            if let Some(v) = map.remove(old) {
                map.insert(new.to_string(), v);
            }
        }
        rename_key(&mut self.drafts, old, new);
        rename_key(&mut self.saved, old, new);
        rename_key(&mut self.results, old, new);
        rename_key(&mut self.sending, old, new);
        rename_key(&mut self.ui.send_started, old, new);
        rename_key(&mut self.ui.body_views, old, new);
        rename_key(&mut self.ui.images, old, new);
        if let Some(result) = self.results.get_mut(new) {
            result.request_id = new.to_string();
        }
        if let Some(run) = self.run.as_mut() {
            for row in run.rows.iter_mut().filter(|r| r.result.request_id == old) {
                row.result.request_id = new.to_string();
            }
            if run.running() {
                for target in run.renamed.values_mut().filter(|t| *t == old) {
                    *target = new.to_string();
                }
                run.renamed.insert(old.to_string(), new.to_string());
            }
        }
    }

    pub fn is_dirty(&self, id: &str) -> bool {
        match (self.drafts.get(id), self.saved.get(id)) {
            (Some(d), Some(s)) => d != s,
            _ => false,
        }
    }

    pub fn active_environment(&self) -> Option<&Environment> {
        self.environments.iter().find(|e| e.name == self.active_env)
    }

    /// Keep a variable private as soon as a draft starts using it for auth.
    fn credential_names(&self) -> std::collections::BTreeSet<String> {
        let mut names = credentials::credential_names(&self.collection);
        for draft in self.drafts.values() {
            credentials::request_names(draft, &mut names);
        }
        names
    }

    pub fn protect_draft(&mut self, id: &str) {
        let Some(draft) = self.drafts.get_mut(id) else { return };
        let mut names = std::collections::BTreeSet::new();
        credentials::request_names(draft, &mut names);
        let vars = &mut self.collection.variables;
        let before = vars.len();
        credentials::protect_request(draft, vars);
        let needs_marking = |rows: &[KeyValue]| rows.iter().any(|r| !r.secret && names.contains(&r.name));
        if vars.len() != before || needs_marking(vars) {
            credentials::mark_references(vars, &names);
            self.meta_save_at = Some(Instant::now());
        }
        for env in &mut self.environments {
            if needs_marking(&env.values) {
                credentials::mark_references(&mut env.values, &names);
                self.env_save_at = Some(Instant::now());
            }
        }
    }

    /// The scopes a send would use right now.
    pub fn scopes(&self) -> VariableScopes {
        VariableScopes {
            secrets: self.collection.variables.iter().chain(self.active_environment().into_iter().flat_map(|e| &e.values))
                .filter(|v| v.secret || credentials::sensitive(&v.name)).map(|v| v.name.clone())
                .chain(self.session_secrets.iter().cloned()).collect(),
            collection: rows_to_map(&self.collection.variables),
            environment: self.active_environment().map(|e| rows_to_map(&e.values)).unwrap_or_default(),
            runtime: self.runtime.clone(),
            hidden: self.hidden.clone(),
        }
    }

    /// Values and where each came from, for highlighting `{{vars}}`.
    pub fn var_lookup(&self) -> crate::widgets::VarLookup {
        let scopes = self.scopes();
        let mut sources = HashMap::new();
        for name in scopes.collection.keys().filter(|n| !scopes.hidden.contains(*n)) {
            sources.insert(name.clone(), "collection");
        }
        for name in scopes.environment.keys().filter(|n| !scopes.hidden.contains(*n)) {
            sources.insert(name.clone(), "environment");
        }
        for name in scopes.runtime.keys() {
            sources.insert(name.clone(), "this session");
        }
        crate::widgets::VarLookup { values: self.display_vars(), sources }
    }
}

/// Every state change the UI can ask for.
#[derive(Clone, Debug)]
pub enum Action {
    OpenCollectionDialog,
    NewCollection,
    CreateCollection(String),
    LoadWorkspace(PathBuf),
    ForgetWorkspace(String),
    CloseWorkspace,
    Refresh,
    ImportPostman,
    ImportPostmanEnvironment,
    ExportPostman,
    ExportEnvironment(usize),

    OpenRequest(String),
    CloseTab(String),
    CloseTabNow(String),
    CloseOtherTabs(String),
    SetActive(String),
    NextTab(i32),
    Save(String),
    SaveActive,
    SaveAll,
    /// Close the window; `save` writes unsaved edits first.
    Quit { save: bool },
    Revert(String),
    /// Throw away every unsaved edit.
    DiscardAll,

    PromptRename { folder: bool, id: String, name: String },
    CollapseAll,
    PromptNewRequest(PathBuf),
    CreateRequest(PathBuf, String),
    PromptNewFolder(PathBuf),
    CreateFolder(PathBuf, String),
    RenameRequest(String, String),
    RenameFolder(String, String),
    Duplicate(String),
    ConfirmDelete(PathBuf, String),
    Delete(PathBuf),
    MoveRequest(String, PathBuf),
    EditFolder(String),
    SaveFolder(Box<FolderNode>),

    Send(String),
    SendActive,
    Cancel(String),
    SetupRun(PathBuf),
    StartRun(PathBuf, RunOptions),
    StopRun,
    ShowRunner,

    SetEnv(String),
    PromptNewEnvironment,
    PromptRenameEnvironment(usize, String),
    CreateEnvironment(String),
    RenameEnvironment(usize, String),
    ConfirmRemoveEnvironment(usize),
    RemoveEnvironment(usize),

    SetSettings(RequestSettings),
    SetProfile(String, apiman_core::security::Profile),
    EncryptLocal,
    ConfirmedExecution(Box<Action>, String),
    Show(ModalKind),
    TogglePalette,
    Toast(ToastKind, String),
    Copy(String),
    CopyResponse(String),
    SaveResponse(String),
    ImportCurl(String, String),
    /// Open the find bar over the active request's response body.
    FindInResponse,
}

/// Modals that can be opened by name from anywhere.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModalKind {
    Environments,
    Collection,
    Settings,
    Security,
    Cookies,
    Session,
    Shortcuts,
    Snippet,
}

/// Results coming back from background work.
pub enum Msg {
    TreeChanged(PathBuf),
    /// `env`: the environment it was sent under, whose session its scripts' changes go to.
    Sent { root: PathBuf, env: String, token: u64, result: Box<ExecResult>, changes: SessionChanges },
    Run { root: PathBuf, event: RunEvent },
    RunDone { root: PathBuf, env: String, summary: RunSummary, changes: SessionChanges },
}

/// How long a failed autosave waits before trying again.
const SAVE_RETRY: Duration = Duration::from_secs(5);

/// How long request edits wait after the last keystroke or click before
/// auto-save writes them.
pub const AUTOSAVE_DELAY: Duration = Duration::from_secs(1);

/// Input that may be editing a request, so auto-save waits for it to pause.
fn is_edit_event(event: &egui::Event) -> bool {
    matches!(
        event,
        egui::Event::Text(_) | egui::Event::Key { pressed: true, .. } | egui::Event::Paste(_) | egui::Event::Cut | egui::Event::PointerButton { pressed: true, .. }
    )
}

/// The network runtime. Dropping it doesn't wait for work still going (a
/// slow send, a large body being decoded): quitting is immediate.
pub struct Background(Option<tokio::runtime::Runtime>);

impl std::ops::Deref for Background {
    type Target = tokio::runtime::Runtime;
    fn deref(&self) -> &tokio::runtime::Runtime {
        self.0.as_ref().expect("the runtime lives as long as the app")
    }
}

impl Drop for Background {
    fn drop(&mut self) {
        if let Some(rt) = self.0.take() {
            rt.shutdown_background();
        }
    }
}

pub struct App {
    pub rt: Background,
    pub engine: Engine,
    pub engine_scope: Option<String>,
    pub other_engines: HashMap<String, Engine>,
    pub tx: Sender<Msg>,
    pub rx: Receiver<Msg>,
    pub ctx: egui::Context,
    pub state_path: Option<PathBuf>,
    pub app_state: AppState,
    pub prefs: Prefs,
    pub ws: Option<Workspace>,
    pub modal: Option<Modal>,
    pub palette: Option<crate::ui::palette::PaletteState>,
    pub toasts: Vec<Toast>,
    next_toast: u64,
    pub actions: Vec<Action>,
    /// Set once the user chose to quit despite unsaved edits.
    pub quit_confirmed: bool,
    /// Tags each send, so its response finds the request after a rename.
    next_token: u64,
}

pub struct SessionChanges {
    edits: Vec<(String, Option<String>)>,
    secrets: std::collections::BTreeSet<String>,
}

/// What a send did to the session: sets, and unsets (`None`). Applied to the
/// workspace afterwards, since other sends may have changed it meanwhile.
fn runtime_changes(before: &VariableScopes, after: &VariableScopes) -> SessionChanges {
    let mut changes = Vec::new();
    for (k, v) in &after.runtime {
        if before.runtime.get(k) != Some(v) {
            changes.push((k.clone(), Some(v.clone())));
        }
    }
    for k in before.runtime.keys().chain(after.hidden.iter()) {
        let newly_unset = !after.runtime.contains_key(k) && (before.runtime.contains_key(k) || !before.hidden.contains(k));
        if newly_unset && after.hidden.contains(k) && !changes.iter().any(|(n, _)| n == k) {
            changes.push((k.clone(), None));
        }
    }
    SessionChanges {
        edits: changes,
        secrets: after.secrets.iter().filter(|n| after.runtime.contains_key(*n)).cloned().collect(),
    }
}

/// Folds a send's variable changes into the session of `env`, the
/// environment it was sent under, active or not.
fn apply_changes(ws: &mut Workspace, env: &str, changes: SessionChanges) {
    if changes.edits.is_empty() && changes.secrets.is_empty() {
        return;
    }
    let active = ws.scope_key() == env;
    let mut session = if active {
        ws.take_session()
    } else {
        if env != crate::security::scope_key(ws.root(), None) && !ws.environments.iter()
            .any(|e| crate::security::scope_key(ws.root(), Some(e)) == env) {
            return; // The environment was removed during the send.
        }
        ws.other_sessions.remove(env).unwrap_or_default()
    };
    let mut scopes = VariableScopes { runtime: session.runtime, hidden: session.hidden, ..VariableScopes::default() };
    for (name, value) in changes.edits {
        scopes.apply_change(&name, value.as_deref());
    }
    session.secrets.extend(changes.secrets);
    session.secrets.retain(|name| scopes.runtime.contains_key(name));
    session.runtime = scopes.runtime;
    session.hidden = scopes.hidden;
    if active {
        ws.restore_session(session);
    } else {
        ws.other_sessions.insert(env.to_string(), session);
    }
}

impl App {
    pub fn new(ctx: egui::Context, prefs: Prefs, state_path: Option<PathBuf>) -> App {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("apiman-net")
            .enable_all()
            .build()
            .map(|rt| Background(Some(rt)))
            .expect("start the network runtime");
        let (tx, rx) = std::sync::mpsc::channel();
        let app_state = state_path.as_deref().map(AppState::load_from).unwrap_or_default();
        prefs.theme.apply(&ctx);
        let mut app = App {
            rt,
            engine: Engine::new(),
            engine_scope: None,
            other_engines: HashMap::new(),
            tx,
            rx,
            ctx,
            state_path,
            app_state,
            prefs,
            ws: None,
            modal: None,
            palette: None,
            toasts: Vec::new(),
            next_toast: 0,
            actions: Vec::new(),
            quit_confirmed: false,
            next_token: 0,
        };
        if let Some(dir) = app.app_state.active_dir.clone()
            && Path::new(&dir).is_dir() {
                app.load_workspace(PathBuf::from(dir));
            }
        app
    }

    pub fn act(&mut self, action: Action) {
        self.actions.push(action);
    }

    pub fn toast(&mut self, kind: ToastKind, text: impl Into<String>, detail: impl Into<String>) {
        self.next_toast += 1;
        self.toasts.push(Toast { id: self.next_toast, kind, text: text.into(), detail: detail.into(), born: Instant::now() });
    }

    fn error(&mut self, text: impl Into<String>) {
        self.toast(ToastKind::Error, text, "");
    }

    fn persist_state(&mut self) {
        if let Some(path) = &self.state_path
            && let Err(err) = self.app_state.save_to(path) {
                let path = path.clone();
                self.toast(ToastKind::Error, err, path.display().to_string());
            }
    }

    // ---------------------------------------------------------------------
    // Background messages
    // ---------------------------------------------------------------------

    /// Has egui forget images whose response was replaced.
    fn sweep_images(&mut self) {
        let ctx = &self.ctx;
        let Some(ws) = self.ws.as_mut() else { return };
        let results = &ws.results;
        ws.ui.images.retain(|id, image| {
            let current = results.get(id).and_then(|r| r.response.as_ref()).is_some_and(|r| image.is_of(&r.body));
            if !current && let Ok(uri) = &image.shown {
                ctx.forget_image(uri);
            }
            current
        });
    }

    pub fn drain_messages(&mut self) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::TreeChanged(root) => {
                    if self.ws.as_ref().is_some_and(|ws| ws.root() == root) {
                        self.refresh();
                    }
                }
                Msg::Sent { root, env, token, result, changes } => {
                    let Some(ws) = self.ws.as_mut().filter(|ws| ws.root() == root) else { continue };
                    // Whichever request this send belongs to now. None: it was
                    // cancelled, and what it did no longer counts.
                    let Some(id) = ws.sending.iter().find(|(_, s)| s.token == token).map(|(id, _)| id.clone()) else { continue };
                    ws.sending.remove(&id);
                    ws.ui.send_started.remove(&id);
                    apply_changes(ws, &env, changes);
                    let mut result = *result;
                    result.request_id = id.clone();
                    ws.results.insert(id, result);
                }
                Msg::Run { root, event } => {
                    let Some(ws) = self.ws.as_mut().filter(|ws| ws.root() == root) else { continue };
                    let Some(run) = ws.run.as_mut() else { continue };
                    match event {
                        RunEvent::Started { name, .. } => run.current = Some(name),
                        RunEvent::Finished { iteration, result, .. } => {
                            let mut result = *result;
                            let id = run.renamed.get(&result.request_id).cloned().unwrap_or_else(|| result.request_id.clone());
                            result.request_id = id.clone();
                            ws.results.insert(id, result.clone());
                            run.rows.push(RunRow { iteration, result: result.without_bodies() });
                        }
                    }
                }
                Msg::RunDone { root, env, summary, changes } => {
                    let Some(ws) = self.ws.as_mut().filter(|ws| ws.root() == root) else { continue };
                    apply_changes(ws, &env, changes);
                    if let Some(run) = ws.run.as_mut() {
                        run.current = None;
                        run.finished = Some(Instant::now());
                        run.abort = None;
                        run.summary = Some(summary);
                    }
                }
            }
        }
        self.sweep_images();
    }

    /// Files chosen with a file button may be uploaded from this computer.
    fn allow_picked_files(&mut self) {
        let picked = crate::ui::kv::take_picked_files(&self.ctx);
        if picked.is_empty() || self.ws.is_none() { return; }
        let mut settings = self.settings();
        for path in picked {
            if !settings.allowed_files.contains(&path) {
                settings.allowed_files.push(path);
            }
        }
        if settings != self.settings() {
            self.apply(Action::SetSettings(settings));
        }
    }

    /// Saves what is waiting for typing to pause: edits made in the
    /// collection and environment modals, and, with auto-save on, requests.
    pub fn flush_debounced(&mut self) {
        self.flush(false);
    }

    fn flush(&mut self, force: bool) {
        let now = Instant::now();
        let settings = self.flush_settings(now);
        let requests = self.autosave_requests(now, force);
        if let Some(at) = settings.into_iter().chain(requests).min() {
            self.ctx.request_repaint_after(at.saturating_duration_since(now));
        }
    }

    /// Writes collection and environment edits whose pause is over. Returns
    /// when the next is due.
    fn flush_settings(&mut self, now: Instant) -> Option<Instant> {
        let ws = self.ws.as_mut()?;
        let mut errors = Vec::new();
        let mut wrote = false;
        // A failed write stays pending, so a reload doesn't swap the edits for
        // what is on disk; it is retried, and reported once per failure.
        if ws.meta_save_at.is_some_and(|t| t <= now) {
            let names = ws.credential_names();
            let c = &mut ws.collection;
            credentials::mark_references(&mut c.variables, &names);
            credentials::protect_auth(&mut c.auth, &mut c.variables);
            credentials::protect_rows(&mut c.headers, &mut c.variables);
            match store::save_collection_meta(&ws.collection.root_dir, &CollectionMeta::of(&ws.collection)) {
                Ok(()) => {
                    ws.meta_save_at = None;
                    ws.meta_save_failed = false;
                    wrote = true;
                }
                Err(e) => {
                    ws.meta_save_at = Some(now + SAVE_RETRY);
                    if !std::mem::replace(&mut ws.meta_save_failed, true) {
                        errors.push(e.0);
                    }
                }
            }
        }
        if ws.env_save_at.is_some_and(|t| t <= now) {
            let names = ws.credential_names();
            for env in &mut ws.environments {
                credentials::mark_references(&mut env.values, &names);
            }
            let mut failed = Vec::new();
            let changed: Vec<Environment> = ws.environments.iter().filter(|e| !ws.env_disk.contains(e)).cloned().collect();
            for env in &changed {
                match store::save_environment(env) {
                    Ok(_) => {
                        ws.env_disk.retain(|d| d.file_path != env.file_path);
                        ws.env_disk.push(env.clone());
                    }
                    Err(e) => failed.push(e.0),
                }
            }
            if failed.is_empty() {
                ws.env_save_at = None;
                ws.env_save_failed = false;
                wrote = true;
            } else {
                ws.env_save_at = Some(now + SAVE_RETRY);
                if !std::mem::replace(&mut ws.env_save_failed, true) {
                    errors.extend(failed);
                }
            }
        }
        let pending = ws.meta_save_at.into_iter().chain(ws.env_save_at).min();
        for e in errors {
            self.error(e);
        }
        if wrote {
            self.check_secret_files();
        }
        pending
    }

    /// With auto-save on, writes edited requests once input has paused for
    /// [`AUTOSAVE_DELAY`]; `force` writes them now (quitting, closing,
    /// leaving the collection). A failure is reported once and retried, and
    /// the request stays unsaved, so quitting still asks. Returns when the
    /// next save is due.
    fn autosave_requests(&mut self, now: Instant, force: bool) -> Option<Instant> {
        if !self.prefs.auto_save {
            return None;
        }
        let ctx = self.ctx.clone();
        let editing = !force && ctx.input(|i| i.events.iter().any(is_edit_event));
        let ws = self.ws.as_mut()?;
        let dirty: Vec<String> = ws.tabs.iter().filter(|id| ws.is_dirty(id)).cloned().collect();
        if dirty.is_empty() {
            ws.drafts_save_at = None;
            return None;
        }
        if editing || ws.drafts_save_at.is_none() {
            ws.drafts_save_at = Some(now + AUTOSAVE_DELAY);
        }
        if !force && ws.drafts_save_at.is_some_and(|at| at > now) {
            return ws.drafts_save_at;
        }
        // A new name renames the file: wait until it has been typed.
        let naming = |id: &String| {
            !force
                && ctx.memory(|m| m.has_focus(crate::ui::request::name_id(id)))
                && ws.drafts.get(id).map(|d| &d.name) != ws.saved.get(id).map(|s| &s.name)
        };
        let (waiting, due): (Vec<String>, Vec<String>) = dirty.into_iter().partition(naming);
        let mut errors = Vec::new();
        let mut failed = false;
        for id in due {
            match self.write_request(&id) {
                Ok(_) => {
                    if let Some(ws) = self.ws.as_mut() {
                        ws.drafts_save_failed.remove(&id);
                    }
                }
                Err(e) => {
                    failed = true;
                    if self.ws.as_mut().is_some_and(|ws| ws.drafts_save_failed.insert(id.clone())) {
                        errors.push(e);
                    }
                }
            }
        }
        for e in errors {
            self.toast(ToastKind::Error, "Auto-save failed", e);
        }
        let ws = self.ws.as_mut()?;
        ws.drafts_save_at = if failed {
            Some(now + SAVE_RETRY)
        } else if !waiting.is_empty() {
            Some(now + AUTOSAVE_DELAY)
        } else {
            None
        };
        ws.drafts_save_at
    }

    /// Warns, once per file and session, when git would commit a secrets
    /// file despite the ignore rules.
    pub fn check_secret_files(&mut self) {
        let Some(ws) = self.ws.as_mut() else { return };
        let root = ws.root().to_path_buf();
        let mut warnings = Vec::new();
        for file in store::secret_files(&root) {
            if ws.secrets_checked.insert(file.clone()) {
                let shown = file.strip_prefix(&root).unwrap_or(&file).display().to_string();
                if let Some(why) = store::git_exposure(&root, &file) {
                    warnings.push(format!("{shown} {why}. Remove it from version control."));
                }
                if store::legacy_secrets(&file) {
                    warnings.push(format!("{shown} is plaintext. Open Security and choose Encrypt existing local files."));
                }
            }
        }
        for warning in warnings {
            self.toast(ToastKind::Error, "Check local secrets", warning);
        }
    }

    /// Writes any pending debounced edits right away (on close), and with
    /// auto-save on, every edited request.
    pub fn flush_now(&mut self) {
        if let Some(ws) = self.ws.as_mut() {
            let past = Instant::now() - Duration::from_secs(1);
            ws.meta_save_at = ws.meta_save_at.map(|_| past);
            ws.env_save_at = ws.env_save_at.map(|_| past);
        }
        self.flush(true);
    }

    // ---------------------------------------------------------------------
    // Workspace lifecycle
    // ---------------------------------------------------------------------

    pub fn load_workspace(&mut self, root: PathBuf) {
        self.flush_now();
        let (collection, environments) = match store::load_workspace(&root) {
            Ok(loaded) => loaded,
            Err(err) => {
                self.error(err.0);
                return;
            }
        };

        self.app_state.remember(&root, &collection.name);
        let active_env = self
            .app_state
            .env_for(&root)
            .filter(|name| environments.iter().any(|e| &e.name == name))
            .map(str::to_string)
            .or_else(|| environments.first().map(|e| e.name.clone()))
            .unwrap_or_default();
        self.persist_state();

        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        let watch_root = root.clone();
        let watcher = watcher::watch(&root, move || {
            let _ = tx.send(Msg::TreeChanged(watch_root.clone()));
            ctx.request_repaint();
        })
        .ok();

        self.remember_tabs();
        self.drop_workspace();
        self.ws = Some(Workspace {
            collection,
            env_disk: environments.clone(),
            secrets_checked: HashSet::new(),
            environments,
            active_env,
            runtime: VarMap::new(),
            hidden: Default::default(),
            session_secrets: Default::default(),
            other_sessions: HashMap::new(),
            tabs: Vec::new(),
            active: None,
            drafts: HashMap::new(),
            saved: HashMap::new(),
            results: HashMap::new(),
            sending: HashMap::new(),
            run: None,
            _watcher: watcher,
            ui: WorkspaceUi::default(),
            meta_save_at: None,
            env_save_at: None,
            meta_save_failed: false,
            env_save_failed: false,
            drafts_save_at: None,
            drafts_save_failed: HashSet::new(),
        });
        self.modal = None;
        self.sync_engine();

        let saved = self.prefs.open_tabs.get(&root.to_string_lossy().into_owned()).cloned().unwrap_or_default();
        for id in &saved.tabs {
            self.open_request(id);
        }
        if let Some(ws) = self.ws.as_mut()
            && let Some(active) = saved.active.filter(|a| ws.tabs.contains(a)) {
                ws.active = Some(active);
            }
        self.check_secret_files();
    }

    /// Lets go of the open collection, stopping its sends and its run.
    fn drop_workspace(&mut self) {
        if let Some(old) = self.ws.take() {
            self.sync_engine();
            self.other_engines.clear();
            for uri in old.ui.images.values().filter_map(|image| image.shown.as_ref().ok()) {
                self.ctx.forget_image(uri);
            }
            for sending in old.sending.values() {
                sending.handle.abort();
            }
            if let Some(abort) = old.run.as_ref().and_then(|r| r.abort.as_ref()) {
                abort.abort();
            }
        }
    }

    /// Records the open tabs of the current collection in the preferences.
    pub fn remember_tabs(&mut self) {
        let Some(ws) = self.ws.as_ref() else { return };
        let tabs: Vec<String> = ws.tabs.iter().filter(|t| *t != RUNNER_TAB).cloned().collect();
        let active = ws.active.clone().filter(|a| a != RUNNER_TAB);
        let key = ws.root().to_string_lossy().into_owned();
        if tabs.is_empty() {
            self.prefs.open_tabs.remove(&key);
        } else {
            self.prefs.open_tabs.insert(key, OpenTabs { tabs, active });
        }
        // Forget collections that are no longer in the recent list.
        let known: HashSet<&str> = self.app_state.workspaces.iter().map(|w| w.root_dir.as_str()).collect();
        self.prefs.open_tabs.retain(|root, _| known.contains(root.as_str()));
    }

    /// Requests with unsaved edits, by name.
    /// Where a new request goes: next to the request on screen, else the
    /// collection's top level.
    pub fn new_request_dir(&self) -> Option<PathBuf> {
        let ws = self.ws.as_ref()?;
        let beside = ws.active.as_deref().filter(|id| *id != RUNNER_TAB).and_then(|id| Path::new(id).parent()).map(Path::to_path_buf);
        Some(beside.unwrap_or_else(|| ws.root().to_path_buf()))
    }

    /// What would be lost now: unsaved requests, and settings whose
    /// autosave is failing.
    pub fn dirty_names(&self) -> Vec<String> {
        let Some(ws) = self.ws.as_ref() else { return Vec::new() };
        let mut names: Vec<String> = ws.tabs.iter().filter(|id| ws.is_dirty(id)).filter_map(|id| ws.drafts.get(id).map(|d| d.name.clone())).collect();
        if ws.meta_save_failed {
            names.push("Collection settings".into());
        }
        if ws.env_save_failed {
            names.push("Environments".into());
        }
        names
    }

    /// Re-reads the tree from disk, keeping open tabs and unsaved edits. A
    /// file deleted underneath us closes its tab rather than leaving a ghost.
    pub fn refresh(&mut self) {
        let Some(ws) = self.ws.as_mut() else { return };
        let (mut collection, mut environments) = match store::load_workspace(ws.root()) {
            Ok(loaded) => loaded,
            Err(err) => {
                let msg = err.0;
                self.error(msg);
                return;
            }
        };
        ws.env_disk = environments.clone();
        // Edits waiting for their debounced save win over the file.
        if ws.meta_save_at.is_some() {
            let children = std::mem::take(&mut collection.children);
            collection = Collection { children, ..ws.collection.clone() };
        }
        if ws.env_save_at.is_some() {
            environments = ws.environments.clone();
        }

        let on_disk: HashMap<String, RequestNode> =
            collection.requests().into_iter().map(|r| (r.id.clone(), r.clone())).collect();
        let mut drafts = HashMap::new();
        let mut saved = HashMap::new();
        for id in &ws.tabs {
            if let Some(fresh) = on_disk.get(id) {
                let draft = match ws.drafts.get(id) {
                    Some(d) if ws.is_dirty(id) => d.clone(),
                    _ => fresh.clone(),
                };
                drafts.insert(id.clone(), draft);
                saved.insert(id.clone(), fresh.clone());
            } else if ws.is_dirty(id) {
                // Deleted underneath us (a branch switch, an editor): unsaved
                // work stays open, and saving writes the file back.
                drafts.insert(id.clone(), ws.drafts[id].clone());
                saved.insert(id.clone(), ws.saved[id].clone());
            }
        }
        // A deleted request's result and in-flight send go with it: a new
        // request at the same path inherited them.
        let exists = |id: &String| on_disk.contains_key(id) || drafts.contains_key(id);
        ws.results.retain(|id, _| exists(id));
        ws.sending.retain(|id, sending| {
            if !exists(id) {
                sending.handle.abort();
            }
            exists(id)
        });
        ws.ui.send_started.retain(|id, _| exists(id));
        ws.ui.body_views.retain(|id, _| exists(id));
        ws.tabs.retain(|id| id == RUNNER_TAB || drafts.contains_key(id));
        if ws.active.as_ref().is_some_and(|a| !ws.tabs.contains(a)) {
            ws.active = ws.tabs.last().cloned();
        }
        ws.drafts = drafts;
        ws.saved = saved;
        let old_key = ws.scope_key();
        if !environments.iter().any(|e| e.name == ws.active_env) && !ws.active_env.is_empty() {
            ws.active_env = environments.first().map(|e| e.name.clone()).unwrap_or_default();
        }
        ws.collection = collection;
        ws.environments = environments;
        ws.switch_session(old_key);
        self.sync_engine();
    }

    // ---------------------------------------------------------------------
    // Actions
    // ---------------------------------------------------------------------

    pub fn apply_actions(&mut self) {
        // Record file permissions before processing a possible environment switch.
        self.allow_picked_files();
        let mut guard = 0;
        while !self.actions.is_empty() && guard < 64 {
            guard += 1;
            let batch = std::mem::take(&mut self.actions);
            for action in batch {
                self.apply(action);
            }
        }
    }

    fn ws_root(&self) -> Option<PathBuf> {
        self.ws.as_ref().map(|ws| ws.root().to_path_buf())
    }

    pub fn apply(&mut self, action: Action) {
        // Leaving the collection drops its drafts, so ask first.
        if matches!(action, Action::LoadWorkspace(_) | Action::CreateCollection(_) | Action::ImportPostman | Action::CloseWorkspace) {
            self.flush_now();
            let names = self.dirty_names();
            if !names.is_empty() {
                self.modal = Some(Modal::Leave { names, then: Box::new(action) });
                return;
            }
        }
        match action {
            Action::OpenCollectionDialog => {
                if let Some(dir) = rfd::FileDialog::new().set_title("Open a collection folder").pick_folder() {
                    self.act(Action::LoadWorkspace(dir));
                }
            }
            Action::NewCollection => {
                self.modal = Some(Modal::Prompt {
                    title: "New collection".into(),
                    message: "Next you'll choose where its folder goes.".into(),
                    value: "My API".into(),
                    confirm: "Choose folder…".into(),
                    then: PromptThen::NewCollection,
                });
            }
            Action::CreateCollection(name) => {
                let Some(parent) = rfd::FileDialog::new().set_title("Where should the collection folder go?").pick_folder() else {
                    return;
                };
                let root = unique_dir(&parent, &store::slugify(&name));
                match store::init_collection(&root, &name) {
                    Ok(()) => {
                        self.load_workspace(root.clone());
                        self.toast(ToastKind::Success, format!("Created {name}"), root.display().to_string());
                    }
                    Err(e) => self.error(e.0),
                }
            }
            Action::LoadWorkspace(root) => {
                if root.is_dir() {
                    self.load_workspace(root);
                } else {
                    self.toast(ToastKind::Error, "That folder no longer exists", root.display().to_string());
                    self.app_state.forget(&root.to_string_lossy());
                    self.persist_state();
                }
            }
            Action::ForgetWorkspace(root) => {
                self.app_state.forget(&root);
                self.persist_state();
            }
            Action::CloseWorkspace => {
                self.flush_now();
                self.remember_tabs();
                self.drop_workspace();
                self.app_state.active_dir = None;
                self.persist_state();
            }
            Action::Refresh => {
                self.refresh();
                self.toast(ToastKind::Info, "Reloaded from disk", "");
            }
            Action::ImportPostman => self.import_postman(),
            Action::ImportPostmanEnvironment => self.import_postman_environment(),
            Action::ExportPostman => self.export_postman(),
            Action::ExportEnvironment(index) => self.export_environment(index),

            Action::OpenRequest(id) => self.open_request(&id),
            Action::CloseTab(id) => {
                let mut id = id;
                let mut dirty = self.ws.as_ref().is_some_and(|ws| ws.is_dirty(&id));
                // With auto-save on, closing saves; if that fails, it asks.
                if dirty && self.prefs.auto_save {
                    match self.write_request(&id) {
                        Ok(now) => {
                            id = now;
                            dirty = false;
                        }
                        Err(e) => self.error(e),
                    }
                }
                if dirty {
                    let name = self.ws.as_ref().and_then(|ws| ws.drafts.get(&id)).map(|r| r.name.clone()).unwrap_or_default();
                    self.modal = Some(Modal::Confirm {
                        title: "Discard changes?".into(),
                        message: format!("\u{201c}{name}\u{201d} has unsaved edits."),
                        confirm: "Discard".into(),
                        danger: true,
                        then: Box::new(Action::CloseTabNow(id)),
                    });
                } else {
                    self.close_tab(&id);
                }
            }
            Action::CloseTabNow(id) => self.close_tab(&id),
            Action::CloseOtherTabs(keep) => {
                let others: Vec<String> = self.ws.as_ref().map(|ws| ws.tabs.iter().filter(|t| **t != keep).cloned().collect()).unwrap_or_default();
                for id in others {
                    if !self.ws.as_ref().is_some_and(|ws| ws.is_dirty(&id)) {
                        self.close_tab(&id);
                    }
                }
            }
            Action::SetActive(id) => {
                if let Some(ws) = self.ws.as_mut() {
                    ws.active = Some(id);
                }
            }
            Action::NextTab(step) => {
                if let Some(ws) = self.ws.as_mut()
                    && !ws.tabs.is_empty() {
                        let at = ws.active.as_ref().and_then(|a| ws.tabs.iter().position(|t| t == a)).unwrap_or(0) as i32;
                        let next = (at + step).rem_euclid(ws.tabs.len() as i32) as usize;
                        ws.active = Some(ws.tabs[next].clone());
                    }
            }
            Action::Save(id) => self.save(&id),
            Action::SaveActive => {
                if let Some(id) = self.ws.as_ref().and_then(|ws| ws.active.clone())
                    && id != RUNNER_TAB {
                        self.save(&id);
                    }
            }
            Action::SaveAll => {
                let dirty: Vec<String> = self.ws.as_ref().map(|ws| ws.tabs.iter().filter(|id| ws.is_dirty(id)).cloned().collect()).unwrap_or_default();
                let count = dirty.len();
                for id in dirty {
                    self.save(&id);
                }
                if count > 0 {
                    self.toast(ToastKind::Success, format!("Saved {count} request{}", if count == 1 { "" } else { "s" }), "");
                }
            }
            Action::Quit { save } => {
                if save {
                    self.apply(Action::SaveAll);
                    self.flush_now();
                    // The errors are on screen; closing now would lose the rest.
                    if !self.dirty_names().is_empty() {
                        self.toast(ToastKind::Error, "Not quitting: some changes couldn't be saved", "");
                        return;
                    }
                } else {
                    // Or the flush on exit would auto-save what was discarded.
                    self.apply(Action::DiscardAll);
                }
                self.quit_confirmed = true;
                self.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Action::DiscardAll => {
                if let Some(ws) = self.ws.as_mut() {
                    for id in ws.tabs.clone() {
                        if let Some(saved) = ws.saved.get(&id).cloned() {
                            ws.drafts.insert(id, saved);
                        }
                    }
                }
            }
            Action::Revert(id) => {
                if let Some(ws) = self.ws.as_mut()
                    && let Some(saved) = ws.saved.get(&id).cloned() {
                        ws.drafts.insert(id, saved);
                    }
            }

            Action::PromptRename { folder, id, name } => {
                self.modal = Some(Modal::Prompt {
                    title: if folder { "Rename folder".into() } else { "Rename request".into() },
                    message: String::new(),
                    value: name,
                    confirm: "Rename".into(),
                    then: if folder { PromptThen::RenameFolder(id) } else { PromptThen::RenameRequest(id) },
                });
            }
            Action::CollapseAll => {
                if let Some(ws) = self.ws.as_mut() {
                    let mut ids = Vec::new();
                    crate::ui::sidebar::collect_folders(&ws.collection.children, &mut ids);
                    ws.ui.collapsed.extend(ids);
                }
            }
            Action::PromptNewRequest(dir) => {
                self.modal = Some(Modal::Prompt {
                    title: "New request".into(),
                    message: self.location_label(&dir),
                    value: "New Request".into(),
                    confirm: "Create".into(),
                    then: PromptThen::NewRequest(dir),
                });
            }
            Action::CreateRequest(dir, name) => match store::create_request(&dir, &name) {
                Ok(request) => {
                    self.refresh();
                    let id = request.id.clone();
                    self.open_request(&id);
                    if let Some(ws) = self.ws.as_mut() {
                        ws.ui.focus_url = Some(id);
                    }
                }
                Err(e) => self.error(e.0),
            },
            Action::PromptNewFolder(dir) => {
                self.modal = Some(Modal::Prompt {
                    title: "New folder".into(),
                    message: self.location_label(&dir),
                    value: "New Folder".into(),
                    confirm: "Create".into(),
                    then: PromptThen::NewFolder(dir),
                });
            }
            Action::CreateFolder(dir, name) => match store::create_folder(&dir, &name) {
                Ok(_) => self.refresh(),
                Err(e) => self.error(e.0),
            },
            Action::RenameRequest(id, name) => {
                self.rename_request(&id, &name);
            }
            Action::RenameFolder(id, name) => {
                let folder = self.ws.as_ref().and_then(|ws| match ws.collection.find(&id) {
                    Some(TreeNode::Folder(f)) => Some(f.clone()),
                    _ => None,
                });
                if let Some(folder) = folder {
                    match store::rename_folder(&folder, &name) {
                        Ok(()) => self.refresh(),
                        Err(e) => self.error(e.0),
                    }
                }
            }
            Action::Duplicate(id) => {
                let request = self.ws.as_ref().and_then(|ws| ws.drafts.get(&id).cloned().or_else(|| ws.collection.find_request(&id).cloned()));
                if let Some(request) = request {
                    match store::duplicate_request(&request) {
                        Ok(copy) => {
                            self.refresh();
                            self.open_request(&copy.id);
                        }
                        Err(e) => self.error(e.0),
                    }
                }
            }
            Action::ConfirmDelete(path, name) => {
                let is_dir = path.is_dir();
                self.modal = Some(Modal::Confirm {
                    title: if is_dir { "Delete folder?".into() } else { "Delete request?".into() },
                    message: if is_dir {
                        format!("\u{201c}{name}\u{201d} and every request inside it will be deleted from disk.")
                    } else {
                        format!("\u{201c}{name}\u{201d} will be deleted from disk.")
                    },
                    confirm: "Delete".into(),
                    danger: true,
                    then: Box::new(Action::Delete(path)),
                });
            }
            Action::Delete(path) => match store::delete_node(&path) {
                Ok(()) => {
                    let id = path_id(&path);
                    let prefix = format!("{id}{}", std::path::MAIN_SEPARATOR);
                    let closing: Vec<String> = self
                        .ws
                        .as_ref()
                        .map(|ws| ws.tabs.iter().filter(|t| **t == id || t.starts_with(&prefix)).cloned().collect())
                        .unwrap_or_default();
                    for tab in closing {
                        self.close_tab(&tab);
                    }
                    self.refresh();
                }
                Err(e) => self.error(e.0),
            },
            Action::MoveRequest(id, dir) => self.move_request(&id, &dir),
            Action::EditFolder(id) => {
                let folder = self.ws.as_ref().and_then(|ws| match ws.collection.find(&id) {
                    Some(TreeNode::Folder(f)) => Some(f.clone()),
                    _ => None,
                });
                if let Some(folder) = folder {
                    self.modal = Some(Modal::Folder { tab: MetaTab::Auth, draft: Box::new(folder) });
                }
            }
            Action::SaveFolder(folder) => match store::save_folder_meta(&folder.dir_path, &FolderMeta::of(&folder)) {
                Ok(()) => {
                    self.refresh();
                    self.toast(ToastKind::Success, format!("Saved folder \u{201c}{}\u{201d}", folder.name), "");
                }
                Err(e) => self.error(e.0),
            },

            Action::Send(_) | Action::StartRun(_, _) => self.execute_action(action, None),
            Action::ConfirmedExecution(action, snapshot) => self.execute_action(*action, Some(snapshot)),
            Action::SendActive => {
                if let Some(id) = self.ws.as_ref().and_then(|ws| ws.active.clone())
                    && id != RUNNER_TAB {
                        self.execute_action(Action::Send(id), None);
                    }
            }
            Action::Cancel(id) => {
                if let Some(ws) = self.ws.as_mut()
                    && let Some(sending) = ws.sending.remove(&id) {
                        sending.handle.abort();
                        ws.ui.send_started.remove(&id);
                        let name = ws.drafts.get(&id).map(|r| r.name.clone()).unwrap_or_default();
                        ws.results.insert(
                            id.clone(),
                            ExecResult { request_id: id, request_name: name, error: Some("Request cancelled".into()), ..ExecResult::default() },
                        );
                    }
            }
            Action::SetupRun(target) => {
                let Some(ws) = self.ws.as_ref() else { return };
                let count = ws.collection.requests_under(&target).len();
                let label = if target == ws.collection.root_dir {
                    ws.collection.name.clone()
                } else {
                    match ws.collection.find(&path_id(&target)) {
                        Some(node) => node.name().to_string(),
                        None => target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                    }
                };
                if count == 0 {
                    self.toast(ToastKind::Info, format!("\u{201c}{label}\u{201d} has no requests to run"), "");
                    return;
                }
                self.modal = Some(Modal::RunSetup { target, label, count, iterations: "1".into(), delay: "0".into(), stop_on_failure: false });
            }

            Action::StopRun => {
                if let Some(run) = self.ws.as_mut().and_then(|ws| ws.run.as_mut()) {
                    if let Some(abort) = run.abort.take() {
                        abort.abort();
                    }
                    run.stopped = true;
                    run.current = None;
                    run.finished = Some(Instant::now());
                }
            }
            Action::ShowRunner => {
                if let Some(ws) = self.ws.as_mut() {
                    if !ws.tabs.iter().any(|t| t == RUNNER_TAB) {
                        ws.tabs.push(RUNNER_TAB.into());
                    }
                    ws.active = Some(RUNNER_TAB.into());
                }
            }

            Action::SetEnv(name) => {
                let Some(root) = self.ws_root() else { return };
                if let Some(ws) = self.ws.as_mut() {
                    ws.switch_env(&name);
                }
                self.sync_engine();
                self.app_state.set_env(&root, &name);
                self.persist_state();
            }
            Action::PromptNewEnvironment => {
                self.flush_now();
                self.modal = Some(Modal::Prompt {
                    title: "New environment".into(),
                    message: "For example Local, Staging, or Production.".into(),
                    value: String::new(),
                    confirm: "Create".into(),
                    then: PromptThen::NewEnvironment,
                });
            }
            Action::PromptRenameEnvironment(index, name) => {
                self.flush_now();
                self.modal = Some(Modal::Prompt {
                    title: "Rename environment".into(),
                    message: String::new(),
                    value: name,
                    confirm: "Rename".into(),
                    then: PromptThen::RenameEnvironment(index),
                });
            }
            Action::CreateEnvironment(name) => {
                let Some(root) = self.ws_root() else { return };
                let env = Environment { name: name.clone(), file_path: store::new_environment_path(&root, &name), values: Vec::new(), local: false };
                match store::save_environment(&env) {
                    Ok(_) => {
                        self.refresh();
                        let index = self.ws.as_ref().and_then(|ws| ws.environments.iter().position(|e| e.name == name)).unwrap_or(0);
                        self.modal = Some(Modal::Environments { selected: index });
                        if self.ws.as_ref().is_some_and(|ws| ws.active_env.is_empty()) {
                            self.act(Action::SetEnv(name));
                        }
                    }
                    Err(e) => self.error(e.0),
                }
            }
            Action::RenameEnvironment(index, name) => {
                let Some(root) = self.ws_root() else { return };
                let env = self.ws.as_ref().and_then(|ws| ws.environments.get(index).cloned());
                if let Some(env) = env {
                    self.flush_now();
                    match store::rename_environment(&root, &env, &name) {
                        Ok(renamed) => {
                            let old = crate::security::scope_key(&root, Some(&env));
                            let new = crate::security::scope_key(&root, Some(&renamed));
                            if let Some(profile) = self.app_state.profiles.shift_remove(&old) {
                                self.app_state.profiles.insert(new.clone(), profile);
                                self.persist_state();
                            }
                            let was_active = self.ws.as_ref().is_some_and(|ws| ws.active_env == env.name);
                            // Its session variables keep to it under the new name.
                            if let Some(ws) = self.ws.as_mut() {
                                if was_active {
                                    ws.active_env = name.clone();
                                    ws.environments[index] = renamed;
                                } else if let Some(session) = ws.other_sessions.remove(&old) {
                                    ws.other_sessions.insert(new, session);
                                }
                            }
                            self.refresh();
                            if was_active {
                                self.act(Action::SetEnv(name.clone()));
                            }
                            let index = self.ws.as_ref().and_then(|ws| ws.environments.iter().position(|e| e.name == name)).unwrap_or(0);
                            self.modal = Some(Modal::Environments { selected: index });
                        }
                        Err(e) => self.error(e.0),
                    }
                }
            }
            Action::ConfirmRemoveEnvironment(index) => {
                let name = self.ws.as_ref().and_then(|ws| ws.environments.get(index)).map(|e| e.name.clone()).unwrap_or_default();
                self.modal = Some(Modal::Confirm {
                    title: "Delete environment?".into(),
                    message: format!("\u{201c}{name}\u{201d} and its local secrets file will be deleted from disk."),
                    confirm: "Delete".into(),
                    danger: true,
                    then: Box::new(Action::RemoveEnvironment(index)),
                });
            }
            Action::RemoveEnvironment(index) => {
                let env = self.ws.as_ref().and_then(|ws| ws.environments.get(index).cloned());
                if let Some(env) = env {
                    if let Some(ws) = self.ws.as_mut() {
                        ws.env_save_at = None;
                    }
                    match store::remove_environment(&env) {
                        Ok(()) => {
                            if let Some(ws) = &mut self.ws {
                                let key = crate::security::scope_key(ws.root(), Some(&env));
                                self.app_state.profiles.shift_remove(&key);
                                ws.other_sessions.remove(&key);
                                if ws.active_env == env.name {
                                    ws.runtime.clear();
                                    ws.hidden.clear();
                                    ws.session_secrets.clear();
                                }
                                self.refresh();
                                self.other_engines.remove(&key);
                                self.persist_state();
                            }
                            self.modal = Some(Modal::Environments { selected: 0 });
                        }
                        Err(e) => self.error(e.0),
                    }
                }
            }

            Action::SetSettings(settings) => {
                if let Some(ws) = &self.ws {
                    let profile = apiman_core::security::Profile { settings, ..self.profile() };
                    self.app_state.profiles.insert(ws.scope_key(), profile);
                } else {
                    self.app_state.settings = settings;
                }
                self.persist_state();
            }
            Action::EncryptLocal => {
                if let Some(root) = self.ws_root() {
                    match store::encrypt_local_files(&root) {
                        Ok(()) => self.toast(ToastKind::Success, "Local secret files encrypted", ""),
                        Err(e) => self.error(e.0),
                    }
                }
            }
            Action::SetProfile(key, profile) => {
                self.app_state.profiles.insert(key, profile);
                self.persist_state();
            }
            Action::Show(kind) => self.show_modal(kind),
            Action::TogglePalette => {
                self.palette = match self.palette {
                    Some(_) => None,
                    None => Some(crate::ui::palette::PaletteState::default()),
                };
            }
            Action::Toast(kind, text) => self.toast(kind, text, ""),
            Action::Copy(text) => {
                let text = self.ws.as_ref().map(|ws| ws.redactor().text(&text)).unwrap_or(text);
                self.copy_to_clipboard(text);
            }
            Action::CopyResponse(id) => {
                if let Some(response) = self.response(&id).filter(|r| r.is_text) {
                    self.copy_to_clipboard(response.text());
                }
            }
            Action::SaveResponse(id) => self.save_response(&id),
            Action::FindInResponse => {
                if let Some(ws) = self.ws.as_mut()
                    && ws.active.as_deref().is_some_and(|id| id != RUNNER_TAB)
                {
                    ws.ui.find.show();
                    ws.ui.resp_tab = RespTab::Body;
                }
            }
            Action::ImportCurl(id, command) => match codegen::parse_curl(&command) {
                Ok(parsed) => {
                    if let Some(ws) = self.ws.as_mut() && let Some(draft) = ws.drafts.get_mut(&id) {
                        draft.method = parsed.method;
                        draft.url = parsed.url;
                        draft.params = parsed.params;
                        draft.headers = parsed.headers;
                        draft.body = parsed.body;
                        draft.auth = parsed.auth;
                        ws.protect_draft(&id);
                        let next = if self.prefs.auto_save { "Review it." } else { "Review it, then save." };
                        self.toast(ToastKind::Success, "Imported the cURL command", next);
                    }
                }
                Err(e) => self.error(format!("Could not read that cURL command: {e}")),
            },
        }
    }

    fn show_modal(&mut self, kind: ModalKind) {
        if self.ws.is_none() && !matches!(kind, ModalKind::Settings | ModalKind::Shortcuts | ModalKind::Cookies) {
            return;
        }
        self.modal = Some(match kind {
            ModalKind::Environments => {
                let selected = self.ws.as_ref().and_then(|ws| ws.environments.iter().position(|e| e.name == ws.active_env)).unwrap_or(0);
                Modal::Environments { selected }
            }
            ModalKind::Collection => Modal::Collection { tab: MetaTab::Variables },
            ModalKind::Settings => Modal::Settings,
            ModalKind::Security => Modal::Security { review: self.ws.as_ref().unwrap().scripts_digest() },
            ModalKind::Cookies => Modal::Cookies,
            ModalKind::Session => {
                let rows = self.ws.as_ref().map(|ws| ws.runtime.iter().map(|(k, v)| KeyValue::new(k.clone(), v.clone())).collect()).unwrap_or_default();
                Modal::Session { rows }
            }
            ModalKind::Shortcuts => Modal::Shortcuts,
            ModalKind::Snippet => {
                let Some(id) = self.ws.as_ref().and_then(|ws| ws.active.clone()).filter(|id| id != RUNNER_TAB) else { return };
                Modal::Snippet { request_id: id, lang: codegen::SnippetLang::Curl }
            }
        });
    }

    fn location_label(&self, dir: &Path) -> String {
        let Some(ws) = self.ws.as_ref() else { return String::new() };
        if dir == ws.collection.root_dir {
            return format!("In {}", ws.collection.name);
        }
        match ws.collection.find(&path_id(dir)) {
            Some(node) => format!("In {}", node.name()),
            None => String::new(),
        }
    }

    pub fn open_request(&mut self, id: &str) {
        let Some(ws) = self.ws.as_mut() else { return };
        if !ws.tabs.iter().any(|t| t == id) {
            let Some(request) = ws.collection.find_request(id).cloned() else { return };
            ws.drafts.insert(id.to_string(), request.clone());
            ws.saved.insert(id.to_string(), request);
            // Open next to the active tab, like a browser.
            let at = ws.active.as_ref().and_then(|a| ws.tabs.iter().position(|t| t == a)).map_or(ws.tabs.len(), |i| i + 1);
            ws.tabs.insert(at, id.to_string());
        }
        ws.active = Some(id.to_string());
    }

    fn close_tab(&mut self, id: &str) {
        let Some(ws) = self.ws.as_mut() else { return };
        let Some(at) = ws.tabs.iter().position(|t| t == id) else { return };
        ws.tabs.remove(at);
        ws.drafts.remove(id);
        ws.saved.remove(id);
        if ws.active.as_deref() == Some(id) {
            ws.active = ws.tabs.get(at).or_else(|| ws.tabs.get(at.saturating_sub(1))).cloned();
        }
    }

    /// Saves a request when asked to. A failure is always reported, and
    /// auto-save doesn't report it again.
    fn save(&mut self, id: &str) {
        let result = self.write_request(id);
        let Some(ws) = self.ws.as_mut() else { return };
        match result {
            Ok(now) => {
                ws.drafts_save_failed.remove(id);
                ws.drafts_save_failed.remove(&now);
            }
            Err(e) => {
                ws.drafts_save_failed.insert(id.to_string());
                self.error(e);
            }
        }
    }

    /// Writes a request's edits to its file, renaming the file if the name
    /// changed. Returns the request's id afterwards.
    fn write_request(&mut self, id: &str) -> Result<String, String> {
        let Some(ws) = self.ws.as_mut() else { return Ok(id.to_string()) };
        ws.protect_draft(id);
        let Some(draft) = ws.drafts.get(id).cloned() else { return Ok(id.to_string()) };
        if ws.meta_save_at.is_some() || ws.env_save_at.is_some() {
            let now = Instant::now();
            ws.meta_save_at = ws.meta_save_at.map(|_| now);
            ws.env_save_at = ws.env_save_at.map(|_| now);
            self.flush_settings(now);
            if self.ws.as_ref().is_some_and(|ws| ws.meta_save_failed || ws.env_save_failed) {
                return Err("Secure collection save failed. The request remains unsaved.".into());
            }
        }
        let saved_name = self.ws.as_ref().and_then(|ws| ws.saved.get(id)).map(|r| r.name.clone());
        store::save_request(&draft).map_err(|e| e.0)?;
        if let Some(ws) = self.ws.as_mut() {
            ws.saved.insert(id.to_string(), draft.clone());
        }
        // A changed name means a changed file name too.
        if saved_name.is_some_and(|n| n != draft.name) && !draft.name.trim().is_empty() {
            return Ok(self.rename_request(id, &draft.name.clone()).unwrap_or_else(|| id.to_string()));
        }
        self.refresh();
        Ok(id.to_string())
    }

    /// Renames a request's file. Returns its new id, or `None` if it failed
    /// (and said so).
    fn rename_request(&mut self, id: &str, name: &str) -> Option<String> {
        let ws = self.ws.as_ref()?;
        let current = ws.drafts.get(id).cloned().or_else(|| ws.collection.find_request(id).cloned())?;
        let was_dirty = ws.is_dirty(id);
        // Rename what is on disk, so unsaved edits stay unsaved.
        let on_disk = ws.saved.get(id).cloned().or_else(|| ws.collection.find_request(id).cloned()).unwrap_or(current.clone());
        let renamed = match store::rename_request(&on_disk, name) {
            Ok(r) => r,
            Err(e) => {
                self.error(e.0);
                return None;
            }
        };
        let new_id = renamed.id.clone();
        if let Some(ws) = self.ws.as_mut() {
            let mut draft = if was_dirty { current } else { renamed.clone() };
            draft.name = name.to_string();
            draft.set_path(renamed.file_path.clone());
            let open = ws.drafts.contains_key(id);
            ws.rekey(id, &new_id);
            if open {
                ws.drafts.insert(new_id.clone(), draft);
                ws.saved.insert(new_id.clone(), renamed);
            }
        }
        self.refresh();
        Some(new_id)
    }

    fn move_request(&mut self, id: &str, dir: &Path) {
        let Some(ws) = self.ws.as_ref() else { return };
        // Move what is on disk, so unsaved edits stay unsaved, as with a rename.
        let Some(on_disk) = ws.saved.get(id).cloned().or_else(|| ws.collection.find_request(id).cloned()) else { return };
        let draft = ws.drafts.get(id).cloned();
        match store::move_request(&on_disk, dir) {
            Ok(moved) => {
                if let Some(ws) = self.ws.as_mut() {
                    ws.rekey(id, &moved.id);
                    if let Some(mut draft) = draft {
                        draft.set_path(moved.file_path.clone());
                        ws.drafts.insert(moved.id.clone(), draft);
                        ws.saved.insert(moved.id.clone(), moved.clone());
                    }
                }
                self.refresh();
            }
            Err(e) => self.error(e.0),
        }
    }

    pub(crate) fn send(&mut self, id: &str) {
        self.next_token += 1;
        let token = self.next_token;
        let settings = self.execution_settings();
        let engine = self.engine.clone();
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        let Some(ws) = self.ws.as_mut() else { return };
        let Some(request) = ws.drafts.get(id).cloned() else { return };
        if ws.sending.contains_key(id) {
            return;
        }
        let collection = ws.collection.clone();
        let mut scopes = ws.scopes();
        let root = ws.root().to_path_buf();
        let env = ws.scope_key();

        let handle = self.rt.spawn(async move {
            let before = scopes.clone();
            let info = ScriptInfo { request_name: request.name.clone(), request_id: request.id.clone(), iteration: 0, iteration_count: 1 };
            let outcome = runner::run_request(&engine, &request, &collection, &mut scopes, &settings, info).await;
            let changes = runtime_changes(&before, &scopes);
            let _ = tx.send(Msg::Sent { root, env, token, result: Box::new(outcome.result), changes });
            ctx.request_repaint();
        });
        ws.sending.insert(id.to_string(), Sending { token, handle: handle.abort_handle() });
        ws.ui.send_started.insert(id.to_string(), Instant::now());
        ws.ui.resp_tab = if ws.ui.resp_tab == RespTab::Sent { RespTab::Body } else { ws.ui.resp_tab };
    }

    pub(crate) fn start_run(&mut self, target: PathBuf, options: RunOptions) {
        let settings = self.execution_settings();
        let engine = self.engine.clone();
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        let Some(ws) = self.ws.as_mut() else { return };
        if ws.run.as_ref().is_some_and(RunState::running) {
            return;
        }
        // Unsaved drafts run as they are on screen.
        let requests: Vec<RequestNode> = ws
            .collection
            .requests_under(&target)
            .into_iter()
            .map(|r| ws.drafts.get(&r.id).cloned().unwrap_or_else(|| r.clone()))
            .collect();
        let label = if target == ws.collection.root_dir {
            ws.collection.name.clone()
        } else {
            ws.collection.find(&path_id(&target)).map(|n| n.name().to_string()).unwrap_or_default()
        };
        let collection = ws.collection.clone();
        let mut scopes = ws.scopes();
        let root = ws.root().to_path_buf();
        let env = ws.scope_key();
        let per_iteration = requests.len();
        let run_options = options.clone();

        let handle = self.rt.spawn(async move {
            let before = scopes.clone();
            let progress_tx = tx.clone();
            let progress_ctx = ctx.clone();
            let progress_root = root.clone();
            let summary = runner::run_sequence(&engine, &requests, &collection, &mut scopes, &settings, &run_options, move |event| {
                let _ = progress_tx.send(Msg::Run { root: progress_root.clone(), event });
                progress_ctx.request_repaint();
            })
            .await;
            let changes = runtime_changes(&before, &scopes);
            let _ = tx.send(Msg::RunDone { root, env, summary, changes });
            ctx.request_repaint();
        });

        ws.run = Some(RunState {
            target,
            label,
            options,
            per_iteration,
            rows: Vec::new(),
            current: None,
            summary: None,
            abort: Some(handle.abort_handle()),
            started: Instant::now(),
            finished: None,
            selected: None,
            stopped: false,
            renamed: HashMap::new(),
        });
        if !ws.tabs.iter().any(|t| t == RUNNER_TAB) {
            ws.tabs.push(RUNNER_TAB.into());
        }
        ws.active = Some(RUNNER_TAB.into());
    }

    fn copy_to_clipboard(&mut self, text: String) {
        self.ctx.copy_text(text);
        self.toast(ToastKind::Success, "Copied to clipboard", "");
    }

    fn response(&self, id: &str) -> Option<&HttpResponse> {
        self.ws.as_ref()?.results.get(id)?.response.as_ref()
    }

    fn save_response(&mut self, id: &str) {
        let Some(response) = self.response(id) else { return };
        let ext = match response.content_type().unwrap_or("") {
            ct if ct.contains("json") => "json",
            ct if ct.contains("html") => "html",
            ct if ct.contains("xml") => "xml",
            ct if ct.contains("png") => "png",
            ct if ct.contains("jpeg") => "jpg",
            ct if ct.contains("pdf") => "pdf",
            ct if ct.starts_with("text/") => "txt",
            _ => "bin",
        };
        let Some(path) = rfd::FileDialog::new().set_title("Save response body").set_file_name(format!("response.{ext}")).save_file() else {
            return;
        };
        match std::fs::write(&path, response.body.as_slice()) {
            Ok(()) => self.toast(ToastKind::Success, "Saved response", path.display().to_string()),
            Err(e) => self.error(format!("Could not save: {e}")),
        }
    }

    fn import_postman(&mut self) {
        let Some(file) = rfd::FileDialog::new().set_title("Import a Postman collection").add_filter("Postman collection", &["json"]).pick_file() else {
            return;
        };
        let json = match std::fs::read_to_string(&file) {
            Ok(text) => text,
            Err(e) => return self.error(format!("Could not read {}: {e}", file.display())),
        };
        if postman::looks_like_environment(&json) {
            if self.ws.is_some() {
                return self.import_environment_json(&json);
            }
            return self.error("That file is a Postman environment. Open a collection first, then import it from Environments.");
        }
        let imported = match postman::import_collection(&json) {
            Ok(imported) => imported,
            Err(e) => return self.error(e.0),
        };
        let Some(parent) = rfd::FileDialog::new()
            .set_title(format!("Where should \u{201c}{}\u{201d} be saved?", imported.collection.name))
            .pick_folder()
        else {
            return;
        };
        let root = unique_dir(&parent, &store::slugify(&imported.collection.name));
        match store::write_collection(&root, &imported.collection) {
            Ok(written) => {
                self.load_workspace(root.clone());
                let name = imported.collection.name.clone();
                let summary = format!("Imported {written} request{} into {name}", if written == 1 { "" } else { "s" });
                if imported.warnings.is_empty() {
                    self.toast(ToastKind::Success, summary, root.display().to_string());
                } else {
                    self.modal = Some(Modal::ImportReport { title: summary, lines: imported.warnings });
                }
            }
            Err(e) => self.error(e.0),
        }
    }

    fn import_postman_environment(&mut self) {
        let Some(file) = rfd::FileDialog::new().set_title("Import a Postman environment").add_filter("Postman environment", &["json"]).pick_file() else {
            return;
        };
        match std::fs::read_to_string(&file) {
            Ok(json) => self.import_environment_json(&json),
            Err(e) => self.error(format!("Could not read {}: {e}", file.display())),
        }
    }

    fn import_environment_json(&mut self, json: &str) {
        let Some(root) = self.ws_root() else { return };
        if !postman::looks_like_environment(json) {
            return self.error("That file looks like a collection, not an environment.");
        }
        match postman::import_environment(json).map_err(|e| e.0).and_then(|env| store::write_environment(&root, &env).map_err(|e| e.0)) {
            Ok(env) => {
                self.refresh();
                self.toast(ToastKind::Success, format!("Imported environment \u{201c}{}\u{201d}", env.name), "");
                if self.ws.as_ref().is_some_and(|ws| ws.active_env.is_empty()) {
                    self.act(Action::SetEnv(env.name));
                }
            }
            Err(e) => self.error(e),
        }
    }

    fn export_postman(&mut self) {
        let Some(ws) = self.ws.as_ref() else { return };
        // Export what is saved on disk, not unsaved drafts.
        let fresh = match store::load_collection(ws.root()) {
            Ok(c) => c,
            Err(e) => return self.error(e.0),
        };
        let name = format!("{}.postman_collection.json", store::slugify(&fresh.name));
        let Some(path) = rfd::FileDialog::new().set_title("Export as a Postman collection").set_file_name(name).add_filter("JSON", &["json"]).save_file() else {
            return;
        };
        match std::fs::write(&path, postman::export_collection(&fresh)) {
            Ok(()) => self.toast(ToastKind::Success, "Exported Postman collection", path.display().to_string()),
            Err(e) => self.error(format!("Could not write {}: {e}", path.display())),
        }
    }

    fn export_environment(&mut self, index: usize) {
        let Some(env) = self.ws.as_ref().and_then(|ws| ws.environments.get(index).cloned()) else { return };
        let name = format!("{}.postman_environment.json", store::slugify(&env.name));
        let Some(path) = rfd::FileDialog::new().set_title("Export as a Postman environment").set_file_name(name).add_filter("JSON", &["json"]).save_file() else {
            return;
        };
        let secrets = env.values.iter().filter(|v| v.secret && !v.value.is_empty()).count();
        match std::fs::write(&path, postman::export_environment(&env)) {
            Ok(()) if secrets > 0 => self.toast(
                ToastKind::Success,
                format!("Exported \u{201c}{}\u{201d} without its secrets", env.name),
                format!("{secrets} secret value{} left blank. {}", if secrets == 1 { " was" } else { "s were" }, path.display()),
            ),
            Ok(()) => self.toast(ToastKind::Success, format!("Exported \u{201c}{}\u{201d}", env.name), path.display().to_string()),
            Err(e) => self.error(format!("Could not write {}: {e}", path.display())),
        }
    }

    /// Confirms a prompt modal with `value`.
    pub fn confirm_prompt(&mut self, then: PromptThen, value: String) {
        let value = value.trim().to_string();
        if value.is_empty() {
            return;
        }
        self.modal = None;
        match then {
            PromptThen::NewRequest(dir) => self.act(Action::CreateRequest(dir, value)),
            PromptThen::NewFolder(dir) => self.act(Action::CreateFolder(dir, value)),
            PromptThen::RenameRequest(id) => self.act(Action::RenameRequest(id, value)),
            PromptThen::RenameFolder(id) => self.act(Action::RenameFolder(id, value)),
            PromptThen::NewEnvironment => self.act(Action::CreateEnvironment(value)),
            PromptThen::RenameEnvironment(index) => self.act(Action::RenameEnvironment(index, value)),
            PromptThen::NewCollection => self.act(Action::CreateCollection(value)),
        }
    }
}

fn unique_dir(parent: &Path, base: &str) -> PathBuf {
    let mut dir = parent.join(base);
    let mut n = 2;
    while dir.exists() {
        dir = parent.join(format!("{base}-{n}"));
        n += 1;
    }
    dir
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runtime_changes_capture_sets_and_unsets() {
        let map = |pairs: &[(&str, &str)]| -> VarMap { pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect() };
        let before = VariableScopes { runtime: map(&[("a", "1"), ("b", "2")]), ..VariableScopes::default() };
        let mut after = before.clone();
        after.apply_change("c", Some("3"));
        after.apply_change("b", None);
        after.apply_change("token", None);
        let changes = runtime_changes(&before, &after);
        assert_eq!(changes.edits, vec![("c".to_string(), Some("3".to_string())), ("b".to_string(), None), ("token".to_string(), None)]);
        assert_eq!(after.hidden.iter().collect::<Vec<_>>(), ["b", "token"]);
    }
}

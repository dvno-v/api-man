use crate::app::{Action, App, Modal, Workspace};
use apiman_core::security::{Profile, fingerprint, scripts_digest};
use apiman_core::{Environment, HttpMethod, RequestSettings, credentials, http::runner, redact::Redactor};

pub fn scope_key(root: &std::path::Path, env: Option<&Environment>) -> String {
    // Use the backing file, not the collection-controlled display name.
    let file = env.and_then(|e| e.file_path.file_stem()).map(|s| s.to_string_lossy());
    serde_json::to_string(&(root.to_string_lossy(), file.as_deref().map(|s| s.strip_suffix(".local").unwrap_or(s))))
        .unwrap()
}

impl Workspace {
    pub fn scope_key(&self) -> String {
        scope_key(self.root(), self.active_environment())
    }

    pub fn scripts_digest(&self) -> String {
        scripts_digest(&self.collection, &self.drafts)
    }

    pub fn redactor(&self) -> Redactor {
        let mut r = Redactor::default();
        r.rows(&self.collection.variables);
        for env in &self.environments {
            r.rows(&env.values);
        }
        let scopes = self.scopes();
        r.scopes(&scopes);
        r
    }

    pub fn display_vars(&self) -> apiman_core::VarMap {
        let scopes = self.scopes();
        let mut vars = scopes.flatten();
        for (name, value) in &mut vars {
            if scopes.secrets.contains(name) || credentials::sensitive(name) {
                *value = credentials::MASK.into();
            }
        }
        vars
    }

    fn snapshot(&self) -> String {
        let mut drafts: Vec<_> = self.drafts.iter().collect();
        drafts.sort_by_key(|(id, _)| *id);
        fingerprint(&(
            &self.collection,
            drafts,
            self.active_environment(),
            &self.runtime,
            &self.hidden,
            &self.session_secrets,
        ))
    }
}

impl App {
    pub fn profile(&self) -> Profile {
        if let Some(ws) = &self.ws {
            if let Some(profile) = self.app_state.profiles.get(&ws.scope_key()) {
                return profile.clone();
            }
            // Never inherit old global TLS exceptions or upload grants.
            let mut profile = Profile::default();
            let global = &self.app_state.settings;
            profile.settings.timeout_ms = global.timeout_ms;
            profile.settings.follow_redirects = global.follow_redirects;
            profile.settings.max_redirects = global.max_redirects;
            profile.settings.cookie_jar = global.cookie_jar;
            return profile;
        }
        Profile { settings: self.app_state.settings.clone(), ..Default::default() }
    }

    pub fn settings(&self) -> RequestSettings {
        self.profile().settings
    }

    pub fn execution_settings(&self) -> RequestSettings {
        self.profile().execution(&self.ws.as_ref().unwrap().scripts_digest())
    }

    pub fn sync_engine(&mut self) {
        let key = self.ws.as_ref().map(Workspace::scope_key);
        if key != self.engine_scope {
            let engine = key.as_ref().and_then(|k| self.other_engines.remove(k)).unwrap_or_default();
            let old = std::mem::replace(&mut self.engine, engine);
            if let Some(previous) = std::mem::replace(&mut self.engine_scope, key) {
                self.other_engines.insert(previous, old);
            }
        }
    }

    /// All send buttons, shortcuts and runs enter here. A confirmation is
    /// valid for this exact snapshot, even if a watcher fires during the dialog.
    pub fn execute_action(&mut self, action: Action, confirmation: Option<String>) {
        let Some(ws) = self.ws.as_ref() else { return };
        let profile = self.profile();
        let (risky, scripted, description) = match &action {
            Action::Send(id) => {
                let Some(r) = ws.drafts.get(id) else { return };
                let scripts = runner::has_scripts(r, &ws.collection);
                (
                    !matches!(r.method, HttpMethod::Get | HttpMethod::Head | HttpMethod::Options) || scripts,
                    scripts,
                    format!("Send {} “{}”", r.method, r.name),
                )
            }
            Action::StartRun(target, options) => {
                let requests = ws.collection.requests_under(target);
                let scripted =
                    requests.iter().any(|r| runner::has_scripts(ws.drafts.get(&r.id).unwrap_or(r), &ws.collection));
                (true, scripted, format!("Run {} requests for {} iteration(s)", requests.len(), options.iterations))
            }
            _ => return,
        };
        // Avoid partially running a sequence before discovering an unapproved script.
        if scripted && !self.execution_settings().access.scripts {
            self.apply(Action::Show(crate::app::ModalKind::Security));
            return;
        }
        if confirmation.is_some() || profile.protected && risky {
            let snapshot = fingerprint(&(ws.snapshot(), &profile));
            if confirmation.as_ref() != Some(&snapshot) {
                self.modal = Some(Modal::Confirm {
                    title: "Protected environment".into(),
                    message: format!(
                        "{description} in “{}” for collection “{}”? Scripts may change requests or send additional requests.",
                        ws.active_env, ws.collection.name
                    ),
                    confirm: "Proceed".into(),
                    danger: true,
                    then: Box::new(Action::ConfirmedExecution(Box::new(action), snapshot)),
                });
                return;
            }
        }
        match action {
            Action::Send(id) => self.send(&id),
            Action::StartRun(target, options) => self.start_run(target, options),
            _ => unreachable!(),
        }
    }
}

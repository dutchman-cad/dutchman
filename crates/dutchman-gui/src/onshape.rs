//! Onshape connection setup. Saved keys are never retained by the form.
use std::sync::mpsc::{channel, Receiver, Sender};

use eframe::egui::{self, RichText};

use crate::theme;

// The GUI has no shared localization catalog yet. Keep account-panel translations
// together; the context override also lets previews render both languages independently.
fn panel_text<'a>(ctx: &egui::Context, english: &'a str) -> &'a str {
    let german = ctx
        .data(|data| data.get_temp::<bool>(egui::Id::new("onshape-german")))
        .unwrap_or_else(|| std::env::var("LANG").is_ok_and(|lang| lang.starts_with("de")));
    if german {
        PANEL_TRANSLATIONS
            .iter()
            .find(|(en, _)| *en == english)
            .map_or(english, |(_, de)| *de)
    } else {
        english
    }
}
const PANEL_TRANSLATIONS: &[(&str, &str)] = &[
    ("Connect Onshape", "Onshape verbinden"),
    ("Sign in with Onshape (recommended)", "Mit Onshape anmelden (empfohlen)"),
    ("Not available in this build", "Nicht verfügbar"),
    ("Opens your browser; no keys to create.", "Öffnet Ihren Browser; keine Schlüssel erforderlich."),
    ("Advanced", "Erweitert"),
    ("Open Onshape sign-in", "Onshape-Anmeldung öffnen"),
    ("Finish signing in in your browser…", "Schließen Sie die Anmeldung im Browser ab…"),
    ("Cancel", "Abbrechen"),
    ("Paste the authorization code from Onshape:", "Autorisierungscode von Onshape einfügen:"),
    ("Finish signing in", "Anmeldung abschließen"),
    ("connected", "verbunden"),
    ("Disconnect", "Trennen"),
    ("Use bearer token file", "Bearer-Token-Datei verwenden"),
    ("Choose private Onshape bearer token file", "Private Onshape-Bearer-Token-Datei auswählen"),
    ("Clear token file", "Token-Datei entfernen"),
    ("Using an OAuth bearer token for fetching.", "Zum Abrufen wird ein OAuth-Bearer-Token verwendet."),
    ("Change keys", "Schlüssel ändern"),
    ("Paste your Onshape Part Studio link", "Link zum Onshape Part Studio einfügen"),
    ("Or use API keys", "Oder API-Schlüssel verwenden"),
    ("Create them in Onshape under My account > Developer > API keys, with two permissions: read your profile information, and read your documents.", "Erstellen Sie diese in Onshape unter Mein Konto > Entwickler > API-Schlüssel mit zwei Berechtigungen: Profilinformationen lesen und Dokumente lesen."),
    ("Open the API keys page", "API-Schlüsselseite öffnen"),
    ("Access key", "Zugriffsschlüssel"),
    ("Secret key", "Geheimer Schlüssel"),
    ("Keys stay on this computer, in its credential store. They are never sent to Dutchman.", "Die Schlüssel bleiben im Anmeldedatenspeicher dieses Computers. Sie werden niemals an Dutchman gesendet."),
    ("Test connection", "Verbindung testen"),
    ("Save", "Speichern"),
    ("Open", "Öffnen"),
    ("The keys work. Connected as", "Die Schlüssel funktionieren. Verbunden als"),
    ("The system credential store is unavailable. Onshape tokens were saved in an owner-only file in your Dutchman settings folder.", "Der Anmeldedatenspeicher ist nicht verfügbar. Onshape-Tokens wurden in einer nur für Sie zugänglichen Datei im Dutchman-Einstellungsordner gespeichert."),
];

const KEYS_URL: &str = "https://dev-portal.onshape.com/keys";

enum Message {
    OAuth(Result<bool, String>),
    Stored(Result<(bool, bool, bool), String>),
    Profile(Result<String, String>),
    BackgroundProfile(u64, Result<String, String>),
    Tested(Result<String, String>),
    Saved(Result<String, String>),
    Forgotten(Result<(), String>),
}

fn connection_profile() -> Result<String, String> {
    dutchman::onshape::status(
        &dutchman::onshape::Store::system(),
        &mut dutchman::onshape::NetworkClient::default(),
    )
    .map_err(|e| e.message.to_owned())
    .and_then(|connection| match connection {
        dutchman::onshape::Connection::Connected { user, .. } => Ok(user),
        dutchman::onshape::Connection::Unchecked { error, .. } => Err(error.message.to_owned()),
        dutchman::onshape::Connection::NotConnected => Ok("connected".into()),
    })
}

fn checked_profile(sender: &Sender<Message>) {
    let _ = sender.send(Message::Profile(connection_profile()));
}
fn oauth_profile(sender: &Sender<Message>, generation: u64) {
    let _ = sender.send(Message::BackgroundProfile(generation, connection_profile()));
}

pub(crate) struct Panel {
    pub(crate) open: bool,
    connected: bool,
    bearer: bool,
    external_bearer: bool,
    pub(crate) bearer_token_file: Option<std::path::PathBuf>,
    user: Option<String>,
    changing_keys: bool,
    access: String,
    secret: String,
    pub(crate) link: String,
    continue_link: bool,
    focus_link: bool,
    pub(crate) saved: bool,
    outcome: Option<(bool, String)>,
    busy: bool,
    generation: u64,
    oauth_cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    oauth_oob: Option<dutchman::onshape::oauth::Authorization>,
    oauth_code: String,
    oauth_url: String,
    browser: fn(&str) -> dutchman::onshape::Result<()>,
    sender: Sender<Message>,
    receiver: Receiver<Message>,
}

impl Panel {
    pub(crate) fn new(ctx: &egui::Context) -> Self {
        let mut panel = Self::blank();
        // Local lookup only: launching the app never contacts Onshape.
        panel.refresh_auth(ctx);
        panel
    }

    fn blank() -> Self {
        let (sender, receiver) = channel();
        Self {
            open: false,
            connected: false,
            bearer: false,
            external_bearer: false,
            bearer_token_file: None,
            user: None,
            changing_keys: false,
            access: String::new(),
            secret: String::new(),
            link: String::new(),
            continue_link: false,
            focus_link: false,
            saved: false,
            outcome: None,
            busy: false,
            generation: 0,
            oauth_cancel: None,
            oauth_oob: None,
            oauth_code: String::new(),
            oauth_url: String::new(),
            browser: if cfg!(test) {
                |_| Ok(())
            } else {
                dutchman::onshape::oauth::open_browser
            },
            sender,
            receiver,
        }
    }

    pub(crate) fn connected(&self) -> bool {
        self.connected
    }

    pub(crate) fn toggle(&mut self, ctx: &egui::Context, clipboard: &str) {
        self.open = !self.open;
        if !self.open {
            if let Some(cancel) = &self.oauth_cancel {
                cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            self.oauth_oob = None;
            self.oauth_code.clear();
        }
        self.focus_link = self.open && self.connected;
        if self.focus_link {
            crate::paste::prefill_onshape(&mut self.link, clipboard);
        }
        if self.open
            && !self.connected
            && dutchman::onshape::oauth::configured()
            && !self.busy
            && self.oauth_cancel.is_none()
            && self.oauth_oob.is_none()
        {
            self.begin_oauth(ctx);
        }
        if self.open && self.connected && self.user.is_none() && !self.busy {
            self.spawn(ctx, checked_profile);
        }
    }

    pub(crate) fn offer_link(&mut self, clipboard: &str) {
        self.open = true;
        self.focus_link = true;
        crate::paste::prefill_onshape(&mut self.link, clipboard);
    }

    pub(crate) fn keep_link(&mut self, link: String) {
        self.link = link;
        self.continue_link = true;
        self.open = true;
    }

    fn begin_oauth(&mut self, ctx: &egui::Context) {
        self.generation = self.generation.saturating_add(1);
        let generation = self.generation;
        match dutchman::onshape::oauth::Authorization::start() {
            Err(e) => self.outcome = Some((false, e.message.into())),
            Ok(flow) => {
                self.oauth_url = flow.url.clone();
                let _ = (self.browser)(&flow.url);
                if flow.is_oob() {
                    self.oauth_oob = Some(flow);
                } else {
                    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                    self.oauth_cancel = Some(cancel.clone());
                    let repaint = ctx.clone();
                    let redirect_uri = flow.redirect_uri.clone();
                    self.spawn(ctx, move |sender| {
                        let code = flow.wait(&cancel, std::time::Duration::from_secs(120));
                        drop(flow);
                        let result = code
                            .and_then(|code| {
                                dutchman::onshape::oauth::Tokens::exchange(&code, &redirect_uri)
                            })
                            .and_then(|tokens| {
                                dutchman::onshape::oauth::check_canceled(&cancel)?;
                                dutchman::onshape::oauth::TokenStore::system().save(tokens)
                            })
                            .map_err(|e| e.message.to_owned());
                        let connected = result.is_ok();
                        let _ = sender.send(Message::OAuth(result));
                        repaint.request_repaint();
                        if connected {
                            oauth_profile(sender, generation);
                        }
                    });
                }
            }
        }
    }

    fn spawn(&mut self, ctx: &egui::Context, work: impl FnOnce(&Sender<Message>) + Send + 'static) {
        self.busy = true;
        self.outcome = None;
        let sender = self.sender.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            work(&sender);
            ctx.request_repaint();
        });
    }

    fn refresh_auth(&mut self, ctx: &egui::Context) {
        self.generation = self.generation.saturating_add(1);
        self.oauth_oob = None;
        self.oauth_code.clear();
        let token_file = self.bearer_token_file.clone();
        self.connected = false;
        self.bearer = false;
        self.external_bearer = false;
        self.user = None;
        self.spawn(ctx, move |sender| {
            let result = dutchman::onshape::FetchAuth::find(
                &dutchman::onshape::Store::system(),
                token_file.as_deref(),
            )
            .map(|found| {
                let external = matches!(&found, Some(dutchman::onshape::FetchAuth::Bearer(_)));
                (
                    found.is_some(),
                    found.is_some_and(|auth| auth.is_bearer()),
                    external,
                )
            })
            .map_err(|why| why.message.to_owned());
            let _ = sender.send(Message::Stored(result));
        });
    }

    fn keys(&self) -> Result<dutchman::onshape::Credentials, String> {
        dutchman::onshape::Credentials::new(
            self.access.trim().to_owned(),
            self.secret.trim().to_owned(),
        )
        .map_err(|why| why.message.to_owned())
    }

    fn test_or_save(&mut self, ctx: &egui::Context, save: bool) {
        let keys = match self.keys() {
            Ok(keys) => keys,
            Err(why) => {
                self.outcome = Some((false, why));
                return;
            }
        };
        self.generation = self.generation.saturating_add(1);
        self.oauth_oob = None;
        self.oauth_code.clear();
        self.spawn(ctx, move |sender| {
            let result = dutchman::onshape::session_user(
                &mut dutchman::onshape::NetworkClient::default(),
                &keys,
            )
            .and_then(|user| {
                if save {
                    dutchman::onshape::Store::system().save(&keys)?;
                    dutchman::onshape::oauth::TokenStore::system().forget()?;
                }
                Ok(user)
            })
            .map_err(|why| why.message.to_owned());
            let _ = sender.send(if save {
                Message::Saved(result)
            } else {
                Message::Tested(result)
            });
        });
    }

    pub(crate) fn poll(&mut self) -> Option<String> {
        let mut link = None;
        while let Ok(message) = self.receiver.try_recv() {
            if !matches!(&message, Message::BackgroundProfile(..)) {
                self.busy = false;
            }
            match message {
                Message::BackgroundProfile(generation, result)
                    if generation == self.generation && self.connected =>
                {
                    match result {
                        Ok(user) => self.user = Some(user),
                        Err(why) if self.outcome.is_none() => self.outcome = Some((false, why)),
                        Err(_) => {}
                    }
                }
                Message::BackgroundProfile(..) => {}
                Message::OAuth(result) => {
                    self.oauth_cancel = None;
                    match result {
                        Ok(fallback) => {
                            self.connected = true;
                            self.bearer = true;
                            self.external_bearer = false;
                            self.user = None;
                            self.changing_keys = false;
                            self.access.clear();
                            self.secret.clear();
                            self.outcome = fallback
                                .then(|| (true, dutchman::onshape::oauth::FALLBACK_WARNING.into()));
                            self.saved = true;
                            self.focus_link = true;
                            if self.continue_link {
                                self.continue_link = false;
                                if !fallback {
                                    link = Some(std::mem::take(&mut self.link));
                                    self.open = false;
                                }
                            }
                        }
                        Err(why) => self.outcome = Some((false, why)),
                    }
                }

                Message::Stored(Ok((connected, bearer, external_bearer))) => {
                    self.connected = connected;
                    self.bearer = bearer;
                    self.external_bearer = external_bearer;
                    self.user = None;
                    if bearer {
                        self.changing_keys = false;
                        self.access.clear();
                        self.secret.clear();
                    }
                    if connected && self.continue_link {
                        link = Some(std::mem::take(&mut self.link));
                        self.continue_link = false;
                        self.open = false;
                    }
                }
                Message::Profile(Ok(user)) => self.user = Some(user),
                Message::Tested(Ok(user)) => {
                    self.outcome = Some((true, format!("The keys work. Connected as {user}.")));
                }
                Message::Saved(Ok(user)) => {
                    self.connected = true;
                    self.user = Some(user);
                    self.access.clear();
                    self.secret.clear();
                    self.changing_keys = false;
                    self.outcome = None;
                    self.open = false;
                    self.saved = true;
                    if self.continue_link {
                        link = Some(std::mem::take(&mut self.link));
                        self.continue_link = false;
                    }
                }
                Message::Forgotten(Ok(())) => {
                    self.connected = false;
                    self.bearer = false;
                    self.external_bearer = false;
                    self.bearer_token_file = None;
                    self.changing_keys = false;
                    self.user = None;
                    self.access.clear();
                    self.secret.clear();
                    self.outcome = None;
                }
                Message::Stored(Err(why))
                | Message::Profile(Err(why))
                | Message::Tested(Err(why))
                | Message::Saved(Err(why))
                | Message::Forgotten(Err(why)) => self.outcome = Some((false, why)),
            }
        }
        link
    }

    pub(crate) fn window(
        &mut self,
        ctx: &egui::Context,
        top: f32,
        can_open: bool,
    ) -> Option<String> {
        if !self.open {
            return None;
        }
        let mut open = true;
        let mut link = None;
        egui::Window::new(panel_text(ctx, "Connect Onshape"))
            .anchor(egui::Align2::RIGHT_TOP, egui::vec2(-24.0, top + 8.0))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(480.0)
            .show(ctx, |ui| {
                if !self.connected && self.oauth_cancel.is_none() && self.oauth_oob.is_none() {
                    let configured = dutchman::onshape::oauth::configured();
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .add_enabled(
                                configured && !self.busy,
                                egui::Button::new(panel_text(
                                    ctx,
                                    "Sign in with Onshape (recommended)",
                                )),
                            )
                            .clicked()
                        {
                            self.begin_oauth(ctx);
                        }
                        if !configured {
                            ui.label(panel_text(ctx, "Not available in this build"));
                        }
                    });
                    ui.label(panel_text(ctx, "Opens your browser; no keys to create."));
                }
                if self.oauth_cancel.is_some() || self.oauth_oob.is_some() {
                    ui.hyperlink_to(panel_text(ctx, "Open Onshape sign-in"), &self.oauth_url);
                }
                if let Some(cancel) = &self.oauth_cancel {
                    ui.label(panel_text(ctx, "Finish signing in in your browser…"));
                    if ui.button(panel_text(ctx, "Cancel")).clicked() {
                        cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                }
                if self.oauth_oob.is_some() {
                    ui.label(panel_text(
                        ctx,
                        "Paste the authorization code from Onshape:",
                    ));
                    ui.add(egui::TextEdit::singleline(&mut self.oauth_code).password(true));
                    if ui.button(panel_text(ctx, "Finish signing in")).clicked() {
                        if let Some(flow) = self.oauth_oob.take() {
                            let code = std::mem::take(&mut self.oauth_code);
                            let generation = self.generation;
                            let repaint = ctx.clone();
                            self.spawn(ctx, move |sender| {
                                let result = flow
                                    .pasted_code(&code)
                                    .and_then(|code| {
                                        dutchman::onshape::oauth::Tokens::exchange(
                                            &code,
                                            &flow.redirect_uri,
                                        )
                                    })
                                    .and_then(|tokens| {
                                        dutchman::onshape::oauth::TokenStore::system().save(tokens)
                                    })
                                    .map_err(|e| e.message.to_owned());
                                let connected = result.is_ok();
                                let _ = sender.send(Message::OAuth(result));
                                repaint.request_repaint();
                                if connected {
                                    oauth_profile(sender, generation);
                                }
                            });
                        }
                    }
                    if ui.button(panel_text(ctx, "Cancel")).clicked() {
                        self.oauth_oob = None;
                        self.oauth_code.clear();
                    }
                }
                if self.connected && self.bearer {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(format!(
                            "Onshape: {}",
                            self.user.as_deref().unwrap_or(panel_text(ctx, "connected"))
                        ));
                        ui.label("·");
                        if ui
                            .add_enabled(
                                !self.busy,
                                egui::Button::new(panel_text(ctx, "Disconnect")),
                            )
                            .clicked()
                        {
                            self.spawn(ctx, |sender| {
                                let result = dutchman::onshape::oauth::TokenStore::system()
                                    .forget()
                                    .and_then(|()| dutchman::onshape::Store::system().forget())
                                    .map_err(|e| e.message.to_owned());
                                let _ = sender.send(Message::Forgotten(result));
                            });
                        }
                    });
                }
                if self.connected && !self.bearer {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(format!(
                            "Onshape: {}",
                            self.user.as_deref().unwrap_or(panel_text(ctx, "connected"))
                        ));
                        ui.label("·");
                        if ui.link(panel_text(ctx, "Change keys")).clicked() {
                            self.changing_keys = true;
                        }
                        ui.label("·");
                        if ui
                            .add_enabled(
                                !self.busy,
                                egui::Button::new(panel_text(ctx, "Disconnect")),
                            )
                            .clicked()
                        {
                            self.spawn(ctx, |sender| {
                                let result = dutchman::onshape::oauth::TokenStore::system()
                                    .forget()
                                    .and_then(|()| dutchman::onshape::Store::system().forget())
                                    .map_err(|why| why.message.to_owned());
                                let _ = sender.send(Message::Forgotten(result));
                            });
                        }
                    });
                }
                if (!self.connected || self.changing_keys) && !self.bearer {
                    self.keys_ui(ui, ctx);
                }
                if self.connected && !self.changing_keys {
                    ui.separator();
                    let focus = std::mem::take(&mut self.focus_link);
                    if link_ui(
                        ui,
                        &mut self.link,
                        panel_text(ctx, "Paste your Onshape Part Studio link"),
                        focus,
                        can_open && !self.busy,
                    ) {
                        link = Some(std::mem::take(&mut self.link));
                    }
                }
                egui::CollapsingHeader::new(panel_text(ctx, "Advanced"))
                    .default_open(false)
                    .show(ui, |ui| {
                        if ui
                            .add_enabled(
                                !self.busy,
                                egui::Button::new(panel_text(ctx, "Use bearer token file")),
                            )
                            .clicked()
                        {
                            if let Some(path) = rfd::FileDialog::new()
                                .set_title(panel_text(
                                    ctx,
                                    "Choose private Onshape bearer token file",
                                ))
                                .pick_file()
                            {
                                self.bearer_token_file = Some(path);
                                self.refresh_auth(ctx);
                            }
                        }
                        if self.bearer_token_file.is_some()
                            && ui
                                .add_enabled(
                                    !self.busy,
                                    egui::Link::new(panel_text(ctx, "Clear token file")),
                                )
                                .clicked()
                        {
                            self.bearer_token_file = None;
                            self.refresh_auth(ctx);
                        }
                        if self.external_bearer {
                            ui.label(panel_text(ctx, "Using an OAuth bearer token for fetching."));
                        }
                    });
                if self.busy {
                    ui.spinner();
                }
                if let Some((good, text)) = &self.outcome {
                    let p = theme::palette(ui);
                    if text == dutchman::onshape::oauth::NOT_CONFIGURED {
                        return;
                    }
                    let text = if let Some(user) = text.strip_prefix("The keys work. Connected as ")
                    {
                        format!("{} {user}", panel_text(ctx, "The keys work. Connected as"))
                    } else {
                        panel_text(ctx, text).to_owned()
                    };
                    ui.label(RichText::new(text).color(if *good { p.tide } else { p.danger }));
                }
            });
        if !open {
            if let Some(cancel) = &self.oauth_cancel {
                cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            self.oauth_oob = None;
            self.oauth_code.clear();
        }
        self.open = open && link.is_none() && self.open;
        link
    }

    fn keys_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.label(RichText::new(panel_text(ctx, "Or use API keys")).strong());
        ui.horizontal_wrapped(|ui| {
            ui.label(panel_text(ctx, "Create them in Onshape under My account > Developer > API keys, with two permissions: read your profile information, and read your documents."));
            ui.hyperlink_to(panel_text(ctx, "Open the API keys page"), KEYS_URL);
        });
        egui::Grid::new("onshape_keys")
            .num_columns(2)
            .show(ui, |ui| {
                let access = ui.label(panel_text(ctx, "Access key"));
                ui.add(
                    egui::TextEdit::singleline(&mut self.access)
                        .password(true)
                        .desired_width(300.0),
                )
                .labelled_by(access.id);
                ui.end_row();
                let secret = ui.label(panel_text(ctx, "Secret key"));
                ui.add(
                    egui::TextEdit::singleline(&mut self.secret)
                        .password(true)
                        .desired_width(300.0),
                )
                .labelled_by(secret.id);
                ui.end_row();
            });
        ui.small(panel_text(
            ctx,
            "Keys stay on this computer, in its credential store. They are never sent to Dutchman.",
        ));
        let ready = !self.busy && !self.access.trim().is_empty() && !self.secret.trim().is_empty();
        ui.horizontal(|ui| {
            if ui
                .add_enabled(ready, egui::Button::new(panel_text(ctx, "Test connection")))
                .clicked()
            {
                self.test_or_save(ctx, false);
            }
            if ui
                .add_enabled(ready, egui::Button::new(panel_text(ctx, "Save")))
                .clicked()
            {
                self.test_or_save(ctx, true);
            }
        });
    }

    pub(crate) fn preview_saved(&self, user: &str) {
        let _ = self.sender.send(Message::Saved(Ok(user.to_owned())));
    }

    pub(crate) fn preview(&mut self, user: Option<&str>) {
        let (sender, receiver) = channel();
        self.sender = sender;
        self.receiver = receiver;
        self.busy = false;
        self.connected = user.is_some();
        self.user = user.map(str::to_owned);
    }
}

pub(crate) fn looks_like_link(text: &str) -> bool {
    dutchman::onshape::DocumentUrl::parse(text.trim(), None).is_ok()
}

pub(crate) fn link_ui(
    ui: &mut egui::Ui,
    link: &mut String,
    label: &str,
    focus: bool,
    enabled: bool,
) -> bool {
    let ctx = &ui.ctx().clone();
    let label = ui.label(label);
    let field = ui
        .add(
            egui::TextEdit::singleline(link)
                .hint_text("https://cad.onshape.com/documents/…")
                .desired_width(f32::INFINITY),
        )
        .labelled_by(label.id);
    if focus {
        field.request_focus();
    }
    ui.add_enabled(
        enabled && looks_like_link(link),
        egui::Button::new(panel_text(ctx, "Open")),
    )
    .clicked()
        || (enabled
            && looks_like_link(link)
            && field.lost_focus()
            && ui.input(|i| i.key_pressed(egui::Key::Enter)))
}

/// Calls a continued fetch may use, at most. The replies already fetched are reused and
/// cost none, so this only covers what is left.
pub(crate) const CONTINUE_CALLS: u32 = 2000;

/// What the confirmation asks, in three parts so the call count can be drawn bold: the text
/// before it, the number, and the text after it. `estimate` is the calls needed. `resume`
/// is a continued fetch; with no estimate it says how many more calls it may use at most.
pub(crate) fn approval_parts(estimate: Option<u32>, resume: bool) -> (String, String, String) {
    use dutchman::onshape::{calls_text, FREE_PLAN_YEARLY_CALLS};
    let yearly = calls_text(FREE_PLAN_YEARLY_CALLS);
    match (estimate, resume) {
        (Some(calls), false) => (
            "This document needs about ".to_owned(),
            calls_text(calls),
            format!(" of your yearly Onshape API calls ({yearly} on Free plans). Continue?"),
        ),
        (Some(calls), true) => (
            "Fetching the rest needs about ".to_owned(),
            calls_text(calls),
            format!(" more of your yearly Onshape API calls ({yearly} on Free plans); replies already fetched cost none. Continue?"),
        ),
        (None, _) => (
            "Fetching the rest may use up to ".to_owned(),
            calls_text(CONTINUE_CALLS),
            format!(" more of your yearly Onshape API calls ({yearly} on Free plans); replies already fetched cost none. Continue?"),
        ),
    }
}

/// The whole confirmation as one string.
#[cfg(test)]
pub(crate) fn approval_question(estimate: Option<u32>, resume: bool) -> String {
    let (before, number, after) = approval_parts(estimate, resume);
    format!("{before}{number}{after}")
}

/// The calls a fetch is estimated to need, worked out from the document listing, which costs
/// at most three calls. Nothing else is spent.
pub(crate) fn estimate_calls(
    link: String,
    bearer_token_file: Option<std::path::PathBuf>,
) -> Result<u32, String> {
    dutchman::onshape::estimate(&dutchman::onshape::FetchOptions {
        document_url: link,
        out: None,
        version: None,
        bearer_token_file,
        max_calls: None,
        yes: false,
        json: false,
    })
    .map(|estimate| estimate.calls)
    .map_err(|why| why.message.to_owned())
}

const STOP_START: &str = "Stopped after ";
const STOP_CALLS: &str = " Onshape API calls.";
const STOP_MORE: &str = " About ";
const STOP_MORE_MID: &str = " more needed, ";
const STOP_MORE_END: &str =
    " in all; choose Continue fetching to confirm them against your yearly allowance.";
const STOP_UNKNOWN: &str =
    " Choose Continue fetching to use more of your yearly allowance, after the app shows how many.";
const STOP_KEPT: &str = " What's fetched so far is kept.";

/// Shown when the fetch stops at Dutchman's limit on Onshape requests: the calls made and,
/// when known, about how many more the rest needs and how many the document needs in all.
/// The Results card offers "Continue fetching" under it, which asks before spending, so the
/// text names no command-line option.
pub(crate) fn budget_stop_text(calls: u32, remaining: Option<u32>) -> String {
    use dutchman::onshape::calls_text;
    let mut text = format!("{STOP_START}{}{STOP_CALLS}", calls_text(calls));
    match remaining {
        Some(more) => text.push_str(&format!(
            "{STOP_MORE}{}{STOP_MORE_MID}{}{STOP_MORE_END}",
            calls_text(more),
            calls_text(calls.saturating_add(more))
        )),
        None => text.push_str(STOP_UNKNOWN),
    }
    text.push_str(STOP_KEPT);
    text
}

/// The calls made and the remaining estimate in a text from [`budget_stop_text`]; `None`
/// when the text is not one.
pub(crate) fn parse_budget_stop(text: &str) -> Option<(u32, Option<u32>)> {
    let number = |digits: &str| digits.replace(',', "").parse::<u32>().ok();
    let rest = text.strip_prefix(STOP_START)?;
    let (made, rest) = rest.split_once(STOP_CALLS)?;
    let made = number(made)?;
    let remaining = rest
        .strip_prefix(STOP_MORE)
        .and_then(|rest| rest.split_once(STOP_MORE_MID))
        .and_then(|(more, _)| number(more));
    Some((made, remaining))
}

pub(crate) fn fetch(
    link: String,
    folder: &std::path::Path,
    progress: &mut dyn dutchman::onshape::FetchProgress,
) -> Result<std::path::PathBuf, String> {
    fetch_with_token_file(link, folder, None, progress)
}

/// Carries on after a stop at the request limit, with a larger limit and the cached replies.
pub(crate) fn fetch_continuing(
    link: String,
    folder: &std::path::Path,
    progress: &mut dyn dutchman::onshape::FetchProgress,
) -> Result<std::path::PathBuf, String> {
    fetch_with_budget(link, folder, None, Some(CONTINUE_CALLS), progress)
}

pub(crate) fn fetch_with_token_file(
    link: String,
    folder: &std::path::Path,
    bearer_token_file: Option<std::path::PathBuf>,
    progress: &mut dyn dutchman::onshape::FetchProgress,
) -> Result<std::path::PathBuf, String> {
    fetch_with_budget(link, folder, bearer_token_file, None, progress)
}

pub(crate) fn fetch_with_budget(
    link: String,
    folder: &std::path::Path,
    bearer_token_file: Option<std::path::PathBuf>,
    max_calls: Option<u32>,
    progress: &mut dyn dutchman::onshape::FetchProgress,
) -> Result<std::path::PathBuf, String> {
    let element = dutchman::onshape::DocumentUrl::parse(&link, None)
        .map_err(|why| why.message.to_owned())?
        .element;
    let out = folder.join(format!("{element}.onshape-bundle"));
    let report = dutchman::onshape::run_with_progress(
        &dutchman::onshape::FetchOptions {
            document_url: link,
            out: Some(out.clone()),
            version: None,
            bearer_token_file,
            max_calls,
            // The app asks before this point whenever the estimate is above 50 calls; the
            // fetch estimates again from the cached listing, so its limit fits the document.
            yes: true,
            json: false,
        },
        Some(progress),
    );
    if report.get("ok").and_then(serde_json::Value::as_bool) == Some(true) {
        // The bundle was written under the link's id; it goes by the design's name once
        // it is whole. The cache of fetched replies is elsewhere, so a resumed fetch
        // does not depend on this name. A failed rename keeps the complete id-named file.
        let titled = report
            .get("title")
            .and_then(serde_json::Value::as_str)
            .and_then(|title| dutchman::onshape::retitle(&out, title).ok());
        Ok(titled.unwrap_or(out))
    } else {
        Err(failure_message(&report))
    }
}

/// The text the Results card shows for a failed fetch.
fn failure_message(report: &serde_json::Value) -> String {
    // A fetch the user stopped is shown like a stop at the request limit: resumable.
    if matches!(
        report
            .pointer("/error/code")
            .and_then(serde_json::Value::as_str),
        Some("onshape/budget" | "onshape/stopped")
    ) {
        let calls = report
            .get("calls")
            .and_then(serde_json::Value::as_u64)
            .map_or(0, |calls| u32::try_from(calls).unwrap_or(u32::MAX));
        // The fetch's own estimate of the whole document, when it had one: what is left is
        // that less what was spent.
        let remaining = report
            .get("estimated_calls")
            .and_then(serde_json::Value::as_u64)
            .and_then(|total| u32::try_from(total).ok())
            .map(|total| total.saturating_sub(calls).max(1));
        return budget_stop_text(calls, remaining);
    }
    report
        .pointer("/error/message")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("Onshape could not be fetched; check the link and retry.")
        .to_owned()
}

/// The source archive stays intact; report transport wraps it in its existing gzip envelope.
pub(crate) struct ReportBundle(pub(crate) Vec<u8>);

pub(crate) fn is_bundle(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("onshape-bundle"))
}

impl ReportBundle {
    pub(crate) fn read(path: &std::path::Path) -> Result<Option<Self>, String> {
        use std::io::Read;
        // Match the report transport's maximum uncompressed attachment size.
        const CAP: u64 = 128 * 1024 * 1024;
        let mut bytes = Vec::new();
        std::fs::File::open(path)
            .and_then(|file| file.take(CAP + 1).read_to_end(&mut bytes))
            .map_err(|_| "Could not read the Onshape bundle; check that it is still in the output folder and retry.".to_owned())?;
        // The review still offers the original file through the private-send card.
        Ok((bytes.len() as u64 <= CAP).then_some(Self(bytes)))
    }
}

impl dutchman::report_send::BundleSource for ReportBundle {
    fn parts(&self) -> Result<Vec<dutchman::report_send::BundlePart>, String> {
        Ok(vec![dutchman::report_send::BundlePart {
            role: "Onshape bundle".into(),
            bytes: self.0.clone(),
        }])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bearer_setup_continues_the_link_and_keeps_only_the_file_selection() {
        let mut panel = Panel::new(&egui::Context::default());
        panel.preview(None);
        panel.bearer_token_file = Some(std::path::PathBuf::from("private-token-file"));
        panel.keep_link("kept-link".into());
        panel
            .sender
            .send(Message::Stored(Ok((true, true, true))))
            .unwrap();
        assert_eq!(panel.poll().as_deref(), Some("kept-link"));
        assert!(panel.connected());
        assert!(panel.bearer);
        assert!(panel.user.is_none());
        assert!(panel.access.is_empty());
        assert!(panel.secret.is_empty());
        assert!(!panel.open);
        assert_eq!(
            panel.bearer_token_file.as_deref(),
            Some(std::path::Path::new("private-token-file"))
        );
    }

    #[test]
    fn bearer_lookup_restores_link_controls_after_abandoned_key_editing() {
        let mut panel = Panel::new(&egui::Context::default());
        panel.preview(Some("Synthetic designer"));
        panel.open = true;
        panel.changing_keys = true;
        panel.access = "synthetic-abandoned-access".into();
        panel.secret = "synthetic-abandoned-secret".into();
        panel
            .sender
            .send(Message::Stored(Ok((true, true, true))))
            .unwrap();
        assert!(panel.poll().is_none());
        assert!(panel.open);
        assert!(panel.connected());
        assert!(panel.bearer);
        assert!(!panel.changing_keys);
        assert!(panel.access.is_empty());
        assert!(panel.secret.is_empty());
        assert!(panel.user.is_none());
    }

    #[test]
    fn disconnect_abandons_key_editing_before_selecting_a_bearer_file() {
        let mut panel = Panel::new(&egui::Context::default());
        panel.preview(Some("Synthetic designer"));
        panel.changing_keys = true;
        panel.access = "synthetic-abandoned-access".into();
        panel.secret = "synthetic-abandoned-secret".into();
        panel.sender.send(Message::Forgotten(Ok(()))).unwrap();
        panel.poll();
        assert!(!panel.changing_keys);
        assert!(panel.access.is_empty());
        assert!(panel.secret.is_empty());
        panel.bearer_token_file = Some(std::path::PathBuf::from("synthetic-token-file"));
        panel
            .sender
            .send(Message::Stored(Ok((true, true, true))))
            .unwrap();
        panel.poll();
        assert!(panel.connected());
        assert!(panel.bearer);
        assert!(!panel.changing_keys);
    }

    #[test]
    fn the_approval_text_groups_thousands_and_keeps_the_number_apart() {
        let (before, number, after) = approval_parts(Some(1234), false);
        assert_eq!(number, "1,234");
        assert_eq!(
            format!("{before}{number}{after}"),
            "This document needs about 1,234 of your yearly Onshape API calls (2,500 on Free plans). Continue?"
        );
        assert_eq!(approval_parts(Some(120), false).1, "120");
        assert_eq!(approval_parts(None, true).1, "2,000");
        assert!(approval_question(Some(900), true).contains("needs about 900 more"));
    }

    #[test]
    fn a_call_limit_stop_names_no_command_line_option() {
        let report = serde_json::json!({"ok": false, "calls": 50,
            "error": {"code": "onshape/budget", "message": "Onshape call budget reached; raise it with --max-calls"}});
        let text = failure_message(&report);
        assert_eq!(
            text,
            "Stopped after 50 Onshape API calls. Choose Continue fetching to use more of your yearly allowance, after the app shows how many. What's fetched so far is kept."
        );
        assert!(!text.contains("--"));
        assert_eq!(parse_budget_stop(&text), Some((50, None)));
        let known = budget_stop_text(50, Some(2500));
        assert_eq!(
            known,
            "Stopped after 50 Onshape API calls. About 2,500 more needed, 2,550 in all; choose Continue fetching to confirm them against your yearly allowance. What's fetched so far is kept."
        );
        assert_eq!(parse_budget_stop(&known), Some((50, Some(2500))));
        assert_eq!(parse_budget_stop("Keys refused"), None);
        let other = serde_json::json!({"ok": false, "error": {"code": "onshape/auth", "message": "Keys refused"}});
        assert_eq!(failure_message(&other), "Keys refused");
    }

    #[test]
    fn a_stop_one_call_short_says_what_was_spent_and_what_the_document_needs() {
        // The document needed 51 calls; the stop came at 50.
        let report = serde_json::json!({"ok": false, "calls": 50, "estimated_calls": 51,
            "error": {"code": "onshape/budget", "message": "Onshape call budget reached; raise it with --max-calls"}});
        let text = failure_message(&report);
        assert_eq!(
            text,
            "Stopped after 50 Onshape API calls. About 1 more needed, 51 in all; choose Continue fetching to confirm them against your yearly allowance. What's fetched so far is kept."
        );
        assert!(!text.contains("--max-calls"));
        assert_eq!(parse_budget_stop(&text), Some((50, Some(1))));
    }

    #[test]
    fn desktop_fetch_uses_the_selected_token_file() {
        let folder = tempfile::tempdir().unwrap();
        let missing = folder.path().join("missing-token");
        let link = "https://cad.onshape.com/documents/111111111111111111111111/v/222222222222222222222222/e/333333333333333333333333";
        struct Silent;
        impl dutchman::onshape::FetchProgress for Silent {
            fn calls(&mut self, _sent: u32, _needed: Option<u32>) {}
        }
        let error = fetch_with_token_file(link.into(), folder.path(), Some(missing), &mut Silent)
            .unwrap_err();
        assert!(error.contains("bearer token file"));
        assert!(!error.contains("missing-token"));
    }

    #[test]
    fn saving_uses_the_profile_name_erases_keys_closes_setup_and_continues_the_link() {
        let mut panel = Panel::new(&egui::Context::default());
        panel.preview(None);
        panel.access = "synthetic-access".into();
        panel.secret = "synthetic-secret".into();
        panel.keep_link("kept-link".into());
        panel.preview_saved("Test designer");
        assert_eq!(panel.poll().as_deref(), Some("kept-link"));
        assert!(panel.connected());
        assert_eq!(panel.user.as_deref(), Some("Test designer"));
        assert!(panel.access.is_empty());
        assert!(panel.secret.is_empty());
        assert!(!panel.open);
        assert!(panel.saved);
        panel.sender.send(Message::Forgotten(Ok(()))).unwrap();
        panel.poll();
        assert!(!panel.connected());
        assert!(panel.user.is_none());
    }
}

#[cfg(test)]
mod oauth_state_tests {
    use super::*;
    #[test]
    fn browser_sign_in_clears_external_bearer_wording() {
        let mut panel = Panel::blank();
        panel
            .sender
            .send(Message::Stored(Ok((true, true, true))))
            .unwrap();
        panel.poll();
        assert!(panel.external_bearer);
        panel.sender.send(Message::OAuth(Ok(false))).unwrap();
        panel.poll();
        assert!(panel.bearer);
        assert!(!panel.external_bearer);
        panel
            .sender
            .send(Message::Stored(Ok((true, true, false))))
            .unwrap();
        panel.poll();
        assert!(panel.bearer);
        assert!(!panel.external_bearer);
    }

    #[test]
    fn stale_account_lookup_cannot_replace_a_new_connection_or_clear_busy() {
        let mut panel = Panel::blank();
        panel.generation = 2;
        panel.connected = true;
        panel.busy = true;
        panel.user = Some("Current account".into());
        assert!(panel
            .sender
            .send(Message::BackgroundProfile(1, Ok("Earlier account".into())))
            .is_ok());
        let _ = panel.poll();
        assert!(panel.busy);
        assert_eq!(panel.user.as_deref(), Some("Current account"));
        assert!(panel
            .sender
            .send(Message::BackgroundProfile(2, Ok("Updated account".into())))
            .is_ok());
        let _ = panel.poll();
        assert!(panel.busy);
        assert_eq!(panel.user.as_deref(), Some("Updated account"));
        panel.connected = false;
        assert!(panel
            .sender
            .send(Message::BackgroundProfile(
                2,
                Err("Earlier request failed".into())
            ))
            .is_ok());
        let _ = panel.poll();
        assert!(panel.outcome.is_none());
    }
}

/// Isolated account-panel preview: no credential lookup, browser, or worker threads.
#[cfg(feature = "test-support")]
pub struct SignInPreview(Panel);

#[cfg(feature = "test-support")]
impl SignInPreview {
    pub fn language(ctx: &egui::Context, language: &str) {
        ctx.data_mut(|data| data.insert_temp(egui::Id::new("onshape-german"), language == "de"));
    }

    pub fn new(state: &str) -> Result<Self, String> {
        use dutchman::onshape::oauth::{Authorization, FALLBACK_WARNING};
        let mut panel = Panel::blank();
        panel.browser = |_| Ok(());
        panel.open = true;
        match state {
            "disconnected" => {
                panel.outcome = Authorization::with_client(None, [])
                    .err()
                    .map(|why| (false, why.message.into()));
            }
            "waiting" => {
                panel.busy = true;
                panel.oauth_cancel = Some(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(
                    false,
                )));
                panel.oauth_url = "https://oauth.onshape.com/oauth/authorize".into();
            }
            "oob" => {
                let flow = Authorization::with_client(Some("synthetic-client"), [])
                    .map_err(|why| why.message.to_owned())?;
                panel.oauth_url = flow.url.clone();
                panel.oauth_oob = Some(flow);
            }
            "connected" | "file-fallback" => {
                panel.connected = true;
                panel.bearer = true;
                panel.user = Some("Example User".into());
                if state == "file-fallback" {
                    panel.outcome = Some((true, FALLBACK_WARNING.into()));
                }
            }
            _ => return Err("Unknown sign-in preview state".into()),
        }
        Ok(Self(panel))
    }
}

#[cfg(feature = "test-support")]
impl eframe::App for SignInPreview {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ctx, |_| {});
        self.0.window(ctx, 24.0, true);
    }
}

#[cfg(test)]
mod translation_tests {
    #[test]
    fn account_translations_are_complete() {
        // Every literal passed to the panel's localization function must have a translation.
        let source = include_str!("onshape.rs");
        let mut keys = std::collections::BTreeSet::new();
        for (en, de) in super::PANEL_TRANSLATIONS {
            assert!(!en.is_empty() && !de.is_empty());
            assert!(keys.insert(en));
        }
        for call in source.split("panel_text(ctx, \"").skip(1) {
            let english = call.split('"').next().unwrap();
            assert!(
                keys.contains(&english),
                "missing German translation: {english}"
            );
        }
    }
}

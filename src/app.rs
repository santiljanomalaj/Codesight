use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;

use eframe::egui::{self, Color32, CornerRadius, FontId, Frame, Margin, RichText, Stroke};
use egui_phosphor::regular as icon;

use crate::claude;
use crate::highlight;
use crate::markdown;
use crate::openai;
use crate::project::{self, Project};
use crate::prompt::{self, Detail, LANGUAGES};
use crate::provider::{self, ProviderKind};
use crate::stream::{Outcome, StreamEvent};
use crate::theme::{self, Accent, Appearance, Palette, Preset};
use crate::window_frame;

/// Above this size we ask for confirmation before sending (cost, not a hard limit).
const LARGE_INPUT_BYTES: usize = 200_000;

/// Explanations read best at document width, not stretched across a wide screen.
const READING_WIDTH: f32 = 760.0;
const CODE_FONT_SIZE: f32 = 13.5;

/// Re-coloring a big file takes long enough to make typing lag, so above
/// this size the editor shows plain text while typing and colors it again
/// once typing pauses.
const LIVE_HIGHLIGHT_BYTES: usize = 20_000;
const TYPING_PAUSE_SECS: f64 = 0.4;

/// The provider a fresh install starts on: free, and available in most countries.
const DEFAULT_PROVIDER: ProviderKind = ProviderKind::OpenRouter;

// Settings remembered between launches. The "v2." prefix starts everyone on
// the new default provider once, instead of an older saved choice.
const KEY_PROVIDER: &str = "v2.provider";
const KEY_MODEL: &str = "v2.model";
const KEY_BASE_URL: &str = "v2.base_url";
const KEY_REMEMBER: &str = "v2.remember_keys";

fn api_key_storage_key(kind: ProviderKind) -> String {
    format!("v2.api_key.{}", kind.id())
}

/// Work run on the background thread: streams one explanation.
type Job = Box<dyn FnOnce(mpsc::Sender<StreamEvent>, Arc<AtomicBool>, egui::Context) + Send>;

/// The two pages of the Settings window.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SettingsPage {
    Provider,
    Appearance,
}

/// What the left panel shows and the Explain button explains.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Code,
    Project,
}

enum Status {
    Idle,
    Waiting,
    Thinking,
    Writing,
    Finished(String),
    Failed(String),
}

pub struct ExplainerApp {
    tab: Tab,
    project: Option<Project>,
    /// A folder scan running in the background.
    scan_rx: Option<Receiver<Result<Project, String>>>,
    code: String,
    file: Option<PathBuf>,
    language: &'static str,
    detail: Detail,

    explanation: String,
    status: Status,
    notices: Vec<String>,
    /// The model that actually served the last response.
    model: Option<String>,
    rx: Option<Receiver<StreamEvent>>,
    cancel: Arc<AtomicBool>,
    /// When the explanation was last copied, for the "Copied" confirmation.
    copied_at: Option<f64>,
    md_cache: markdown::Cache,
    /// Reasoning text the model shared while thinking (may stay empty).
    thinking: String,
    /// When the current request started, and how long the last one took.
    started_at: f64,
    elapsed_secs: f64,
    /// Where the editor was drawn last frame, for the drop-file overlay.
    editor_rect: Option<egui::Rect>,
    /// Time of the last edit in the editor.
    last_edit: f64,

    show_settings: bool,
    settings_page: SettingsPage,
    appearance: Appearance,
    /// Free OpenRouter models for the picker in Settings, loaded on demand.
    free_models: Option<Result<Vec<String>, String>>,
    free_models_rx: Option<Receiver<Result<Vec<String>, String>>>,
    provider: ProviderKind,
    model_name: String,
    base_url: String,
    api_keys: HashMap<ProviderKind, String>,
    remember_keys: bool,
    show_key: bool,
    confirm_large: bool,
}

impl ExplainerApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::init(&cc.egui_ctx);

        let stored = |key: &str| cc.storage.and_then(|s| s.get_string(key));
        let appearance = Appearance::load(stored);
        theme::set_appearance(&cc.egui_ctx, &appearance);
        let provider = stored(KEY_PROVIDER)
            .and_then(|id| ProviderKind::from_id(&id))
            .unwrap_or(DEFAULT_PROVIDER);
        let model_name = stored(KEY_MODEL)
            .filter(|m| !m.trim().is_empty())
            .unwrap_or_else(|| provider.default_model().to_owned());
        let base_url = stored(KEY_BASE_URL)
            .filter(|u| !u.trim().is_empty())
            .unwrap_or_else(|| provider.default_base_url().to_owned());
        let remember_keys = stored(KEY_REMEMBER).is_none_or(|v| v == "true");
        let api_keys = ProviderKind::ALL
            .into_iter()
            .filter_map(|k| {
                stored(&api_key_storage_key(k))
                    .filter(|key| !key.is_empty())
                    .map(|key| (k, key))
            })
            .collect();

        Self {
            tab: Tab::Code,
            project: None,
            scan_rx: None,
            code: String::new(),
            file: None,
            language: "Auto-detect",
            detail: Detail::Walkthrough,
            explanation: String::new(),
            status: Status::Idle,
            notices: Vec::new(),
            model: None,
            rx: None,
            cancel: Arc::new(AtomicBool::new(false)),
            copied_at: None,
            md_cache: markdown::Cache::default(),
            thinking: String::new(),
            started_at: 0.0,
            elapsed_secs: 0.0,
            editor_rect: None,
            last_edit: f64::NEG_INFINITY,
            show_settings: false,
            settings_page: SettingsPage::Provider,
            appearance,
            free_models: None,
            free_models_rx: None,
            provider,
            model_name,
            base_url,
            api_keys,
            remember_keys,
            show_key: false,
            confirm_large: false,
        }
    }

    fn busy(&self) -> bool {
        self.rx.is_some()
    }

    fn current_key(&self) -> &str {
        self.api_keys
            .get(&self.provider)
            .map(String::as_str)
            .unwrap_or_default()
    }

    fn open_file(&mut self) {
        if let Some(path) = rfd::FileDialog::new().pick_file() {
            match std::fs::read(&path) {
                Ok(bytes) => self.load(Some(path), bytes),
                Err(e) => self.status = Status::Failed(format!("Couldn't read file: {e}")),
            }
        }
    }

    /// Put a file's text in the editor, picking the language from its name.
    fn load(&mut self, path: Option<PathBuf>, bytes: Vec<u8>) {
        match String::from_utf8(bytes) {
            Ok(text) => {
                self.code = text;
                self.language = path
                    .as_deref()
                    .and_then(prompt::language_from_path)
                    .unwrap_or("Auto-detect");
                self.file = path;
                self.confirm_large = false;
                // Show it, even when the file was dropped on the Project view.
                self.tab = Tab::Code;
                if matches!(self.status, Status::Failed(_)) {
                    self.status = Status::Idle;
                }
            }
            Err(_) => {
                self.status =
                    Status::Failed("That file isn't UTF-8 text, so it can't be explained.".into())
            }
        }
    }

    fn pick_folder(&mut self) {
        if let Some(dir) = rfd::FileDialog::new().pick_folder() {
            self.open_folder(dir);
        }
    }

    /// Scan a folder in the background and switch to the Project view.
    fn open_folder(&mut self, dir: PathBuf) {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(project::scan(&dir));
        });
        self.scan_rx = Some(rx);
        self.project = None;
        self.tab = Tab::Project;
    }

    fn poll_scan(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.scan_rx else { return };
        match rx.try_recv() {
            Ok(Ok(project)) => {
                self.project = Some(project);
                self.scan_rx = None;
            }
            Ok(Err(e)) => {
                self.status = Status::Failed(e);
                self.scan_rx = None;
            }
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
            Err(mpsc::TryRecvError::Disconnected) => self.scan_rx = None,
        }
    }

    /// Open one file of the project in the Code view.
    fn open_project_file(&mut self, rel: &str) {
        let Some(project) = &self.project else { return };
        let path = project.root.join(rel);
        match std::fs::read(&path) {
            Ok(bytes) => self.load(Some(path), bytes),
            Err(e) => self.status = Status::Failed(format!("Couldn't read file: {e}")),
        }
    }

    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let Some(file) = ctx.input(|i| i.raw.dropped_files.first().cloned()) else {
            return;
        };
        if self.busy() {
            return;
        }
        if let Some(path) = file.path {
            if path.is_dir() {
                self.open_folder(path);
                return;
            }
            match std::fs::read(&path) {
                Ok(bytes) => self.load(Some(path), bytes),
                Err(e) => self.status = Status::Failed(format!("Couldn't read file: {e}")),
            }
        } else if let Some(bytes) = file.bytes {
            let path = (!file.name.is_empty()).then(|| PathBuf::from(&file.name));
            self.load(path, bytes.to_vec());
        }
    }

    fn start(&mut self, ctx: &egui::Context) {
        let Some((system, user)) = (match self.tab {
            Tab::Code => self.code_request(),
            Tab::Project => self.project_request(),
        }) else {
            return;
        };

        let job: Job = if self.provider == ProviderKind::Claude {
            let credential = match claude::resolve_credential(self.current_key()) {
                Ok(c) => c,
                Err(e) => return self.fail_and_open_settings(e),
            };
            let req = claude::Request {
                credential,
                model: self.model_name.clone(),
                system,
                user,
                effort: self.detail.effort(),
            };
            Box::new(move |tx, cancel, ctx| {
                claude::stream_explanation(req, tx, cancel, || ctx.request_repaint())
            })
        } else {
            let api_key = match provider::resolve_key(self.provider, self.current_key()) {
                Ok(k) => k,
                Err(e) => return self.fail_and_open_settings(e),
            };
            let req = openai::Request {
                base_url: self.base_url.clone(),
                api_key,
                model: self.model_name.clone(),
                system,
                user,
                // Reasoning models can think for minutes; low effort answers far
                // sooner and is plenty for explaining code.
                reasoning_effort: (self.provider == ProviderKind::OpenRouter).then_some("low"),
                // Projects get more room: their explanations cover more ground.
                max_tokens: Some(
                    self.detail.max_output_tokens()
                        + if self.tab == Tab::Project { 4_000 } else { 0 },
                ),
            };
            Box::new(move |tx, cancel, ctx| {
                openai::stream_explanation(req, tx, cancel, || ctx.request_repaint())
            })
        };

        self.explanation.clear();
        self.thinking.clear();
        self.started_at = ctx.input(|i| i.time);
        self.notices.clear();
        self.model = None;
        self.status = Status::Waiting;
        self.cancel = Arc::new(AtomicBool::new(false));

        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        let cancel = self.cancel.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || job(tx, cancel, ctx));
    }

    /// System prompt and message for the code in the editor.
    fn code_request(&mut self) -> Option<(String, String)> {
        if self.code.trim().is_empty() {
            self.status = Status::Failed("Paste some code or open a file first.".into());
            return None;
        }
        if self.code.len() > LARGE_INPUT_BYTES && !self.confirm_large {
            self.confirm_large = true;
            return None;
        }
        self.confirm_large = false;
        let file_name = self
            .file
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned());
        Some((
            prompt::SYSTEM_PROMPT.to_owned(),
            prompt::user_message(&self.code, self.language, file_name.as_deref(), self.detail),
        ))
    }

    /// System prompt and message for the ticked files of the open project.
    fn project_request(&mut self) -> Option<(String, String)> {
        let Some(project) = &self.project else {
            self.status = Status::Failed("Open a folder first.".into());
            return None;
        };
        if project.included_count() == 0 {
            self.status = Status::Failed("Tick at least one file to explain.".into());
            return None;
        }
        Some((
            prompt::PROJECT_SYSTEM_PROMPT.to_owned(),
            prompt::project_message(&project.build_digest(), self.detail),
        ))
    }

    /// Stop the current request right away. The worker only notices the
    /// cancel flag when the next line arrives, which can take minutes while
    /// connecting or while a local model works, so stop listening to it now
    /// instead of waiting; it exits on its own later.
    fn stop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        if self.rx.take().is_some() {
            self.status = Status::Finished("Stopped".into());
        }
    }

    fn fail_and_open_settings(&mut self, message: String) {
        self.status = Status::Failed(message);
        self.show_settings = true;
    }

    fn set_provider(&mut self, kind: ProviderKind) {
        if kind == self.provider {
            return;
        }
        self.provider = kind;
        self.model_name = kind.default_model().to_owned();
        self.base_url = kind.default_base_url().to_owned();
        self.show_key = false;
    }

    fn poll(&mut self) {
        let Some(rx) = &self.rx else { return };
        let mut finished = false;
        while let Ok(ev) = rx.try_recv() {
            match ev {
                StreamEvent::Model(m) => self.model = Some(m),
                StreamEvent::Thinking(t) => {
                    self.thinking.push_str(&t);
                    if self.explanation.is_empty() {
                        self.status = Status::Thinking;
                    }
                }
                StreamEvent::Text(t) => {
                    self.status = Status::Writing;
                    self.explanation.push_str(&t);
                }
                StreamEvent::FellBack { from, to } => self.notices.push(format!(
                    "{from} declined this request, so {to} continued the explanation."
                )),
                StreamEvent::Done(outcome) => {
                    finished = true;
                    self.status = match outcome {
                        Outcome::Complete {
                            output_tokens: Some(n),
                        } => Status::Finished(format!(
                            "Done in {} · {n} output tokens",
                            format_secs(self.elapsed_secs)
                        )),
                        Outcome::Complete {
                            output_tokens: None,
                        } => {
                            Status::Finished(format!("Done in {}", format_secs(self.elapsed_secs)))
                        }
                        Outcome::Cancelled => Status::Finished("Stopped".into()),
                        Outcome::Truncated => Status::Failed(
                            "The answer reached the length limit and stopped early, so it is \
                             incomplete. Reasoning models count their hidden thinking toward \
                             that limit. Try again, choose the Overview level, or pick another \
                             model in Settings."
                                .into(),
                        ),
                        Outcome::Refused { category } => {
                            if !self.explanation.is_empty() {
                                self.notices.push(
                                    "The partial text above was cut off by a refusal and may \
                                     be incomplete."
                                        .into(),
                                );
                            }
                            Status::Failed(match category {
                                Some(c) => format!("The model declined this request ({c})."),
                                None => "The model declined this request.".into(),
                            })
                        }
                        Outcome::Other(r) => Status::Finished(format!("Stopped: {r}")),
                    };
                }
                StreamEvent::Error(e) => {
                    finished = true;
                    self.status = Status::Failed(e);
                }
            }
        }
        if finished {
            self.rx = None;
        }
    }

    // ── Layout ───────────────────────────────────────────────────────────

    fn header(&mut self, ui: &mut egui::Ui, p: &Palette) {
        if window_frame::ENABLED {
            // The whole header (including its padding) moves the window.
            window_frame::title_bar_drag(ui, ui.max_rect().expand2(egui::vec2(16.0, 10.0)));
        }
        ui.horizontal(|ui| {
            Frame::new()
                .fill(p.accent)
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin::symmetric(6, 3))
                .show(ui, |ui| {
                    ui.label(RichText::new(icon::CODE).size(16.0).color(p.on_accent));
                });
            ui.label(
                RichText::new("Codesight")
                    .font(FontId::new(16.0, theme::bold()))
                    .color(p.text),
            );
            ui.label(RichText::new("Understand any source file").color(p.text_weak));

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if window_frame::ENABLED {
                    window_frame::window_controls(ui, p);
                    ui.separator();
                }
                let dark = ui.visuals().dark_mode;
                let (glyph, tip) = if dark {
                    (icon::SUN, "Switch to light theme")
                } else {
                    (icon::MOON, "Switch to dark theme")
                };
                if icon_button(ui, p, glyph, tip).clicked() {
                    self.appearance.mode = if dark {
                        egui::ThemePreference::Light
                    } else {
                        egui::ThemePreference::Dark
                    };
                    theme::set_appearance(ui.ctx(), &self.appearance);
                }
                if ui.button(format!("{}  Settings", icon::GEAR_SIX)).clicked() {
                    self.show_settings = !self.show_settings;
                }
                let chip = format!(
                    "{}  {}  ·  {}",
                    icon::CPU,
                    short_label(self.provider),
                    self.model_name
                );
                if ui
                    .add(
                        egui::Button::new(RichText::new(chip).small().color(p.text_weak))
                            .fill(p.surface_alt)
                            .stroke(Stroke::new(1.0_f32, p.border))
                            .corner_radius(CornerRadius::same(12)),
                    )
                    .on_hover_text("AI provider and model. Click to change.")
                    .clicked()
                {
                    self.show_settings = true;
                }
            });
        });
    }

    fn status_bar(&self, ui: &mut egui::Ui, p: &Palette) {
        let secs = format_secs(self.elapsed_secs);
        let (text, dot) = match &self.status {
            Status::Idle => ("Ready".to_owned(), p.text_weak),
            Status::Waiting => (format!("Connecting… {secs}"), p.accent),
            Status::Thinking => (format!("Thinking… {secs}"), p.accent),
            Status::Writing => (format!("Writing… {secs}"), p.accent),
            Status::Finished(s) => (s.clone(), p.success),
            Status::Failed(_) => ("Error".to_owned(), p.danger),
        };
        ui.horizontal(|ui| {
            status_dot(ui, dot);
            ui.label(RichText::new(text).small().color(p.text));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if let Some(m) = &self.model {
                    ui.label(
                        RichText::new(format!("Answered by {m}"))
                            .small()
                            .color(p.text_weak),
                    );
                }
            });
        });
    }

    fn input_panel(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, p: &Palette) {
        // Title row: Code / Project switch, then that view's actions.
        ui.horizontal(|ui| {
            segmented(
                ui,
                p,
                &mut self.tab,
                &[
                    (
                        Tab::Code,
                        format!("{}  Code", icon::CODE),
                        "Explain one file or snippet",
                    ),
                    (
                        Tab::Project,
                        format!("{}  Project", icon::FOLDER),
                        "Explain a whole folder",
                    ),
                ],
            );
            if self.tab == Tab::Project {
                self.project_actions(ui, p);
                return;
            }
            if let Some(name) = self.file.as_ref().and_then(|f| f.file_name()) {
                ui.label(
                    RichText::new(name.to_string_lossy())
                        .small()
                        .color(p.text_weak),
                );
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add_enabled(
                        !self.busy() && !self.code.is_empty(),
                        egui::Button::new(format!("{}  Clear", icon::TRASH)),
                    )
                    .clicked()
                {
                    self.code.clear();
                    self.file = None;
                    self.language = "Auto-detect";
                    self.confirm_large = false;
                }
                if ui
                    .add_enabled(
                        !self.busy(),
                        egui::Button::new(format!("{}  Open file…", icon::FOLDER_OPEN)),
                    )
                    .on_hover_text("Or drop a file onto the editor")
                    .clicked()
                {
                    self.open_file();
                }
            });
        });

        // Options row.
        ui.horizontal_wrapped(|ui| {
            if self.tab == Tab::Code {
                ui.label(RichText::new("Language").color(p.text_weak));
                egui::ComboBox::from_id_salt("language")
                    .selected_text(self.language)
                    .width(140.0)
                    .show_ui(ui, |ui| {
                        for &lang in LANGUAGES {
                            ui.selectable_value(&mut self.language, lang, lang);
                        }
                    });
                ui.add_space(8.0);
            }
            ui.label(RichText::new("Detail").color(p.text_weak));
            let details: Vec<_> = Detail::ALL
                .iter()
                .map(|&d| (d, d.label().to_owned(), d.hint()))
                .collect();
            segmented(ui, p, &mut self.detail, &details);
        });
        ui.add_space(4.0);

        // Editor fills the space left above the action row.
        let warning_h = if self.confirm_large { 52.0 } else { 0.0 };
        let editor_h = (ui.available_height() - 52.0 - warning_h).max(120.0);
        if self.tab == Tab::Code {
            self.code_editor(ui, p, editor_h);
        } else {
            self.project_body(ui, p, editor_h);
        }

        if self.confirm_large && self.tab == Tab::Code {
            ui.add_space(4.0);
            callout(
                ui,
                p.warning,
                icon::WARNING,
                &format!(
                    "This input is {} KB, so explaining it will use a lot of tokens. \
                     Press Explain again to continue.",
                    self.code.len() / 1024
                ),
            );
        }

        // Action row.
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if self.busy() {
                if ui
                    .add(
                        egui::Button::new(format!("{}  Stop", icon::STOP))
                            .min_size(egui::vec2(110.0, 32.0)),
                    )
                    .clicked()
                {
                    self.stop();
                }
                ui.spinner();
            } else if primary_button(
                ui,
                p,
                &format!(
                    "{}  {}",
                    icon::SPARKLE,
                    if self.tab == Tab::Code {
                        "Explain code"
                    } else {
                        "Explain project"
                    }
                ),
            )
            .on_hover_text("Ctrl+Enter")
            .clicked()
            {
                self.start(ctx);
            }
            ui.label(RichText::new("Ctrl+Enter").small().color(p.text_weak));
            ui.with_layout(
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| match (self.tab, &self.project) {
                    (Tab::Code, _) => {
                        let lines = self.code.lines().count();
                        let chars = self.code.chars().count();
                        ui.label(
                            RichText::new(format!("{lines} lines · {chars} characters"))
                                .small()
                                .color(p.text_weak),
                        );
                    }
                    (Tab::Project, Some(project)) => {
                        let tokens = project.estimated_tokens();
                        let text = format!(
                            "{} files · about {} tokens",
                            project.included_count(),
                            format_count(tokens)
                        );
                        let color = if project.over_budget() {
                            p.warning
                        } else {
                            p.text_weak
                        };
                        let label = ui.label(RichText::new(text).small().color(color));
                        if project.over_budget() {
                            label.on_hover_text(
                                "More than fits in one request: the most important files are \
                                 sent in full, the rest as their first lines or not at all.",
                            );
                        }
                    }
                    (Tab::Project, None) => {}
                },
            );
        });
    }

    /// The code editor with line numbers and syntax colors.
    fn code_editor(&mut self, ui: &mut egui::Ui, p: &Palette, editor_h: f32) {
        let ext = self
            .file
            .as_ref()
            .and_then(|f| f.extension())
            .and_then(|e| e.to_str());
        let now = ui.input(|i| i.time);
        let typing_big_file =
            self.code.len() > LIVE_HIGHLIGHT_BYTES && now - self.last_edit < TYPING_PAUSE_SECS;
        let token = if typing_big_file {
            String::new() // plain text until typing pauses
        } else {
            highlight::editor_token(ext, self.language, &self.code)
        };
        let font = FontId::monospace(CODE_FONT_SIZE);
        let line_count = self.code.lines().count().max(1) + usize::from(self.code.ends_with('\n'));

        let editor = Frame::new()
            .fill(p.editor)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin {
                left: 0,
                right: 6,
                top: 10,
                bottom: 6,
            })
            .show(ui, |ui| {
                ui.set_height(editor_h - 16.0);
                egui::ScrollArea::vertical()
                    .id_salt("code_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            line_numbers(ui, p, &font, line_count);
                            ui.add_space(12.0);
                            let min_h = ui.available_height().max(editor_h - 24.0);
                            egui::ScrollArea::horizontal()
                                .id_salt("code_hscroll")
                                .auto_shrink([false, true])
                                .show(ui, |ui| {
                                    let mut layouter =
                                        |ui: &egui::Ui, text: &str, _wrap_width: f32| {
                                            let job =
                                                highlight::highlight(ui.ctx(), text, &token, &font);
                                            ui.fonts(|f| f.layout_job(job))
                                        };
                                    let edit = ui.add(
                                        egui::TextEdit::multiline(&mut self.code)
                                            .code_editor()
                                            .frame(false)
                                            .margin(Margin::ZERO)
                                            .hint_text("Paste code here, or open or drop a file…")
                                            .desired_width(f32::INFINITY)
                                            .min_size(egui::vec2(ui.available_width(), min_h))
                                            .layouter(&mut layouter),
                                    );
                                    if edit.changed() {
                                        self.last_edit = now;
                                        // The size warning was about the old text.
                                        self.confirm_large = false;
                                        if self.code.len() > LIVE_HIGHLIGHT_BYTES {
                                            ui.ctx().request_repaint_after(
                                                std::time::Duration::from_secs_f64(
                                                    TYPING_PAUSE_SECS + 0.05,
                                                ),
                                            );
                                        }
                                    }
                                });
                        });
                    });
            });
        self.editor_rect = Some(editor.response.rect);
    }

    /// Open folder / Close buttons and the folder name, for the Project view.
    fn project_actions(&mut self, ui: &mut egui::Ui, p: &Palette) {
        if let Some(project) = &self.project {
            ui.label(RichText::new(&project.name).small().color(p.text_weak))
                .on_hover_text(project.root.display().to_string());
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let has_project = self.project.is_some();
            if ui
                .add_enabled(
                    !self.busy() && has_project,
                    egui::Button::new(format!("{}  Close", icon::X)),
                )
                .clicked()
            {
                self.project = None;
            }
            if ui
                .add_enabled(
                    !self.busy() && self.scan_rx.is_none(),
                    egui::Button::new(format!("{}  Open folder…", icon::FOLDER_OPEN)),
                )
                .on_hover_text("Or drop a folder onto this panel")
                .clicked()
            {
                self.pick_folder();
            }
        });
    }

    /// The Project view: file tree with checkboxes, or a prompt to open a folder.
    fn project_body(&mut self, ui: &mut egui::Ui, p: &Palette, height: f32) {
        let mut open_file = None;
        let mut pick = false;
        let scanning = self.scan_rx.is_some();
        let frame = Frame::new()
            .fill(p.editor)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_height(height - 20.0);
                ui.set_width(ui.available_width());
                if scanning {
                    ui.vertical_centered(|ui| {
                        ui.add_space(ui.available_height() * 0.35);
                        ui.spinner();
                        ui.label(RichText::new("Scanning folder…").color(p.text_weak));
                    });
                    return;
                }
                let Some(project) = &mut self.project else {
                    pick = project_empty_state(ui, p);
                    return;
                };
                egui::ScrollArea::vertical()
                    .id_salt("project_tree")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        open_file = project.tree_ui(ui, p);
                        ui.add_space(8.0);
                        let mut notes = vec![
                            "Build output, dependencies and .gitignore'd files are skipped."
                                .to_owned(),
                        ];
                        if project.skipped > 0 {
                            notes.push(format!(
                                "{} binary or very large files are not listed.",
                                project.skipped
                            ));
                        }
                        if project.hit_limit {
                            notes.push(
                                "This folder is very large; only the first 3,000 files are listed."
                                    .to_owned(),
                            );
                        }
                        for n in notes {
                            ui.label(RichText::new(n).small().color(p.text_weak));
                        }
                    });
            });
        self.editor_rect = Some(frame.response.rect);
        if let Some(project) = &self.project {
            if project.has_secret_included() {
                callout(
                    ui,
                    p.warning,
                    icon::WARNING,
                    "A ticked file may contain passwords or keys. It will be sent to the AI \
                     service if you explain the project.",
                );
            }
        }
        if pick {
            self.pick_folder();
        }
        if let Some(rel) = open_file {
            self.open_project_file(&rel);
        }
    }

    fn output_panel(&mut self, ui: &mut egui::Ui, p: &Palette) {
        ui.horizontal(|ui| {
            section_title(ui, p, "Explanation");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let now = ui.input(|i| i.time);
                let copied = self.copied_at.is_some_and(|t| now - t < 1.5);
                let label = if copied {
                    format!("{}  Copied", icon::CHECK)
                } else {
                    format!("{}  Copy", icon::COPY)
                };
                if ui
                    .add_enabled(!self.explanation.is_empty(), egui::Button::new(label))
                    .on_hover_text("Copy the explanation as Markdown")
                    .clicked()
                {
                    ui.ctx().copy_text(self.explanation.clone());
                    self.copied_at = Some(now);
                }
                if copied {
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(250));
                }
            });
        });

        if let Status::Failed(msg) = &self.status {
            callout(ui, p.danger, icon::WARNING_CIRCLE, msg);
        }
        for n in &self.notices {
            callout(ui, p.warning, icon::WARNING, n);
        }

        let card = Frame::new()
            .fill(p.surface)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::symmetric(8, 8))
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("explanation_scroll")
                    .auto_shrink([false, false])
                    .stick_to_bottom(self.busy())
                    .show(ui, |ui| {
                        if self.explanation.is_empty() {
                            self.empty_state(ui, p);
                            return;
                        }
                        // Centered column at a comfortable reading width.
                        let avail = ui.available_width();
                        let width = (avail - 40.0).clamp(200.0, READING_WIDTH);
                        ui.horizontal_top(|ui| {
                            ui.add_space(((avail - width) / 2.0).max(0.0));
                            ui.vertical(|ui| {
                                ui.set_width(width);
                                ui.add_space(14.0);
                                markdown::show(ui, &mut self.md_cache, &self.explanation, p);
                                ui.add_space(24.0);
                            });
                        });
                    });
            });

        if self.busy() {
            progress_line(ui, card.response.rect, p);
        }
    }

    /// Shown before the first words of the answer arrive: a timer, and the
    /// model's reasoning as it streams in, when the provider shares it.
    fn waiting_view(&self, ui: &mut egui::Ui, p: &Palette) {
        ui.spinner();
        ui.add_space(6.0);
        let msg = match self.status {
            Status::Thinking => "The model is thinking",
            _ => "Waiting for the model",
        };
        ui.label(
            RichText::new(format!("{msg} · {}", format_secs(self.elapsed_secs))).color(p.text_weak),
        );
        let tail = last_lines(&self.thinking, 8);
        if tail.trim().is_empty() {
            return;
        }
        ui.add_space(14.0);
        let width = (ui.available_width() - 40.0).clamp(200.0, 620.0);
        ui.allocate_ui_with_layout(
            egui::vec2(width, 0.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                Frame::new()
                    .fill(p.surface_alt.gamma_multiply(0.6))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::symmetric(14, 10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            RichText::new(format!("{}  Reasoning", icon::BRAIN))
                                .small()
                                .color(p.text_weak),
                        );
                        ui.add(
                            egui::Label::new(
                                RichText::new(tail)
                                    .italics()
                                    .size(13.0)
                                    .color(p.text_weak.gamma_multiply(0.85)),
                            )
                            .wrap(),
                        );
                    });
            },
        );
    }

    fn empty_state(&self, ui: &mut egui::Ui, p: &Palette) {
        ui.vertical_centered(|ui| {
            ui.add_space((ui.available_height() * 0.28).max(24.0));
            if self.busy() {
                self.waiting_view(ui, p);
                return;
            }
            ui.label(
                RichText::new(icon::FILE_CODE)
                    .size(44.0)
                    .color(p.text_weak.gamma_multiply(0.6)),
            );
            ui.add_space(6.0);
            ui.label(
                RichText::new("No explanation yet")
                    .font(FontId::new(16.0, theme::bold()))
                    .color(p.text_strong),
            );
            ui.add_space(10.0);
            // The steps share one left edge, so their icons line up.
            ui.allocate_ui_with_layout(
                egui::vec2(300.0, 90.0),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    let steps = match self.tab {
                        Tab::Code => [
                            (icon::FOLDER_OPEN, "Paste code, or open or drop a file"),
                            (icon::TEXT_ALIGN_LEFT, "Choose how detailed it should be"),
                            (icon::SPARKLE, "Press Explain code, or Ctrl+Enter"),
                        ],
                        Tab::Project => [
                            (icon::FOLDER_OPEN, "Open a project folder"),
                            (icon::CHECK_SQUARE, "Untick files you don't want sent"),
                            (icon::SPARKLE, "Press Explain project, or Ctrl+Enter"),
                        ],
                    };
                    for (glyph, step) in steps {
                        ui.label(RichText::new(format!("{glyph}   {step}")).color(p.text_weak));
                    }
                },
            );
        });
    }

    fn settings_window(&mut self, ctx: &egui::Context, p: &Palette) {
        let mut open = self.show_settings;
        let mut close = false;
        egui::Window::new("Settings")
            .open(&mut open)
            .resizable(false)
            .collapsible(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .fixed_size([440.0, 0.0])
            .show(ctx, |ui| {
                segmented(
                    ui,
                    p,
                    &mut self.settings_page,
                    &[
                        (
                            SettingsPage::Provider,
                            format!("{}  AI provider", icon::CPU),
                            "Which AI service explains your code",
                        ),
                        (
                            SettingsPage::Appearance,
                            format!("{}  Appearance", icon::PALETTE),
                            "Colors, theme and text size",
                        ),
                    ],
                );
                ui.add_space(10.0);
                if self.settings_page == SettingsPage::Appearance {
                    self.appearance_ui(ui, p);
                } else {
                    section_title(ui, p, "AI provider");
                    egui::Grid::new("provider_grid")
                        .num_columns(2)
                        .spacing([12.0, 8.0])
                        .show(ui, |ui| {
                            ui.label(RichText::new("Provider").color(p.text_weak));
                            let mut chosen = self.provider;
                            egui::ComboBox::from_id_salt("provider")
                                .selected_text(chosen.label())
                                .width(300.0)
                                .show_ui(ui, |ui| {
                                    for kind in ProviderKind::ALL {
                                        ui.selectable_value(&mut chosen, kind, kind.label());
                                    }
                                });
                            self.set_provider(chosen);
                            ui.end_row();

                            ui.label(RichText::new("Model").color(p.text_weak));
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.model_name)
                                        .margin(Margin::symmetric(8, 6))
                                        .desired_width(236.0),
                                );
                                if ui
                                    .button(format!("{}  Reset", icon::ARROW_COUNTER_CLOCKWISE))
                                    .on_hover_text(format!(
                                        "Use the default: {}",
                                        self.provider.default_model()
                                    ))
                                    .clicked()
                                {
                                    self.model_name = self.provider.default_model().to_owned();
                                }
                            });
                            ui.end_row();

                            if self.provider == ProviderKind::OpenRouter {
                                ui.label("");
                                self.free_model_picker(ui, p);
                                ui.end_row();
                            }

                            if self.provider.base_url_editable() {
                                ui.label(RichText::new("Base URL").color(p.text_weak));
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.base_url)
                                        .margin(Margin::symmetric(8, 6))
                                        .hint_text("https://…/v1")
                                        .desired_width(300.0),
                                );
                                ui.end_row();
                            }
                        });

                    ui.add_space(10.0);
                    ui.separator();
                    ui.add_space(6.0);

                    section_title(ui, p, "API key");
                    if self.provider != ProviderKind::Ollama {
                        let provider = self.provider;
                        let key = self.api_keys.entry(provider).or_default();
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(key)
                                    .margin(Margin::symmetric(8, 6))
                                    .password(!self.show_key)
                                    .hint_text("Paste your key")
                                    .desired_width(300.0),
                            );
                            let label = if self.show_key {
                                format!("{}  Hide", icon::EYE_SLASH)
                            } else {
                                format!("{}  Show", icon::EYE)
                            };
                            if ui.button(label).clicked() {
                                self.show_key = !self.show_key;
                            }
                        });
                        ui.checkbox(&mut self.remember_keys, "Remember keys on this computer")
                            .on_hover_text(
                                "Saved unencrypted in this app's settings file in your user \
                                 folder. Turn off to keep keys for this session only.",
                            );
                    }
                    let (hint, url) = self.provider.signup();
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(hint).small().color(p.text_weak));
                        if !url.is_empty() {
                            ui.hyperlink(url);
                        }
                    });
                    ui.label(RichText::new(self.key_source()).small().color(p.text_weak));
                }
                ui.add_space(10.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if primary_button(ui, p, &format!("{}  Done", icon::CHECK)).clicked() {
                        close = true;
                    }
                });
            });
        self.show_settings = open && !close;
    }

    /// A list of OpenRouter's current free models, fetched the first time
    /// Settings shows it. Picking one fills in the Model field.
    fn free_model_picker(&mut self, ui: &mut egui::Ui, p: &Palette) {
        if let Some(rx) = &self.free_models_rx {
            if let Ok(result) = rx.try_recv() {
                self.free_models = Some(result);
                self.free_models_rx = None;
            }
        }
        if self.free_models.is_none() && self.free_models_rx.is_none() {
            let (tx, rx) = mpsc::channel();
            let ctx = ui.ctx().clone();
            std::thread::spawn(move || {
                let _ = tx.send(openai::openrouter_free_models());
                ctx.request_repaint();
            });
            self.free_models_rx = Some(rx);
        }
        ui.vertical(|ui| {
            match &self.free_models {
                None => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(RichText::new("Loading free models…").small().color(p.text_weak));
                    });
                }
                Some(Err(e)) => {
                    ui.label(RichText::new(e).small().color(p.warning));
                }
                Some(Ok(models)) => {
                    let models = models.clone();
                    egui::ComboBox::from_id_salt("free_models")
                        .selected_text(format!("{}  Choose a free model", icon::LIGHTNING))
                        .width(300.0)
                        .height(360.0)
                        .show_ui(ui, |ui| {
                            for id in &models {
                                let label = if id == "openrouter/free" {
                                    format!("{id}  (automatic)")
                                } else {
                                    id.clone()
                                };
                                ui.selectable_value(&mut self.model_name, id.clone(), label);
                            }
                        });
                }
            }
            ui.label(
                RichText::new(
                    "Smaller models answer faster. \"openrouter/free\" picks any free model, sometimes a very large, slow one.",
                )
                .small()
                .color(p.text_weak),
            );
        });
    }

    /// Settings page for colors, theme, text size and code colors.
    fn appearance_ui(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let before = self.appearance;
        let dark = ui.visuals().dark_mode;
        let a = &mut self.appearance;

        section_title(ui, p, "Mode");
        segmented(
            ui,
            p,
            &mut a.mode,
            &[
                (
                    egui::ThemePreference::System,
                    format!("{}  System", icon::MONITOR),
                    "Follow your computer's light or dark setting",
                ),
                (
                    egui::ThemePreference::Light,
                    format!("{}  Light", icon::SUN),
                    "Always light",
                ),
                (
                    egui::ThemePreference::Dark,
                    format!("{}  Dark", icon::MOON),
                    "Always dark",
                ),
            ],
        );

        ui.add_space(10.0);
        section_title(ui, p, "Theme");
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
            for preset in Preset::ALL {
                if theme_card(
                    ui,
                    p,
                    preset,
                    a.accent.color(dark),
                    dark,
                    a.preset == preset,
                )
                .clicked()
                {
                    a.preset = preset;
                }
            }
        });

        ui.add_space(10.0);
        section_title(ui, p, "Accent color");
        ui.horizontal_wrapped(|ui| {
            for accent in Accent::PRESETS {
                let selected = a.accent == accent;
                if color_dot(ui, p, accent.color(dark), selected)
                    .on_hover_text(accent.label())
                    .clicked()
                {
                    a.accent = accent;
                }
            }
            ui.add_space(6.0);
            let mut custom = a.accent.color(dark);
            if ui
                .color_edit_button_srgba(&mut custom)
                .on_hover_text("Pick any color")
                .changed()
            {
                a.accent = Accent::Custom(custom);
            }
            let label = if matches!(a.accent, Accent::Custom(_)) {
                "Custom"
            } else {
                "Custom…"
            };
            ui.label(RichText::new(label).small().color(p.text_weak));
        });

        ui.add_space(10.0);
        section_title(ui, p, "Text size");
        let scales: Vec<_> = theme::TEXT_SCALES
            .iter()
            .map(|&(v, name)| (v, name.to_owned(), "Scales the whole window"))
            .collect();
        segmented(ui, p, &mut a.text_scale, &scales);

        ui.add_space(10.0);
        section_title(ui, p, "Code colors");
        egui::Grid::new("code_colors")
            .num_columns(2)
            .spacing([12.0, 8.0])
            .show(ui, |ui| {
                for (label, list, value) in [
                    ("Dark mode", theme::CODE_THEMES_DARK, &mut a.code_dark),
                    ("Light mode", theme::CODE_THEMES_LIGHT, &mut a.code_light),
                ] {
                    ui.label(RichText::new(label).color(p.text_weak));
                    let shown = list
                        .iter()
                        .find(|(k, _)| k == value)
                        .map_or("", |(_, name)| *name);
                    egui::ComboBox::from_id_salt(label)
                        .selected_text(shown)
                        .width(160.0)
                        .show_ui(ui, |ui| {
                            for &(key, name) in list {
                                ui.selectable_value(value, key, name);
                            }
                        });
                    ui.end_row();
                }
            });

        ui.add_space(8.0);
        if ui
            .button(format!(
                "{}  Reset to defaults",
                icon::ARROW_COUNTER_CLOCKWISE
            ))
            .clicked()
        {
            *a = Appearance::default();
        }

        if self.appearance != before {
            theme::set_appearance(ui.ctx(), &self.appearance);
        }
    }

    /// Describes which credential the next request will use.
    fn key_source(&self) -> String {
        if self.provider == ProviderKind::Ollama {
            return "Ollama runs on this computer and needs no key.".into();
        }
        if !self.current_key().trim().is_empty() {
            return if self.remember_keys {
                "Using the key above. It will be remembered.".into()
            } else {
                "Using the key above, for this session only.".into()
            };
        }
        let env = self
            .provider
            .env_var()
            .filter(|v| std::env::var(v).is_ok_and(|k| !k.trim().is_empty()));
        match (env, self.provider) {
            (Some(var), _) => format!("Using the key from the {var} environment variable."),
            (None, ProviderKind::Claude) => {
                "No key entered or in ANTHROPIC_API_KEY; will try `ant auth login`.".into()
            }
            (None, ProviderKind::Custom) => "No key set; requests are sent without one.".into(),
            (None, kind) => format!(
                "No key yet. Paste one above, or set {}.",
                kind.env_var().unwrap_or_default()
            ),
        }
    }
}

impl eframe::App for ExplainerApp {
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        self.appearance.save(|k, v| storage.set_string(k, v));
        storage.set_string(KEY_PROVIDER, self.provider.id().to_owned());
        storage.set_string(KEY_MODEL, self.model_name.clone());
        storage.set_string(KEY_BASE_URL, self.base_url.clone());
        storage.set_string(KEY_REMEMBER, self.remember_keys.to_string());
        for kind in ProviderKind::ALL {
            // Writing an empty value also clears keys saved earlier.
            let value = match (self.remember_keys, self.api_keys.get(&kind)) {
                (true, Some(k)) => k.trim().to_owned(),
                _ => String::new(),
            };
            storage.set_string(&api_key_storage_key(kind), value);
        }
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll();
        let p = theme::palette(ctx);
        if window_frame::ENABLED {
            window_frame::edges(ctx, &p);
        }

        if !self.busy() && ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Enter)) {
            self.start(ctx);
        }
        self.handle_dropped_files(ctx);
        self.poll_scan(ctx);
        if self.busy() {
            // Keeps the progress line moving between streamed chunks.
            // 20 redraws a second is smooth enough for the progress line and
            // timer, and much lighter than 60 when drawing on the CPU (WSL).
            self.elapsed_secs = ctx.input(|i| i.time) - self.started_at;
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }

        egui::TopBottomPanel::top("header")
            .frame(
                Frame::new()
                    .fill(p.surface)
                    .inner_margin(Margin::symmetric(16, 10)),
            )
            .show(ctx, |ui| self.header(ui, &p));

        egui::TopBottomPanel::bottom("status")
            .frame(
                Frame::new()
                    .fill(p.surface)
                    .inner_margin(Margin::symmetric(16, 5)),
            )
            .show(ctx, |ui| self.status_bar(ui, &p));

        egui::SidePanel::left("source")
            .resizable(true)
            .default_width(ctx.screen_rect().width() * 0.5)
            .min_width(320.0)
            .frame(Frame::new().fill(p.bg).inner_margin(Margin::same(16)))
            .show(ctx, |ui| self.input_panel(ui, ctx, &p));

        egui::CentralPanel::default()
            .frame(Frame::new().fill(p.bg).inner_margin(Margin::same(16)))
            .show(ctx, |ui| self.output_panel(ui, &p));

        self.settings_window(ctx, &p);
        self.drop_overlay(ctx, &p);
    }
}

impl ExplainerApp {
    /// Highlights the editor while a file is dragged over the window.
    fn drop_overlay(&self, ctx: &egui::Context, p: &Palette) {
        let hovering = ctx.input(|i| !i.raw.hovered_files.is_empty());
        let (true, Some(rect)) = (hovering && !self.busy(), self.editor_rect) else {
            return;
        };
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::new("drop_overlay"),
        ));
        painter.rect_filled(rect, 8.0, p.editor.gamma_multiply(0.92));
        painter.rect_stroke(
            rect.shrink(1.0),
            8.0,
            Stroke::new(2.0_f32, p.accent),
            egui::StrokeKind::Inside,
        );
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            format!("{}   Drop a file or folder to open it", icon::FILE_ARROW_UP),
            FontId::new(16.0, theme::bold()),
            p.accent,
        );
    }
}

// ── Small widgets ────────────────────────────────────────────────────────

fn short_label(kind: ProviderKind) -> &'static str {
    match kind {
        ProviderKind::Claude => "Claude",
        ProviderKind::Gemini => "Gemini",
        ProviderKind::Groq => "Groq",
        ProviderKind::OpenRouter => "OpenRouter",
        ProviderKind::Ollama => "Ollama",
        ProviderKind::Custom => "Custom",
    }
}

fn section_title(ui: &mut egui::Ui, p: &Palette, text: &str) {
    ui.label(
        RichText::new(text)
            .font(FontId::new(14.5, theme::bold()))
            .color(p.text),
    );
}

fn status_dot(ui: &mut egui::Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
    ui.painter().circle_filled(rect.center(), 4.0, color);
}

/// A filled accent button for the main action on screen.
fn primary_button(ui: &mut egui::Ui, p: &Palette, text: &str) -> egui::Response {
    ui.scope(|ui| {
        let w = &mut ui.visuals_mut().widgets;
        for (state, fill) in [
            (&mut w.inactive, p.accent),
            (&mut w.hovered, p.accent_hover),
            (&mut w.active, p.accent_hover),
        ] {
            state.weak_bg_fill = fill;
            state.bg_stroke = Stroke::NONE;
            state.fg_stroke = Stroke::new(1.0_f32, p.on_accent);
        }
        ui.add(
            egui::Button::new(RichText::new(text).font(FontId::new(14.0, theme::bold())))
                .min_size(egui::vec2(120.0, 32.0)),
        )
    })
    .inner
}

/// Tinted message box for errors and warnings.
fn callout(ui: &mut egui::Ui, color: Color32, glyph: &str, text: &str) {
    Frame::new()
        .fill(color.gamma_multiply(0.10))
        .stroke(Stroke::new(1.0_f32, color.gamma_multiply(0.5)))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                ui.label(RichText::new(glyph).size(15.0).color(color));
                ui.add(egui::Label::new(RichText::new(text).color(color)).wrap());
            });
        });
}

/// A clickable miniature of a theme: its background, a card, text lines and
/// the accent color, outlined when selected.
fn theme_card(
    ui: &mut egui::Ui,
    p: &Palette,
    preset: Preset,
    accent: Color32,
    dark: bool,
    selected: bool,
) -> egui::Response {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        let (rect, response) = ui.allocate_exact_size(egui::vec2(76.0, 52.0), egui::Sense::click());
        let (bg, card, line) = preset.swatch(dark);
        let painter = ui.painter();
        painter.rect_filled(rect, 8.0, bg);
        let inner = egui::Rect::from_min_max(
            rect.min + egui::vec2(8.0, 8.0),
            rect.max - egui::vec2(8.0, 8.0),
        );
        painter.rect_filled(inner, 4.0, card);
        for (i, w) in [(0, 0.7), (1, 0.45)] {
            let y = inner.top() + 8.0 + i as f32 * 7.0;
            let r = egui::Rect::from_min_size(
                egui::pos2(inner.left() + 6.0, y),
                egui::vec2(inner.width() * w, 3.0),
            );
            painter.rect_filled(r, 1.5, line);
        }
        let pill = egui::Rect::from_min_size(
            egui::pos2(inner.left() + 6.0, inner.bottom() - 10.0),
            egui::vec2(22.0, 5.0),
        );
        painter.rect_filled(pill, 2.5, accent);
        let (width, color) = if selected {
            (2.0_f32, p.accent)
        } else if response.hovered() {
            (1.0_f32, p.border_strong)
        } else {
            (1.0_f32, p.border)
        };
        painter.rect_stroke(
            rect,
            8.0,
            Stroke::new(width, color),
            egui::StrokeKind::Inside,
        );
        let text_color = if selected { p.text_strong } else { p.text_weak };
        ui.label(RichText::new(preset.label()).small().color(text_color));
        response
    })
    .inner
}

/// A round color swatch, ringed when selected.
fn color_dot(ui: &mut egui::Ui, p: &Palette, color: Color32, selected: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(28.0, 28.0), egui::Sense::click());
    let c = rect.center();
    ui.painter().circle_filled(c, 10.0, color);
    if selected {
        ui.painter()
            .circle_stroke(c, 13.0, Stroke::new(2.0_f32, p.text_strong));
    } else if response.hovered() {
        ui.painter()
            .circle_stroke(c, 13.0, Stroke::new(1.0_f32, p.border_strong));
    }
    response
}

/// A borderless square button showing one icon.
fn icon_button(ui: &mut egui::Ui, p: &Palette, glyph: &str, tip: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(32.0, 30.0), egui::Sense::click());
    let response = response.on_hover_text(tip);
    let (bg, fg) = if response.hovered() {
        (p.surface_alt, p.text_strong)
    } else {
        (Color32::TRANSPARENT, p.text_weak)
    };
    ui.painter().rect_filled(rect, 6.0, bg);
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        glyph,
        FontId::proportional(16.0),
        fg,
    );
    response
}

/// Line-number gutter, using the editor's font so rows line up.
fn line_numbers(ui: &mut egui::Ui, p: &Palette, font: &FontId, count: usize) {
    let digits = count.to_string().len().max(2);
    let numbers = (1..=count)
        .map(|n| format!("{n:>digits$}"))
        .collect::<Vec<_>>()
        .join("\n");
    ui.add_space(12.0);
    ui.add(
        egui::Label::new(
            RichText::new(numbers)
                .font(font.clone())
                .color(p.text_weak.gamma_multiply(0.55)),
        )
        .selectable(false),
    );
}

/// Indeterminate progress line along the top of the explanation card.
fn progress_line(ui: &egui::Ui, card: egui::Rect, p: &Palette) {
    let track = egui::Rect::from_min_max(
        egui::pos2(card.left() + 8.0, card.top() + 1.0),
        egui::pos2(card.right() - 8.0, card.top() + 3.0),
    );
    let t = ui.input(|i| i.time) as f32;
    let w = track.width();
    let seg = w * 0.25;
    let x = track.left() - seg + ((t * 0.7).fract() * (w + seg));
    let bar = egui::Rect::from_min_size(egui::pos2(x, track.top()), egui::vec2(seg, 2.0));
    ui.painter()
        .with_clip_rect(track)
        .rect_filled(bar, 1.0, p.accent);
}

/// Segmented control: one button per option, the current one raised.
fn segmented<T: PartialEq + Copy>(
    ui: &mut egui::Ui,
    p: &Palette,
    current: &mut T,
    options: &[(T, String, &str)],
) {
    Frame::new()
        .fill(p.surface_alt)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(CornerRadius::same(7))
        .inner_margin(Margin::same(2))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.spacing_mut().button_padding = egui::vec2(10.0, 3.0);
            ui.horizontal(|ui| {
                for (value, label, hint) in options {
                    let selected = *current == *value;
                    let (fill, stroke, color) = if selected {
                        (p.surface, Stroke::new(1.0_f32, p.border_strong), p.text)
                    } else {
                        (Color32::TRANSPARENT, Stroke::NONE, p.text_weak)
                    };
                    let clicked = ui
                        .add(
                            egui::Button::new(RichText::new(label).color(color))
                                .fill(fill)
                                .stroke(stroke)
                                .corner_radius(CornerRadius::same(5))
                                .min_size(egui::vec2(0.0, 24.0)),
                        )
                        .on_hover_text(*hint)
                        .clicked();
                    if clicked {
                        *current = *value;
                    }
                }
            });
        });
}

/// Shown in the Project view before a folder is open. Returns true when the
/// Open folder button was pressed.
fn project_empty_state(ui: &mut egui::Ui, p: &Palette) -> bool {
    let mut pick = false;
    ui.vertical_centered(|ui| {
        ui.add_space((ui.available_height() * 0.25).max(16.0));
        ui.label(
            RichText::new(icon::FOLDER_OPEN)
                .size(44.0)
                .color(p.text_weak.gamma_multiply(0.6)),
        );
        ui.add_space(6.0);
        ui.label(
            RichText::new("Explain a whole project")
                .font(FontId::new(16.0, theme::bold()))
                .color(p.text_strong),
        );
        ui.add_space(4.0);
        ui.label(
            RichText::new(
                "Open a folder to see its files. Build output, dependencies,\n\
                 binaries and likely secrets are left out automatically.",
            )
            .color(p.text_weak),
        );
        ui.add_space(12.0);
        pick = primary_button(ui, p, &format!("{}  Open folder…", icon::FOLDER_OPEN)).clicked();
    });
    pick
}

/// "950", "12.4k".
fn format_count(n: usize) -> String {
    if n < 1000 {
        n.to_string()
    } else {
        format!("{:.1}k", n as f64 / 1000.0)
    }
}

/// "8s", "1m 05s".
fn format_secs(secs: f64) -> String {
    let s = secs.max(0.0) as u64;
    if s < 60 {
        format!("{s}s")
    } else {
        format!("{}m {:02}s", s / 60, s % 60)
    }
}

/// The last `n` lines of `text`, for a short live preview.
fn last_lines(text: &str, n: usize) -> String {
    let lines: Vec<&str> = text.trim_end().lines().collect();
    let start = lines.len().saturating_sub(n);
    let mut out = lines[start..].join("\n");
    if start > 0 {
        out.insert_str(0, "…\n");
    }
    out
}

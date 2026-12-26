//! The state of the application, and the functions that change it.
//!
//! A view function reads this state and returns elements. A handler of an element calls a function here. The engine does
//! all work on the document. The user interface only sends commands and shows the result.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use rune::time::Instant;

use rattlecraft_engine::color::Rgba8;
use rattlecraft_engine::doc::Layer;
use rattlecraft_engine::raster::Surface;
use rattlecraft_engine::session::StudioSession;
use rune::{El, FileDialogOptions, Tx, col, el, row, text};
use serde_json::{Value, json};

use crate::commands;
use crate::dialogs::{Dialog, Place};
use crate::geometry::{DocView, Fit, ViewXform};
use crate::panels::{Lower, Panel, PanelStates};
use crate::platform;
use crate::render::Render;
use crate::shell::{self, MenuState};
use crate::tools::ToolState;
use crate::ui::kit::{ControlState, Edit};
use crate::ui::tokens::*;
use crate::ui::{Button, Ui, icons};
use crate::ui::tokens::Palette;

/// A document and how the stage shows it.
pub struct DocTab {
    pub session: StudioSession,
    pub view: DocView,
    /// This number stays the same when other tabs open and close.
    pub id: u64,
}

impl DocTab {
    pub fn new(mut session: StudioSession) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        // The panels show the complete preset library from the start.
        rattlecraft_engine::studio5::formats::library::sync(&mut session);
        Self { session, view: DocView::default(), id: NEXT.fetch_add(1, Ordering::Relaxed) }
    }

    pub fn size(&self) -> [u32; 2] {
        [self.session.doc.w, self.session.doc.h]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Error,
}

/// A short message above the status bar.
#[derive(Clone, Debug)]
pub struct Toast {
    pub text: String,
    pub kind: ToastKind,
    pub created: Instant,
}

impl Toast {
    fn life(&self) -> Duration {
        Duration::from_secs(if self.kind == ToastKind::Error { 8 } else { 4 })
    }
}

/// What the stage shows in addition to the picture.
#[derive(Clone, Copy, Debug)]
pub struct ViewOptions {
    pub rulers: bool,
    pub grid: bool,
    pub guides: bool,
    pub snap: bool,
    pub selection_edges: bool,
    pub task_bar: bool,
    pub pixel_grid: bool,
    /// Position of the line between the previous state (left) and the current state (right), 0 to 1 of the stage width.
    pub compare: Option<f32>,
    /// The stage shows the mask of this layer in gray while the layer is active.
    pub mask: Option<u32>,
    /// Only the picture: no bars and no panels.
    pub clean: bool,
}

impl Default for ViewOptions {
    fn default() -> Self {
        Self {
            rulers: false,
            grid: false,
            guides: true,
            snap: true,
            selection_edges: true,
            task_bar: true,
            pixel_grid: true,
            compare: None,
            mask: None,
            clean: false,
        }
    }
}

/// The kind of a file dialog of the system.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    Open,
    Save,
    Folder,
}

/// The answer of a file dialog of the system.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Picked {
    Path(PathBuf),
    Cancelled,
    /// The system has no file dialog, or the dialog reported a problem.
    NoDialog,
}

struct FileRequest {
    kind: FileKind,
    options: FileDialogOptions,
    answer: Box<dyn FnOnce(&mut AppState, Picked)>,
}

pub struct AppState {
    /// Never empty. When `home` is true, the start screen is in front of an unused blank document.
    pub docs: Vec<DocTab>,
    pub active: usize,
    pub home: bool,

    pub palette: Palette,
    pub view: ViewOptions,
    /// Window size at the last view. Handlers need it to calculate the position of the stage.
    pub win: Cell<[f32; 2]>,

    /// Width of the workspace that replaces the dock. The view function sets it.
    pub workspace: Cell<Option<f32>>,

    /// Safe-area insets `[top, right, bottom, left]` in layout points, from
    /// the last view. On a phone these keep the bars clear of the status
    /// bar, the display cutout and the navigation buttons.
    pub insets: Cell<[f32; 4]>,

    /// The UI zoom of the last view (Android variants scale the desktop
    /// layout to the phone; see `crate::variant`). `1.0` elsewhere.
    pub ui_zoom: Cell<f32>,
    /// The person's own UI zoom multiplier (pinch outside the canvas).
    pub ui_zoom_user: Cell<f32>,
    /// Height of the on-screen keyboard in layout points (0 when hidden).
    pub keyboard: Cell<f32>,

    pub controls: ControlState,
    pub tools: ToolState,
    pub menu: MenuState,
    /// The panel in the upper part of the dock. None gives the space to the layers.
    pub panel: Option<Panel>,
    /// Mobile variant: the dock is a drawer over the canvas, closed by
    /// default so the picture gets the whole width; the rail opens it.
    pub dock_open: bool,
    pub lower: Lower,
    pub timeline_open: bool,
    pub panels: PanelStates,
    pub dialog: Option<Box<dyn Dialog>>,
    /// The application ends after the answers to the questions about documents with changes.
    pub quitting: bool,
    pub quick_mask: bool,

    /// Pointer position on the stage.
    pub hover: Option<[f32; 2]>,
    pub toasts: Vec<Toast>,
    /// Files that open in the background now, so a second press does not decode
    /// the same large file twice.
    opening: Vec<PathBuf>,
    /// Work that runs beside the window.
    pub jobs: crate::jobs::Jobs,
    pub recent: Vec<PathBuf>,
    /// Values from the Preferences window that have no other place.
    pub settings: crate::dialogs::preferences::Settings,

    /// Increases with each change that the canvas must show.
    pub revision: u64,
    pub render: RefCell<Render>,
    /// A picture that replaces the composite on the stage, for example the mask view of a workspace.
    pub override_view: Option<Surface>,
    /// The fast preview while a person moves a slider.
    pub quick: crate::preview::Quick,
    open_edit: Option<OpenEdit>,

    pending_file: Option<FileRequest>,
    /// Waits for the file window of the browser.
    waits_for_file: Option<Box<dyn FnOnce(&mut AppState, Picked)>>,
    /// What the window must do with the clipboard of the system after the current handler.
    pub clipboard_request: Option<crate::transfer::Request>,
    /// Copy and Paste also use the clipboard of the system. Tests set it when they need it.
    pub system_clipboard: bool,
    /// A person holds files of another program over the canvas.
    pub drop_over: bool,
    last_autosave: Instant,
    /// The start looks for recovery files one time.
    looked_for_copies: bool,
    /// The folder of the recovery files, and the lock that keeps other windows away from the copies of this one.
    lock: Option<(PathBuf, std::fs::File)>,
    /// The time of the last look at the settings, and the settings on the disk.
    pub(crate) saved_settings: (Instant, String),
    pub headless: bool,
}

struct OpenEdit {
    pushed: bool,
}

impl AppState {
    pub fn new(headless: bool) -> Self {
        let blank = || StudioSession::new_blank("Untitled", 1, 1, Rgba8::transparent());
        Self::with_document(headless, if headless { StudioSession::new_showcase_doc() } else { blank() })
    }

    /// The state with one document. Without a window, the document is open. Else the window shows its start screen.
    pub fn with_document(headless: bool, session: StudioSession) -> Self {
        let mut s = Self {
            docs: vec![DocTab::new(session)],
            active: 0,
            home: !headless,
            palette: Palette::default(),
            view: ViewOptions::default(),
            win: Cell::new([1440.0, 900.0]),
            workspace: Cell::new(None),
            insets: Cell::new([0.0; 4]),
            ui_zoom: Cell::new(1.0),
            ui_zoom_user: Cell::new(1.0),
            keyboard: Cell::new(0.0),
            controls: ControlState::default(),
            tools: ToolState::default(),
            menu: MenuState::default(),
            panel: if crate::variant::MOBILE { None } else { Some(Panel::Properties) },
            lower: Lower::Layers,
            dock_open: !crate::variant::MOBILE,
            timeline_open: false,
            panels: PanelStates::default(),
            dialog: None,
            quitting: false,
            quick_mask: false,
            hover: None,
            toasts: Vec::new(),
            opening: Vec::new(),
            jobs: Default::default(),
            recent: Vec::new(),
            settings: Default::default(),
            revision: 1,
            render: RefCell::default(),
            override_view: None,
            quick: Default::default(),
            open_edit: None,
            pending_file: None,
            clipboard_request: None,
            system_clipboard: !headless,
            drop_over: false,
            waits_for_file: None,
            last_autosave: Instant::now(),
            looked_for_copies: false,
            lock: None,
            saved_settings: (Instant::now(), String::new()),
            headless,
        };
        s.docs[0].session.dirty = false;
        s
    }

    // ---- Documents ----

    pub fn tab(&self) -> &DocTab {
        &self.docs[self.active]
    }

    pub fn tab_mut(&mut self) -> &mut DocTab {
        &mut self.docs[self.active]
    }

    pub fn session(&self) -> &StudioSession {
        &self.docs[self.active].session
    }

    pub fn session_mut(&mut self) -> &mut StudioSession {
        &mut self.docs[self.active].session
    }

    pub fn doc_size(&self) -> [u32; 2] {
        self.tab().size()
    }

    pub fn active_layer(&self) -> Option<&Layer> {
        let s = self.session();
        s.doc.layers.get(s.active_layer_idx())
    }

    pub fn active_layer_id(&self) -> Option<u32> {
        self.active_layer().map(|l| l.id)
    }

    /// Selects a layer by its index in the document.
    pub fn select_layer(&mut self, idx: usize) {
        if idx < self.session().doc.layers.len() && self.session().doc.active_layer != idx {
            self.commit_typing();
            self.session_mut().doc.active_layer = idx;
            // Selecting a layer changes no pixel: the composite, the layer
            // thumbnails and the navigator stay valid.
            self.touch_ui();
        }
    }

    /// Shows a session in a new tab.
    pub fn add_doc(&mut self, mut session: StudioSession) {
        self.leave_document();
        self.settings.apply_to(&mut session);
        if !self.headless {
            session.autosave_path = self.session().autosave_path.clone();
        }
        crate::panels::actions::carry_over(self.session(), &mut session);
        if self.home {
            self.docs.clear();
            self.home = false;
        }
        self.docs.push(DocTab::new(session));
        self.active = self.docs.len() - 1;
        self.touch();
    }

    pub fn activate(&mut self, idx: usize) {
        if idx < self.docs.len() && idx != self.active {
            self.leave_document();
            if let Ok([from, to]) = self.docs.get_disjoint_mut([self.active, idx]) {
                crate::panels::actions::carry_over(&from.session, &mut to.session);
            }
            self.active = idx;
            self.touch();
        }
    }

    /// Shows the document with this number of its tab. The result is false if the tab is closed.
    pub fn activate_id(&mut self, id: u64) -> bool {
        let Some(i) = self.docs.iter().position(|d| d.id == id) else { return false };
        self.activate(i);
        true
    }

    /// Ends everything that refers to the active document and that is not finished.
    fn leave_document(&mut self) {
        while self.cancel_dialog() {}
        self.commit_typing();
        crate::tools::cancel(self);
        self.override_view = None;
        self.view.compare = None;
        self.view.mask = None;
        self.quick_mask = false;
    }

    pub fn close_doc(&mut self, idx: usize) {
        if idx >= self.docs.len() {
            return;
        }
        self.leave_document();
        let was_active = idx == self.active;
        let mut closed = self.docs.remove(idx).session;
        if self.active > idx || self.active >= self.docs.len() {
            self.active = self.active.saturating_sub(1);
        }
        if self.docs.is_empty() {
            self.docs.push(DocTab::new(StudioSession::new_blank("Untitled", 1, 1, Rgba8::transparent())));
            self.docs[0].session.dirty = false;
            self.docs[0].session.autosave_path = closed.autosave_path.clone();
            self.active = 0;
            self.home = true;
        }
        // The actions belong to the person, not to the document.
        if was_active {
            crate::panels::actions::carry_over(&closed, &mut self.docs[self.active].session);
        }
        // The person decided about the changes, so the start must not offer the automatic copy.
        if !self.headless
            && let Err(e) = closed.discard_own_recovery()
        {
            self.error(format!("The automatic copy cannot be deleted. {e}"));
        }
        self.touch();
    }

    /// Opens a file in a new tab. If the file is open already, the function shows its tab.
    ///
    /// The decode runs beside the window (see [`crate::jobs`]): the status bar
    /// and the start screen show the progress with a Cancel button, and a PSD
    /// whose layers pass the memory budget first asks whether only the merged
    /// image should open. Without a window, and in the browser, the file opens
    /// at once, as before. The result is true when the file is open or opening.
    pub fn open_file(&mut self, path: impl AsRef<Path>) -> bool {
        let path = path.as_ref().to_path_buf();
        if let Some(i) = self.docs.iter().position(|d| !self.home && d.session.path.as_deref() == Some(path.as_path())) {
            self.activate(i);
            return true;
        }
        if self.opening.contains(&path) {
            self.info(format!("{} is already opening.", file_name(&path)));
            return true;
        }
        // A huge picture must fail with a message, never take the app down:
        // refuse work that cannot fit in phone memory before decoding it,
        // and turn any decoder panic into the same kind of message.
        if let Some(why) = too_large_to_open(&path) {
            self.error(format!("Cannot open {}. {why}", file_name(&path)));
            return false;
        }
        let colors = (self.session().foreground, self.session().background);
        if self.headless || platform::IN_BROWSER {
            let mut session = blank_with(colors);
            let opened = catch_open(|| session.open_path(&path));
            return match opened {
                Ok(()) => {
                    self.finish_open(&path, session, false);
                    true
                }
                Err(e) => {
                    self.error(format!("Cannot open {}. {e}", file_name(&path)));
                    false
                }
            };
        }
        self.opening.push(path.clone());
        self.start_open(path, colors, None, false);
        true
    }

    /// Starts the background open of one file. `bytes` is the file already read
    /// for the estimate, so a large PSD is read from the disk one time.
    fn start_open(&mut self, path: PathBuf, colors: (Rgba8, Rgba8), bytes: Option<Arc<Vec<u8>>>, merged_only: bool) {
        let label = format!("Opening {}…", file_name(&path));
        let job_path = path.clone();
        crate::jobs::start_with(
            self,
            label,
            move |progress| {
                if !progress.step(0, 3) {
                    return Ok(OpenOutcome::Cancelled);
                }
                let bytes = match bytes {
                    Some(bytes) => bytes,
                    None => Arc::new(platform::read(&job_path)?),
                };
                // Preflight before any pixel is decoded: when the layers pass
                // the budget but the merged image fits, the person chooses.
                // When even the merged image passes it, the engine refuses
                // with the numbers, also before decoding.
                if !merged_only
                    && bytes.starts_with(b"8BPS")
                    && let Ok(est) = rattlecraft_engine::studio5::psd::estimate(&bytes)
                    && est.retained() > rattlecraft_engine::studio5::psd::import::BUDGET
                    && est.merged <= rattlecraft_engine::studio5::psd::import::BUDGET
                {
                    return Ok(OpenOutcome::NeedsChoice { bytes, retained: est.retained(), merged: est.merged, records: est.records });
                }
                if !progress.step(1, 3) {
                    return Ok(OpenOutcome::Cancelled);
                }
                let mut session = blank_with(colors);
                let name = file_name(&job_path);
                let opened = catch_open(|| {
                    if merged_only {
                        session.open_psd_merged_shared(&name, bytes, Some(job_path.clone()))
                    } else {
                        session.open_shared(&name, bytes, Some(job_path.clone()))
                    }
                });
                opened?;
                // Cancel during the decode discards the result; the decode
                // itself has no point where it can stop in the middle.
                if !progress.step(3, 3) {
                    return Ok(OpenOutcome::Cancelled);
                }
                Ok(OpenOutcome::Opened(Box::new(session)))
            },
            move |st, result| match result {
                Ok(OpenOutcome::Opened(session)) => {
                    st.opening.retain(|p| p != &path);
                    st.finish_open(&path, *session, merged_only);
                }
                Ok(OpenOutcome::NeedsChoice { bytes, retained, merged, records }) => {
                    // The file stays in `opening` until the choice is made and
                    // that open ends, so it cannot start a second time.
                    st.open_dialog(LargePsd { path, bytes: Some(bytes), colors, retained, merged, records, started: false });
                }
                Ok(OpenOutcome::Cancelled) => {
                    st.opening.retain(|p| p != &path);
                    st.info(format!("Opening {}: cancelled.", file_name(&path)));
                }
                Err(e) => {
                    st.opening.retain(|p| p != &path);
                    st.error(format!("Cannot open {}. {e}", file_name(&path)));
                }
            },
        );
    }

    /// Shows an opened document and tells the person what the open left out:
    /// degraded features and a merged-only fallback arrive as warnings from
    /// the engine and must not stay invisible.
    fn finish_open(&mut self, path: &Path, session: StudioSession, merged_only: bool) {
        let warnings = session.v5.project.open_warnings.clone();
        self.remember(path);
        self.add_doc(session);
        if merged_only {
            self.info("Only the merged image was opened. The layers are not loaded.");
        }
        if !warnings.is_empty() {
            let shown: Vec<&str> = warnings.iter().take(3).map(String::as_str).collect();
            let more = if warnings.len() > 3 { format!(" (+{} more warnings)", warnings.len() - 3) } else { String::new() };
            self.error(format!("Opened with warnings: {}{more}", shown.join(" ")));
        }
    }

    /// Puts a file at the start of the list of recent files.
    pub fn remember(&mut self, path: &Path) {
        self.recent.retain(|p| p != path);
        self.recent.insert(0, path.to_path_buf());
        self.recent.truncate(12);
        if !self.headless {
            crate::prefs::save(self);
        }
    }

    // ---- Files ----

    /// Asks the person for a file. The dialog of the system opens when the handler of the press or the key returns.
    pub fn pick_file(&mut self, done: impl FnOnce(&mut AppState, PathBuf) + 'static) {
        let options = FileDialogOptions { title: "Open".into(), directory: crate::dialogs::path::start_folder(self), ..Default::default() };
        self.ask_system(FileKind::Open, options, move |st, picked| match picked {
            Picked::Path(p) => done(st, p),
            Picked::Cancelled => {}
            // The person can type the path.
            Picked::NoDialog => crate::dialogs::path::ask(st, Box::new(done)),
        });
    }

    /// Asks for a folder. A window that calls this function has a text field for the folder, so a system without a dialog
    /// only gets a message.
    pub fn pick_folder(&mut self, start: PathBuf, done: impl FnOnce(&mut AppState, PathBuf) + 'static) {
        let directory = start.is_dir().then_some(start);
        let options = FileDialogOptions { title: "Choose a folder".into(), directory, confirm_label: Some("Choose".into()), ..Default::default() };
        self.ask_system(FileKind::Folder, options, move |st, picked| match picked {
            Picked::Path(p) => done(st, p),
            Picked::Cancelled => {}
            Picked::NoDialog => st.info("This system has no folder dialog. Type the folder in the text field."),
        });
    }

    /// Keeps the request until the next call of `flush`, because only a handler with `Tx` can open a dialog of the system.
    pub fn ask_system(&mut self, kind: FileKind, options: FileDialogOptions, answer: impl FnOnce(&mut AppState, Picked) + 'static) {
        self.pending_file = Some(FileRequest { kind, options, answer: Box::new(answer) });
    }

    /// Handlers that have a [`Tx`] call this after a command.
    pub fn flush(&mut self, tx: &mut Tx) {
        crate::transfer::flush(self, tx);
        let Some(FileRequest { kind, options, answer }) = self.pending_file.take() else { return };
        if platform::IN_BROWSER {
            // The browser has a window to open files only. A new file goes to the person as a download.
            if !matches!(kind, FileKind::Open) {
                return answer(self, Picked::NoDialog);
            }
            match platform::show_file_window() {
                Ok(()) => self.waits_for_file = Some(answer),
                Err(e) => self.error(e),
            }
            return;
        }
        // Android documents come from the Storage Access Framework as handles,
        // not paths; the bridge answers with a real path like the desktop does.
        #[cfg(target_os = "android")]
        {
            crate::android_files::ask(self, tx, kind, options, answer);
            return;
        }
        #[cfg(not(target_os = "android"))]
        let done = move |st: &mut AppState, result: Option<Option<PathBuf>>| {
            answer(st, result.map_or(Picked::NoDialog, |p| p.map_or(Picked::Cancelled, Picked::Path)));
        };
        #[cfg(not(target_os = "android"))]
        match kind {
            FileKind::Open => tx.open_file(options, move |st: &mut AppState, r, _| done(st, r.ok())),
            FileKind::Save => tx.save_file(options, move |st: &mut AppState, r, _| done(st, r.ok())),
            FileKind::Folder => tx.open_folder(options, move |st: &mut AppState, r, _| done(st, r.ok())),
        }
    }

    /// Only in the browser: gives a picked file to the function that asked for it, and gives new files to the person as
    /// downloads. The result is true if the window must be drawn again.
    fn exchange_files(&mut self) -> bool {
        let mut changed = false;
        if let Some(answer) = platform::picked_file() {
            changed = true;
            match (answer, self.waits_for_file.take()) {
                (Ok(path), Some(answer)) => answer(self, Picked::Path(path)),
                (Err(e), _) => self.error(e),
                (Ok(_), None) => {}
            }
        }
        for (path, bytes) in rattlecraft_engine::studio5::memory_files::take_written() {
            if let Err(e) = platform::download(&path, &bytes) {
                changed = true;
                self.error(e);
            }
        }
        changed
    }

    // ---- Commands ----

    /// Runs a command of a menu, a key or a button. Commands with parameters open their dialog when `params` is empty.
    pub fn run(&mut self, id: &str, params: Value) -> bool {
        self.commit_typing();
        self.controls.open_select = None;
        self.menu.close();
        commands::run(self, id, params)
    }

    /// Runs a command at once. [`AppState::run`] opens the window of a command that has no parameters yet. A button that does
    /// its work with the default values needs this function.
    pub fn run_now(&mut self, id: &str, params: Value) -> bool {
        self.commit_typing();
        self.controls.open_select = None;
        self.menu.close();
        commands::execute(self, id, &params)
    }

    /// Runs a command without parameters.
    pub fn cmd(&mut self, id: &str) -> bool {
        self.run(id, json!({}))
    }

    /// The same as [`AppState::cmd`], and opens the file dialog of the system if the command needs one.
    pub fn cmd_tx(&mut self, id: &str, tx: &mut Tx) -> bool {
        let ok = self.cmd(id);
        self.flush(tx);
        ok
    }

    /// Sends a command to the engine. An error is shown to the person.
    pub fn apply(&mut self, id: &str, params: &Value) -> Option<Value> {
        // While the contents of a smart object are open, the autosave cannot read the outer document.
        if id == "layer.smartObjects.editContents"
            && !self.headless
            && self.settings.autosave > 0
            && self.session().dirty
            && !self.preview_active()
            && let Err(e) = self.session_mut().autosave()
        {
            self.error(format!("Autosave failed. {e}"));
        }
        let result = self.session_mut().dispatch(id, params);
        self.touch();
        match result {
            Ok(v) => Some(v),
            Err(e) => {
                self.error(e);
                None
            }
        }
    }

    // ---- Direct edits ----

    /// Changes the document from a control. All changes from `Edit::Begin` to `Edit::End` make one undo step, and no
    /// undo step is made if nothing changes. `changed` tells if the new value is different from the current value.
    pub fn edit(&mut self, label: &str, phase: Edit, changed: bool, apply: impl FnOnce(&mut StudioSession)) {
        if phase == Edit::Begin {
            self.open_edit = Some(OpenEdit { pushed: false });
            return;
        }
        if changed {
            let open = self.open_edit.get_or_insert(OpenEdit { pushed: false });
            if !std::mem::replace(&mut open.pushed, true) {
                self.session_mut().push_history(label);
            }
            apply(self.session_mut());
            self.session_mut().dirty = true;
            self.touch();
        }
        if phase == Edit::End {
            self.open_edit = None;
        }
    }

    /// One change with its own undo step.
    pub fn edit_once(&mut self, label: &str, apply: impl FnOnce(&mut StudioSession)) {
        self.open_edit = None;
        self.session_mut().push_history(label);
        apply(self.session_mut());
        self.touch();
    }

    /// Changes the active layer from a control. See [`AppState::edit`].
    pub fn edit_layer(&mut self, label: &str, phase: Edit, changed: bool, apply: impl FnOnce(&mut Layer)) {
        self.edit(label, phase, changed, |s| {
            let i = s.active_layer_idx();
            if let Some(l) = s.doc.layers.get_mut(i) {
                apply(l);
            }
        });
    }

    /// The canvas must show a change at the next frame.
    pub fn touch(&mut self) {
        self.revision += 1;
    }

    /// A change of the interface only (another active layer, a window opens):
    /// the revision grows, so revision-keyed logic still sees a change, but
    /// the pictures of the unchanged document are carried over instead of
    /// being composited and thumbnailed again on a phone.
    pub fn touch_ui(&mut self) {
        let from = self.revision;
        // A mask view or an override picture depends on the active layer or
        // the preview, so the flat picture is only carried over without them.
        let flat_valid = self.override_view.is_none() && self.view.mask.is_none();
        self.render.borrow_mut().keep_for_ui(from, from + 1, flat_valid);
        self.revision = from + 1;
    }

    /// True while a person drags on the stage or changes a slider.
    pub fn gesture_active(&self) -> bool {
        self.open_edit.is_some() || self.tools.gesture.is_some()
    }

    // ---- View ----

    /// The size of the stage in logical pixels.
    pub fn stage_size(&self) -> [f32; 2] {
        let r = shell::stage_rect(self);
        [r.w, r.h]
    }

    /// The view of the active document with the fit modes applied.
    pub fn doc_view(&self) -> DocView {
        let mut v = self.tab().view;
        v.update_fit(self.stage_size(), self.doc_size());
        v
    }

    pub fn xform(&self) -> ViewXform {
        self.doc_view().xform(self.stage_size())
    }

    /// Changes the view. The closure gets the current view, the stage size and the document size.
    pub fn change_view(&mut self, f: impl FnOnce(&mut DocView, [f32; 2], [u32; 2])) {
        let (stage, doc) = (self.stage_size(), self.doc_size());
        let mut v = self.doc_view();
        f(&mut v, stage, doc);
        if v.fit == Fit::Free {
            v.keep_visible(stage, doc);
        }
        self.tab_mut().view = v;
    }

    /// Zooms in or out by one step around the pointer, or around the center of the stage.
    pub fn zoom_step(&mut self, larger: bool) {
        self.change_view(|v, stage, _| v.zoom_at(DocView::next_step(v.zoom, larger), [stage[0] * 0.5, stage[1] * 0.5], stage));
    }

    // ---- Messages ----

    pub fn info(&mut self, text: impl Into<String>) {
        self.push_toast(text.into(), ToastKind::Info);
    }

    pub fn error(&mut self, text: impl Into<String>) {
        self.push_toast(text.into(), ToastKind::Error);
    }

    fn push_toast(&mut self, text: String, kind: ToastKind) {
        self.toasts.retain(|t| t.text != text && t.created.elapsed() < t.life());
        self.toasts.push(Toast { text, kind, created: Instant::now() });
        if self.toasts.len() > 3 {
            self.toasts.remove(0);
        }
    }

    /// Runs at the start of a frame. `now` is the clock of the framework in seconds. The result is true if the window must be
    /// drawn again.
    pub fn poll(&mut self, now: f64, tx: &mut Tx) -> bool {
        let mut changed = crate::jobs::poll(self, tx);
        // Later saves of an exported staging file go to the chosen document.
        #[cfg(target_os = "android")]
        {
            crate::android_files::sync_exports();
            for e in crate::android_files::take_errors() {
                self.error(e);
                changed = true;
            }
        }
        if platform::IN_BROWSER {
            changed |= self.exchange_files();
            platform::set_unsaved(self.docs.iter().any(|d| d.session.dirty));
        }
        if crate::panels::timeline::is_playing(self) {
            changed = true;
            if let Some(next) = crate::panels::timeline::tick(self, now) {
                tx.wake_after(next);
            }
        }
        // The person answered the question about one document. The next question or the end of the application follows.
        if self.quitting && self.dialog.is_none() {
            self.quitting = false;
            if crate::dialogs::close::ask_before_quit(self) {
                tx.request_quit();
            }
            changed = true;
        }
        // A handler without a `Tx` can leave a request.
        if self.pending_file.is_some() || self.clipboard_request.is_some() {
            self.flush(tx);
            changed = true;
        }
        if !self.headless {
            if !self.looked_for_copies {
                self.looked_for_copies = true;
                self.keep_copies_in_settings_folder();
                crate::dialogs::recovery::offer(self);
                changed |= self.dialog.is_some();
            }
            for rest in [self.autosave_if_due(), crate::prefs::save_if_changed(self)].into_iter().flatten() {
                tx.wake_after(rest);
            }
        }
        // A message disappears when its time ends.
        let count = self.toasts.len();
        self.toasts.retain(|t| t.created.elapsed() < t.life());
        if let Some(rest) = self.toasts.iter().map(|t| t.life().saturating_sub(t.created.elapsed())).min() {
            tx.wake_after(rest);
        }
        if self.toasts.len() != count {
            tx.animated();
            changed = true;
        }
        changed
    }

    pub fn visible_toasts(&self) -> impl Iterator<Item = (usize, &Toast)> {
        self.toasts.iter().enumerate().filter(|(_, t)| t.created.elapsed() < t.life())
    }

    // ---- Dialogs ----

    pub fn open_dialog(&mut self, d: impl Dialog) {
        while self.cancel_dialog() {}
        self.commit_typing();
        self.dialog = Some(Box::new(d));
        // Opening a window changes no pixel by itself; a preview inside it
        // touches normally when it changes the document.
        self.touch_ui();
    }

    /// Calls `f` with the open dialog if it has the type `D`. The dialog is not in the state during the call.
    pub fn with_dialog<D: Dialog>(&mut self, f: impl FnOnce(&mut D, &mut AppState)) {
        let Some(mut d) = self.dialog.take() else { return };
        if let Some(d) = (d.as_mut() as &mut dyn Any).downcast_mut::<D>() {
            f(d, self);
        }
        // The function can open another dialog.
        if self.dialog.is_none() {
            self.dialog = Some(d);
        }
    }

    pub fn dialog_ref<D: Dialog>(&self) -> Option<&D> {
        self.dialog.as_ref().and_then(|d| (d.as_ref() as &dyn Any).downcast_ref::<D>())
    }

    pub fn cancel_dialog(&mut self) -> bool {
        let Some(mut d) = self.dialog.take() else { return false };
        d.cancel(self);
        self.controls.open_select = None;
        // The color picker can bring back the dialog that opened it. That dialog keeps its preview.
        if self.dialog.is_none() {
            self.preview_cancel();
            self.override_view = None;
        }
        self.touch();
        true
    }

    /// Runs the main action of the dialog. The dialog stays open if the action reports a problem.
    pub fn confirm_dialog(&mut self) -> bool {
        if !self.dialog.as_ref().is_some_and(|d| d.takes_text()) {
            self.commit_typing();
        }
        let Some(mut d) = self.dialog.take() else { return false };
        self.controls.open_select = None;
        if d.confirm(self) {
            if self.dialog.is_none() {
                self.preview_cancel();
                self.override_view = None;
            }
        } else if self.dialog.is_none() {
            self.dialog = Some(d);
        }
        self.touch();
        true
    }

    // ---- Autosave ----

    /// The recovery files are in the configuration folder of the user, not in a folder that all users can read.
    fn keep_copies_in_settings_folder(&mut self) {
        let Some(dir) = crate::prefs::folder().map(|d| d.join("recovery")) else { return };
        if let Err(e) = std::fs::create_dir_all(&dir) {
            return self.error(format!("The folder for the recovery files cannot be created. {e}"));
        }
        // Without a lock, the window still works. Other windows then look only at the process number.
        self.lock = crate::dialogs::recovery::hold_lock(&dir, std::process::id()).map(|f| (dir.clone(), f));
        let path = dir.join("autosave.rcraft").display().to_string();
        for d in &mut self.docs {
            d.session.autosave_path = path.clone();
        }
    }

    /// Writes recovery files if the interval of the settings is over. Zero means never. The result is the time until the
    /// next look, or None if no document has changes.
    pub fn autosave_if_due(&mut self) -> Option<Duration> {
        let minutes = self.settings.autosave as u64;
        // Files in the memory of a web page go away with the page, so a recovery copy has no use there.
        if platform::IN_BROWSER || self.headless || self.home || minutes == 0 || !self.docs.iter().any(|d| d.session.dirty) {
            return None;
        }
        let interval = Duration::from_secs(minutes * 60);
        let rest = interval.saturating_sub(self.last_autosave.elapsed());
        if !rest.is_zero() {
            return Some(rest);
        }
        // A drag or a preview changes the document for a short time. The copy waits for the end.
        if self.gesture_active() || self.preview_active() {
            return Some(Duration::from_secs(2));
        }
        self.last_autosave = Instant::now();
        let failed: Vec<String> = self.docs.iter_mut().filter(|d| d.session.dirty).filter_map(|d| d.session.autosave().err()).collect();
        if let Some(e) = failed.first() {
            self.error(format!("Autosave failed. {e}"));
        }
        Some(interval)
    }
}

/// The system can end the application without a question. So the end of the application writes a copy of each document with
/// changes, and the next start offers the copies.
impl Drop for AppState {
    fn drop(&mut self) {
        // Before the first frame, the copies have no folder yet, and no document has changes.
        if platform::IN_BROWSER || !self.looked_for_copies {
            return;
        }
        for d in self.docs.iter_mut().filter(|d| d.session.dirty) {
            d.session.cancel_preview();
            let _ = d.session.autosave();
        }
        if let Some((dir, lock)) = self.lock.take() {
            drop(lock);
            crate::dialogs::recovery::remove_lock(&dir);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_end_of_the_application_keeps_a_copy_of_unsaved_changes() {
        let dir = crate::dialogs::path::sample_folder("quit");
        let mut s = AppState::new(true);
        s.looked_for_copies = true;
        s.session_mut().autosave_path = dir.join("autosave.rcraft").display().to_string();
        s.session_mut().dirty = true;
        drop(s);
        let mut next = StudioSession::new_blank("Next", 1, 1, Rgba8::white());
        next.autosave_path = dir.join("autosave.rcraft").display().to_string();
        let files = next.recovery_files();
        assert!(!files.is_empty());
        for f in files {
            next.discard_recovery(&f.file).unwrap();
        }
    }

    #[test]
    fn a_drag_on_a_control_makes_one_undo_step() {
        let mut s = AppState::new(true);
        let before = s.session().past.len();
        for (phase, v) in [(Edit::Begin, 255), (Edit::Change, 200), (Edit::Change, 120), (Edit::End, 120)] {
            let changed = s.active_layer().unwrap().opacity != v;
            s.edit_layer("Opacity", phase, changed, |l| l.opacity = v);
        }
        assert_eq!(s.session().past.len(), before + 1);
        assert!(!s.gesture_active());
        s.cmd("edit.undo");
        assert_eq!(s.active_layer().unwrap().opacity, 255);
        // No change, no step.
        for phase in [Edit::Begin, Edit::Change, Edit::End] {
            s.edit_layer("Opacity", phase, false, |l| l.opacity = 255);
        }
        assert_eq!(s.session().past.len(), before);
    }

    #[test]
    fn a_file_request_gives_a_path_or_uses_the_own_window() {
        let mut s = AppState::new(true);
        let mut run = |picked: Picked| {
            s.pick_file(|st, p| st.info(p.display().to_string()));
            let request = s.pending_file.take().expect("the request waits for `flush`");
            assert_eq!(request.kind, FileKind::Open);
            (request.answer)(&mut s, picked);
            (s.toasts.pop().map(|t| t.text), s.cancel_dialog())
        };
        assert_eq!(run(Picked::Path("/tmp/a.png".into())), (Some("/tmp/a.png".into()), false));
        assert_eq!(run(Picked::Cancelled), (None, false));
        assert_eq!(run(Picked::NoDialog), (None, true));
    }

    #[test]
    fn a_late_answer_saves_the_document_that_asked() {
        let dir = crate::dialogs::path::sample_folder("late");
        let mut s = AppState::new(true);
        s.add_doc(StudioSession::new_blank("First", 30, 10, Rgba8::white()));
        // The dialog of the system opens only with a window.
        s.headless = false;
        crate::dialogs::path::save_as(&mut s);
        s.headless = true;
        let request = s.pending_file.take().expect("the request waits for `flush`");
        s.add_doc(StudioSession::new_blank("Second", 20, 10, Rgba8::white()));
        let file = dir.join("First.rcraft");
        (request.answer)(&mut s, Picked::Path(file.clone()));
        assert_eq!((s.active, s.session().path.as_ref()), (1, Some(&file)));
        assert_eq!((s.doc_size(), s.docs[2].session.path.is_none()), ([30, 10], true));
    }

    #[test]
    fn the_last_closed_document_shows_the_start_screen() {
        let mut s = AppState::new(true);
        s.add_doc(StudioSession::new_blank("Second", 20, 10, Rgba8::white()));
        assert_eq!((s.docs.len(), s.active), (2, 1));
        s.close_doc(0);
        assert_eq!((s.docs.len(), s.active, s.session().title.as_str()), (1, 0, "Second"));
        s.close_doc(0);
        assert!(s.home);
        s.add_doc(StudioSession::new_blank("Third", 20, 10, Rgba8::white()));
        assert!(!s.home);
        assert_eq!(s.docs.len(), 1);
    }

    #[test]
    fn a_file_opens_in_the_background_and_warnings_are_shown() {
        let dir = crate::dialogs::path::sample_folder("background-open");
        let mut s = AppState::new(true);
        s.headless = false;
        s.home = true;
        let file = dir.join("Meadow.png");
        assert!(s.open_file(&file));
        assert!(s.open_file(&file), "the second press waits for the first open");
        // A test never writes the settings of the user.
        s.headless = true;
        let start = std::time::Instant::now();
        while s.home {
            assert!(start.elapsed() < Duration::from_secs(20), "the open does not end");
            crate::jobs::poll(&mut s, &mut Tx::default());
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(s.doc_size(), [48, 32]);
        assert!(s.opening.is_empty());
        // Warnings of an open reach the person as a message.
        let mut warned = StudioSession::new_blank("Warned", 4, 4, Rgba8::white());
        warned.v5.project.open_warnings = Arc::new(vec!["Only the merged image was opened.".to_string()]);
        s.finish_open(&dir.join("Warned.psd"), warned, false);
        assert!(s.toasts.iter().any(|t| t.text.contains("Opened with warnings")), "{:?}", s.toasts);
    }

    #[test]
    fn selecting_a_layer_keeps_the_composite() {
        let mut s = AppState::new(true);
        let flat = s.flat().data.as_ptr();
        let revision = s.revision;
        let other = (s.session().doc.active_layer + 1) % s.session().doc.layers.len();
        s.select_layer(other);
        assert_eq!(s.revision, revision + 1);
        assert_eq!(s.flat().data.as_ptr(), flat, "no new composite for a selection");
    }
}

fn file_name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// A new session starts with the application state of the current one: colors, presets and limits.
fn blank_with(colors: (Rgba8, Rgba8)) -> StudioSession {
    let mut session = StudioSession::new_blank("Untitled", 1, 1, Rgba8::transparent());
    (session.foreground, session.background) = colors;
    session
}

/// A decoder panic becomes a message, never a crash of the application.
fn catch_open(open: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(open)) {
        Ok(result) => result,
        Err(_) => Err("the file could not be read safely (it may be damaged or too large for this phone)".to_string()),
    }
}

/// What the background open of one file gives back to the window.
enum OpenOutcome {
    Opened(Box<StudioSession>),
    /// The layers pass the memory budget; the merged image fits. The bytes
    /// stay in memory for the choice, so the file is not read a second time.
    NeedsChoice { bytes: Arc<Vec<u8>>, retained: u64, merged: u64, records: usize },
    Cancelled,
}

/// The question for a PSD whose layers pass the memory budget of the device.
struct LargePsd {
    path: PathBuf,
    bytes: Option<Arc<Vec<u8>>>,
    colors: (Rgba8, Rgba8),
    retained: u64,
    merged: u64,
    records: usize,
    /// The chosen open runs; closing this window must not forget the file.
    started: bool,
}

impl LargePsd {
    fn start(&mut self, st: &mut AppState, merged_only: bool) {
        self.started = true;
        if let Some(bytes) = self.bytes.take() {
            st.start_open(self.path.clone(), self.colors, Some(bytes), merged_only);
        }
    }
}

impl Dialog for LargePsd {
    fn title(&self, _st: &AppState) -> String {
        "Large Photoshop file".into()
    }

    fn place(&self, _st: &AppState) -> Place {
        Place::Modal { w: 460.0, h: 104.0 }
    }

    fn view(&self, ui: &Ui) -> El {
        let t = ui.t;
        let budget = rattlecraft_engine::studio5::psd::import::BUDGET >> 20;
        let detail = format!(
            "{} has {} layers and needs about {} MB of memory. The limit on this device is {budget} MB.",
            file_name(&self.path),
            self.records,
            self.retained >> 20
        );
        let merged = format!("The merged image needs about {} MB and opens as one flat layer.", self.merged >> 20);
        el().size(460.0, 104.0).child(
            row()
                .absolute(0.0, 4.0)
                .w(460.0)
                .gap(12.0)
                .child(ui.icon(&icons::WARNING, 20.0, t.text2))
                .child(
                    col()
                        .gap(6.0)
                        .child(text(detail).font(TY).color(t.text))
                        .child(text(merged).font(TY).color(t.text))
                        .child(ui.hint("Opening the layers anyway lets the app reduce or merge them to fit.")),
                ),
        )
    }

    fn footer(&self, ui: &Ui) -> Option<El> {
        Some(ui.btn("large-psd-layers", "Open layers anyway", Button::Quiet).on_press(|st: &mut AppState| {
            st.with_dialog::<LargePsd>(|d, st| d.start(st, false));
            st.cancel_dialog();
        }))
    }

    fn confirm_label(&self) -> &str {
        "Open merged image"
    }

    fn confirm(&mut self, st: &mut AppState) -> bool {
        self.start(st, true);
        true
    }

    fn cancel(&mut self, st: &mut AppState) {
        if !self.started {
            let path = self.path.clone();
            st.opening.retain(|p| p != &path);
        }
    }
}

/// Why a file is refused before decoding, when its picture cannot fit in
/// the memory a phone can give one application. PSD and PSB headers carry
/// the size, so they are judged exactly; other files by their byte size.
fn too_large_to_open(path: &Path) -> Option<String> {
    // Decoded layers, the composite, thumbnails and one history copy need
    // several times the raw pixels; keep the raw estimate conservative.
    const MAX_RAW_BYTES: u64 = 700 * 1024 * 1024;
    const MAX_FILE_BYTES: u64 = 400 * 1024 * 1024;
    let meta = std::fs::metadata(path).ok()?;
    if meta.len() > MAX_FILE_BYTES {
        return Some(format!("the file is {} MB, too large to open on this phone", meta.len() / (1024 * 1024)));
    }
    let mut head = [0u8; 26];
    {
        use std::io::Read;
        std::fs::File::open(path).ok()?.read_exact(&mut head).ok()?;
    }
    if &head[0..4] == b"8BPS" {
        let channels = u16::from_be_bytes([head[12], head[13]]) as u64;
        let height = u32::from_be_bytes([head[14], head[15], head[16], head[17]]) as u64;
        let width = u32::from_be_bytes([head[18], head[19], head[20], head[21]]) as u64;
        let depth = u16::from_be_bytes([head[22], head[23]]) as u64;
        // Layers multiply this; the file size bounds how many there can be,
        // so judge by pixels times channels and by pixels alone as well.
        let raw = width.saturating_mul(height).saturating_mul(channels.max(4)).saturating_mul((depth / 8).max(1));
        if width == 0 || height == 0 || raw > MAX_RAW_BYTES {
            return Some(format!(
                "the picture is {width} x {height} with {channels} channels, too large to open on this phone"
            ));
        }
    }
    None
}

#[cfg(test)]
mod open_size_tests {
    use super::too_large_to_open;

    fn psd_head(width: u32, height: u32, channels: u16) -> std::path::PathBuf {
        let mut head = vec![0u8; 26];
        head[0..4].copy_from_slice(b"8BPS");
        head[12..14].copy_from_slice(&channels.to_be_bytes());
        head[14..18].copy_from_slice(&height.to_be_bytes());
        head[18..22].copy_from_slice(&width.to_be_bytes());
        head[22..24].copy_from_slice(&8u16.to_be_bytes());
        let path = std::env::temp_dir().join(format!("rattlecraft-open-size-{width}x{height}.psd"));
        std::fs::write(&path, head).unwrap();
        path
    }

    #[test]
    fn a_huge_psd_is_refused_before_decoding() {
        assert!(too_large_to_open(&psd_head(20_000, 20_000, 4)).is_some());
        assert!(too_large_to_open(&psd_head(4_000, 3_000, 4)).is_none());
    }
}

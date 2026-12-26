//! The box a tool's JSON goes in. Four ways in: type or paste it; drop a file on
//! the window; "Open file…"; or "Open document", the document open in the main
//! window. A file that fits is read into the box, where it can be edited; one too
//! big for a text box (see [`TEXT_LIMIT`]) is not shown but read when the tool
//! runs, and the open document is shared rather than copied. The text a move, or a
//! line typed over, in the Diff page's side-by-side view makes, if too big for a text
//! box too, is held without being shown ([`Operand::set_moved`]). A document that one
//! of those has changed remembers the file it came from, to be saved under its name
//! and in its folder ([`Operand::save_name`]), and says that it is changed until it is
//! saved.
//!
//! Format uses one box; Diff, Patch and Validate use two.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui::{self, Align, Layout, RichText};
use jsonquery_core::{Document, DocumentSource};

use super::jobs::Input;
use super::past::PastInput;
use super::shared::Env;
use super::widgets::{file_name, header, note_box, text_box, Mark, STACK_GAP};
use crate::app::human_bytes;
use crate::theme::error_color;

/// The most text the box takes. egui lays out a whole text box at once, so a
/// megabyte is about as much as it can edit without stalling; a bigger file is
/// kept as a path instead (up to what the tools can handle — the user's limit,
/// `Env::tool_bytes`).
pub(super) const TEXT_LIMIT: u64 = 1024 * 1024;

#[derive(Clone)]
enum Content {
    /// Whatever is in the text box.
    Text,
    /// A file too big to show: read when the tool runs.
    Big { path: PathBuf, bytes: u64 },
    /// The document open in the main window, as it was when it was picked.
    Open(Arc<Document>),
    /// Text that was made here but is too big to show: what a move leaves in the
    /// box it changed. Used as it is when the tool runs.
    Held(Arc<str>),
}

pub(super) struct Operand {
    /// The title over the box: "Left", "Schema"…
    title: &'static str,
    /// Tells this box from the others on the page, for widget ids.
    id: &'static str,
    /// What the empty box says.
    hint: &'static str,
    text: String,
    content: Content,
    /// What the box holds, as the title row says it ("orders.json"): the file
    /// the text was read from, or the open document; until the text is edited.
    name: Option<String>,
    /// The file that was read, if one was (and not an open document that has no
    /// file): what a save of the result is named after.
    file: Option<String>,
    /// Where that file is, for the folder a save is offered in.
    path: Option<PathBuf>,
    /// A move or an edit changed the text and it has not been saved since.
    changed: bool,
    /// Why the last file could not be used.
    problem: Option<String>,
    /// Whether the page can work on a document that is kept as its file, whatever
    /// its size (Format writes it out as it goes), and so takes the open one
    /// when it is.
    takes_documents_on_disk: bool,
    /// The part of the text the page points out, until it is edited.
    mark: Option<Mark>,
    /// Where the box was drawn, and in which frame: what a document carried out of the
    /// workspace is put down on.
    area: Option<(u64, egui::Rect)>,
}

impl Operand {
    pub fn new(title: &'static str, id: &'static str, hint: &'static str) -> Self {
        Self {
            title,
            id,
            hint,
            text: String::new(),
            content: Content::Text,
            name: None,
            file: None,
            path: None,
            changed: false,
            problem: None,
            takes_documents_on_disk: false,
            mark: None,
            area: None,
        }
    }

    /// Where the box (its title row and the box) was drawn, if that was in this frame
    /// or the one before.
    pub fn area_at(&self, frame: u64) -> Option<egui::Rect> {
        self.area
            .filter(|(at, _)| frame.saturating_sub(*at) <= 1)
            .map(|(_, rect)| rect)
    }

    /// A box for a page that can work on a document kept as its file, however big.
    pub fn and_documents_on_disk(mut self) -> Self {
        self.takes_documents_on_disk = true;
        self
    }

    /// Nothing to work on yet.
    pub fn is_empty(&self) -> bool {
        matches!(self.content, Content::Text) && self.text.trim().is_empty()
    }

    /// The document as a job takes it; none while the box is empty.
    pub fn input(&self) -> Option<Input> {
        match &self.content {
            Content::Text if self.text.trim().is_empty() => None,
            Content::Text => Some(Input::Text(self.text.clone())),
            Content::Big { path, .. } => Some(Input::File(path.clone())),
            Content::Open(doc) => Some(Input::Document(doc.clone())),
            Content::Held(text) => Some(Input::Text(text.to_string())),
        }
    }

    /// What the box holds, as the history remembers it: a file by where it is, as long as
    /// it was not changed here; else the text. The open document, if it is no file, is
    /// written out as text if that would fit in the box.
    pub fn past_input(&self) -> PastInput {
        if let Some(path) = self.path.as_ref().filter(|_| !self.changed) {
            return PastInput::File(path.clone());
        }
        match &self.content {
            Content::Text => PastInput::Text(Arc::from(self.text.as_str())),
            Content::Big { path, .. } => PastInput::File(path.clone()),
            Content::Held(text) => PastInput::Text(text.clone()),
            Content::Open(doc) => {
                let text = doc
                    .tree()
                    .filter(|_| doc.byte_len <= TEXT_LIMIT)
                    .and_then(|value| serde_json::to_string_pretty(value).ok());
                match (text, &doc.source) {
                    (Some(text), _) => PastInput::Text(Arc::from(text)),
                    // (An address may have a key in it.)
                    (None, DocumentSource::Url(url)) => PastInput::Gone(
                        crate::history::host_of(url).unwrap_or_else(|| "Web address".to_owned()),
                    ),
                    (None, _) => PastInput::Gone(short_source(doc)),
                }
            }
        }
    }

    /// Put back what the history remembers of the box; where that is nothing any more, the
    /// box is empty and says why.
    pub fn put_back(&mut self, past: Option<&PastInput>) {
        self.clear();
        match past {
            None => {}
            Some(PastInput::File(path)) => self.load_file(path),
            Some(PastInput::Text(text)) if text.len() as u64 <= TEXT_LIMIT => {
                self.set_text(&**text);
            }
            Some(PastInput::Text(text)) => self.content = Content::Held(text.clone()),
            Some(PastInput::Gone(name)) => {
                self.problem = Some(format!("Not in the history: {name}"));
            }
        }
    }

    /// The name of the file this was read from, if it was read from one: for
    /// a default file name.
    pub fn source_file(&self) -> Option<&str> {
        self.file.as_deref()
    }

    /// What the box holds, in a few words ("orders.json", "(pasted JSON)"), when
    /// it holds a file or the open document and not text that was typed.
    #[cfg(test)]
    pub fn label(&self) -> Option<&str> {
        self.name.as_deref()
    }

    pub fn set_text(&mut self, text: impl Into<String>) {
        self.text = text.into();
        self.content = Content::Text;
        self.mark = None;
        self.name = None;
        self.file = None;
        self.path = None;
        self.changed = false;
        self.problem = None;
    }

    /// Put in the text a move, or a line typed over, made. One that is too big for a text box to edit
    /// (see [`TEXT_LIMIT`]) is kept without being shown, and the box says so. The
    /// document is still the one that came from its file — said to be changed, and
    /// saved under that name — until the text is edited or put in anew.
    pub fn set_moved(&mut self, text: Arc<str>) {
        let (name, file, path) = (self.name.take(), self.file.take(), self.path.take());
        if text.len() as u64 <= TEXT_LIMIT {
            self.set_text(&*text);
        } else {
            self.set_text(String::new());
            self.content = Content::Held(text);
        }
        (self.name, self.file, self.path) = (name, file, path);
        self.changed = true;
    }

    /// A move or an edit changed the document and it has not been saved since.
    pub fn changed(&self) -> bool {
        self.changed
    }

    /// What the box is called over it ("orders.json", "orders.json (changed)",
    /// "(changed)"), when it is called anything.
    pub fn heading(&self) -> Option<String> {
        match (&self.name, self.changed) {
            (Some(name), true) => Some(format!("{name} (changed)")),
            (Some(name), false) => Some(name.clone()),
            (None, true) => Some("(changed)".to_owned()),
            (None, false) => None,
        }
    }

    /// Whether the document is a text in the box (or one that is too big to show
    /// that a move made), which a save can write. A file that was not read into the
    /// box, and the open document, are as they are on disk and in the main window.
    pub fn can_save(&self) -> bool {
        match &self.content {
            Content::Text => !self.text.trim().is_empty(),
            Content::Held(_) => true,
            Content::Big { .. } | Content::Open(_) => false,
        }
    }

    /// What a save writes: the text of the box, or the text a move made.
    pub fn text_to_save(&self) -> Option<Arc<str>> {
        match &self.content {
            Content::Text if !self.text.trim().is_empty() => Some(Arc::from(self.text.as_str())),
            Content::Held(text) => Some(text.clone()),
            _ => None,
        }
    }

    /// The file name a save offers: the file the document came from, or `fallback`.
    pub fn save_name(&self, fallback: &str) -> String {
        self.file.clone().unwrap_or_else(|| fallback.to_owned())
    }

    /// The folder a save is offered in: the one the file the document came from is in.
    pub fn save_folder(&self) -> Option<&Path> {
        self.path.as_deref().and_then(Path::parent)
    }

    /// Make the text in the box the file at `path`, as if it had been read from it (for
    /// the tests, which have no file to read).
    #[cfg(test)]
    pub fn pretend_read_from(&mut self, path: &Path) {
        self.saved_as(path);
    }

    /// The document was written to `path`: it is that file now, and not changed.
    pub fn saved_as(&mut self, path: &Path) {
        let name = file_name(path);
        self.name = Some(name.clone());
        self.file = Some(name);
        self.path = Some(path.to_owned());
        self.changed = false;
    }

    /// The text in the box, when it is shown there: not a file or a document
    /// that is only named.
    pub fn shown_text(&self) -> Option<&str> {
        matches!(self.content, Content::Text).then_some(self.text.as_str())
    }

    /// Point out `range` of the text, and scroll to it; or nothing.
    pub fn set_mark(&mut self, range: Option<Range<usize>>) {
        self.mark = range.map(Mark::reveal);
    }

    #[cfg(test)]
    pub fn text(&self) -> &str {
        match &self.content {
            Content::Held(text) => text,
            _ => &self.text,
        }
    }

    pub fn title(&self) -> &'static str {
        self.title
    }

    pub fn clear(&mut self) {
        self.set_text(String::new());
    }

    /// Put the file in the box — its text, if it is small enough to edit, else
    /// just where it is. If it can't be read the box is left as it was, and
    /// says why.
    pub fn load_file(&mut self, path: &Path) {
        let name = file_name(path);
        let bytes = match std::fs::metadata(path) {
            Ok(meta) if meta.is_file() => meta.len(),
            Ok(_) => {
                self.problem = Some(format!("{name} is not a file"));
                return;
            }
            Err(e) => {
                self.problem = Some(format!("Could not read {name}: {e}"));
                return;
            }
        };
        if bytes > TEXT_LIMIT {
            self.text.clear();
            self.content = Content::Big {
                path: path.to_owned(),
                bytes,
            };
            self.name = Some(name.clone());
            self.file = Some(name);
            self.path = Some(path.to_owned());
            self.changed = false;
            self.problem = None;
            return;
        }
        match std::fs::read_to_string(path) {
            Ok(text) => {
                // A byte-order mark is not JSON.
                let text = match text.strip_prefix('\u{feff}') {
                    Some(rest) => rest.to_owned(),
                    None => text,
                };
                self.set_text(text);
                self.name = Some(name.clone());
                self.file = Some(name);
                self.path = Some(path.to_owned());
            }
            Err(e) => self.problem = Some(format!("Could not read {name}: {e}")),
        }
    }

    /// Use the document open in the main window. One that the tools would only
    /// refuse (it is over `tool_bytes`, what they take, or it is kept on disk and
    /// this page cannot work on that) is not taken — the box says so and stays as
    /// it was — rather than keep a huge document alive for nothing.
    pub fn use_document(&mut self, doc: Arc<Document>, tool_bytes: u64) {
        let kept_on_disk = self.takes_documents_on_disk && doc.is_lazy();
        if doc.byte_len > tool_bytes && !kept_on_disk {
            self.problem = Some(format!(
                "The open document is {}, more than the {} these tools take",
                human_bytes(doc.byte_len),
                human_bytes(tool_bytes)
            ));
            return;
        }
        // Not over what the tools take, but not in memory either: the user keeps
        // files on disk from a lower size than that (Settings).
        if doc.is_lazy() && !self.takes_documents_on_disk {
            self.problem = Some(format!(
                "The open document is {}, kept on disk, which this tool can't work on: it \
                 needs the whole document in memory (see \"Keep a file on disk from\" in \
                 Settings)",
                human_bytes(doc.byte_len),
            ));
            return;
        }
        self.text.clear();
        self.name = Some(short_source(&doc));
        self.file = match &doc.source {
            DocumentSource::File(path) => Some(file_name(path)),
            _ => None,
        };
        self.path = match &doc.source {
            DocumentSource::File(path) => Some(path.clone()),
            _ => None,
        };
        self.changed = false;
        self.content = Content::Open(doc);
        self.problem = None;
    }

    /// Hold what `other` holds (not its title): the same text, file or document.
    pub fn copy_from(&mut self, other: &Operand) {
        self.text.clone_from(&other.text);
        self.content = other.content.clone();
        self.name.clone_from(&other.name);
        self.file.clone_from(&other.file);
        self.path.clone_from(&other.path);
        self.changed = other.changed;
        self.problem = None;
        self.mark = None;
    }

    /// Exchange what two boxes hold (not their titles).
    pub fn swap_with(&mut self, other: &mut Operand) {
        std::mem::swap(&mut self.text, &mut other.text);
        std::mem::swap(&mut self.content, &mut other.content);
        std::mem::swap(&mut self.name, &mut other.name);
        std::mem::swap(&mut self.file, &mut other.file);
        std::mem::swap(&mut self.path, &mut other.path);
        std::mem::swap(&mut self.changed, &mut other.changed);
        std::mem::swap(&mut self.problem, &mut other.problem);
        std::mem::swap(&mut self.mark, &mut other.mark);
    }

    /// Draw the header and the box, which fill the height there is. True when
    /// what the box holds changed. `drop_target` says a dragged file would land
    /// here, which the box shows.
    pub fn ui(&mut self, ui: &mut egui::Ui, env: &Env, drop_target: bool) -> bool {
        self.area = Some((
            ui.ctx().cumulative_frame_nr(),
            ui.available_rect_before_wrap(),
        ));
        let mut changed = self.title_row(ui, env);

        let dragging = ui.ctx().input(|i| !i.raw.hovered_files.is_empty());
        let accent = dragging && drop_target;
        match &self.content {
            Content::Text => {
                let mark = self.mark.as_mut();
                if text_box(ui, self.id, &mut self.text, self.hint, None, accent, mark) {
                    self.mark = None;
                    self.name = None;
                    self.file = None;
                    self.path = None;
                    self.changed = false;
                    self.problem = None;
                    changed = true;
                }
            }
            Content::Big { path, bytes } => note_box(
                ui,
                accent,
                &file_name(path),
                &format!("{} · read when you run it", human_bytes(*bytes)),
            ),
            Content::Open(doc) => note_box(
                ui,
                accent,
                "The open document",
                &format!("{} · {}", short_source(doc), human_bytes(doc.byte_len)),
            ),
            Content::Held(text) => note_box(
                ui,
                accent,
                "Too big to show",
                &format!(
                    "{} · used as it is when you run it",
                    human_bytes(text.len() as u64)
                ),
            ),
        }
        changed
    }

    /// The header: the title, what the box holds (or why a file could not be
    /// used), and the buttons to fill or empty it.
    fn title_row(&mut self, ui: &mut egui::Ui, env: &Env) -> bool {
        let mut changed = false;
        header(
            ui,
            self.title,
            |_| {},
            |ui| {
                // Right to left: Clear is the right-most.
                if ui
                    .add_enabled(!self.is_empty(), egui::Button::new("Clear"))
                    .on_hover_text("Empty this box")
                    .clicked()
                {
                    self.clear();
                    changed = true;
                }
                let open = ui
                    .add_enabled(env.open_doc.is_some(), egui::Button::new("Open document"))
                    .on_hover_text("Use the document open in the main window")
                    .on_disabled_hover_text("No document is open in the main window");
                if open.clicked() {
                    if let Some(doc) = env.open_doc {
                        self.use_document(doc.clone(), env.tool_bytes);
                        changed = true;
                    }
                }
                if ui
                    .button("Open file…")
                    .on_hover_text("Read a JSON file into this box")
                    .clicked()
                {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("JSON", &["json", "ndjson", "jsonl", "log", "txt"])
                        .pick_file()
                    {
                        self.load_file(&path);
                        changed = true;
                    }
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    // (Cut off, a label says all of itself on hover.)
                    if let Some(problem) = &self.problem {
                        ui.add(
                            egui::Label::new(RichText::new(problem).color(error_color(ui)))
                                .truncate(),
                        );
                    } else if let Some(name) = self.heading() {
                        ui.add(egui::Label::new(RichText::new(&name).weak()).truncate());
                    }
                });
            },
        );
        changed
    }
}

/// A document's source in a few words: a file by its name, others as they
/// label themselves.
fn short_source(doc: &Document) -> String {
    match &doc.source {
        DocumentSource::File(path) => file_name(path),
        other => other.label(),
    }
}

/// Two boxes, one above the other, sharing the height there is. True when
/// either changed.
pub(super) fn stacked(
    ui: &mut egui::Ui,
    env: &Env,
    first: &mut Operand,
    second: &mut Operand,
) -> bool {
    let target = drop_target(&[&*first, &*second]);
    // Besides the gap, egui puts its item spacing after the first box.
    let spaces = STACK_GAP + ui.spacing().item_spacing.y;
    let height = ((ui.available_height() - spaces) / 2.0).floor().max(0.0);
    let size = egui::vec2(ui.available_width(), height);
    let mut changed = false;
    ui.allocate_ui(size, |ui| {
        changed |= first.ui(ui, env, target == 0);
    });
    ui.add_space(STACK_GAP);
    ui.allocate_ui(size, |ui| {
        changed |= second.ui(ui, env, target == 1);
    });
    changed
}

/// The files dropped on the window this frame.
pub(super) fn dropped_files(ctx: &egui::Context) -> Vec<PathBuf> {
    ctx.input(|i| {
        i.raw
            .dropped_files
            .iter()
            .map(|f| f.path().to_path_buf())
            .filter(|p| !p.as_os_str().is_empty())
            .collect()
    })
}

/// Which of a page's boxes a dropped file goes to: the first one that is
/// empty, or the last when none is.
pub(super) fn drop_target(boxes: &[&Operand]) -> usize {
    target_of(boxes.iter().map(|b| b.is_empty()), boxes.len())
}

fn target_of(mut empty: impl Iterator<Item = bool>, count: usize) -> usize {
    empty
        .position(|is_empty| is_empty)
        .unwrap_or(count.saturating_sub(1))
}

/// Put dropped files in a page's boxes, one each as [`drop_target`] says. True
/// when there was anything to put.
pub(super) fn deliver(boxes: &mut [&mut Operand], paths: Vec<PathBuf>) -> bool {
    let mut any = false;
    for path in paths {
        let at = target_of(boxes.iter().map(|b| b.is_empty()), boxes.len());
        if let Some(target) = boxes.get_mut(at) {
            target.load_file(&path);
            any = true;
        }
    }
    any
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scratch_dir::ScratchDir;

    /// What the tools take, unless the user has changed it.
    const TOOL_BYTES: u64 = crate::settings::DEFAULT_TOOLS_BYTES;

    fn temp_dir(name: &str) -> ScratchDir {
        ScratchDir::new("operand", name)
    }

    fn operand() -> Operand {
        Operand::new("Document", "t", "hint")
    }

    #[test]
    fn moved_text_that_fits_a_box_goes_in_it_and_bigger_text_is_held_unseen() {
        let mut o = operand();
        let dir = temp_dir("moved");
        let path = dir.join("a.json");
        std::fs::write(&path, "[1]").unwrap();
        o.load_file(&path);
        assert_eq!(o.label(), Some("a.json"));
        o.set_moved(Arc::from("[2]"));
        assert_eq!(o.text(), "[2]");
        assert!(matches!(o.input(), Some(Input::Text(text)) if text == "[2]"));
        // Still called by the file it came from, and said to be changed.
        assert_eq!(o.label(), Some("a.json"));
        assert!(o.changed());
        assert_eq!(o.heading().as_deref(), Some("a.json (changed)"));

        let big: Arc<str> = Arc::from(format!("[{}]", "1,".repeat(TEXT_LIMIT as usize) + "1"));
        o.set_moved(big.clone());
        assert!(!o.is_empty());
        assert_eq!(o.text().len(), big.len());
        assert!(matches!(o.input(), Some(Input::Text(text)) if text.len() == big.len()));
        assert!(
            o.changed(),
            "a document that was held unseen is changed too"
        );
        assert_eq!(o.label(), Some("a.json"));
        // Clearing empties it, and typing goes in the text box again.
        o.clear();
        assert!(o.is_empty());
        assert!(o.input().is_none());
        assert!(!o.changed());
        assert_eq!(o.heading(), None);
    }

    #[test]
    fn a_document_that_a_move_changed_is_saved_where_and_as_it_was_and_then_is_unchanged() {
        let mut o = operand();
        let dir = temp_dir("saved");
        let path = dir.join("orders.json");
        std::fs::write(&path, "[1]").unwrap();
        o.load_file(&path);
        assert!(o.can_save(), "text in the box can be written");
        assert!(!o.changed());
        o.set_moved(Arc::from("[2]"));
        // Offered in its folder, under its name.
        assert_eq!(o.save_folder(), Some(&*dir));
        assert_eq!(o.save_name("left.json"), "orders.json");
        assert_eq!(o.text_to_save().as_deref(), Some("[2]"));
        o.saved_as(&path);
        assert!(!o.changed());
        assert_eq!(o.heading().as_deref(), Some("orders.json"));

        // Typed text has no file: the fallback name, no folder, nothing changed.
        let mut typed = operand();
        typed.set_text("[3]");
        assert_eq!(typed.save_name("right.json"), "right.json");
        assert_eq!(typed.save_folder(), None);
        assert_eq!(typed.text_to_save().as_deref(), Some("[3]"));
        // A move gives it no name either, but says it is changed.
        typed.set_moved(Arc::from("[4]"));
        assert_eq!(typed.heading().as_deref(), Some("(changed)"));
        assert_eq!(typed.save_name("right.json"), "right.json");
        // Typing in it again is a new text: not changed, and no longer anyone's file.
        o.set_text("[5]");
        assert_eq!(o.save_name("left.json"), "left.json");
        assert!(!o.changed());
    }

    #[test]
    fn what_is_not_text_in_the_box_is_not_saved_from_here() {
        let mut o = operand();
        assert!(!o.can_save(), "an empty box");
        assert!(o.text_to_save().is_none());
        let dir = temp_dir("big-not-saved");
        let path = dir.join("big.json");
        let big = format!("[{}]", "1,".repeat(TEXT_LIMIT as usize) + "1");
        std::fs::write(&path, &big).unwrap();
        o.load_file(&path);
        assert!(
            !o.can_save(),
            "a file that is read when the tool runs is on disk as it is"
        );
        assert!(o.text_to_save().is_none());
    }

    #[test]
    fn a_box_with_only_white_space_is_empty() {
        let mut o = operand();
        assert!(o.is_empty() && o.input().is_none());
        o.set_text("  \n ");
        assert!(o.is_empty() && o.input().is_none());
        o.set_text("[1]");
        assert!(!o.is_empty());
        assert!(matches!(o.input(), Some(Input::Text(t)) if t == "[1]"));
    }

    #[test]
    fn a_small_file_is_read_into_the_box() {
        let dir = temp_dir("small");
        let path = dir.join("a.json");
        std::fs::write(&path, "\u{feff}[1, 2]").unwrap();
        let mut o = operand();
        o.load_file(&path);
        assert_eq!(o.text(), "[1, 2]", "the byte-order mark is dropped");
        assert_eq!(o.source_file(), Some("a.json"));
        assert!(o.problem.is_none());
    }

    #[test]
    fn a_big_file_is_kept_as_a_path() {
        let dir = temp_dir("big");
        let path = dir.join("big.json");
        std::fs::File::create(&path)
            .unwrap()
            .set_len(TEXT_LIMIT + 1)
            .unwrap();
        let mut o = operand();
        o.set_text("old");
        o.load_file(&path);
        assert!(o.text().is_empty());
        assert!(matches!(o.input(), Some(Input::File(p)) if p == path));
        assert!(!o.is_empty());
    }

    #[test]
    fn a_file_that_cannot_be_read_leaves_the_box_as_it_was() {
        let mut o = operand();
        o.set_text("[1]");
        o.load_file(&temp_dir("none").join("nope.json"));
        assert_eq!(o.text(), "[1]");
        assert!(o
            .problem
            .as_deref()
            .is_some_and(|p| p.contains("nope.json")));

        let dir = temp_dir("binary");
        let path = dir.join("b.bin");
        std::fs::write(&path, [0xff, 0xfe, 0x00]).unwrap();
        o.load_file(&path);
        assert_eq!(o.text(), "[1]");
        assert!(o.problem.is_some());

        o.load_file(&dir);
        assert!(o
            .problem
            .as_deref()
            .is_some_and(|p| p.contains("not a file")));
    }

    #[test]
    fn the_open_document_is_shared_not_copied() {
        let doc = Arc::new(jsonquery_core::load_text("[1]").unwrap());
        let mut o = operand();
        o.use_document(doc.clone(), TOOL_BYTES);
        assert!(!o.is_empty());
        assert!(matches!(o.input(), Some(Input::Document(d)) if Arc::ptr_eq(&d, &doc)));
        o.clear();
        assert!(o.is_empty() && o.input().is_none());
    }

    #[test]
    fn only_a_file_gives_a_name_for_a_save() {
        let mut o = operand();
        o.use_document(
            Arc::new(jsonquery_core::load_text("[1]").unwrap()),
            TOOL_BYTES,
        );
        assert_eq!(
            o.name.as_deref(),
            Some("(pasted JSON)"),
            "shown in the title row"
        );
        assert_eq!(o.source_file(), None, "but it is not a file name");

        let dir = temp_dir("open-file");
        let path = dir.join("orders.json");
        std::fs::write(&path, "[1]").unwrap();
        let doc = jsonquery_core::load(&path).unwrap();
        o.use_document(Arc::new(doc), TOOL_BYTES);
        assert_eq!(o.source_file(), Some("orders.json"));

        // Typing over it makes it text again, which came from no file.
        o.set_text("[2]");
        assert_eq!(o.source_file(), None);
    }

    #[test]
    fn a_document_the_tools_would_refuse_is_not_held() {
        let big = Arc::new(Document::from_value(
            serde_json::json!([1]),
            DocumentSource::Pasted,
            TOOL_BYTES + 1,
            std::time::Duration::ZERO,
        ));
        let mut o = operand();
        o.set_text("[1]");
        o.use_document(big, TOOL_BYTES);
        assert_eq!(o.text(), "[1]", "the box is as it was");
        assert!(matches!(o.input(), Some(Input::Text(_))));
        assert!(
            o.problem
                .as_deref()
                .is_some_and(|p| p.contains("more than")),
            "{:?}",
            o.problem
        );

        let fits = Arc::new(Document::from_value(
            serde_json::json!([1]),
            DocumentSource::Pasted,
            TOOL_BYTES,
            std::time::Duration::ZERO,
        ));
        o.use_document(fits, TOOL_BYTES);
        assert!(matches!(o.input(), Some(Input::Document(_))));
        assert!(o.problem.is_none());
    }

    #[test]
    fn what_the_tools_take_is_what_the_user_set() {
        let doc = |bytes| {
            Arc::new(Document::from_value(
                serde_json::json!([1]),
                DocumentSource::Pasted,
                bytes,
                std::time::Duration::ZERO,
            ))
        };
        let mut o = operand();
        // Over a lower limit than the default…
        o.use_document(doc(10 * 1024 * 1024), 5 * 1024 * 1024);
        assert!(o.input().is_none());
        let problem = o.problem.clone().expect("refused");
        assert!(problem.contains("more than the 5.0 MB"), "{problem}");
        // …and under a higher one than the default.
        o.use_document(doc(TOOL_BYTES * 4), TOOL_BYTES * 8);
        assert!(matches!(o.input(), Some(Input::Document(_))));
        assert!(o.problem.is_none());
    }

    #[test]
    fn a_document_kept_on_disk_is_refused_by_a_page_that_needs_it_in_memory_even_under_the_limit() {
        // The user keeps files on disk from a lower size than the tools take: a
        // document of 1 MB is kept on disk and under what the tools take.
        let dir = temp_dir("on-disk-small");
        let path = dir.join("small.json");
        std::fs::write(&path, "[1, 2]").unwrap();
        let file = std::fs::File::open(&path).unwrap();
        let doc = jsonquery_core::load_open_file(&file, DocumentSource::File(path), 1).unwrap();
        assert!(doc.is_lazy() && doc.byte_len < TOOL_BYTES);
        let doc = Arc::new(doc);

        let mut other = operand();
        other.use_document(doc.clone(), TOOL_BYTES);
        assert!(other.input().is_none(), "not held");
        let problem = other.problem.clone().expect("said why");
        assert!(
            problem.contains("kept on disk") && problem.contains("Settings"),
            "{problem}"
        );

        // Format writes it from the file, whatever its size.
        let mut format = operand().and_documents_on_disk();
        format.use_document(doc, TOOL_BYTES);
        assert!(format.problem.is_none());
        assert!(matches!(format.input(), Some(Input::Document(_))));
    }

    #[test]
    fn a_page_that_works_from_the_file_takes_a_document_kept_on_disk_of_any_size() {
        let dir = temp_dir("on-disk");
        let path = dir.join("big.json");
        std::fs::write(&path, "[1, 2]").unwrap();
        let file = std::fs::File::open(&path).unwrap();
        let doc = jsonquery_core::load_open_file(&file, DocumentSource::File(path), 1).unwrap();
        assert!(doc.is_lazy());
        // Said to be bigger than any tool takes.
        let mut big = doc;
        big.byte_len = TOOL_BYTES * 10;
        let big = Arc::new(big);

        let mut other = operand();
        other.use_document(big.clone(), TOOL_BYTES);
        assert!(other.problem.is_some() && other.input().is_none());

        let mut format = operand().and_documents_on_disk();
        format.use_document(big, TOOL_BYTES);
        assert!(format.problem.is_none());
        assert!(matches!(format.input(), Some(Input::Document(_))));
    }

    #[test]
    fn swapping_keeps_the_titles() {
        let mut a = Operand::new("Left", "a", "");
        let mut b = Operand::new("Right", "b", "");
        a.set_text("1");
        b.set_text("2");
        a.swap_with(&mut b);
        assert_eq!((a.text(), b.text()), ("2", "1"));
        assert_eq!((a.title, b.title), ("Left", "Right"));
    }

    #[test]
    fn dropped_files_fill_the_empty_boxes_first() {
        let dir = temp_dir("deliver");
        let one = dir.join("one.json");
        let two = dir.join("two.json");
        let three = dir.join("three.json");
        std::fs::write(&one, "1").unwrap();
        std::fs::write(&two, "2").unwrap();
        std::fs::write(&three, "3").unwrap();

        let mut a = Operand::new("A", "a", "");
        let mut b = Operand::new("B", "b", "");
        assert_eq!(drop_target(&[&a, &b]), 0);
        assert!(deliver(&mut [&mut a, &mut b], vec![one, two]));
        assert_eq!((a.text(), b.text()), ("1", "2"));

        // Both are full: the last one is replaced.
        assert_eq!(drop_target(&[&a, &b]), 1);
        deliver(&mut [&mut a, &mut b], vec![three]);
        assert_eq!((a.text(), b.text()), ("1", "3"));

        assert!(!deliver(&mut [&mut a, &mut b], Vec::new()));
    }
}

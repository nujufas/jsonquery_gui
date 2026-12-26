//! The history pane: the strip at the right of the main window that lists what was opened
//! and run (`history.rs`), the newest first. It looks and works as the workspace pane at the
//! left does (`workspace_pane.rs`), and takes its rows' tags, its pictures and its
//! dragging from it.
//!
//! * A click picks a row, which is then shown in full under the list, with its buttons; a
//!   double click opens it (a query is put in the box and not run, and the page of a tool is
//!   put back as it was, not run either); a right click has the
//!   menu; and a row can be dragged to the place it belongs in.
//! * It is not there until the clock at the right of the status bar is clicked, and it folds to
//!   a strip at the right edge, as the workspace does at the left.
//!
//! As the workspace's, the pane only says what it wants done ([`Action`]).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use eframe::egui::{self, FontId, Rect, TextStyle};

use crate::app::human_bytes;
use crate::history::{ago, now, Entry, History, What};
use crate::pane_header;
use crate::settings::{size_text, PaneView};
use crate::text_menu;
use crate::theme::Theme;
use crate::tools::Tool;
use crate::workspace::ItemKind;
use crate::workspace_pane::{self, drag, icons, Env, Front};

/// How wide the pane is the first time, the least it can be dragged to, and the narrowest
/// window it has room in: the workspace pane's.
pub const DEFAULT_WIDTH: f32 = workspace_pane::DEFAULT_WIDTH;
pub const MIN_WIDTH: f32 = workspace_pane::MIN_WIDTH;
pub const MIN_WINDOW_WIDTH: f32 = workspace_pane::MIN_WINDOW_WIDTH;

/// The narrowest window that has room for both panes: in a narrower one the workspace is
/// folded while the history is shown.
pub const BOTH_WINDOW_WIDTH: f32 = 1100.0;

/// What the two panes leave between them, at least.
pub const MIDDLE_WIDTH: f32 = 400.0;

/// Two lines: what it is, and where and when.
const ROW_HEIGHT: f32 = 36.0;

/// How much of an entry is looked through by the filter, and shown under the list.
const MOST_SEARCHED: usize = 16 * 1024;
const MOST_SHOWN: usize = 4_000;

/// How high the text under the list may be before it scrolls.
const DETAILS_HEIGHT: f32 = 132.0;

/// What the clock says it is.
const ABOUT: &str = "History — the queries and tools you ran and the files you opened";

/// What the pane asks the app to do.
#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    /// Open it where it belongs, as an item of the workspace is; a query is run if `run`.
    Open {
        what: What,
        run: bool,
    },
    /// Open this file in the box called `title` on the page of `tool`, which is shown.
    OpenIn {
        tool: Tool,
        title: &'static str,
        path: PathBuf,
    },
    /// Put this query in the box, and open the form that saves it in the workspace.
    Save(What),
    Remove(What),
    Clear,
    /// Keep the history after the app closes, or no longer.
    SetKeep(bool),
    SetView(PaneView),
}

/// Which entries the list shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Group {
    #[default]
    All,
    Queries,
    Files,
    Tools,
}

impl Group {
    const ALL: [Self; 4] = [Self::All, Self::Queries, Self::Files, Self::Tools];

    fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Queries => "Queries",
            Self::Files => "Files",
            Self::Tools => "Tools",
        }
    }

    fn takes(self, what: &What) -> bool {
        match self {
            Self::All => true,
            Self::Queries => what.is_query(),
            Self::Files => matches!(what, What::File(_) | What::Url(_)),
            Self::Tools => matches!(what, What::Tool(_)),
        }
    }
}

/// The row that is being dragged.
struct Carried(What);

/// The files of the list that are not there. They are looked for on a thread of their own:
/// a disk that is slow, or gone, would hold the window up.
#[derive(Default)]
struct Missing {
    found: Arc<Mutex<HashSet<PathBuf>>>,
    looking: Arc<AtomicBool>,
    /// The history whose files were looked for last ([`History::revision`]).
    asked: Option<u64>,
}

impl Missing {
    /// Look for the files of `history` again, if it has changed since the last time.
    fn look(&mut self, ctx: &egui::Context, history: &History) {
        let revision = Some(history.revision());
        if self.asked == revision || self.looking.swap(true, Ordering::AcqRel) {
            return;
        }
        self.asked = revision;
        let files: HashSet<PathBuf> = history
            .entries()
            .iter()
            .flat_map(|entry| entry.what.files())
            .map(Path::to_owned)
            .collect();
        let (found, looking) = (self.found.clone(), self.looking.clone());
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let gone = files.into_iter().filter(|path| !path.exists()).collect();
            *found.lock().unwrap_or_else(PoisonError::into_inner) = gone;
            looking.store(false, Ordering::Release);
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        });
    }

    /// The first of the files of `what` that is gone, if one is.
    fn of(&self, what: &What) -> Option<PathBuf> {
        let files = what.files();
        if files.is_empty() {
            return None;
        }
        let found = self.found.lock().unwrap_or_else(PoisonError::into_inner);
        let gone = files.into_iter().find(|path| found.contains(*path))?;
        Some(gone.to_owned())
    }
}

#[derive(Default)]
pub struct HistoryPane {
    filter: String,
    group: Group,
    selected: Option<What>,
    missing: Missing,
    /// *Clear history…* was chosen, and is asked about.
    clearing: bool,
    was_focused: bool,
    actions: Vec<Action>,
}

impl HistoryPane {
    /// What the pane has asked the app to do since it was last asked.
    pub fn take_actions(&mut self) -> Vec<Action> {
        std::mem::take(&mut self.actions)
    }

    /// The pane, in the room that it has.
    pub fn pane(&mut self, ui: &mut egui::Ui, history: &History, env: &Env<'_>) {
        let ctx = ui.ctx().clone();
        self.look_for_files(&ctx, history);
        // "5 min ago" is another number in a while.
        ctx.request_repaint_after_secs(30.0);
        if let Some(what) = &self.selected {
            if !history.entries().iter().any(|entry| entry.what == *what) {
                self.selected = None;
            }
        }

        self.header(ui, history);
        self.filter_and_chips(ui);
        egui::Panel::bottom("history_details")
            .resizable(false)
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                self.details_ui(ui, env);
                if let Some(error) = history.error() {
                    let error = egui::RichText::new(error).small();
                    ui.add(egui::Label::new(error.color(crate::theme::error_color(ui))).wrap());
                }
            });
        self.list_ui(ui, history, env);
        self.carry(ui, env);
    }

    /// See which files are gone: when the list of them changes, and when the window gets the
    /// focus back, as another program may have moved one.
    fn look_for_files(&mut self, ctx: &egui::Context, history: &History) {
        let focused = ctx.input(|i| i.viewport().focused.unwrap_or(true));
        if focused && !self.was_focused {
            self.missing.asked = None;
        }
        self.was_focused = focused;
        self.missing.look(ctx, history);
    }

    /// The strip of the folded pane, which opens it if there is `room` for it.
    pub fn rail(&mut self, ui: &mut egui::Ui, room: bool) {
        let strip = workspace_pane::Strip {
            button: "history unfold",
            to_the_right: false,
            show: "Show the history",
            no_room: "Make the window wider to show the history",
            picture: icons::clock,
            about: ABOUT,
        };
        if strip.show(ui, room) {
            self.actions.push(Action::SetView(PaneView::Open));
        }
    }

    fn header(&mut self, ui: &mut egui::Ui, history: &History) {
        ui.horizontal(|ui| {
            pane_header::title(ui, "History");
            pane_header::pinned_right(ui, |ui| {
                if icons::button(ui, "history fold", |painter, c, color| {
                    icons::pointer(painter, c, true, color);
                })
                .on_hover_text("Fold the history away")
                .clicked()
                {
                    self.actions.push(Action::SetView(PaneView::Rail));
                }
                let more = icons::button(ui, "history menu", icons::dots)
                    .on_hover_text("Remember it, or clear it");
                egui::Popup::menu(&more).show(|ui| self.menu_items(ui, history));
            });
        });
        let line = match history.path().filter(|_| history.is_kept()) {
            Some(path) => format!("Kept in {}", workspace_pane::abbreviate(path)),
            None => "Kept until the app closes".to_owned(),
        };
        let hover = format!(
            "{line}\n{} of {}",
            human_bytes(history.size()),
            size_text(history.limit())
        );
        let line = egui::Label::new(egui::RichText::new(line).small().weak()).truncate();
        ui.add(line.show_tooltip_when_elided(false))
            .on_hover_text(hover);
    }

    fn menu_items(&mut self, ui: &mut egui::Ui, history: &History) {
        let mut keep = history.is_kept();
        if ui
            .checkbox(&mut keep, "Remember history after closing")
            .clicked()
        {
            self.actions.push(Action::SetKeep(keep));
            ui.close();
        }
        ui.separator();
        let any = !history.entries().is_empty();
        if ui
            .add_enabled(any, egui::Button::new("Clear history…"))
            .clicked()
        {
            self.clearing = true;
            ui.close();
        }
        if ui.button("Hide the history").clicked() {
            self.actions.push(Action::SetView(PaneView::Hidden));
            ui.close();
        }
    }

    fn filter_and_chips(&mut self, ui: &mut egui::Ui) {
        let filter = ui.add(
            egui::TextEdit::singleline(&mut self.filter)
                .id(egui::Id::new("history_filter"))
                .hint_text("Filter…")
                .desired_width(f32::INFINITY),
        );
        text_menu::attach(&filter, &self.filter, text_menu::Kind::Typed);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for group in Group::ALL {
                let label = egui::RichText::new(group.label()).small();
                if ui.selectable_label(self.group == group, label).clicked() {
                    self.group = group;
                }
            }
        });
    }

    /// The entries that the filter and the chips leave.
    fn shown<'a>(&self, history: &'a History) -> Vec<&'a Entry> {
        let needle = self.filter.trim().to_lowercase();
        let has = |text: &str| {
            let end = text.floor_char_boundary(MOST_SEARCHED);
            text[..end].to_lowercase().contains(&needle)
        };
        history
            .entries()
            .iter()
            .filter(|entry| self.group.takes(&entry.what))
            .filter(|entry| {
                needle.is_empty()
                    || entry.on.as_deref().is_some_and(has)
                    || match &entry.what {
                        What::Query { text, .. } | What::Url(text) => has(text),
                        What::File(path) => has(&path.display().to_string()),
                        What::Tool(run) => run.any(has),
                    }
            })
            .collect()
    }

    fn list_ui(&mut self, ui: &mut egui::Ui, history: &History, env: &Env<'_>) {
        let entries = self.shown(history);
        let height = ui.available_height().max(40.0);
        if entries.is_empty() {
            ui.allocate_ui(egui::vec2(ui.available_width(), height), |ui| {
                ui.add_space(8.0);
                let said = if history.entries().is_empty() {
                    "The queries and tools you run and the files you open are listed here."
                } else {
                    "Nothing in the history matches."
                };
                ui.label(egui::RichText::new(said).small().weak());
            });
            return;
        }
        let time = now();
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            egui::ScrollArea::vertical()
                .id_salt("history_list")
                .max_height(height)
                .auto_shrink([false, false])
                .show_rows(ui, ROW_HEIGHT, entries.len(), |ui, range| {
                    for entry in &entries[range] {
                        self.row_ui(ui, entry, time, env);
                    }
                });
        });
    }

    fn row_ui(&mut self, ui: &mut egui::Ui, entry: &Entry, time: u64, env: &Env<'_>) {
        let what = &entry.what;
        // (By when it was: a new entry on top moves the rows, and not what is done to one.)
        let id = egui::Id::new(("history_row", badge(what), entry.at));
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), ROW_HEIGHT),
            egui::Sense::hover(),
        );
        let response = ui.interact(rect, id, egui::Sense::click_and_drag());
        if ui.is_rect_visible(rect) {
            self.paint_row(ui, rect, &response, entry, time);
        }
        if response.drag_started_by(egui::PointerButton::Primary) {
            response.dnd_set_drag_payload(Carried(what.clone()));
        }
        if response.clicked() {
            self.selected = Some(what.clone());
        }
        if response.double_clicked() {
            self.open(what, false);
        }
        response.context_menu(|ui| {
            self.selected = Some(what.clone());
            self.row_menu(ui, what, env);
        });
    }

    fn paint_row(
        &self,
        ui: &egui::Ui,
        rect: Rect,
        response: &egui::Response,
        entry: &Entry,
        time: u64,
    ) {
        let visuals = ui.visuals().clone();
        let painter = ui.painter_at(rect);
        if self.selected.as_ref() == Some(&entry.what) {
            painter.rect_filled(rect, 2.0, visuals.selection.bg_fill.linear_multiply(0.5));
        } else if response.hovered() {
            painter.rect_filled(rect, 2.0, visuals.widgets.hovered.weak_bg_fill);
        }
        let body: FontId = TextStyle::Body.resolve(ui.style());
        let small: FontId = TextStyle::Small.resolve(ui.style());
        let weak = visuals.weak_text_color();
        let gone = self.missing.of(&entry.what);
        let lifted = egui::DragAndDrop::payload::<Carried>(ui.ctx())
            .is_some_and(|carried| carried.0 == entry.what);
        let color = if gone.is_some() || lifted {
            weak
        } else {
            visuals.text_color()
        };

        // (A tool's tag is grey, as a document's is: it is the word that tells them apart.)
        let kind = entry.what.kind().unwrap_or(ItemKind::Document);
        let (background, foreground) = workspace_pane::badge_colors(kind, Theme::of(&visuals));
        let tag = badge(&entry.what).to_owned();
        let tag = painter.layout_no_wrap(tag, small.clone(), foreground);
        let (first, second) = (rect.top() + 11.0, rect.top() + 26.0);
        let tag_rect = Rect::from_center_size(
            egui::pos2(rect.right() - tag.size().x / 2.0 - 8.0, first),
            egui::vec2(tag.size().x + 8.0, tag.size().y + 2.0),
        );
        painter.rect_filled(tag_rect, tag_rect.height() / 2.0, background);
        painter.galley(tag_rect.center() - tag.size() / 2.0, tag, foreground);

        let left = rect.left() + 4.0;
        let line = |text: String, font: FontId, color, right: f32, y: f32| {
            let mut job = egui::text::LayoutJob::simple_singleline(text, font, color);
            job.wrap = egui::text::TextWrapping::truncate_at_width((right - left).max(10.0));
            let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
            painter.galley(egui::pos2(left, y - galley.size().y / 2.0), galley, color);
        };
        line(
            entry.what.title(),
            body,
            color,
            tag_rect.left() - 4.0,
            first,
        );

        let when = painter.layout_no_wrap(ago(entry.at, time), small.clone(), weak);
        let when_at = egui::pos2(
            rect.right() - 4.0 - when.size().x,
            second - when.size().y / 2.0,
        );
        painter.galley(when_at, when, weak);
        let place = match (gone, &entry.what) {
            // (Of a tool's files, it may be any.)
            (Some(path), What::Tool(_)) => {
                let name = path.file_name().unwrap_or(path.as_os_str());
                format!("Not found: {}", name.to_string_lossy())
            }
            (Some(_), _) => "Not found".to_owned(),
            (None, _) => place_of(entry),
        };
        line(place, small, weak, when_at.x - 6.0, second);
    }

    /// The menu of a right click on a row.
    fn row_menu(&mut self, ui: &mut egui::Ui, what: &What, env: &Env<'_>) {
        if ui.button(open_label(what, env.front)).clicked() {
            self.open(what, false);
            ui.close();
        }
        if what.is_query() {
            let can_run = env.doc.is_some();
            if ui
                .add_enabled(can_run, egui::Button::new("Run"))
                .on_disabled_hover_text("Open a document first")
                .clicked()
            {
                self.open(what, true);
                ui.close();
            }
        }
        if let What::Tool(_) = what {
            if ui.button("Run").clicked() {
                self.open(what, true);
                ui.close();
            }
        }
        let copy = match what {
            What::Query { .. } => Some("Copy the query"),
            What::File(_) => Some("Copy the path"),
            What::Url(_) => Some("Copy the address"),
            What::Tool(_) => None,
        };
        if copy.is_some_and(|copy| ui.button(copy).clicked()) {
            ui.ctx().copy_text(what.text(usize::MAX));
            ui.close();
        }
        if what.is_query() && ui.button("Save to Workspace…").clicked() {
            self.actions.push(Action::Save(what.clone()));
            ui.close();
        }
        ui.separator();
        if ui.button("Remove from the history").clicked() {
            self.actions.push(Action::Remove(what.clone()));
            ui.close();
        }
    }

    fn open(&mut self, what: &What, run: bool) {
        // A file that is gone may be back: what the app says of it is what counts.
        self.missing.asked = None;
        self.actions.push(Action::Open {
            what: what.clone(),
            run,
        });
    }

    /// Under the list: the question before the history is cleared, or the entry that is
    /// picked, in full, with its buttons.
    fn details_ui(&mut self, ui: &mut egui::Ui, env: &Env<'_>) {
        ui.add_space(4.0);
        if self.clearing {
            ui.label("Clear the whole history?");
            ui.horizontal(|ui| {
                if ui.button("Clear").clicked() {
                    self.actions.push(Action::Clear);
                    self.clearing = false;
                }
                let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
                if ui.button("Cancel").clicked() || escape {
                    self.clearing = false;
                }
            });
            return;
        }
        let Some(what) = self.selected.clone() else {
            ui.label(
                egui::RichText::new("Pick a row to see it here.")
                    .small()
                    .weak(),
            );
            return;
        };
        let mut text = what.text(MOST_SHOWN / 2);
        if text.len() > MOST_SHOWN {
            text.truncate(text.floor_char_boundary(MOST_SHOWN));
            text.push('…');
        }
        egui::ScrollArea::vertical()
            .id_salt("history_details_text")
            .max_height(DETAILS_HEIGHT)
            .min_scrolled_height(DETAILS_HEIGHT)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                let text = egui::RichText::new(text).small().monospace();
                ui.add(egui::Label::new(text).wrap());
            });
        ui.horizontal_wrapped(|ui| {
            if ui.button(open_label(&what, env.front)).clicked() {
                self.open(&what, false);
            }
            if let What::Tool(_) = what {
                let run = ui.button("Run").on_hover_text("Open it and run it");
                if run.clicked() {
                    self.open(&what, true);
                }
            }
            if what.is_query() {
                if ui
                    .add_enabled(env.doc.is_some(), egui::Button::new("Run"))
                    .on_hover_text("Open it and run it")
                    .on_disabled_hover_text("Open a document first")
                    .clicked()
                {
                    self.open(&what, true);
                }
                if ui
                    .button("Save…")
                    .on_hover_text("Save this query in the workspace…")
                    .clicked()
                {
                    self.actions.push(Action::Save(what.clone()));
                }
            }
        });
    }

    /// What is done with a row that is being dragged: the place it would be opened in is
    /// lit and said beside the pointer, and let go there, it is opened.
    fn carry(&mut self, ui: &egui::Ui, env: &Env<'_>) {
        let ctx = ui.ctx();
        let Some(carried) = egui::DragAndDrop::payload::<Carried>(ctx) else {
            return;
        };
        let what = &carried.0;
        let (down, released) = ctx.input(|i| (i.pointer.any_down(), i.pointer.any_released()));
        let boxes = match env.front {
            Front::Tool(tool) => env.tools.box_areas(tool, ctx.cumulative_frame_nr()),
            Front::Query => Vec::new(),
        };
        let drops = drag::Drops {
            places: &env.places,
            boxes: &boxes,
            front: env.front,
        };
        let pointer = ctx.pointer_interact_pos();
        let onto = pointer.and_then(|at| match what.kind() {
            Some(kind) => drag::landing(kind, &drops, at),
            // A tool that ran is put down anywhere beside the panes: its page is shown.
            None => env
                .places
                .main
                .filter(|area| area.contains(at))
                .map(|area| (area, None)),
        });
        if !down {
            let _ = egui::DragAndDrop::take_payload::<Carried>(ctx);
            // (Neither: the button went up where the window was not told.)
            let Some((_, title)) = onto.filter(|_| released) else {
                return;
            };
            self.selected = Some(what.clone());
            match (title, what, env.front) {
                (Some(title), What::File(path), Front::Tool(tool)) => {
                    self.actions.push(Action::OpenIn {
                        tool,
                        title,
                        path: path.clone(),
                    });
                }
                _ => self.open(what, false),
            }
            return;
        }
        // Beside the pointer, a long query is its beginning.
        let mut name: String = what.title();
        if let Some((end, _)) = name.char_indices().nth(48) {
            name.truncate(end);
            name.push('…');
        }
        if let Some((area, _)) = onto {
            drag::light_place(ui, area);
        }
        if let Some(at) = pointer {
            let text = match onto {
                Some((_, Some(title))) => drag::put_in_text(&name, title),
                Some((_, None)) => match (what.kind(), what) {
                    (Some(kind), _) => drag::put_text(kind, env.front, &name),
                    (None, What::Tool(run)) => format!("Open “{name}” in {}", run.tool().label()),
                    (None, _) => name,
                },
                None => name,
            };
            drag::show_ghost(ctx, at, &text);
        }
    }
}

fn open_label(what: &What, front: Front) -> &'static str {
    what.kind()
        .map_or("Open", |kind| workspace_pane::labels(kind, front).0)
}

/// What the tag of a row says.
fn badge(what: &What) -> &'static str {
    match (what, what.kind()) {
        (_, Some(kind)) => kind.badge(),
        (What::Tool(run), None) => match run.tool() {
            Tool::Merge => "merge",
            Tool::Format => "format",
            Tool::Diff => "diff",
            Tool::Patch => "patch",
            Tool::Validate => "validate",
            Tool::Create => "create",
        },
        (_, None) => "",
    }
}

/// The second line of a row: what a query ran on, the folder of a file, how a tool's page
/// was set.
fn place_of(entry: &Entry) -> String {
    match &entry.what {
        What::Query { .. } => entry.on.clone().unwrap_or_default(),
        What::File(path) => path
            .parent()
            .map(|folder: &Path| workspace_pane::abbreviate(folder))
            .unwrap_or_default(),
        What::Url(_) => "Web address".to_owned(),
        What::Tool(run) => run.about(),
    }
}

/// The small button in the status bar that shows the history or hides it: a clock, dimmed
/// while neither the pane nor its strip is shown.
pub fn status_button(ui: &mut egui::Ui, view: &mut PaneView) {
    let shown = *view != PaneView::Hidden;
    let weak = ui.visuals().weak_text_color();
    let response = icons::button(ui, "history", |painter, c, color| {
        icons::clock(painter, c, if shown { color } else { weak });
    });
    let hint = if shown {
        "Click to hide it."
    } else {
        "Click to show it at the right of the window."
    };
    if response.on_hover_text(format!("{ABOUT}\n{hint}")).clicked() {
        *view = if shown {
            PaneView::Hidden
        } else {
            PaneView::Open
        };
    }
}

/// What the tests look at.
#[cfg(test)]
impl HistoryPane {
    pub fn selected(&self) -> Option<&What> {
        self.selected.as_ref()
    }

    pub fn is_missing(&self, what: &What) -> bool {
        self.missing.of(what).is_some()
    }
}

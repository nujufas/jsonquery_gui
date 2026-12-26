//! The Tools: a second native window (an egui *viewport*, like the tutorial)
//! that holds the small utilities that go with the main viewer:
//!
//! * **Merge JSON** — several files into one, with a jq filter (`merge.rs`);
//! * **Format JSON** — pretty-print, minify, sort the keys (`format.rs`);
//! * **Diff JSON** — what differs between two documents, as a list and as a
//!   JSON Patch (`diff.rs`);
//! * **Patch JSON** — apply a JSON Patch or a JSON Merge Patch (`patch.rs`);
//! * **Validate Schema** — check a document against a JSON Schema
//!   (`validate.rs`);
//! * **Create Schema** — make a JSON Schema of a document, with the patterns its
//!   strings have (`create.rs`).
//!
//! The logic of each is in `crates/query` and the work runs on the worker
//! thread (`jobs.rs`); a page here only collects what the tool needs, shows what
//! came out, and asks the app — through a [`Request`], the way the tutorial
//! does — to do whatever has to be done outside the window: start a job, open
//! a result in the main window, save a file.
//!
//! The window looks like the main window, and is made of the same parts
//! (`widgets.rs`): a row of tabs on top, one for each tool; a command row with
//! the page's main button and options, as the Query row has Run; two panes, each
//! with a heading, its buttons and a line in a header, as Source and Results
//! have; and a status bar at the bottom. The JSON a tool works on goes in the
//! same kind of box everywhere (`operand.rs`). Explanations are tooltips rather
//! than paragraphs.
//!
//! On a desktop it is a *deferred* viewport — eframe redraws the window by
//! itself and calls back into the app through its lock (`App::satellite_frame`)
//! — so it keeps working when the main window is not being redrawn, which is
//! the case once something covers the main window completely (GNOME sends no
//! redraw callbacks then). Where there are no real windows (an embedded
//! viewport; the headless tests) it is an immediate viewport, drawn inside the
//! main window's frame, and egui shows it as a floating window.
//!
//! The Tools need not be a window. They can be *docked*: the main window then has
//! a row of tabs on top — [`QUERY_TAB`], which is the window as it has always
//! been (the source field, the query, Source and Results), and one for each tool —
//! and shows what the tab in front holds, in all the room there is. The main window
//! is what the app is for, and with the Tools in it nothing of it is out of reach.
//! The [`DOCK_ICON`] button (`dock_button`) at the right end of the Tools window's
//! row of tabs docks them ([`Place`]); the [`UNDOCK_ICON`] button (`undock_button`),
//! in the main window's status bar beside the ⚙ and nowhere else, takes them out
//! again. The place is kept for the next run (`settings`), and
//! they start as a window. The pages do not know the difference: the main window
//! draws their row of tabs and their status line (`App::tab_strip`,
//! `Tools::status_bar`), and leaves the files dropped on it and the keys pressed in
//! it to the page in front.

mod create;
mod diff;
mod format;
pub(crate) mod jobs;
pub(crate) mod line_edit;
mod merge;
mod operand;
pub(crate) mod past;
mod patch;
mod shared;
mod side_by_side;
mod validate;
mod widgets;

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use eframe::egui::{self, RichText};
use jsonquery_core::Document;
use jsonquery_query::tutorial::tools::{self as lessons, Setting, ToolExample};

use crate::pane_header;
use crate::settings::FileLimits;
use crate::worker::MergeOutcome;
use create::Create;
use diff::Diff;
use format::Format;
pub use jobs::Job;
use jobs::Outcome;
use merge::Merge;
use past::PastRun;
use patch::Patch;
use shared::{Env, Shared};
use validate::Validate;
use widgets::ERROR;

/// How a page is set, when it is filled from outside (`Tools::fill_page`,
/// [`Tools::open_past`]): the tool, and its options.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PageSetting {
    Merge {
        filter: String,
    },
    Format(jsonquery_query::reformat::Options),
    Diff,
    /// A JSON Merge Patch (RFC 7386) rather than a list of operations (RFC 6902).
    Patch {
        merge_patch: bool,
    },
    Validate {
        check_formats: bool,
    },
    Create(jsonquery_query::infer::Options),
}

impl PageSetting {
    pub fn tool(&self) -> Tool {
        match self {
            PageSetting::Merge { .. } => Tool::Merge,
            PageSetting::Format(_) => Tool::Format,
            PageSetting::Diff => Tool::Diff,
            PageSetting::Patch { .. } => Tool::Patch,
            PageSetting::Validate { .. } => Tool::Validate,
            PageSetting::Create(_) => Tool::Create,
        }
    }
}

/// What the window asks the app to do.
pub enum Request {
    /// Start a merge on the worker; its answer comes back to
    /// [`Tools::merge_done`] under the same `gen`.
    Merge {
        paths: Vec<PathBuf>,
        filter: String,
        gen: u64,
        cancel: Arc<AtomicBool>,
    },
    /// Start a job on the worker; its answer comes back to [`Tools::job_done`]
    /// under the same `tool` and `gen`.
    Job {
        tool: Tool,
        job: Job,
        gen: u64,
        cancel: Arc<AtomicBool>,
    },
    /// Show the document in the main window.
    Open(Arc<Document>),
    /// Write the document to `path`.
    Save { doc: Arc<Document>, path: PathBuf },
    /// Write the text to `path`.
    SaveText { text: Arc<str>, path: PathBuf },
    /// Write a document that is kept as its file to `path`, laid out as Format was
    /// asked to, a piece at a time.
    SaveFormatted {
        streamed: jobs::Streamed,
        path: PathBuf,
    },
    /// Show the value at this JSON Pointer in the document open in the main
    /// window.
    Show(String),
}

/// How the pages are shown in a frame.
#[derive(Clone, Copy)]
enum Showing {
    /// In a window of their own. `own_input`: the files dropped on it are the
    /// pages'; not so when it is embedded in the main window's frame, which shares
    /// the main window's input and so has taken them.
    Window { own_input: bool },
    /// As a tab of the main window, which draws the row of tabs and the status line
    /// and has left the files dropped on it to the page.
    Docked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Merge,
    Format,
    Diff,
    Patch,
    Validate,
    Create,
}

impl Tool {
    const ALL: [Tool; 6] = [
        Tool::Merge,
        Tool::Format,
        Tool::Diff,
        Tool::Patch,
        Tool::Validate,
        Tool::Create,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Tool::Merge => "Merge JSON",
            Tool::Format => "Format JSON",
            Tool::Diff => "Diff JSON",
            Tool::Patch => "Patch JSON",
            Tool::Validate => "Validate Schema",
            Tool::Create => "Create Schema",
        }
    }
}

/// The page of a tool the tutorial's lessons are about.
fn tool_of(tool: lessons::Tool) -> Tool {
    match tool {
        lessons::Tool::Merge => Tool::Merge,
        lessons::Tool::Format => Tool::Format,
        lessons::Tool::Diff => Tool::Diff,
        lessons::Tool::Patch => Tool::Patch,
        lessons::Tool::Validate => Tool::Validate,
        lessons::Tool::Create => Tool::Create,
    }
}

/// What the main window paints an error in.
pub const ERROR_COLOR: egui::Color32 = ERROR;

/// The ⚓ on the button that docks the Tools in the main window.
pub const DOCK_ICON: &str = "⚓";

/// The 🗗 (two windows, one over the other) on the button that undocks the Tools
/// again, into a window of their own.
pub const UNDOCK_ICON: &str = "🗗";

/// What the first tab of the main window says while the Tools are docked: the window
/// as it is without them, the one the app is for.
pub const QUERY_TAB: &str = "Json Query";

/// Where the Tools are shown, and where they open.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Place {
    /// A window of their own.
    #[default]
    Window,
    /// Tabs of the main window, beside the [`QUERY_TAB`].
    Docked,
}

pub struct Tools {
    place: Place,
    /// In a window of their own: the window is open. (Docked, the Tools are in the
    /// main window all the time.)
    window_open: bool,
    /// Where the Tools are asked to go, once the frame that asked has been drawn
    /// (see [`Tools::request_place`]).
    moving: Option<Place>,
    /// Docked: the [`QUERY_TAB`] is the one in front, and not a tool's.
    query_front: bool,
    tool: Tool,
    merge: Merge,
    format: Format,
    diff: Diff,
    patch: Patch,
    validate: Validate,
    create: Create,
    shared: Shared,
    /// The most the tools take (see `Env::tool_bytes`).
    tool_bytes: u64,
    /// From what size a result is kept on disk (see `Env::keep_bytes`).
    keep_bytes: u64,
    icon: Option<Arc<egui::IconData>>,
}

impl Default for Tools {
    fn default() -> Self {
        Self {
            place: Place::Window,
            window_open: false,
            moving: None,
            query_front: true,
            tool: Tool::Merge,
            merge: Merge::default(),
            format: Format::default(),
            diff: Diff::default(),
            patch: Patch::default(),
            validate: Validate::default(),
            create: Create::default(),
            shared: Shared::default(),
            tool_bytes: crate::settings::DEFAULT_TOOLS_BYTES,
            keep_bytes: jsonquery_core::LAZY_THRESHOLD,
            icon: None,
        }
    }
}

pub(crate) fn viewport_id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("jsonquery_tools_window")
}

impl Tools {
    /// Open the Tools where they were left: their window — or, if it is open
    /// already, bring it to the front — or, docked, the tab of the tool they were
    /// on (they are in the main window all the time).
    pub fn open_or_focus(&mut self, ctx: &egui::Context) {
        match self.place {
            Place::Window if self.window_open => {
                ctx.send_viewport_cmd_to(viewport_id(), egui::ViewportCommand::Focus);
            }
            Place::Window => self.window_open = true,
            Place::Docked => self.query_front = false,
        }
    }

    /// Showing, in a window that is open or docked in the main window.
    #[cfg(test)]
    pub fn is_open(&self) -> bool {
        self.window_open || self.is_docked()
    }

    /// Open in a window of their own.
    pub fn in_window(&self) -> bool {
        self.window_open && self.place == Place::Window
    }

    /// Tabs of the main window.
    pub fn is_docked(&self) -> bool {
        self.place == Place::Docked
    }

    /// Where they are shown, and where they open next.
    pub fn place(&self) -> Place {
        self.place
    }

    /// Start out in `place` — as the settings have it. (For a move while the
    /// app runs, [`Tools::request_place`].)
    pub fn use_place(&mut self, place: Place) {
        self.place = place;
    }

    /// Ask for the Tools to be moved to `place` once the frame is drawn. A page is
    /// drawn in one place a frame — its ids are the same in a window and in the
    /// main window, so drawing it in both would make its widgets clash — and so it
    /// cannot move part-way through one.
    pub fn request_place(&mut self, place: Place) {
        self.moving = Some(place);
    }

    /// Make the move that was asked for, after the frame. True when the Tools
    /// went to the other place.
    pub fn apply_place_request(&mut self) -> bool {
        let Some(place) = self.moving.take() else {
            return false;
        };
        let moved = self.place != place;
        self.place = place;
        match place {
            // The window is gone, and the page that was in it is in front.
            Place::Docked => {
                self.window_open = false;
                self.query_front = false;
            }
            Place::Window => self.window_open = true,
        }
        moved
    }

    /// The window of the Tools was closed: stop showing it. What the Tools hold is
    /// kept for when they are opened again.
    pub fn close(&mut self) {
        self.window_open = false;
    }

    /// Docked, with the page of a tool in front: it is what the main window shows,
    /// in place of the [`QUERY_TAB`].
    pub fn page_in_front(&self) -> bool {
        self.is_docked() && !self.query_front
    }

    /// Bring the [`QUERY_TAB`] to the front — for whatever has just been put in
    /// it: a document, a value to show, a list of hits, a query to run. (Nothing
    /// changes where there is no tab to bring forward.)
    pub fn show_query(&mut self) {
        self.query_front = true;
    }

    /// The limits on files from now on: the most the tools take, all of a job's
    /// documents together, and the size from which a result is kept on disk.
    pub fn use_limits(&mut self, limits: &FileLimits) {
        self.tool_bytes = limits.tools();
        self.keep_bytes = limits.keep_on_disk();
    }

    /// Open the window on `tool`'s page.
    #[cfg(test)]
    pub fn open_on(&mut self, ctx: &egui::Context, tool: Tool) {
        self.tool = tool;
        self.open_or_focus(ctx);
    }

    /// The tool whose page is the one that is in front (or that opens), and so what
    /// the pane of the workspace is for.
    pub fn current_tool(&self) -> Tool {
        self.tool
    }

    /// Show `tool`'s page: its window, opened or brought to the front, or, docked,
    /// its tab.
    pub fn show_tool(&mut self, ctx: &egui::Context, tool: Tool) {
        self.tool = tool;
        self.open_or_focus(ctx);
    }

    /// The text in the box called `title` on `tool`'s page, if it is text that a
    /// save would write (not a file that was not read into the box, nor the
    /// document that is open in the main window).
    pub fn text_in_box(&self, tool: Tool, title: &str) -> Option<Arc<str>> {
        let operand = match tool {
            Tool::Validate => self.validate.operand_ref(title),
            Tool::Patch => self.patch.operand_ref(title),
            Tool::Merge | Tool::Format | Tool::Diff | Tool::Create => None,
        }?;
        operand.text_to_save()
    }

    /// Put the file `path`, from the workspace, in the page of `tool` that takes
    /// one (the schema of Validate, the patch of Patch), and, if there is one,
    /// the file `sample` in its Document box, show the page — and, with a sample,
    /// run it: what is asked of the app is given.
    pub fn use_workspace_files(
        &mut self,
        ctx: &egui::Context,
        tool: Tool,
        path: &Path,
        sample: Option<&Path>,
    ) -> Option<Request> {
        let request = match tool {
            Tool::Validate => self.validate.use_files(path, sample),
            Tool::Patch => self.patch.use_files(path, sample),
            Tool::Merge | Tool::Format | Tool::Diff | Tool::Create => None,
        };
        self.show_tool(ctx, tool);
        request
    }

    /// Open the document in the file `path`, from the workspace, on `tool`'s page: in
    /// the box the page works on (Diff: the first side that is empty, else the right;
    /// Merge: one more file in its list), and show the page.
    pub fn open_document(&mut self, ctx: &egui::Context, tool: Tool, path: &Path) {
        match tool {
            Tool::Merge => self.merge.add([path.to_owned()]),
            Tool::Format => self.format.open_document(path),
            Tool::Diff => self.diff.open_document(path),
            Tool::Patch => self.patch.open_document(path),
            Tool::Validate => self.validate.open_document(path),
            Tool::Create => self.create.open_document(path),
        }
        self.show_tool(ctx, tool);
    }

    /// Where the boxes of `tool`'s page were drawn, as of `frame`, by title: what a
    /// document carried out of the workspace may be put down on (Merge has none: its list
    /// is the whole page).
    pub fn box_areas(&self, tool: Tool, frame: u64) -> Vec<(&'static str, egui::Rect)> {
        let operands = match tool {
            Tool::Merge => Vec::new(),
            Tool::Format => self.format.operands(),
            Tool::Diff => self.diff.operands(),
            Tool::Patch => self.patch.operands(),
            Tool::Validate => self.validate.operands(),
            Tool::Create => self.create.operands(),
        };
        operands
            .into_iter()
            .filter_map(|o| Some((o.title(), o.area_at(frame)?)))
            .collect()
    }

    /// Open the document in the file `path`, from the workspace, in the box called
    /// `title` on `tool`'s page, and show the page.
    pub fn open_document_in(&mut self, ctx: &egui::Context, tool: Tool, title: &str, path: &Path) {
        match tool {
            Tool::Merge => self.merge.add([path.to_owned()]),
            Tool::Format => self.format.open_document_in(title, path),
            Tool::Diff => self.diff.open_document_in(title, path),
            Tool::Patch => self.patch.open_document_in(title, path),
            Tool::Validate => self.validate.open_document_in(title, path),
            Tool::Create => self.create.open_document_in(title, path),
        }
        self.show_tool(ctx, tool);
    }

    /// Fill `tool`'s page with `files`, in the order of its boxes (Diff: the left and
    /// the right; Patch: the document and the patch; Validate: the document and the
    /// schema; Merge: its list), show the page, and run it once every box it needs is
    /// full: what the command line's `--diff` and the others ask for.
    pub fn open_files(
        &mut self,
        ctx: &egui::Context,
        tool: Tool,
        files: &[PathBuf],
    ) -> Option<Request> {
        let request = match (tool, files) {
            (_, []) => None,
            (Tool::Merge, files) => self.merge.use_files(files),
            (Tool::Diff, [left]) => self.diff.use_files(left, None),
            (Tool::Diff, [left, right, ..]) => self.diff.use_files(left, Some(right)),
            (Tool::Patch, [document]) => {
                self.patch.open_document(document);
                None
            }
            (Tool::Patch, [document, patch, ..]) => self.patch.use_files(patch, Some(document)),
            (Tool::Validate, [document]) => {
                self.validate.open_document(document);
                None
            }
            (Tool::Validate, [document, schema, ..]) => {
                self.validate.use_files(schema, Some(document))
            }
            (Tool::Format, [file, ..]) => self.format.use_file(file),
            (Tool::Create, [file, ..]) => self.create.use_file(file),
        };
        self.show_tool(ctx, tool);
        request
    }

    /// Put the samples of a Tools lesson of the tutorial in the page of its tool,
    /// set the page as the lesson has it, and show the page — and, with `run`, run
    /// it: what is asked of the app is given. (Merge's samples are files: they are
    /// written to a folder of the system's temporary one first.)
    pub fn try_example(
        &mut self,
        ctx: &egui::Context,
        example: &ToolExample,
        run: bool,
    ) -> Option<Request> {
        let text = |i: usize| example.samples.get(i).map_or("", |s| s.text);
        let tool = tool_of(example.tool());
        let request = match example.setting {
            Setting::Merge { filter } => match merge::sample_files(example) {
                Ok(paths) => self.merge.use_sample(paths, filter, run),
                Err(error) => {
                    self.shared.say(
                        Tool::Merge,
                        format!("Could not write the samples: {error}"),
                        true,
                    );
                    None
                }
            },
            Setting::Format(options) => self.format.use_sample(text(0), options, run),
            Setting::Diff => self.diff.use_sample(text(0), text(1), run),
            Setting::Patch { merge_patch } => {
                self.patch.use_sample(text(0), text(1), merge_patch, run)
            }
            Setting::Validate { check_formats } => {
                self.validate
                    .use_sample(text(0), text(1), check_formats, run)
            }
            Setting::Create(options) => self.create.use_sample(text(0), options, run),
        };
        self.show_tool(ctx, tool);
        request
    }

    /// Put `texts` in the boxes of the page `setting` is for (Merge: `files` in its
    /// list), set the page as `setting` says, and show it — and, with `run`, run it:
    /// what is asked of the app is given. What the MCP server's `show_in_tool` does.
    #[cfg(feature = "mcp")]
    pub fn fill_page(
        &mut self,
        ctx: &egui::Context,
        setting: &PageSetting,
        texts: &[String],
        files: Vec<PathBuf>,
        run: bool,
    ) -> Option<Request> {
        let text = |i: usize| texts.get(i).map_or("", String::as_str);
        let (tool, request) = match setting {
            PageSetting::Merge { filter } => {
                (Tool::Merge, self.merge.use_sample(files, filter, run))
            }
            PageSetting::Format(options) => {
                (Tool::Format, self.format.use_sample(text(0), *options, run))
            }
            PageSetting::Diff => (Tool::Diff, self.diff.use_sample(text(0), text(1), run)),
            PageSetting::Patch { merge_patch } => (
                Tool::Patch,
                self.patch.use_sample(text(0), text(1), *merge_patch, run),
            ),
            PageSetting::Validate { check_formats } => (
                Tool::Validate,
                self.validate
                    .use_sample(text(0), text(1), *check_formats, run),
            ),
            PageSetting::Create(options) => {
                (Tool::Create, self.create.use_sample(text(0), *options, run))
            }
        };
        self.show_tool(ctx, tool);
        request
    }

    /// `tool`'s page as it is, for the history: how it is set and what is in its boxes.
    pub fn past_run(&self, tool: Tool) -> PastRun {
        let (setting, operands) = match tool {
            Tool::Merge => return self.merge.past_run(),
            Tool::Format => (self.format.setting(), self.format.operands()),
            Tool::Diff => (PageSetting::Diff, self.diff.operands()),
            Tool::Patch => (self.patch.setting(), self.patch.operands()),
            Tool::Validate => (self.validate.setting(), self.validate.operands()),
            Tool::Create => (self.create.setting(), self.create.operands()),
        };
        PastRun {
            setting,
            inputs: operands.into_iter().map(|o| o.past_input()).collect(),
        }
    }

    /// Put a page back as it was when `past` ran, show it, and, with `run`, run it: what
    /// is asked of the app is given.
    pub fn open_past(&mut self, ctx: &egui::Context, past: &PastRun, run: bool) -> Option<Request> {
        let inputs = &past.inputs;
        let request = match &past.setting {
            PageSetting::Merge { filter } => {
                let files: Vec<PathBuf> = past.files().map(Path::to_owned).collect();
                let run = run && !files.is_empty();
                self.merge.use_sample(files, filter, run)
            }
            PageSetting::Format(options) => self.format.open_past(*options, inputs, run),
            PageSetting::Diff => self.diff.open_past(inputs, run),
            PageSetting::Patch { merge_patch } => self.patch.open_past(*merge_patch, inputs, run),
            PageSetting::Validate { check_formats } => {
                self.validate.open_past(*check_formats, inputs, run)
            }
            PageSetting::Create(options) => self.create.open_past(*options, inputs, run),
        };
        self.show_tool(ctx, past.tool());
        request
    }

    /// Put `text` in the box called `title` on `tool`'s page.
    #[cfg(test)]
    pub fn fill(&mut self, tool: Tool, title: &str, text: &str) {
        let operand = match tool {
            Tool::Merge => None,
            Tool::Format => self.format.operand(title),
            Tool::Diff => self.diff.operand(title),
            Tool::Patch => self.patch.operand(title),
            Tool::Validate => self.validate.operand(title),
            Tool::Create => self.create.operand(title),
        };
        operand
            .unwrap_or_else(|| panic!("there is no box called {title:?} on {tool:?}"))
            .set_text(text);
    }

    /// The text in the box called `title` on `tool`'s page.
    #[cfg(test)]
    pub fn box_text(&mut self, tool: Tool, title: &str) -> String {
        let operand = match tool {
            Tool::Merge => None,
            Tool::Format => self.format.operand(title),
            Tool::Diff => self.diff.operand(title),
            Tool::Patch => self.patch.operand(title),
            Tool::Validate => self.validate.operand(title),
            Tool::Create => self.create.operand(title),
        };
        operand
            .unwrap_or_else(|| panic!("there is no box called {title:?} on {tool:?}"))
            .text()
            .to_owned()
    }

    /// The schema of the Create Schema page as it is now: as made, or as changed.
    #[cfg(test)]
    pub fn created_schema(&self) -> Option<String> {
        self.create.schema_text()
    }

    /// Read the file at `path` into the box called `title` on `tool`'s page, as
    /// "Open file…" does.
    #[cfg(test)]
    pub fn fill_file(&mut self, tool: Tool, title: &str, path: &Path) {
        let operand = match tool {
            Tool::Merge => None,
            Tool::Format => self.format.operand(title),
            Tool::Diff => self.diff.operand(title),
            Tool::Patch => self.patch.operand(title),
            Tool::Validate => self.validate.operand(title),
            Tool::Create => self.create.operand(title),
        };
        operand
            .unwrap_or_else(|| panic!("there is no box called {title:?} on {tool:?}"))
            .load_file(path);
    }

    /// Put `paths` in the Merge tool's list (after the files already there)
    /// and show it — what dropping several files on the main window does.
    pub fn add_files(&mut self, ctx: &egui::Context, paths: Vec<PathBuf>) {
        self.tool = Tool::Merge;
        self.merge.add(paths);
        self.open_or_focus(ctx);
    }

    /// The answer to a [`Request::Merge`]. One from a merge that has since
    /// been cancelled or replaced is dropped.
    pub fn merge_done(&mut self, gen: u64, result: Result<MergeOutcome, String>) {
        self.merge.done(gen, result);
    }

    /// The answer to a [`Request::Job`]. One to a job that has since been
    /// replaced is dropped.
    pub fn job_done(&mut self, tool: Tool, gen: u64, result: Result<Outcome, String>) {
        fn pick<T>(
            result: Result<Outcome, String>,
            from: impl FnOnce(Outcome) -> Option<T>,
        ) -> Result<T, String> {
            result.and_then(|outcome| {
                from(outcome).ok_or_else(|| "the answer was for another tool".to_owned())
            })
        }
        match tool {
            Tool::Merge => {}
            Tool::Format => self.format.done(
                gen,
                pick(result, |o| match o {
                    Outcome::Format(f) => Some(f),
                    _ => None,
                }),
            ),
            Tool::Diff => self.diff.done(
                gen,
                pick(result, |o| match o {
                    Outcome::Diff(d) => Some(d),
                    _ => None,
                }),
            ),
            Tool::Patch => self.patch.done(
                gen,
                pick(result, |o| match o {
                    Outcome::Patch(p) => Some(p),
                    _ => None,
                }),
            ),
            Tool::Validate => self.validate.done(
                gen,
                pick(result, |o| match o {
                    Outcome::Validate(v) => Some(v),
                    _ => None,
                }),
            ),
            Tool::Create => self.create.done(
                gen,
                pick(result, |o| match o {
                    Outcome::Create(c) => Some(c),
                    _ => None,
                }),
            ),
        }
    }

    /// A save finished; says so if it was one this window asked for.
    pub fn saved(&mut self, path: &Path) {
        if let Some((tool, _)) = self
            .shared
            .saving
            .take_if(|(_, saving)| saving.as_path() == path)
        {
            self.shared
                .say(tool, format!("Saved to {}", path.display()), false);
            // A document of the Diff page is that file now, and is no longer changed.
            if tool == Tool::Diff {
                self.diff.saved(path);
            }
        }
    }

    /// A save failed; says so if it was one this window asked for.
    pub fn save_failed(&mut self, error: &str) {
        if let Some((tool, _)) = self.shared.saving.take() {
            self.shared
                .say(tool, format!("Could not save: {error}"), true);
            if tool == Tool::Diff {
                self.diff.save_failed();
            }
        }
    }

    /// Where the arrow of difference `block` of the Diff page's side-by-side view that
    /// points to `into` was drawn at the last frame.
    #[cfg(test)]
    pub fn diff_arrow(
        &self,
        block: usize,
        into: jsonquery_query::diff::Side,
    ) -> Option<egui::Pos2> {
        self.diff.arrow(block, into)
    }

    /// Make the dialogs that ask where a document of the Diff page is saved answer
    /// `path` (or be cancelled), in this thread.
    #[cfg(test)]
    pub fn answer_save_dialogs_with(&self, path: Option<PathBuf>) {
        diff::tests::answer_save_dialogs_with(path);
    }

    /// The window the page is shown in. The same every frame it is open: egui
    /// patches the real window to match a builder that changed.
    pub fn builder(&mut self) -> egui::ViewportBuilder {
        let icon = self
            .icon
            .get_or_insert_with(|| Arc::new(crate::app_icon()))
            .clone();
        egui::ViewportBuilder::default()
            .with_title(crate::title_of("Tools"))
            .with_inner_size([900.0, 580.0])
            .with_min_inner_size([760.0, 440.0])
            .with_app_id(crate::APP_ID)
            .with_icon(icon)
    }

    /// One frame of the window when it is a window of its own, redrawn by
    /// eframe by itself. `open_doc` is the document open in the main window.
    /// Returns what the window asks the app to do, if anything.
    pub fn window_frame(
        &mut self,
        ui: &mut egui::Ui,
        open_doc: Option<&Arc<Document>>,
    ) -> Option<Request> {
        self.contents(ui, Showing::Window { own_input: true }, open_doc)
    }

    /// Draw the window (if open) for this frame as an immediate viewport, inside
    /// the main window's frame — where there are no real windows to redraw by
    /// themselves. `open_doc` is the document open in the main window, which the
    /// tools can work on. Returns what the window asks the app to do, if
    /// anything.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        open_doc: Option<&Arc<Document>>,
    ) -> Option<Request> {
        if !self.in_window() {
            return None;
        }

        let builder = self.builder();
        let mut request = None;
        let mut close = false;
        ctx.show_viewport_immediate(viewport_id(), builder, |ui, class| {
            close = ui.ctx().input(|i| i.viewport().close_requested());
            // An embedded window shares the main window's input, and so its
            // dropped files — which the main window has already taken.
            let own_input = class != egui::ViewportClass::EmbeddedWindow;
            request = self.contents(ui, Showing::Window { own_input }, open_doc);
        });
        if close {
            self.window_open = false;
        }
        request
    }

    /// One frame of the page of the tool whose tab is in front, docked: in `ui`,
    /// the room the main window has left between its row of tabs and its status
    /// bar. `open_doc` is the document open in the main window. Returns what the
    /// page asks the app to do, if anything.
    pub fn docked_page(
        &mut self,
        ui: &mut egui::Ui,
        open_doc: Option<&Arc<Document>>,
    ) -> Option<Request> {
        self.contents(ui, Showing::Docked, open_doc)
    }

    fn contents(
        &mut self,
        ui: &mut egui::Ui,
        showing: Showing,
        open_doc: Option<&Arc<Document>>,
    ) -> Option<Request> {
        // The same ids in a window and in the main window, so that what a page keeps
        // (scrolling, the caret in a box) is still there when the Tools move.
        let scope = egui::UiBuilder::new().id(egui::Id::new("jsonquery_tools"));
        ui.scope_builder(scope, |ui| self.pages(ui, showing, open_doc))
            .inner
    }

    fn pages(
        &mut self,
        ui: &mut egui::Ui,
        showing: Showing,
        open_doc: Option<&Arc<Document>>,
    ) -> Option<Request> {
        self.shared.expire(ui.ctx());
        let own_input = match showing {
            Showing::Window { own_input } => {
                egui::Panel::top("tools_tabs").show(ui, |ui| self.tabs(ui));
                egui::Panel::bottom("tools_status").show(ui, |ui| self.status_bar(ui));
                own_input
            }
            // The main window has drawn those, and leaves the files dropped on it to
            // the page in front.
            Showing::Docked => true,
        };

        // The page takes what is left: its command row, then its two panes.
        let mut env = Env {
            open_doc,
            own_input,
            tool_bytes: self.tool_bytes,
            keep_bytes: self.keep_bytes,
            shared: &mut self.shared,
        };
        let mut request = match self.tool {
            Tool::Merge => self.merge.ui(ui, &mut env),
            Tool::Format => self.format.ui(ui, &mut env),
            Tool::Diff => self.diff.ui(ui, &mut env),
            Tool::Patch => self.patch.ui(ui, &mut env),
            Tool::Validate => self.validate.ui(ui, &mut env),
            Tool::Create => self.create.ui(ui, &mut env),
        };

        // A schema made to be checked: the document and the schema go to Validate
        // Schema, which shows and checks them.
        if let Some(schema) = self.create.take_handoff() {
            request = self.validate.check(self.create.document(), &schema);
            self.tool = Tool::Validate;
            ui.ctx().request_repaint();
        }

        // A save the window asked for: remember which, to say how it went.
        if let Some(
            Request::Save { path, .. }
            | Request::SaveText { path, .. }
            | Request::SaveFormatted { path, .. },
        ) = &request
        {
            self.shared.saving = Some((self.tool, path.clone()));
            self.shared.say(self.tool, "Saving…", false);
        }
        request
    }

    /// The tools, as tabs: what the Tree and Text tabs of the main window's
    /// panes are. At the right end, the way to dock them in the main window.
    fn tabs(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            for tool in Tool::ALL {
                ui.selectable_value(&mut self.tool, tool, tool.label());
            }
            pane_header::pinned_right(ui, |ui| {
                if dock_button(ui) {
                    self.request_place(Place::Docked);
                }
            });
        });
    }

    /// The tabs of the main window while the Tools are docked in it: [`QUERY_TAB`],
    /// which is the window as it is without them, and one for each tool.
    pub fn main_tabs(&mut self, ui: &mut egui::Ui) {
        if ui.selectable_label(self.query_front, QUERY_TAB).clicked() {
            self.query_front = true;
        }
        for tool in Tool::ALL {
            let selected = !self.query_front && self.tool == tool;
            if ui.selectable_label(selected, tool.label()).clicked() {
                self.query_front = false;
                self.tool = tool;
            }
        }
    }

    /// What the page says about its result, then the line about what was last
    /// done (a save, a copy), as the main window's status bar says such things.
    /// The main window shows it as its own while a tool's tab is in front.
    pub fn status_bar(&mut self, ui: &mut egui::Ui) {
        // The bar keeps its height when there is nothing to say.
        let row = ui.spacing().interact_size.y;
        ui.set_min_height(row);
        ui.horizontal_wrapped(|ui| {
            let said = match self.tool {
                Tool::Merge => self.merge.status_line(ui),
                Tool::Format => self.format.status_line(ui),
                Tool::Diff => self.diff.status_line(ui),
                Tool::Patch => self.patch.status_line(ui),
                Tool::Validate => self.validate.status_line(ui),
                Tool::Create => self.create.status_line(ui),
            };
            if let Some(notice) = self.shared.notice_for(self.tool) {
                if said {
                    ui.separator();
                }
                if notice.error {
                    ui.colored_label(ERROR, notice.text.as_str());
                } else {
                    ui.weak(notice.text.as_str());
                }
            }
        });
    }
}

/// Small, dimmed 🛠 button that opens the Tools window (or brings it to the
/// front if it's already open) — the same single-icon-plus-hover-text shape as
/// the tutorial and autocomplete buttons beside it.
pub fn button(ui: &mut egui::Ui, tools: &mut Tools) {
    let icon = RichText::new("🛠").color(ui.visuals().weak_text_color());
    if ui
        .button(icon)
        .on_hover_text(
            "Tools — merge, format, diff, patch, validate, create schemas.\n\
             Drop several files on the window to merge them.",
        )
        .clicked()
    {
        tools.open_or_focus(ui.ctx());
    }
}

/// Small, dimmed [`DOCK_ICON`] button, in the shape of the tutorial and theme
/// buttons, at the right end of the Tools window's row of tabs: the anchor docks the
/// Tools in the main window. Gives whether it was clicked, and the caller moves the
/// Tools (`Tools::request_place`).
pub fn dock_button(ui: &mut egui::Ui) -> bool {
    dim_button(
        ui,
        DOCK_ICON,
        false,
        "Dock the Tools in the main window, as tabs beside Json Query.\n\
         They keep what they hold.",
    )
}

/// The [`UNDOCK_ICON`] button that takes the docked Tools out of the main window
/// again, into a window of their own. It is the main window's one way out, in the
/// status bar beside the ⚙, and small as the buttons there are; the row of tabs has
/// none. Gives whether it was clicked, and the caller moves the Tools.
pub fn undock_button(ui: &mut egui::Ui) -> bool {
    dim_button(
        ui,
        UNDOCK_ICON,
        true,
        "Undock the Tools — open them in a window of their own.\n\
         They keep what they hold.",
    )
}

/// A single-icon-plus-hover-text button, dimmed like the tutorial's and theme's.
fn dim_button(ui: &mut egui::Ui, icon: &str, small: bool, tip: &str) -> bool {
    let icon = RichText::new(icon).color(ui.visuals().weak_text_color());
    let mut button = egui::Button::new(icon);
    if small {
        button = button.small();
    }
    ui.add(button).on_hover_text(tip).clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_save_the_window_asked_for_is_reported_on_the_page_that_asked() {
        let mut tools = Tools::default();
        tools.shared.saving = Some((Tool::Patch, PathBuf::from("/x/a.json")));

        // Someone else's save (the main window's) is none of its business.
        tools.saved(Path::new("/x/other.json"));
        assert!(tools.shared.saving.is_some());
        assert!(tools.shared.notice_for(Tool::Patch).is_none());

        tools.saved(Path::new("/x/a.json"));
        assert!(tools.shared.saving.is_none());
        let notice = tools.shared.notice_for(Tool::Patch).expect("it says so");
        assert_eq!(notice.text, "Saved to /x/a.json");
        assert!(!notice.error);
        assert!(tools.shared.notice_for(Tool::Format).is_none());
    }

    #[test]
    fn a_failed_save_is_an_error_line_but_only_if_the_window_asked() {
        let mut tools = Tools::default();
        tools.save_failed("disk full");
        assert!(tools.shared.notice_for(Tool::Format).is_none());

        tools.shared.saving = Some((Tool::Format, PathBuf::from("/x/a.json")));
        tools.save_failed("disk full");
        let notice = tools.shared.notice_for(Tool::Format).expect("it says so");
        assert_eq!(notice.text, "Could not save: disk full");
        assert!(notice.error);
        assert!(tools.shared.saving.is_none());
    }

    #[test]
    fn the_tools_are_a_window_until_docked_and_open_where_they_were_left() {
        let ctx = egui::Context::default();
        let mut tools = Tools::default();
        assert_eq!(tools.place(), Place::Window);
        assert!(!tools.is_open() && !tools.in_window() && !tools.is_docked());

        tools.open_or_focus(&ctx);
        assert!(tools.in_window() && !tools.is_docked());
        tools.close();
        assert!(!tools.is_open());
        assert_eq!(tools.place(), Place::Window, "closing forgets nothing");

        // Docked, they are in the main window from the start: there is nothing to
        // open, and no window.
        tools.use_place(Place::Docked);
        assert!(tools.is_docked() && tools.is_open());
        assert!(!tools.in_window());
    }

    #[test]
    fn a_move_asked_for_is_made_once_and_the_tools_are_there() {
        let mut tools = Tools::default();
        assert!(!tools.apply_place_request(), "nothing was asked");

        tools.request_place(Place::Docked);
        assert!(!tools.is_docked(), "nothing moves until the frame is drawn");
        assert!(tools.apply_place_request(), "it moved");
        assert!(tools.is_docked() && !tools.in_window());
        assert!(!tools.apply_place_request(), "and it was made once");

        // A move to where they already are is no move.
        tools.request_place(Place::Docked);
        assert!(!tools.apply_place_request(), "no move");
        assert!(tools.is_docked());

        // Out of the main window, they are a window that is open.
        tools.request_place(Place::Window);
        assert!(tools.apply_place_request());
        assert!(tools.in_window() && !tools.is_docked());
        // Closed, and docked again, they leave no window behind.
        tools.request_place(Place::Docked);
        tools.apply_place_request();
        tools.request_place(Place::Window);
        tools.apply_place_request();
        tools.close();
        assert!(!tools.in_window() && !tools.is_open());
    }

    #[test]
    fn docked_the_tab_in_front_is_jsonquerys_or_a_tools_and_a_move_goes_to_the_tool() {
        let ctx = egui::Context::default();
        let mut tools = Tools::default();
        assert!(!tools.page_in_front(), "not docked: no page in the way");

        // From the start the window is jsonquery.
        tools.use_place(Place::Docked);
        assert!(tools.is_docked() && !tools.page_in_front());

        // Opening the Tools (a drop of several files does) is going to a tool.
        tools.open_on(&ctx, Tool::Diff);
        assert!(tools.page_in_front());
        // What has to be seen in the Json Query tab brings it forward.
        tools.show_query();
        assert!(!tools.page_in_front() && tools.is_docked());

        // Docking from their window leaves the user with the tool they were on.
        let mut tools = Tools::default();
        tools.open_on(&ctx, Tool::Patch);
        tools.request_place(Place::Docked);
        tools.apply_place_request();
        assert!(tools.page_in_front());
        // And it is not forgotten when the Tools leave the main window and come back.
        tools.show_query();
        tools.request_place(Place::Window);
        tools.apply_place_request();
        assert!(!tools.page_in_front(), "a window has no tab in front");
        tools.request_place(Place::Docked);
        tools.apply_place_request();
        assert!(tools.page_in_front());
    }

    #[test]
    fn every_tool_has_a_page_in_the_list() {
        let labels: Vec<_> = Tool::ALL.iter().map(|t| t.label()).collect();
        assert_eq!(
            labels,
            [
                "Merge JSON",
                "Format JSON",
                "Diff JSON",
                "Patch JSON",
                "Validate Schema",
                "Create Schema"
            ]
        );
    }

    #[test]
    fn every_tools_lesson_of_the_tutorial_fills_its_page_as_it_says_and_runs_it() {
        use jobs::Job;
        let ctx = egui::Context::default();
        let examples = lessons::TOPICS
            .iter()
            .flat_map(|t| t.lessons)
            .flat_map(|l| l.examples);
        for example in examples {
            let at = example.caption;
            let tool = tool_of(example.tool());
            let mut tools = Tools::default();
            let request = tools.try_example(&ctx, example, true);
            assert!(tools.is_open(), "{at}: the page is shown");
            assert_eq!(tools.current_tool(), tool, "{at}");
            match (request, example.setting) {
                (Some(Request::Merge { paths, filter, .. }), Setting::Merge { filter: wanted }) => {
                    assert_eq!(filter, wanted, "{at}");
                    assert_eq!(paths.len(), example.samples.len(), "{at}");
                    for (path, sample) in paths.iter().zip(example.samples) {
                        assert_eq!(
                            path.file_name().and_then(|n| n.to_str()),
                            Some(sample.name),
                            "{at}"
                        );
                        assert_eq!(std::fs::read_to_string(path).unwrap(), sample.text, "{at}");
                    }
                }
                (
                    Some(Request::Job {
                        tool: asked, job, ..
                    }),
                    setting,
                ) => {
                    assert_eq!(asked, tool, "{at}");
                    match (job, setting) {
                        (Job::Format { options, .. }, Setting::Format(wanted)) => {
                            assert_eq!(options, wanted, "{at}")
                        }
                        (Job::Diff { take, edit, .. }, Setting::Diff) => {
                            assert!(take.is_none() && edit.is_none(), "{at}")
                        }
                        (
                            Job::Patch { merge_patch, .. },
                            Setting::Patch {
                                merge_patch: wanted,
                            },
                        ) => {
                            assert_eq!(merge_patch, wanted, "{at}")
                        }
                        (
                            Job::Validate { check_formats, .. },
                            Setting::Validate {
                                check_formats: wanted,
                            },
                        ) => assert_eq!(check_formats, wanted, "{at}"),
                        (Job::Create { options, .. }, Setting::Create(wanted)) => {
                            assert_eq!(options, wanted, "{at}")
                        }
                        _ => panic!("{at}: the job of another tool"),
                    }
                    let boxes = example.tool().boxes();
                    assert_eq!(boxes.len(), example.samples.len(), "{at}");
                    for (title, sample) in boxes.iter().zip(example.samples) {
                        assert_eq!(tools.box_text(tool, title), sample.text, "{at}: {title}");
                    }
                }
                _ => panic!("{at}: no request, or one of another tool"),
            }

            // Loaded, and not run: nothing is asked of the app, and the page is there.
            let mut tools = Tools::default();
            assert!(tools.try_example(&ctx, example, false).is_none(), "{at}");
            assert_eq!(tools.current_tool(), tool, "{at}");
        }
    }

    #[test]
    fn the_first_tab_and_the_buttons_that_move_the_tools_say_what_they_are() {
        assert_eq!(QUERY_TAB, "Json Query");
        assert_eq!(DOCK_ICON, "⚓");
        assert_eq!(UNDOCK_ICON, "🗗");
    }
}

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender};
use eframe::egui;
use jsonquery_core::{
    path_string, resolve, Document, DocumentSource, NodePath, PathSegment, Root, SourceMatches,
    ValueKind, ValueView,
};
use jsonquery_query::OutputFormat;
use serde_json::Value;

use self::issues_view::IssuesView;
use self::satellites::{Leaving, Satellite};
use crate::auto_run::AutoRun;
use crate::dock::{Central, Dock, Pane};
use crate::history::{self, History, What};
use crate::history_pane::{self, HistoryPane};
use crate::pane_header;
use crate::query_highlight;
use crate::query_suggest::{apply_suggestion, QuerySuggest};
use crate::settings::{PaneView, Settings, Store, DEFAULT_WINDOW, MIN_WINDOW};
use crate::settings_window::SettingsWindow;
use crate::text_menu;
use crate::theme::{error_color, Theme};
use crate::tools::past::PastRun;
use crate::tools::{self, Job, Place, Tool, Tools};
use crate::tree_view::{RowAction, TreeView, EXPAND_ALL_ROWS};
use crate::tutorial::{self, Tutorial};
use crate::worker::{self, Command, CopyTarget, Event, SearchRoot};
use crate::workspace_pane::{self, WorkspacePane};
use crate::x11_alert::X11Alert;

mod issues_view;
#[cfg(feature = "mcp")]
mod mcp;
#[cfg(feature = "mcp")]
pub(crate) use mcp::icon_in as mcp_icon;
mod satellites;

/// Bounded live-preview cap (Architecture §7): the results tree never holds
/// more than this many items in memory at once, no matter how large the
/// query's actual output is. "Save results to file" (Phase 3) is what
/// bypasses this for the full output.
const LIVE_PREVIEW_CAP: usize = 50_000;

/// Cap on how many nodes the "Text" view's pretty-printer walks (see
/// `jsonquery_core::pretty_print_bounded`) — protects the render from a huge
/// source document, or a huge single query result (e.g. `.` over a
/// multi-GB doc, which `LIVE_PREVIEW_CAP` alone wouldn't bound: one item can
/// still be arbitrarily large).
const TEXT_VIEW_NODE_BUDGET: usize = 20_000;

/// Above this many bytes of serialized JSON, "Copy to Clipboard" asks for
/// confirmation (`App::clipboard_warning_dialog`) before actually touching
/// the OS clipboard, rather than doing it silently: pasting that much text
/// can be slow, or make the target application unresponsive, and unlike a
/// file save there's no natural place to show progress or let it happen in
/// the background.
const CLIPBOARD_WARN_BYTES: usize = 5 * 1024 * 1024;

/// Height the query panel starts at: its header row plus four rows of query
/// text with the default fonts. The panel keeps whatever height the user drags
/// it to from there; the query scrolls inside it instead of growing it. (The
/// GUI tests' fixed coordinates for everything below the panel rely on this
/// value — `layout_tests::the_default_layout_is_unchanged` pins it.)
const QUERY_PANEL_DEFAULT_HEIGHT: f32 = 101.5;
/// The panel can't be dragged shorter than this: the header and one row.
const QUERY_PANEL_MIN_HEIGHT: f32 = 60.0;
/// Inner margin of the query box — the one `TextEdit` uses by default.
const QUERY_BOX_MARGIN: egui::Margin = egui::Margin::symmetric(4, 2);
/// Side of the square a pane header's pop-out icon is clicked in.
const POP_BUTTON_SIZE: f32 = 16.0;
/// Font size of that icon: a notch under the body text, so it stays quiet.
const POP_ICON_FONT_SIZE: f32 = 10.0;
/// How long a window whose pane has been docked waits for the main window to
/// drop it before it gets out of the way by itself, in seconds.
const WINDOW_DROP_GRACE_SECS: f64 = 0.5;

/// How long what the interface looks like (the theme, the size of the window and
/// of its panes) has to stay as it is, in seconds, before it is written to the
/// settings: a window being dragged to a size is not a size to keep at every
/// step of the way.
const INTERFACE_SETTLE_SECS: f64 = 0.5;

/// How long the size of the window and of its panes has to hold still, in
/// seconds, to be the size they have: a window that is being maximized has the
/// size of the screen for a moment before it says that it is maximized (or the
/// other way round), and that is not a size to start with again.
const LAYOUT_HOLD_SECS: f64 = 0.25;

/// Width the toolbar keeps free to the right of its source field: the "…",
/// "Load" and "Clear" buttons, the byte size, and the icon buttons pinned to
/// the far right.
const TOOLBAR_TRAILING_RESERVE: f32 = 380.0;
/// The same for the row that begins the Json Query tab while the Tools are docked,
/// which has only the autocomplete button pinned to the far right (the theme, the
/// tutorial and the Tools are on the row of tabs above it).
const SOURCE_BAR_TRAILING_RESERVE: f32 = 290.0;
/// The narrowest the toolbar's source field is made, however much the rest of
/// the row wants.
const SOURCE_FIELD_MIN_WIDTH: f32 = 120.0;
/// Width the row of a popped-out Source pane's window keeps free to the right of
/// its source field: the "…", "Load" and "Clear" buttons.
const SOURCE_ROW_BUTTONS_WIDTH: f32 = 130.0;
/// And, while something is loaded or loading, what the row says after them: a
/// separator, the "(pasted JSON)" label and the byte size.
const SOURCE_ROW_INFO_WIDTH: f32 = 170.0;
/// The narrowest the field of that row is made. (It is the whole window's
/// width, less what the row needs besides, so it is wide but for the narrowest
/// windows.)
const SOURCE_ROW_FIELD_MIN_WIDTH: f32 = 80.0;
/// Extra width reserved while the "(N NDJSON records)" note is showing.
const NDJSON_NOTE_WIDTH: f32 = 150.0;
/// Extra width reserved for a merge's "(merged from N files)" label, which is
/// longer than the "(pasted JSON)" the reserve was sized for.
const MERGED_LABEL_EXTRA_WIDTH: f32 = 60.0;
/// Extra width reserved for the "dock all" button, which is there only while a
/// pane is in a window of its own.
const DOCK_ALL_BUTTON_WIDTH: f32 = 30.0;
/// What the Query row keeps free for the engine picker and the pop-out button, which
/// the workspace's button and where the query came from may not take.
const QUERY_ROW_ENGINE_RESERVE: f32 = 340.0;

/// What the workspace pane is lent for a frame, from the app's own fields: a macro,
/// and not a method, so that the pane can be borrowed mutably beside it.
macro_rules! workspace_env {
    ($app:expr) => {
        workspace_pane::Env {
            places: workspace_pane::Places {
                main: $app.seen_main_rect,
                query: $app.seen_query_rect,
                source: $app.seen_source_rect,
                source_panel: $app.seen_source_panel,
            },
            query_text: &$app.query_text,
            engine: $app
                .query_engine
                .unwrap_or_else(|| jsonquery_query::Kind::detect(&$app.query_text)),
            doc: $app.doc.as_ref(),
            source_text: &$app.source_input,
            sample_limit: $app.settings.limits.tools(),
            front: if $app.tools.page_in_front() {
                workspace_pane::Front::Tool($app.tools.current_tool())
            } else {
                workspace_pane::Front::Query
            },
            tools: &$app.tools,
        }
    };
}

pub struct App {
    cmd_tx: Sender<Command>,
    evt_rx: Receiver<Event>,

    doc: Option<Arc<Document>>,
    loading: bool,
    load_error: Option<String>,
    save_error: Option<String>,
    last_saved: Option<PathBuf>,
    /// "Copy to Clipboard" (a row's context menu) outcome, shown in the
    /// status bar the same way `save_error`/`last_saved` are.
    copy_error: Option<String>,
    last_copied: bool,
    /// A `Command::CopyNode` came back too large to copy without asking
    /// first (`CLIPBOARD_WARN_BYTES`) — held here until the warning
    /// dialog's "Copy Anyway" is clicked, or dropped on "Cancel".
    pending_clipboard: Option<String>,

    /// "Reveal in source" request/reply state (results panel row clicks).
    find_gen: u64,
    finding: bool,
    find_message: Option<String>,
    /// The results row the in-flight (or last) "Find in Source" was asked
    /// about, as a jq-style path — the heading of its candidate list.
    find_row: String,

    query_text: String,
    /// The query box was just edited, so it must scroll to the cursor once
    /// more on the next frame — see `App::query_text_edit`.
    query_follow_cursor: bool,
    query_gen: u64,
    active_cancel: Option<Arc<AtomicBool>>,
    query_running: bool,
    query_error: Option<String>,

    /// Explicit engine-picker selection (`None` = no button selected, so
    /// [`jsonquery_query::Kind::detect`] chooses one from the query text at
    /// run time).
    query_engine: Option<jsonquery_query::Kind>,
    /// Which engine the most recently run/running query actually used —
    /// `query_engine` if set, else whatever `detect` picked — kept around
    /// purely for the status bar's "ran with X" line.
    last_resolved_engine: Option<jsonquery_query::Kind>,
    /// The query box's autocomplete popup: current candidates, keyboard
    /// selection, and dismiss/re-arm state (see `query_suggest.rs`).
    query_suggest: QuerySuggest,

    /// The tutorial window (a second native window) and its state.
    tutorial: Tutorial,
    /// The Tools: a second native window, or tabs of the main window.
    tools: Tools,
    /// The workspace: the user's saved queries, schemas and samples, in a pane at the
    /// left of the window (`workspace_pane.rs`).
    workspace_pane: WorkspacePane,
    /// How wide the workspace pane was drawn last (none while it is not open).
    seen_workspace_width: Option<f32>,
    /// What was opened and run (`history.rs`), and the pane at the right of the window
    /// that lists it.
    history: History,
    history_pane: HistoryPane,
    /// How wide the history pane was drawn last (none while it is not shown).
    seen_history_width: Option<f32>,
    /// The queries that were sent off, by generation, and what they are on: they go in
    /// the history once they have run, and not if they could not be read.
    history_waiting: Vec<(u64, What, Option<String>)>,
    /// The same for the tools' jobs.
    tools_waiting: Vec<(u64, PastRun)>,
    /// When the query runs by itself (`auto_run.rs`), and the one that is running so.
    auto_run: AutoRun,
    ran_by_itself: Option<(What, Option<String>)>,
    /// The results are still those of the query before: this one began by itself, and they are
    /// dropped when it gives its first (and not if it cannot be read). The format of its own.
    results_due: Option<OutputFormat>,
    /// The theme button is on its way back to dark, and not on to light.
    themes_back: bool,
    /// The (i) info window (also a second native window) — license, source,
    /// issues/contact, privacy and known limitations.
    info_window: InfoWindow,
    /// The ⚙ Settings window (also a second native window): the limit on from
    /// what size a file is kept on disk, and under Advanced the other limits on
    /// the size of files.
    settings_window: SettingsWindow,
    /// What the user has set (`settings.rs`), and where it is kept between runs.
    settings: Settings,
    store: Store,
    /// What the interface looked like when the settings were last written (or
    /// read): what `settings.interface` is kept up to date with as the user
    /// changes the theme, the size of the window and of its panes.
    interface_kept: crate::settings::Interface,
    /// What the interface looked like when it was last seen to differ from
    /// `interface_kept`, and since when (in egui's time): it is written once it
    /// has stayed as it is for a moment.
    interface_pending: Option<(crate::settings::Interface, f64)>,
    /// How high the query panel and how much of the width Source took, as they
    /// were drawn last (none while the pane is out in a window of its own).
    seen_query_height: Option<f32>,
    seen_source_share: Option<f32>,
    /// How much of the window's width the panes at its sides took when Source and Results
    /// were drawn last.
    seen_sides_width: Option<f32>,
    /// Where the query panel was drawn last, for the workspace pane: a query carried
    /// from its list and put down there is opened. None while it is not in the window.
    seen_query_rect: Option<egui::Rect>,
    /// What is in the window beside the workspace pane, and where the Source's row was drawn
    /// last: the places an item carried out of the pane is put down.
    seen_main_rect: Option<egui::Rect>,
    seen_source_rect: Option<egui::Rect>,
    seen_source_panel: Option<egui::Rect>,
    /// A window opened at a saved size was checked against its screen.
    window_checked: bool,
    /// What the window and its panes measured when last seen, and since when (in
    /// egui's time): they are kept once they have held still for a moment.
    layout_seen: Option<(Layout, f64)>,
    /// A window that was left maximized was asked to be, as the app started.
    maximize_asked: bool,
    /// The ⚠ beside the (i), on a Wayland desktop: files can't be dropped on
    /// the window there, and what to do about it (`x11_alert.rs`).
    x11_alert: X11Alert,
    /// How long each of those windows that was closed has waited for the main
    /// window to drop it (`satellites.rs`).
    leaving: Leaving,
    /// Which of the Query, Source and Results panes are in windows of their
    /// own (`dock.rs`).
    dock: Dock,
    /// A window to bring to the front on the next frame (a revealed row, or a
    /// Find dialog, belongs to a window other than the one that asked).
    raise_window: Option<egui::ViewportId>,
    /// The tutorial's "▶ Try it" replaced the source document and wants the
    /// query run as soon as that new document has loaded (loading is
    /// asynchronous, and finishing it cancels any query already running).
    run_after_load: bool,

    /// Always a `Value::Array` — the accumulated (possibly capped) results
    /// of the current query, in the shape the results tree renders directly.
    results: Value,
    /// What `results` are written as by Copy to Clipboard, Save… and the Text
    /// view: JSON, or CSV/TSV rows when the query that made them ends in
    /// `@csv`/`@tsv` (`OutputFormat::detect`, decided when the query is run).
    results_format: OutputFormat,
    results_item_errors: usize,
    last_item_error: Option<String>,
    results_count_so_far: usize,
    results_truncated: bool,
    /// The live-preview item cap in effect for the *current* results —
    /// normally `LIVE_PREVIEW_CAP`, or `usize::MAX` once the user has hit
    /// "Expand All" to fetch the complete (unbounded) result set. Also
    /// doubles as the node budget for the results "Text" view, so expanding
    /// clears both caps together.
    results_cap: usize,
    last_query_elapsed: Option<Duration>,
    last_query_cancelled: bool,
    /// A "Find"/"Find All" over Results arrived while `results_truncated`
    /// was still true — deferred until the "Expand All" rerun it triggered
    /// finishes, so the search covers the complete results rather than the
    /// capped preview. Holds what the search is for.
    pending_results_search: Option<SearchPurpose>,
    /// Same idea as `pending_results_search`, for "Save…" over Results: the
    /// destination path chosen while results were still truncated, applied
    /// once the "Expand All" rerun it triggered completes.
    pending_save_results: Option<PathBuf>,

    source_tree: TreeView,
    results_tree: TreeView,
    source_view: ViewMode,
    results_view: ViewMode,
    source_text_cache: String,
    source_text_dirty: bool,
    /// A `Command::RenderText` for the source is in flight; used to avoid
    /// spamming the worker with a fresh request every frame while dirty and
    /// to show a "Rendering…" placeholder instead of stale text.
    source_text_pending: bool,
    source_text_gen: u64,
    source_text_truncated: bool,
    results_text_cache: String,
    results_text_dirty: bool,
    results_text_pending: bool,
    results_text_gen: u64,
    results_text_truncated: bool,

    /// Buffer for the inline "paste JSON" text area shown while no document
    /// is loaded.
    paste_text: String,

    /// Which panel a click landed in most recently — Ctrl+F and Ctrl+S act
    /// on this one, the same way a desktop app's "Find"/"Save" menu commands
    /// act on whichever document window last had focus.
    focused_panel: PanelKind,

    /// The toolbar's source field: typed or pasted by the user (a URL or a
    /// local path), and set to name the source whenever one is opened or
    /// loads, so it always says what is showing.
    source_input: String,

    /// State for the "Search…" popup, which stays open while "Find" steps
    /// through the matches one at a time.
    show_search_dialog: bool,
    search_input: String,
    search_regex: bool,
    search_target: PanelKind,
    /// Ctrl+F / "Search…" asked for the Find field to take keyboard focus
    /// (with its text selected) the next time the popup is drawn.
    focus_search_field: bool,
    search_gen: u64,
    searching: bool,
    search_error: Option<String>,
    /// What the in-flight search (`searching`) was asked for.
    search_request: Option<SearchRequest>,
    /// The last completed search, and where "Find" has got to in it.
    find_cursor: Option<FindCursor>,

    /// The bottom panel — `Some` while it is shown: every match of a "Find
    /// All", or the candidates of a "Find in Source".
    hit_list: Option<HitList>,

    /// The MCP server (`mcp.rs`): the 🔌 in the status bar, and the server it starts.
    #[cfg(feature = "mcp")]
    mcp: mcp::Link,
}

/// What the window and its panes measure, as far as it is kept for the next start:
/// the size of the window, how high the query panel is and how much of the width
/// Source has.
#[derive(Clone, Copy, PartialEq)]
struct Layout {
    window: [f32; 2],
    query_height: Option<f32>,
    source_share: Option<f32>,
    workspace_width: Option<f32>,
    history_width: Option<f32>,
}

/// What a "Search…" run looked for — "Find" and "Find All" re-search whenever
/// the popup no longer matches the query the hits were found for.
#[derive(Clone, PartialEq, Eq)]
struct SearchQuery {
    target: PanelKind,
    text: String,
    regex: bool,
}

/// The hits of the last completed search, in document order, and the one
/// "Find" revealed last — Notepad++'s "Find Next" position.
struct FindCursor {
    query: SearchQuery,
    hits: Vec<NodePath>,
    /// Index into `hits`; `None` until the first hit has been revealed.
    pos: Option<usize>,
    /// The last step ran past the final hit and came back to the first.
    wrapped: bool,
}

/// What a search from the dialog is for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SearchPurpose {
    /// "Find": reveal the first match, then step on through the rest.
    Step,
    /// "Find All": list every match in the bottom panel.
    List,
}

/// A search that has been sent to the worker thread.
struct SearchRequest {
    query: SearchQuery,
    purpose: SearchPurpose,
}

/// The bottom panel: tree nodes to pick from, and what they are a list of.
struct HitList {
    kind: HitListKind,
    matches: Vec<SearchMatch>,
    /// Which entry is the one currently revealed in its tree — drawn
    /// highlighted in the panel: the best guess of a "Find in Source"
    /// (revealed as soon as it's found), then whatever was clicked, or
    /// stepped to with "Find".
    selected: Option<usize>,
}

enum HitListKind {
    /// Every match of a "Find All" for this query, in document order.
    Search(SearchQuery),
    /// The candidates of a "Find in Source" for the results row `row` (a
    /// jq-style path), best first.
    FindInSource {
        row: String,
        /// The text searched for when no node held an equal value (the row's
        /// value was computed), so the list is only an approximation.
        searched_for: Option<String>,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ViewMode {
    Tree,
    Text,
}

/// The Source or Results panel — which tree a search/save action targets,
/// and (via `App::focused_panel`) which one last had a click in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PanelKind {
    Source,
    Results,
}

impl PanelKind {
    fn label(self) -> &'static str {
        match self {
            PanelKind::Source => "Source",
            PanelKind::Results => "Results",
        }
    }

    fn pane(self) -> Pane {
        match self {
            PanelKind::Source => Pane::Source,
            PanelKind::Results => Pane::Results,
        }
    }
}

/// The tree a pane shows, if it shows one — the query pane has none.
fn panel_kind(pane: Pane) -> Option<PanelKind> {
    match pane {
        Pane::Query => None,
        Pane::Source => Some(PanelKind::Source),
        Pane::Results => Some(PanelKind::Results),
    }
}

/// One hit from a "Search…" run, ready for the results panel: enough to
/// display it and, on click, reveal it back in its owning tree.
struct SearchMatch {
    target: PanelKind,
    path: NodePath,
    preview: String,
}

/// Where the context keeps the windows, other than the main one, that its latest frame
/// showed: what `wake_windows` wakes.
fn open_windows() -> egui::Id {
    egui::Id::new("jsonquery_open_windows")
}

/// What the worker does when it has something to say: ask for a frame of every
/// window that may show it. A pane in a window of its own is redrawn on its own
/// schedule (see `show_popped_panes`), and so is each of the other windows
/// (`show_satellites`: the Tools window waits for what the worker does), while
/// the main window may not be redrawn at all (it is not while it is hidden), so
/// each of them has to be woken. Only those that are open: egui lists any window it
/// is asked to redraw, and until the main window's next frame eframe opens what is
/// listed, with no title, over the others and with the keyboard.
fn wake_windows(ctx: &egui::Context) {
    ctx.request_repaint_of(egui::ViewportId::ROOT);
    let open = ctx.data(|data| data.get_temp::<Vec<egui::ViewportId>>(open_windows()));
    for window in open.unwrap_or_default() {
        ctx.request_repaint_of(window);
    }
}

impl App {
    /// The app with `settings`, which were read from `store` and are written
    /// back to it as they change.
    pub fn new(cc: &eframe::CreationContext<'_>, store: Store, settings: Settings) -> Self {
        Self::with_settings(&cc.egui_ctx, store, settings)
    }

    /// The whole app needs from eframe is the `egui::Context`, so this is
    /// what lets the layout tests run it without a window — and without reading
    /// the settings of whoever runs them.
    #[cfg(test)]
    fn with_context(egui_ctx: &egui::Context) -> Self {
        Self::with_settings(egui_ctx, Store::none(), Settings::default())
    }

    /// The app with the settings that are in `store`.
    #[cfg(test)]
    fn with_store(egui_ctx: &egui::Context, mut store: Store) -> Self {
        let settings = store.load();
        Self::with_settings(egui_ctx, store, settings)
    }

    fn with_settings(egui_ctx: &egui::Context, store: Store, settings: Settings) -> Self {
        let (cmd_tx, cmd_rx) = crossbeam_channel::unbounded();
        let (evt_tx, evt_rx) = crossbeam_channel::unbounded();

        // A deterministic starting theme (rather than following the system,
        // which would make what the theme button does first a surprise): the
        // one the user left, and dark the first time.
        settings.interface.theme.apply(egui_ctx);
        egui_ctx.add_plugin(crate::typing_first::TypingFirst::default());
        let mut query_suggest = QuerySuggest::default();
        query_suggest.set_enabled(settings.interface.autocomplete);

        let ctx = egui_ctx.clone();
        worker::spawn(cmd_rx, evt_tx, settings.limits, move || wake_windows(&ctx));
        let mut tools = Tools::default();
        tools.use_limits(&settings.limits);
        tools.use_place(if settings.interface.tools_docked {
            Place::Docked
        } else {
            Place::Window
        });

        let workspace_pane = WorkspacePane::new(
            store.default_workspace_folder(),
            settings.workspace_folder.clone(),
        );
        let history = History::new(
            store.path().and_then(std::path::Path::parent),
            settings.keep_history,
            settings.limits.history(),
        );
        #[cfg(feature = "mcp")]
        let mcp = mcp::Link::new(&store);

        Self {
            cmd_tx,
            evt_rx,
            doc: None,
            loading: false,
            load_error: None,
            save_error: None,
            last_saved: None,
            copy_error: None,
            last_copied: false,
            pending_clipboard: None,
            find_gen: 0,
            finding: false,
            find_message: None,
            find_row: String::new(),
            query_text: String::new(),
            query_follow_cursor: false,
            query_gen: 0,
            active_cancel: None,
            query_running: false,
            query_error: None,
            query_engine: None,
            last_resolved_engine: None,
            query_suggest,
            tutorial: Tutorial::default(),
            tools,
            workspace_pane,
            seen_workspace_width: None,
            history,
            history_pane: HistoryPane::default(),
            seen_history_width: None,
            history_waiting: Vec::new(),
            tools_waiting: Vec::new(),
            auto_run: AutoRun::default(),
            ran_by_itself: None,
            results_due: None,
            info_window: InfoWindow::default(),
            themes_back: false,
            settings_window: SettingsWindow::default(),
            interface_kept: settings.interface,
            interface_pending: None,
            seen_query_height: None,
            seen_source_share: None,
            seen_sides_width: None,
            seen_query_rect: None,
            seen_main_rect: None,
            seen_source_rect: None,
            seen_source_panel: None,
            window_checked: false,
            layout_seen: None,
            maximize_asked: false,
            settings,
            store,
            // The layout tests must not depend on the session they run from.
            x11_alert: if cfg!(test) {
                X11Alert::default()
            } else {
                X11Alert::detect()
            },
            leaving: Leaving::default(),
            dock: Dock::default(),
            raise_window: None,
            run_after_load: false,
            results: Value::Array(Vec::new()),
            results_format: OutputFormat::Json,
            results_item_errors: 0,
            last_item_error: None,
            results_count_so_far: 0,
            results_truncated: false,
            results_cap: LIVE_PREVIEW_CAP,
            last_query_elapsed: None,
            last_query_cancelled: false,
            pending_results_search: None,
            pending_save_results: None,
            source_tree: TreeView::default(),
            results_tree: TreeView::default(),
            source_view: ViewMode::Tree,
            results_view: ViewMode::Tree,
            source_text_cache: String::new(),
            source_text_dirty: true,
            source_text_pending: false,
            source_text_gen: 0,
            source_text_truncated: false,
            results_text_cache: String::new(),
            results_text_dirty: true,
            results_text_pending: false,
            results_text_gen: 0,
            results_text_truncated: false,
            paste_text: String::new(),
            focused_panel: PanelKind::Source,
            source_input: String::new(),
            show_search_dialog: false,
            search_input: String::new(),
            search_regex: false,
            search_target: PanelKind::Source,
            focus_search_field: false,
            search_gen: 0,
            searching: false,
            search_error: None,
            search_request: None,
            find_cursor: None,
            hit_list: None,
            #[cfg(feature = "mcp")]
            mcp,
        }
    }

    /// A document finished loading (or a merge was opened): make it the one
    /// shown, dropping everything that belonged to the previous one.
    fn document_loaded(&mut self, doc: Arc<Document>) {
        self.loading = false;
        self.load_error = None;
        self.save_error = None;
        self.last_saved = None;
        self.copy_error = None;
        self.last_copied = false;
        self.pending_clipboard = None;

        // A newly loaded document invalidates any query that was
        // running against the previous one.
        if let Some(prev) = self.active_cancel.take() {
            prev.store(true, Ordering::Relaxed);
        }
        self.query_running = false;
        self.query_error = None;
        self.auto_run.new_document();
        self.ran_by_itself = None;
        self.results_due = None;
        self.results = Value::Array(Vec::new());
        self.results_format = OutputFormat::Json;
        self.results_item_errors = 0;
        self.last_item_error = None;
        self.results_count_so_far = 0;
        self.results_truncated = false;
        self.results_cap = LIVE_PREVIEW_CAP;
        self.pending_results_search = None;
        self.pending_save_results = None;
        self.last_query_elapsed = None;
        self.last_resolved_engine = None;
        self.results_tree.reset();
        self.invalidate_results_text();

        // Invalidates any in-flight "reveal in source" too — it
        // would otherwise land on an unrelated new document.
        self.find_gen += 1;
        self.finding = false;
        self.find_message = None;
        self.invalidate_search();

        // Pasted JSON and a merge have no address to name, so the field goes
        // back to empty, ready for the next source.
        self.source_input = match &doc.source {
            DocumentSource::Pasted
            | DocumentSource::Stdin
            | DocumentSource::Merged(_)
            | DocumentSource::Derived { .. } => String::new(),
            source => source.label(),
        };
        // A document that is read from its file as it is looked at can have
        // lists of millions, which the tree shows in runs.
        self.source_tree.group_long_lists(doc.is_lazy());
        if let Some(what) = source_of(&doc) {
            self.history.add(what, None);
        }
        self.doc = Some(doc);
        self.source_tree.reset();
        self.invalidate_source_text();

        if std::mem::take(&mut self.run_after_load) {
            self.run_query();
        }
    }

    /// The query of generation `gen`, which waited to be put in the history.
    fn take_waiting(&mut self, gen: u64) -> Option<(What, Option<String>)> {
        let at = self.history_waiting.iter().position(|w| w.0 == gen)?;
        let (_, what, on) = self.history_waiting.swap_remove(at);
        Some((what, on))
    }

    /// The job `gen` of `tool` is over: it is in the history now, as a query that ran is,
    /// if it ran (or was cancelled). One that could not be done, such as a document with a
    /// mistake in it, is not.
    fn remember_tool(&mut self, tool: Tool, gen: u64, error: Option<&String>) {
        let waiting = &mut self.tools_waiting;
        let Some(at) = waiting
            .iter()
            .position(|w| w.0 == gen && w.1.tool() == tool)
        else {
            return;
        };
        let (_, run) = waiting.swap_remove(at);
        if error.is_none_or(|error| error == "cancelled") {
            self.history.add(What::Tool(run), None);
        }
    }

    fn drain_events(&mut self, ctx: &egui::Context) {
        while let Ok(event) = self.evt_rx.try_recv() {
            match event {
                Event::Loading => {
                    self.loading = true;
                    self.load_error = None;
                }
                Event::Loaded(doc) => self.document_loaded(doc),
                Event::LoadError(e) => {
                    self.loading = false;
                    self.load_error = Some(e);
                    self.run_after_load = false;
                }
                Event::Saved(path) => {
                    // The sample of an item that is being saved in the workspace is
                    // not a file that the user saved: it is not said to be.
                    if self.workspace_pane.sample_written(ctx, &path) {
                        continue;
                    }
                    self.save_error = None;
                    self.tools.saved(&path);
                    self.last_saved = Some(path);
                }
                Event::SaveError(e) => {
                    if self.workspace_pane.sample_failed(ctx, &e) {
                        continue;
                    }
                    self.last_saved = None;
                    self.tools.save_failed(&e);
                    self.save_error = Some(e);
                }
                Event::MergeDone { gen, result } => {
                    self.remember_tool(Tool::Merge, gen, result.as_ref().err());
                    self.tools.merge_done(gen, result);
                }
                Event::ToolDone { tool, gen, result } => {
                    self.remember_tool(tool, gen, result.as_ref().err());
                    self.tools.job_done(tool, gen, result);
                }
                Event::CopyReady(text) => {
                    self.copy_error = None;
                    if text.len() <= CLIPBOARD_WARN_BYTES {
                        ctx.copy_text(text);
                        self.last_copied = true;
                    } else {
                        self.last_copied = false;
                        self.pending_clipboard = Some(text);
                    }
                }
                Event::CopyError(e) => {
                    self.pending_clipboard = None;
                    self.last_copied = false;
                    self.copy_error = Some(e);
                }
                Event::Found { gen, matches } => {
                    if gen != self.find_gen {
                        continue;
                    }
                    self.finding = false;
                    self.find_message = None;
                    let SourceMatches {
                        paths,
                        searched_for,
                    } = matches;
                    let Some(best) = paths.first().cloned() else {
                        self.find_message = Some("Not found in source.".to_string());
                        continue;
                    };
                    // An exact match is revealed straight away: the only one,
                    // or the best guess of several. A text-search fallback is
                    // approximate, so it's only listed — it shouldn't yank
                    // the Source tree somewhere on a guess.
                    if searched_for.is_none() {
                        self.reveal_in_tree(PanelKind::Source, best);
                    }
                    if searched_for.is_some() || paths.len() > 1 {
                        self.show_find_list(paths, searched_for);
                    }
                }
                Event::SearchDone { gen, matches } => {
                    if gen != self.search_gen {
                        continue;
                    }
                    self.searching = false;
                    self.search_error = None;
                    let Some(SearchRequest { query, purpose }) = self.search_request.take() else {
                        continue;
                    };
                    self.find_cursor = Some(FindCursor {
                        query,
                        hits: matches,
                        pos: None,
                        wrapped: false,
                    });
                    match purpose {
                        SearchPurpose::Step => self.reveal_first_hit_if_current(),
                        SearchPurpose::List => self.show_search_list(),
                    }
                }
                Event::SearchError { gen, error } => {
                    if gen != self.search_gen {
                        continue;
                    }
                    self.searching = false;
                    self.search_error = Some(error);
                    // Remembered like any other outcome, so "Find" doesn't
                    // re-run a query that is known not to compile.
                    if let Some(SearchRequest { query, .. }) = self.search_request.take() {
                        self.find_cursor = Some(FindCursor {
                            query,
                            hits: Vec::new(),
                            pos: None,
                            wrapped: false,
                        });
                    }
                }
                Event::TextRendered {
                    target,
                    gen,
                    text,
                    truncated,
                } => match target {
                    worker::TextTargetKind::Source => {
                        if gen == self.source_text_gen {
                            self.source_text_cache = text;
                            self.source_text_truncated = truncated;
                            self.source_text_pending = false;
                        }
                    }
                    worker::TextTargetKind::Results => {
                        if gen == self.results_text_gen {
                            self.results_text_cache = text;
                            self.results_text_truncated = truncated;
                            self.results_text_pending = false;
                        }
                    }
                },
                Event::QueryItem { gen, value } => {
                    if gen != self.query_gen {
                        continue;
                    }
                    self.drop_old_results();
                    self.results_count_so_far += 1;
                    if let Value::Array(arr) = &mut self.results {
                        if arr.len() < self.results_cap {
                            arr.push(value);
                        } else {
                            self.results_truncated = true;
                        }
                    }
                    self.results_tree.mark_dirty();
                    self.results_text_dirty = true;
                }
                Event::QueryItemError { gen, error } => {
                    if gen != self.query_gen {
                        continue;
                    }
                    self.drop_old_results();
                    self.results_item_errors += 1;
                    self.last_item_error = Some(error);
                }
                Event::QueryDone {
                    gen,
                    cancelled,
                    elapsed,
                } => {
                    // (One that another query took the place of ran too.)
                    if let Some((what, on)) = self.take_waiting(gen) {
                        self.history.add(what, on);
                    }
                    if gen != self.query_gen {
                        continue;
                    }
                    self.drop_old_results();
                    if let Some((what, on)) = self.ran_by_itself.take() {
                        let now = ctx.input(|i| i.time);
                        self.auto_run.ran_by_itself(what, on, now);
                    }
                    self.query_running = false;
                    self.last_query_elapsed = Some(elapsed);
                    self.last_query_cancelled = cancelled;

                    // If the "Expand All" re-run a pending search/save was
                    // waiting on got cancelled instead of completing, its
                    // results are only a partial, arbitrarily-cut-off
                    // snapshot — not the complete set either was promised —
                    // so drop them rather than search/save that silently.
                    if cancelled {
                        if self.pending_results_search.take().is_some() {
                            self.searching = false;
                            self.search_error =
                                Some("Cancelled while fetching full results.".to_string());
                        }
                        self.pending_save_results = None;
                    } else {
                        if let Some(purpose) = self.pending_results_search.take() {
                            self.run_search(purpose);
                        }
                        if let Some(path) = self.pending_save_results.take() {
                            let _ = self.cmd_tx.send(Command::SaveResults {
                                results: self.results.clone(),
                                path,
                                format: self.results_format,
                            });
                        }
                    }
                }
                Event::QueryError { gen, error } => {
                    self.take_waiting(gen);
                    if gen != self.query_gen {
                        continue;
                    }
                    self.query_running = false;
                    // (What there was of an earlier query stays, if this one began by itself.)
                    self.results_due = None;
                    self.query_error = Some(error.clone());
                    // The "Expand All" re-run that a pending search/save was
                    // waiting on failed outright — surface that instead of
                    // leaving the search panel spinning or the save silently
                    // dropped.
                    if self.pending_results_search.take().is_some() {
                        self.searching = false;
                        self.search_error = Some(error);
                    }
                    self.pending_save_results = None;
                }
            }
        }
    }

    // `open_file` and `open_url` put what they were asked to open in the
    // source field, so a load that fails still shows what was attempted
    // (and a dropped file shows up there too).
    fn open_file(&mut self, path: PathBuf) {
        self.source_input = path.display().to_string();
        let _ = self.cmd_tx.send(Command::OpenFile(path));
    }

    fn open_text(&mut self, text: String) {
        let _ = self.cmd_tx.send(Command::OpenText(text));
    }

    fn open_url(&mut self, url: String) {
        self.source_input.clone_from(&url);
        let _ = self.cmd_tx.send(Command::OpenUrl(url));
    }

    /// Open what is piped into the app (`-` on the command line): it has no address
    /// to put in the source field, which is left empty, as for pasted JSON.
    fn open_stdin(&mut self) {
        self.source_input.clear();
        let _ = self.cmd_tx.send(Command::OpenStdin);
    }

    /// Start as the command line asks (`cli.rs`): put its query in the box, open its
    /// document (and run the query on it once it has loaded), put several documents in
    /// Merge's list as when they are dropped, and fill a tool's page with files — run
    /// once its boxes are full.
    pub(crate) fn launch(&mut self, ctx: &egui::Context, launch: crate::cli::Launch) {
        let crate::cli::Launch {
            open,
            query,
            merge,
            tool,
        } = launch;
        let query_given = query.is_some();
        if let Some(query) = query {
            self.tools.show_query();
            self.query_engine = query.language;
            self.query_text.clone_from(&query.text);
            self.query_follow_cursor = true;
            if let Some(file) = &query.file {
                self.workspace_pane.note_dropped(file, query.text);
            }
        }
        if let Some(source) = open {
            self.run_after_load = query_given;
            match source {
                crate::cli::Source::File(path) => self.open_file(path),
                crate::cli::Source::Url(url) => self.open_url(url),
                crate::cli::Source::Stdin => self.open_stdin(),
            }
        }
        if !merge.is_empty() {
            self.tools.add_files(ctx, merge);
        }
        if let Some((tool, files)) = tool {
            if let Some(request) = self.tools.open_files(ctx, tool, &files) {
                self.apply_tools_request(ctx, request);
            }
        }
    }

    /// Load whatever the toolbar's source field holds — a URL or a local
    /// path (see [`parse_source_input`]).
    fn load_source_input(&mut self) {
        match parse_source_input(&self.source_input) {
            Some(SourceInput::Url(url)) => self.open_url(url),
            Some(SourceInput::Path(path)) => self.open_file(path),
            None => {}
        }
    }

    /// Prompt for a destination and write the currently loaded source data
    /// to it as pretty-printed JSON — how pasted, edited, or
    /// URL-downloaded data (which otherwise only lives in memory or a temp
    /// file) gets made permanent.
    fn save_source(&mut self) {
        let Some(doc) = self.doc.clone() else { return };
        let default_name = default_filename_for_source(&doc.source);
        if let Some(path) = rfd::FileDialog::new()
            .set_file_name(&default_name)
            .add_filter("JSON", &["json"])
            .save_file()
        {
            let _ = self.cmd_tx.send(Command::SaveFile {
                doc,
                node_path: None,
                path,
            });
        }
    }

    /// Like `save_source`, but for one row of the source tree (a right-click
    /// "Save…") rather than the whole document.
    fn save_source_node(&mut self, node_path: NodePath) {
        let Some(doc) = self.doc.clone() else { return };
        let default_name = default_filename_for_node(&node_path, "data", "json");
        if let Some(path) = rfd::FileDialog::new()
            .set_file_name(&default_name)
            .add_filter("JSON", &["json"])
            .save_file()
        {
            let _ = self.cmd_tx.send(Command::SaveFile {
                doc,
                node_path: Some(node_path),
                path,
            });
        }
    }

    /// Prompt for a destination and write the current results to it as
    /// pretty-printed JSON — or, for a query ending in `@csv` or `@tsv`, as the
    /// CSV or TSV rows it made (`results_format`). If the live preview is still
    /// capped, this first re-runs the query unbounded (`expand_results`) and
    /// defers the actual save until that completes, so the file gets the
    /// complete results, not just the up-to-`LIVE_PREVIEW_CAP` preview.
    fn save_results(&mut self) {
        let format = self.results_format;
        if let Some(path) = rfd::FileDialog::new()
            .set_file_name(format!("results.{}", format.extension()))
            .add_filter(format.label(), &[format.extension()])
            .save_file()
        {
            if self.results_truncated {
                self.expand_results();
                self.pending_save_results = Some(path);
            } else {
                let _ = self.cmd_tx.send(Command::SaveResults {
                    results: self.results.clone(),
                    path,
                    format,
                });
            }
        }
    }

    /// Like `save_results`, but for one row of the results tree.
    fn save_results_node(&mut self, node_path: NodePath) {
        let Some(value) = resolve(&self.results, &node_path) else {
            return;
        };
        let value = value.clone();
        let format = self.results_format;
        let default_name = default_filename_for_node(&node_path, "results", format.extension());
        if let Some(path) = rfd::FileDialog::new()
            .set_file_name(&default_name)
            .add_filter(format.label(), &[format.extension()])
            .save_file()
        {
            let _ = self.cmd_tx.send(Command::SaveResults {
                results: value,
                path,
                format,
            });
        }
    }

    /// "Copy to Clipboard" over a row of the *source* tree — like
    /// `save_source_node`, resolves `node_path` on the worker thread so a
    /// huge document isn't cloned just to grab one branch of it.
    fn copy_source_node(&mut self, node_path: NodePath) {
        let Some(doc) = self.doc.clone() else { return };
        let _ = self.cmd_tx.send(Command::CopyNode {
            target: CopyTarget::Source {
                doc,
                node_path: Some(node_path),
            },
            format: OutputFormat::Json,
        });
    }

    /// "Copy to Clipboard" over a row of the *results* tree — like
    /// `save_results_node`, resolves `node_path` here (cheap: results are
    /// already bounded by `LIVE_PREVIEW_CAP`) before handing the value off
    /// to serialize. Rows of CSV or TSV (a query ending in `@csv`/`@tsv`) are
    /// copied as the rows they are; the results root, all of them, as a
    /// line each.
    fn copy_results_node(&mut self, node_path: NodePath) {
        let Some(value) = resolve(&self.results, &node_path) else {
            return;
        };
        let value = value.clone();
        let _ = self.cmd_tx.send(Command::CopyNode {
            target: CopyTarget::Value(value),
            format: self.results_format,
        });
    }

    /// Say in the status bar when "Expand All" left some of it closed.
    fn note_expanded(&mut self, complete: bool) {
        self.find_message = (!complete)
            .then(|| format!("Expanded up to {EXPAND_ALL_ROWS} rows; the rest is still closed."));
    }

    /// "Find in Source": work out where the results row at `node_path` came
    /// from in the loaded source document (`jsonquery_core::locate`). One
    /// exact hit is expanded/scrolled/highlighted there; several — or a
    /// text-search fallback for a computed value — are listed in the bottom
    /// panel (`Event::Found`). The lookup runs on the worker thread since
    /// the source document can be large, and is discarded if it's stale by
    /// the time it comes back — same `gen` pattern as queries.
    fn navigate_to_source(&mut self, node_path: &NodePath) {
        let Some(doc) = self.doc.clone() else { return };
        // A results row's first segment is which query output it belongs to;
        // the results root, the whole result set, isn't anything the source
        // could hold — and isn't worth cloning to find that out.
        let Some((&PathSegment::Index(nth), rel)) = node_path.split_first() else {
            self.find_message = Some("Not found in source.".to_string());
            return;
        };
        let Some(target) = resolve(&self.results, node_path) else {
            return;
        };
        self.find_gen += 1;
        self.finding = true;
        self.find_message = None;
        self.find_row = path_string(node_path);
        let _ = self.cmd_tx.send(Command::FindInSource {
            doc,
            target: target.clone(),
            nth,
            rel: rel.to_vec(),
            gen: self.find_gen,
        });
    }

    /// List `paths` — Source nodes, best guess first — in the bottom panel as
    /// the candidates for the results row `self.find_row`, in place of any
    /// list it showed before.
    fn show_find_list(&mut self, paths: Vec<NodePath>, searched_for: Option<String>) {
        // Supersede any "Find" still in flight, so its late first hit can't
        // pull the Source tree away from the candidate revealed here.
        self.search_gen += 1;
        self.searching = false;
        self.search_error = None;
        let root = self.doc.as_ref().map(|d| d.root());
        let matches = build_search_matches(PanelKind::Source, root, paths);
        // Only an exact match was revealed (see `Event::Found`), and it was
        // the first entry.
        let selected = searched_for.is_none().then_some(0);
        // (Docked, a tool's page may be in front of the list.)
        self.tools.show_query();
        self.hit_list = Some(HitList {
            kind: HitListKind::FindInSource {
                row: self.find_row.clone(),
                searched_for,
            },
            matches,
            selected,
        });
    }

    /// "Find All": list every hit of `self.find_cursor` in the bottom panel,
    /// in place of any list it showed before — with the hit "Find" is at, if
    /// it has been stepping, selected.
    fn show_search_list(&mut self) {
        let Some(cursor) = &self.find_cursor else {
            return;
        };
        let root = match cursor.query.target {
            PanelKind::Source => self.doc.as_ref().map(|d| d.root()),
            PanelKind::Results => Some(Root::Tree(&self.results)),
        };
        let matches = build_search_matches(cursor.query.target, root, cursor.hits.clone());
        self.tools.show_query();
        self.hit_list = Some(HitList {
            kind: HitListKind::Search(cursor.query.clone()),
            matches,
            selected: cursor.pos,
        });
    }

    /// Ctrl+F (search) and Ctrl+S (save) act on `self.focused_panel` — the
    /// Source or Results panel that last saw a click — the same way a
    /// desktop app's menu-bar Find/Save act on whichever document window is
    /// frontmost, rather than requiring a dedicated shortcut per panel.
    ///
    /// Every window of the app has its own input, so each runs this for the
    /// keys pressed in it. A pane's own window says which `pane_window` it
    /// is: there, Ctrl+F and Ctrl+S are plainly about the pane in front of
    /// the user. The query pane's window (and the main window) have no tree
    /// of their own and go by the last click.
    ///
    /// This runs every frame for every window, so it must not touch
    /// `focused_panel` unless a key was actually pressed: a pane's window
    /// claiming it every frame would overwrite a click made in the main window.
    fn handle_shortcuts(&mut self, ctx: &egui::Context, pane_window: Option<PanelKind>) {
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::F1)) {
            self.tutorial.open_or_focus(ctx);
        }

        // With the Tools docked in the main window and a tool's tab in front, the
        // keys pressed in it are the page's: Ctrl+Enter runs the tool, and there is
        // no tree for Ctrl+F or Ctrl+S to be about. (The window of a pane that was
        // popped out has its own input, and is still about its pane.)
        let page = ctx.viewport_id() == egui::ViewportId::ROOT && self.tools.page_in_front();

        // Ctrl+Enter runs the query from any window, not just the one the
        // query box is in. Read, not consumed: the editable Source text view
        // takes the same keys as its "Apply".
        let run = ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Enter));
        if run && !page && self.doc.is_some() && !self.query_running {
            self.run_query();
        }

        let find =
            !page && ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::F));
        if find {
            let panel = pane_window.unwrap_or(self.focused_panel);
            self.focused_panel = panel;
            match panel {
                PanelKind::Source if self.doc.is_some() => {
                    self.open_search_dialog(PanelKind::Source);
                }
                PanelKind::Results => self.open_search_dialog(PanelKind::Results),
                PanelKind::Source => {}
            }
            // The Find dialog is drawn in the window of the tree it searches:
            // bring that window forward if the key was pressed in another one.
            if self.show_search_dialog {
                let host = self.viewport_of(self.search_target);
                if host != ctx.viewport_id() {
                    self.raise_window = Some(host);
                }
            }
        }

        let save =
            !page && ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::S));
        if save {
            let panel = pane_window.unwrap_or(self.focused_panel);
            self.focused_panel = panel;
            match panel {
                PanelKind::Source if self.doc.is_some() => self.save_source(),
                PanelKind::Results if self.results.as_array().is_some_and(|a| !a.is_empty()) => {
                    self.save_results();
                }
                _ => {}
            }
        }
    }

    /// Update `focused_panel` from a click this frame, so the next Ctrl+F or
    /// Ctrl+S knows which panel to act on. `rect` is the pane's full
    /// on-screen area (in this window) this frame.
    fn note_panel_click(&mut self, ctx: &egui::Context, panel: PanelKind, rect: egui::Rect) {
        if !ctx.input(|i| i.pointer.any_pressed()) {
            return;
        }
        let Some(pos) = ctx.input(|i| i.pointer.interact_pos()) else {
            return;
        };
        if rect.contains(pos) {
            self.focused_panel = panel;
        }
    }

    /// The window `panel`'s tree is shown in: its own if it has been popped
    /// out, the main window's otherwise.
    fn viewport_of(&self, panel: PanelKind) -> egui::ViewportId {
        let pane = panel.pane();
        if self.dock.is_popped(pane) {
            pane.viewport_id()
        } else {
            egui::ViewportId::ROOT
        }
    }

    /// Bring the window `panel`'s tree is in to the front next frame — for
    /// something that just happened in it (a row revealed) and may have been
    /// asked for from another window.
    fn raise_pane(&mut self, panel: PanelKind) {
        let window = self.viewport_of(panel);
        if window == egui::ViewportId::ROOT {
            // Docked, a tool's page may be in front of the tree.
            self.tools.show_query();
        }
        self.raise_window = Some(window);
    }

    /// The dialogs that belong to `viewport`: the Find dialog is drawn in the
    /// window of the tree it searches, and the "copy this much?" warning in
    /// the window of the tree last clicked — the one the copy was asked in.
    fn dialogs(&mut self, ctx: &egui::Context, viewport: egui::ViewportId) {
        if self.viewport_of(self.search_target) == viewport {
            self.search_dialog(ctx);
        }
        if self.viewport_of(self.focused_panel) == viewport {
            self.clipboard_warning_dialog(ctx);
        }
        // The workspace's windows are the main window's.
        if viewport == egui::ViewportId::ROOT {
            let env = workspace_env!(self);
            self.workspace_pane.windows(ctx, &env);
            self.apply_workspace_actions(ctx);
        }
    }

    /// Open the "Search…" dialog for `target`'s tree with the Find field
    /// ready to type into, discarding whatever text was left over from a
    /// previous search. Asked again for the tree it is already searching
    /// (Ctrl+F while it's open), it keeps the text — selected, so typing
    /// replaces it — as Notepad++'s Find dialog does.
    fn open_search_dialog(&mut self, target: PanelKind) {
        if !self.show_search_dialog || self.search_target != target {
            self.search_target = target;
            self.search_input.clear();
        }
        self.show_search_dialog = true;
        self.focus_search_field = true;
    }

    /// What the dialog is asking for right now.
    fn dialog_query(&self) -> SearchQuery {
        SearchQuery {
            target: self.search_target,
            text: self.search_input.clone(),
            regex: self.search_regex,
        }
    }

    /// Whether `self.find_cursor` holds the outcome of the query the dialog
    /// is asking for now, so "Find"/"Find All" can use it instead of searching
    /// again.
    fn find_cursor_is_current(&self) -> bool {
        self.find_cursor
            .as_ref()
            .is_some_and(|c| c.query == self.dialog_query())
    }

    /// The dialog's "Find" (button or Enter) — Notepad++'s "Find Next": reveal
    /// the match after the one revealed last, wrapping from the final match
    /// back to the first. The first Find for a query searches the whole tree
    /// on the worker thread and reveals the first match once that finishes
    /// (`Event::SearchDone`); a changed query starts over from there.
    fn find_next(&mut self) {
        if self.search_input.trim().is_empty() || self.searching {
            return;
        }
        if self.find_cursor_is_current() {
            self.step_find();
        } else {
            self.run_search(SearchPurpose::Step);
        }
    }

    /// The dialog's "Find All": list every match in the bottom panel, where
    /// clicking one reveals it. Searches the tree first, unless "Find" has
    /// already done so for this query.
    fn find_all(&mut self) {
        if self.search_input.trim().is_empty() || self.searching {
            return;
        }
        if !self.find_cursor_is_current() {
            self.run_search(SearchPurpose::List);
        } else if self.search_error.is_none() {
            self.show_search_list();
        }
    }

    /// Reveal the next hit of `self.find_cursor` in its tree, moving the
    /// cursor on to it.
    fn step_find(&mut self) {
        let Some(cursor) = &mut self.find_cursor else {
            return;
        };
        let count = cursor.hits.len();
        let (next, wrapped) = match cursor.pos {
            None => (0, false),
            Some(i) if i + 1 < count => (i + 1, false),
            Some(_) => (0, true),
        };
        let Some(path) = cursor.hits.get(next).cloned() else {
            return;
        };
        cursor.pos = Some(next);
        cursor.wrapped = wrapped;
        let target = cursor.query.target;
        // Keep the highlight of a "Find All" list on the hit just revealed.
        if let Some(HitList {
            kind: HitListKind::Search(query),
            selected,
            ..
        }) = &mut self.hit_list
        {
            if *query == cursor.query {
                *selected = Some(next);
            }
        }
        self.reveal_in_tree(target, path);
    }

    /// A search just finished: reveal its first hit, provided the dialog is
    /// still open and still asking for that query — the user may have closed
    /// it, or retyped, while the worker was searching.
    fn reveal_first_hit_if_current(&mut self) {
        let current = self.show_search_dialog
            && self
                .find_cursor
                .as_ref()
                .is_some_and(|c| c.query == self.dialog_query());
        if current {
            self.step_find();
        }
    }

    /// Expand, scroll to and highlight `path` in `target`'s tree, switching
    /// that panel to its Tree view if it was showing Text.
    fn reveal_in_tree(&mut self, target: PanelKind, path: NodePath) {
        self.raise_pane(target);
        match target {
            PanelKind::Source => {
                self.source_tree.reveal(path);
                self.source_view = ViewMode::Tree;
            }
            PanelKind::Results => {
                self.results_tree.reveal(path);
                self.results_view = ViewMode::Tree;
            }
        }
    }

    /// Send the current search dialog's query to the worker thread, over
    /// whichever tree it was opened for, for `purpose`. Searching Results
    /// while the live preview is still capped would silently miss matches
    /// beyond the cap, so that case first re-runs the query unbounded
    /// (`expand_results`) and retries the search once it completes
    /// (`pending_results_search`, handled in `Event::QueryDone`).
    fn run_search(&mut self, purpose: SearchPurpose) {
        if self.search_target == PanelKind::Results && self.results_truncated {
            self.expand_results();
            self.pending_results_search = Some(purpose);
            self.searching = true;
            self.search_error = None;
            return;
        }

        let root = match self.search_target {
            PanelKind::Source => match self.doc.clone() {
                Some(doc) => SearchRoot::Source(doc),
                None => return,
            },
            PanelKind::Results => SearchRoot::Results(Arc::new(self.results.clone())),
        };
        self.search_gen += 1;
        self.searching = true;
        self.search_error = None;
        self.search_request = Some(SearchRequest {
            query: self.dialog_query(),
            purpose,
        });
        let _ = self.cmd_tx.send(Command::Search {
            root,
            text: self.search_input.clone(),
            regex: self.search_regex,
            gen: self.search_gen,
        });
    }

    /// Discard any in-flight or completed search, and the bottom panel's
    /// candidates — the tree they were found in just changed out from under
    /// them (a new document loaded, a new query run, or the source cleared).
    fn invalidate_search(&mut self) {
        self.search_gen += 1;
        self.searching = false;
        self.search_error = None;
        self.search_request = None;
        self.find_cursor = None;
        self.clear_hits();
    }

    /// Hide the bottom panel, dropping its list.
    fn clear_hits(&mut self) {
        self.hit_list = None;
    }

    /// Discard any in-flight or displayed source "Text" render — the
    /// document it was rendering just changed out from under it.
    fn invalidate_source_text(&mut self) {
        self.source_text_gen += 1;
        self.source_text_pending = false;
        self.source_text_dirty = true;
        self.source_text_truncated = false;
    }

    /// Same as `invalidate_source_text`, for the results panel.
    fn invalidate_results_text(&mut self) {
        self.results_text_gen += 1;
        self.results_text_pending = false;
        self.results_text_dirty = true;
        self.results_text_truncated = false;
    }

    /// Reset all document-derived state back to "nothing loaded", so the app
    /// can be pointed at a new source without restarting it.
    fn clear_source(&mut self) {
        if let Some(prev) = self.active_cancel.take() {
            prev.store(true, Ordering::Relaxed);
        }
        self.query_gen += 1;
        self.query_running = false;
        self.query_error = None;
        self.auto_run.new_document();
        self.ran_by_itself = None;
        self.results_due = None;

        self.doc = None;
        self.loading = false;
        self.load_error = None;
        self.save_error = None;
        self.last_saved = None;
        self.find_gen += 1;
        self.finding = false;
        self.find_message = None;
        self.invalidate_search();

        self.results = Value::Array(Vec::new());
        self.results_format = OutputFormat::Json;
        self.results_item_errors = 0;
        self.last_item_error = None;
        self.results_count_so_far = 0;
        self.results_truncated = false;
        self.results_cap = LIVE_PREVIEW_CAP;
        self.pending_results_search = None;
        self.pending_save_results = None;
        self.last_query_elapsed = None;
        self.last_query_cancelled = false;
        self.last_resolved_engine = None;
        self.results_tree.reset();
        self.invalidate_results_text();

        self.source_tree.reset();
        self.source_text_cache.clear();
        self.invalidate_source_text();
        self.paste_text.clear();
    }

    /// Start a new query run, cancelling whatever query was previously in
    /// flight (Architecture §5's generation-counter pattern). Always resets
    /// the live-preview cap back to the bounded default — a fresh "Run"
    /// means a new query intent, not a continuation of a previous "Expand
    /// All".
    fn run_query(&mut self) {
        self.run_query_capped(LIVE_PREVIEW_CAP, None);
    }

    /// Run the query by itself, if that is asked for (*Auto-run*) and it is time to.
    fn run_by_itself(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        let on = self.settings.interface.auto_run && self.doc.is_some();
        let due = self
            .auto_run
            .look(on, &self.query_text, self.query_engine, now);
        if let Some((what, on)) = due.remember {
            // One that was put in the box from the history is there already, and stepping on
            // from it is to go on from where it is.
            if !self.history.is_walking(&self.query_text) {
                self.history.add(what, on);
            }
        }
        if due.run {
            self.run_query_capped(LIVE_PREVIEW_CAP, Some(now));
            // (To say that it is running, if it still is then.)
            ctx.request_repaint_after_secs(0.3);
        }
        if let Some(seconds) = due.again_in {
            ctx.request_repaint_after_secs(seconds as f32 + 0.01);
        }
    }

    /// Re-run the current query with the live-preview cap lifted, so the
    /// results tree, its "Text" view, and (via `pending_results_search` /
    /// `pending_save_results`) any search or save waiting on it all end up
    /// working from the complete, unbounded result set instead of the
    /// capped live preview.
    fn expand_results(&mut self) {
        self.run_query_capped(usize::MAX, None);
    }

    /// `by_itself` is the time, if the query was not asked to run.
    fn run_query_capped(&mut self, cap: usize, by_itself: Option<f64>) {
        let Some(doc) = self.doc.clone() else { return };

        if let Some(prev) = self.active_cancel.take() {
            prev.store(true, Ordering::Relaxed);
        }
        self.query_gen += 1;
        let cancel = Arc::new(AtomicBool::new(false));
        self.active_cancel = Some(cancel.clone());

        // A new query invalidates any search over the previous results —
        // the source tree isn't affected, but discarding both is simpler
        // and correct either way.
        self.invalidate_search();

        // Nor is what was said of a row of them ("Not found in source.", or how
        // much "Expand All" opened) true of the new ones.
        self.find_message = None;

        self.results_cap = cap;
        self.pending_results_search = None;
        self.pending_save_results = None;
        self.query_running = true;
        self.auto_run
            .runs(&self.query_text, self.query_engine, by_itself);

        let engine = self
            .query_engine
            .unwrap_or_else(|| jsonquery_query::Kind::detect(&self.query_text));
        self.last_resolved_engine = Some(engine);
        self.results_due = Some(OutputFormat::detect(engine, &self.query_text));
        if by_itself.is_none() {
            self.drop_old_results();
        }
        let what = What::Query {
            engine,
            text: self.query_text.clone(),
        };
        let on = source_of(&doc).as_ref().and_then(history::short_name);
        self.ran_by_itself = None;
        if by_itself.is_some() {
            self.ran_by_itself = Some((what, on));
        } else {
            self.history_waiting.push((self.query_gen, what, on));
        }

        let _ = self.cmd_tx.send(Command::Query {
            doc,
            text: self.query_text.clone(),
            engine,
            gen: self.query_gen,
            cancel,
        });
    }

    /// Drop the results of the query before, if they are still there: this one's come now.
    fn drop_old_results(&mut self) {
        let Some(format) = self.results_due.take() else {
            return;
        };
        self.results = Value::Array(Vec::new());
        self.results_tree.reset();
        self.invalidate_results_text();
        self.results_format = format;
        self.results_item_errors = 0;
        self.last_item_error = None;
        self.results_count_so_far = 0;
        self.results_truncated = false;
        self.query_error = None;
        self.last_query_elapsed = None;
    }

    fn cancel_query(&mut self) {
        if let Some(c) = self.active_cancel.take() {
            c.store(true, Ordering::Relaxed);
        }
        self.query_running = false;
        self.last_query_cancelled = true;
    }

    /// Apply what the tutorial window asked for: for a query lesson, pin the
    /// engine to the lesson's dialect (a bare `office.city` would otherwise be
    /// auto-detected as jq), put the query in the box, and/or replace the
    /// source document — running the query once that document has loaded; for
    /// a Tools lesson, put its samples in its tool's page, show it and run it.
    fn apply_tutorial_request(&mut self, ctx: &egui::Context, request: tutorial::Request) {
        let request = match request {
            tutorial::Request::Query(request) => request,
            tutorial::Request::Tool { example, run } => {
                if let Some(request) = self.tools.try_example(ctx, example, run) {
                    self.apply_tools_request(ctx, request);
                }
                return;
            }
        };
        // What it loads and runs is for the main window's own tab to show.
        self.tools.show_query();
        if let Some(query) = request.query {
            self.query_engine = Some(request.kind);
            self.query_text = query.to_owned();
            self.query_suggest.close();
        }
        match request.data {
            Some(data) => {
                self.run_after_load = request.run;
                self.open_text(data.to_owned());
            }
            None if request.run => self.run_query(),
            None => {}
        }
    }

    /// Do what the Tools window asked for (see `tools::Request`).
    fn apply_tools_request(&mut self, ctx: &egui::Context, request: tools::Request) {
        match request {
            tools::Request::Merge {
                paths,
                filter,
                gen,
                cancel,
            } => {
                let run = self.tools.past_run(Tool::Merge);
                self.tools_waiting.push((gen, run));
                let _ = self.cmd_tx.send(Command::Merge {
                    paths,
                    filter,
                    gen,
                    cancel,
                });
            }
            tools::Request::Open(doc) => {
                self.document_loaded(doc);
                self.tools.show_query();
                ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Focus);
            }
            tools::Request::Job {
                tool,
                job,
                gen,
                cancel,
            } => {
                // (A difference that is moved, or a line typed over, is a step in a
                // comparison that ran.)
                let step = match &job {
                    Job::Diff { take, edit, .. } => take.is_some() || edit.is_some(),
                    _ => false,
                };
                if !step {
                    self.tools_waiting.push((gen, self.tools.past_run(tool)));
                }
                let _ = self.cmd_tx.send(Command::Tool {
                    tool,
                    job,
                    gen,
                    cancel,
                });
            }
            tools::Request::Save { doc, path } => {
                let _ = self.cmd_tx.send(Command::SaveFile {
                    doc,
                    node_path: None,
                    path,
                });
            }
            tools::Request::SaveText { text, path } => {
                let _ = self.cmd_tx.send(Command::SaveText { text, path });
            }
            tools::Request::SaveFormatted { streamed, path } => {
                let _ = self.cmd_tx.send(Command::SaveFormatted { streamed, path });
            }
            tools::Request::Show(pointer) => self.show_pointer(ctx, pointer),
        }
    }

    /// Show the value at a JSON Pointer in the open document, which is what the
    /// Tools window's Validate does for a problem: the pointer goes in the
    /// query box, under the Pointer engine, and runs.
    /// The user changed the settings (in the Settings window): keep them for the
    /// next run, and tell what has to know now — the worker, which does what
    /// the limits on files are about, and the Tools window.
    fn apply_settings(&mut self, settings: Settings) {
        if settings == self.settings {
            return;
        }
        self.settings = settings;
        self.history.set_limit(self.settings.limits.history());
        self.history.set_keep(self.settings.keep_history);
        self.save_settings();
        self.tools.use_limits(&self.settings.limits);
        let _ = self.cmd_tx.send(Command::UseLimits(self.settings.limits));
    }

    fn show_pointer(&mut self, ctx: &egui::Context, pointer: String) {
        self.tools.show_query();
        self.query_engine = Some(jsonquery_query::Kind::JsonPointer);
        self.query_text = pointer;
        self.query_suggest.close();
        let before = self.query_gen;
        self.run_query();
        if self.query_gen != before {
            // Not a query of the user's: a place that they were shown.
            self.take_waiting(self.query_gen);
        }
        ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Focus);
    }

    /// Whether a file is being dragged over this window, opening one that is
    /// dropped on it (several go to the Tools' merge) — unless `open_dropped` is
    /// off: for a pane in an embedded window, which shares the main window's input
    /// and so its dropped file, and for the main window with the page of a tool
    /// docked in front of it, whose boxes take the files dropped on it.
    fn handle_drag_and_drop(&mut self, ui: &egui::Ui, open_dropped: bool) -> bool {
        let (hovering, dropped) = ui.ctx().input(|i| {
            let hovering = !i.raw.hovered_files.is_empty();
            let dropped: Vec<PathBuf> = i
                .raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect();
            (hovering, dropped)
        });
        if open_dropped {
            // One file is opened; several are not something to open, so they
            // go to the Tools window to be merged.
            match <[PathBuf; 1]>::try_from(dropped) {
                Ok([path]) => self.take_dropped_file(path),
                Err(several) if several.len() > 1 => self.tools.add_files(ui.ctx(), several),
                Err(_) => {}
            }
        }
        hovering
    }

    /// A file that was dropped on a window: a query — what its name ends in says so
    /// (`.jq`, `.jsonpath`, `.jmespath`, `.jsonptr`) — goes in the query box, in its
    /// language, and any other file is opened as the Source.
    ///
    /// The window is not told where in it a file was let go, so which pane the file is for
    /// cannot be the pointer's to say: the file says.
    fn take_dropped_file(&mut self, path: PathBuf) {
        match query_language_of_path(&path) {
            Some(engine) => self.use_query_file(path, engine),
            None => self.open_file(path),
        }
    }

    /// Put the text of the file `path` in the query box, in `engine`'s language. A file
    /// that cannot be read, or is too big to be a query, is said in the status bar, and
    /// the box is left as it is; a file that is used takes away what was said of the last
    /// one, as a file that is opened does.
    fn use_query_file(&mut self, path: PathBuf, engine: jsonquery_query::Kind) {
        match crate::workspace::read_text(&path, workspace_pane::QUERY_LIMIT) {
            Ok(text) => {
                self.load_error = None;
                self.put_query(engine, text.clone());
                self.workspace_pane.note_dropped(&path, text);
            }
            Err(error) => self.load_error = Some(error),
        }
    }

    /// Put `text` in the query box, in `engine`'s language, and show the box: what a
    /// query that is opened from the workspace, or dropped on the window, comes to.
    fn put_query(&mut self, engine: jsonquery_query::Kind, text: String) {
        // What it opens is for the main window's own tab to show.
        self.tools.show_query();
        self.query_engine = Some(engine);
        self.query_text = text;
        self.query_follow_cursor = true;
        self.query_suggest.close();
    }

    /// One row: a source field that takes a typed or pasted URL or local
    /// path, then "…" (browse for a file), "Load" and "Clear", then what is
    /// loaded (size, NDJSON note) and the icon buttons pinned to the right.
    ///
    /// With the Tools docked it is the first row of the Json Query tab, under
    /// the row of tabs (`tab_strip`) that has the theme, the tutorial and the
    /// Tools' button: what is left at the right is what is about the query.
    fn toolbar(&mut self, ui: &mut egui::Ui) {
        let tabbed = self.tools.is_docked();
        ui.horizontal(|ui| {
            // The field gets the row minus a reserve for everything after it
            // (the three buttons, the byte size and an occasional NDJSON
            // note, and the icon buttons pinned to the far right) rather
            // than a fixed width — a long URL should get to use the room a
            // short one leaves empty.
            //
            // A merge names itself in the toolbar ("(merged from 3 files)"),
            // longer than "(pasted JSON)"; and either of those labels leaves
            // too little room for the "dock all" button while a pane is out.
            let labelled = self.doc.as_ref().is_some_and(|d| {
                matches!(
                    d.source,
                    DocumentSource::Pasted
                        | DocumentSource::Stdin
                        | DocumentSource::Merged(_)
                        | DocumentSource::Derived { .. }
                )
            });
            let trailing = if tabbed {
                SOURCE_BAR_TRAILING_RESERVE
            } else {
                TOOLBAR_TRAILING_RESERVE
            };
            let mut reserve = trailing + self.source_info_extra_width();
            if labelled && self.dock.any_popped() {
                reserve += DOCK_ALL_BUTTON_WIDTH;
            }
            self.source_field(ui, reserve, SOURCE_FIELD_MIN_WIDTH);
            ui.separator();
            self.source_info(ui);

            // Claims whatever width is left after everything above, so the
            // theme toggle (and, just to its left, the autocomplete toggle
            // and the tutorial button) sit pinned at the top-right corner
            // regardless of how long the status text is.
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), ui.spacing().interact_size.y),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    if !tabbed {
                        self.theme_button(ui);
                    }
                    autocomplete_toggle_button(ui, &mut self.query_suggest);
                    if !tabbed {
                        tutorial_button(ui, &mut self.tutorial);
                        tools::button(ui, &mut self.tools);
                    }
                    // Only while something is popped out, so the toolbar is
                    // exactly what it always was the rest of the time.
                    if self.dock.any_popped() {
                        dock_all_button(ui, &mut self.dock);
                    }
                },
            );
        });
    }

    /// The row on top of the main window while the Tools are docked in it: a tab
    /// for jsonquery itself, which holds the source field, the query, Source and
    /// Results, and one for each tool; and at the right end what belongs to the
    /// window and not to a tab — the theme and the tutorial. (The way to undock the
    /// Tools is not here but at the bottom of the window, in the status bar.)
    fn tab_strip(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            self.tools.main_tabs(ui);
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), ui.spacing().interact_size.y),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    self.theme_button(ui);
                    tutorial_button(ui, &mut self.tutorial);
                },
            );
        });
    }

    /// Small button with the picture of the theme that comes next, which goes to it: from
    /// dark to light, and back again.
    fn theme_button(&mut self, ui: &mut egui::Ui) {
        let theme = self.settings.interface.theme;
        let (next, back) = theme.next(self.themes_back);
        let tooltip = format!("Theme — {}\nClick for {}.", theme.name(), next.name());
        if ui.button(next.icon()).on_hover_text(tooltip).clicked() {
            next.apply(ui.ctx());
            self.settings.interface.theme = next;
            self.themes_back = back;
        }
    }

    /// "Source:", the field that takes a typed or pasted URL or local path, and
    /// the buttons that go with it: "…" (browse for a file), "Load" and
    /// "Clear". The toolbar begins with them, and so does the window of a
    /// Source pane that has been popped out. The field is as wide as the row
    /// allows once `reserve`, the width the row keeps free to the right of the
    /// field for what follows the buttons, is left, but no narrower than
    /// `min_width`.
    fn source_field(&mut self, ui: &mut egui::Ui, reserve: f32, min_width: f32) {
        ui.label("Source:");
        let field = ui.add(
            egui::TextEdit::singleline(&mut self.source_input)
                .desired_width((ui.available_width() - reserve).max(min_width))
                .font(egui::TextStyle::Monospace)
                .hint_text("URL or local path…"),
        );
        text_menu::attach(&field, &self.source_input, text_menu::Kind::Typed);
        if field.changed() {
            // The field of the other window (the toolbar's, the Source
            // window's) shows the same text, and is redrawn on its own
            // schedule.
            ui.ctx().request_repaint_of(egui::ViewportId::ROOT);
            ui.ctx().request_repaint_of(Pane::Source.viewport_id());
        }
        // Enter takes the focus out of a single-line field, which is how
        // it's told apart from other keys.
        let mut load = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));

        if ui
            .button("…")
            .on_hover_text("Browse for a local JSON file")
            .clicked()
        {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("JSON", &["json", "ndjson", "jsonl", "log", "txt"])
                .pick_file()
            {
                self.open_file(path);
            }
        }
        load |= ui
            .add_enabled(
                !self.source_input.trim().is_empty(),
                egui::Button::new("Load"),
            )
            .on_hover_text("Load the URL or file path in the field (Enter)")
            .clicked();
        if load {
            self.load_source_input();
        }

        let has_source = self.doc.is_some() || self.loading || self.load_error.is_some();
        if ui
            .add_enabled(
                has_source || !self.source_input.is_empty(),
                egui::Button::new("Clear"),
            )
            .on_hover_text("Empty the field and unload the current document")
            .clicked()
        {
            if has_source {
                self.clear_source();
            }
            self.source_input.clear();
        }
    }

    /// What is loaded, as the line of the source field says it: where a
    /// pasted, merged or derived document came from, its size and an NDJSON
    /// note — or, while one loads, a spinner.
    fn source_info(&self, ui: &mut egui::Ui) {
        if let Some(doc) = &self.doc {
            if matches!(
                doc.source,
                DocumentSource::Pasted
                    | DocumentSource::Stdin
                    | DocumentSource::Merged(_)
                    | DocumentSource::Derived { .. }
            ) {
                ui.label(doc.source.label());
            }
            ui.weak(human_bytes(doc.byte_len));
            if doc.top_level_values > 1 {
                ui.weak(format!("({} NDJSON records)", doc.top_level_values));
            }
        } else if self.loading {
            ui.spinner();
            ui.label("Loading…");
        }
    }

    /// The room `source_info` needs beyond the "(pasted JSON)" and the size
    /// that a row's reserve has room for anyway: the NDJSON note, and a merge's
    /// longer label.
    fn source_info_extra_width(&self) -> f32 {
        let doc = self.doc.as_ref();
        let mut extra = 0.0;
        if doc.is_some_and(|d| d.top_level_values > 1) {
            extra += NDJSON_NOTE_WIDTH;
        }
        if doc.is_some_and(|d| matches!(d.source, DocumentSource::Merged(_))) {
            extra += MERGED_LABEL_EXTRA_WIDTH;
        }
        extra
    }

    /// The source field's row in the window of a Source pane that has been
    /// popped out — the toolbar's own is in the main window, which the pane has
    /// left. The same field, buttons and line about what is loaded, and, under
    /// it, the error when a load failed (the main window's status bar says so
    /// too, but that window may be out of sight).
    fn popped_source_row(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            // Room for what follows the field, which is only the buttons while
            // nothing is loaded.
            let says_something = self.doc.is_some() || self.loading;
            let mut reserve = SOURCE_ROW_BUTTONS_WIDTH;
            if says_something {
                reserve += SOURCE_ROW_INFO_WIDTH + self.source_info_extra_width();
            }
            self.source_field(ui, reserve, SOURCE_ROW_FIELD_MIN_WIDTH);
            if says_something {
                ui.separator();
                self.source_info(ui);
            }
        });
        if let Some(err) = &self.load_error {
            message(ui, error_color(ui), format!("Load error: {err}"));
        }
    }

    /// Popup prompting for a search query; shown when `show_search_dialog`
    /// is set by Ctrl+F or a row's "Search…" context-menu item. Searches the
    /// whole tree it was opened for (`self.search_target`), not just the row
    /// that was right-clicked. Like Notepad++'s Find dialog it stays open:
    /// "Find" steps through the matches one at a time, "Find All" lists them
    /// all in the bottom panel; Cancel or Escape closes it.
    fn search_dialog(&mut self, ctx: &egui::Context) {
        if !self.show_search_dialog {
            return;
        }

        let field_id = egui::Id::new("search_find_field");
        let mut open = true;
        let mut cancel = false;
        egui::Window::new(format!("Search — {}", self.search_target.label()))
            .id(egui::Id::new("search_dialog"))
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.set_max_width(340.0);
                ui.label("Find:");
                // Focus (and select) the field before it is added, so it is
                // typable from the frame the dialog first shows. Not during
                // the window's invisible first "sizing pass": egui drops the
                // focus of every widget it lays out there.
                if !ui.is_sizing_pass() && std::mem::take(&mut self.focus_search_field) {
                    let len = self.search_input.chars().count();
                    select_text_edit_range(ui.ctx(), field_id, 0, len);
                }
                let field = ui.add(
                    egui::TextEdit::singleline(&mut self.search_input)
                        .id(field_id)
                        .desired_width(320.0)
                        .hint_text("text to find…"),
                );
                text_menu::attach(&field, &self.search_input, text_menu::Kind::Typed);
                // Enter and Escape each take the focus out of a single-line
                // field, which is how they're told apart from other keys.
                let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let escape = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape));
                let regex = ui.checkbox(&mut self.search_regex, "Regex");
                if field.changed() || regex.changed() {
                    self.search_error = None;
                }
                if regex.changed() {
                    // So Enter still means "Find" after ticking the box.
                    field.request_focus();
                }
                let mut find = enter;
                let mut find_all = false;
                ui.horizontal(|ui| {
                    let has_text = !self.search_input.trim().is_empty();
                    find |= ui
                        .add_enabled(has_text, egui::Button::new("Find"))
                        .clicked();
                    find_all = ui
                        .add_enabled(has_text, egui::Button::new("Find All"))
                        .clicked();
                    cancel = ui.button("Cancel").clicked() || escape;
                });
                if find {
                    self.find_next();
                } else if find_all {
                    self.find_all();
                }
                if find || find_all {
                    // Keep typing, or pressing Enter for the next match,
                    // possible right after either.
                    field.request_focus();
                }
                self.find_status(ui);
            });

        if cancel || !open {
            self.show_search_dialog = false;
        }
    }

    /// Shown when a "Copy to Clipboard" came back over `CLIPBOARD_WARN_BYTES`
    /// (`self.pending_clipboard`): asks before actually touching the OS
    /// clipboard rather than just doing it, but still lets the user go
    /// ahead — "Copy Anyway" copies exactly the text that was measured.
    fn clipboard_warning_dialog(&mut self, ctx: &egui::Context) {
        let Some(text) = &self.pending_clipboard else {
            return;
        };
        let bytes = text.len() as u64;

        let mut open = true;
        let mut copy_anyway = false;
        let mut cancel = false;
        egui::Window::new("Copy to Clipboard")
            .id(egui::Id::new("clipboard_warning_dialog"))
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.set_max_width(360.0);
                ui.label(format!(
                    "This value is {} of JSON — copying that much text to the clipboard can be \
                     slow, or make other applications unresponsive when you paste it.",
                    human_bytes(bytes)
                ));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    copy_anyway = ui.button("Copy Anyway").clicked();
                    cancel = ui.button("Cancel").clicked();
                });
            });

        if copy_anyway {
            if let Some(text) = self.pending_clipboard.take() {
                ctx.copy_text(text);
                self.last_copied = true;
            }
        } else if cancel || !open {
            self.pending_clipboard = None;
        }
    }

    /// The dialog's bottom line: where "Find" stands for the query in the
    /// field. Always takes a line's height, so the dialog doesn't jump as the
    /// message comes and goes.
    fn find_status(&self, ui: &mut egui::Ui) {
        let red = error_color(ui);
        let cursor = self
            .find_cursor
            .as_ref()
            .filter(|c| c.query == self.dialog_query());
        if self.searching {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Searching…");
            });
        } else if let Some(err) = &self.search_error {
            message(ui, red, format!("Search error: {err}"));
        } else if cursor.is_some_and(|c| c.hits.is_empty()) {
            ui.colored_label(red, "No matches found.");
        } else if let Some((cursor, pos)) = cursor.and_then(|c| Some((c, c.pos?))) {
            let mut text = format!("{} of {}", pos + 1, cursor.hits.len());
            if cursor.wrapped {
                text.push_str(" — wrapped around to the top");
            }
            ui.label(text);
        } else if let Some(cursor) = cursor {
            // Searched, but "Find" hasn't stepped to any of them: a "Find All".
            let n = cursor.hits.len();
            ui.label(format!("{n} match{}", if n == 1 { "" } else { "es" }));
        } else {
            ui.label(" ");
        }
    }

    /// The bottom panel (`self.hit_list`): every match of a "Find All", or the
    /// candidates of a "Find in Source" that had more than one answer. Clicking
    /// an entry reveals it in its tree.
    fn hit_list_panel(&mut self, ui: &mut egui::Ui) {
        let Some(list) = &self.hit_list else {
            return;
        };
        let heading = match &list.kind {
            HitListKind::FindInSource { row, .. } => format!("Find in Source — {row}"),
            HitListKind::Search(query) => {
                let mut heading = format!("Search results — {}", query.target.label());
                if !query.text.is_empty() {
                    heading.push_str(&format!(" \"{}\"", query.text));
                }
                if query.regex {
                    heading.push_str(" (regex)");
                }
                heading
            }
        };
        let mut count = format!("{} match(es)", list.matches.len());
        match &list.kind {
            HitListKind::FindInSource {
                searched_for: Some(text),
                ..
            } => count.push_str(&format!(" — no exact match, text search for \"{text}\"")),
            HitListKind::FindInSource { .. } => count.push_str(" — best match first"),
            HitListKind::Search(_) => {}
        }

        let mut close = false;
        ui.horizontal(|ui| {
            ui.strong(heading);
            ui.weak(count);

            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), ui.spacing().interact_size.y),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| close = ui.button("Close").clicked(),
            );
        });
        if close {
            self.clear_hits();
            return;
        }

        if list.matches.is_empty() {
            ui.weak("No matches found.");
            return;
        }

        let mut reveal: Option<(usize, PanelKind, NodePath)> = None;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (i, m) in list.matches.iter().enumerate() {
                    let text = format!(
                        "[{}]  {}   {}",
                        m.target.label(),
                        path_string(&m.path),
                        m.preview
                    );
                    // Reserve the highlight's slot before the label so it's
                    // painted behind the text; same tint the trees use for a
                    // revealed row.
                    let full_width = ui.available_width();
                    let highlight = ui.painter().add(egui::Shape::Noop);
                    let resp = ui.add(
                        egui::Label::new(egui::RichText::new(&text).monospace())
                            .sense(egui::Sense::click()),
                    );
                    if list.selected == Some(i) {
                        let row = egui::Rect::from_min_size(
                            resp.rect.min,
                            egui::vec2(full_width.max(resp.rect.width()), resp.rect.height()),
                        );
                        ui.painter().set(
                            highlight,
                            egui::Shape::rect_filled(
                                row,
                                2.0,
                                ui.visuals().selection.bg_fill.linear_multiply(0.5),
                            ),
                        );
                    }
                    if resp.clicked() {
                        reveal = Some((i, m.target, m.path.clone()));
                    }
                    resp.context_menu(|ui| {
                        if ui.button("Copy path").clicked() {
                            ui.ctx().copy_text(path_string(&m.path));
                            ui.close();
                        }
                        if ui.button("Copy line").clicked() {
                            ui.ctx().copy_text(text.clone());
                            ui.close();
                        }
                    });
                }
            });

        if let Some((i, target, path)) = reveal {
            if let Some(list) = &mut self.hit_list {
                list.selected = Some(i);
                // "Find" carries on from the entry picked, as Notepad++'s
                // Find Next carries on from where the caret was left.
                if let (HitListKind::Search(query), Some(cursor)) =
                    (&list.kind, &mut self.find_cursor)
                {
                    if cursor.query == *query {
                        cursor.pos = Some(i);
                        cursor.wrapped = false;
                    }
                }
            }
            self.reveal_in_tree(target, path);
        }
    }

    /// The inline "paste JSON" panel shown in place of the source tree while
    /// no document is loaded: paste, and it loads immediately — no button.
    fn paste_area(&mut self, ui: &mut egui::Ui, hovering_drop: bool) {
        if hovering_drop {
            let what = if query_file_hovered(ui.ctx()) {
                "Drop to use as the query"
            } else {
                "Drop to open"
            };
            ui.vertical_centered(|ui| {
                ui.add_space(40.0);
                ui.heading(what);
            });
            return;
        }

        ui.weak("Drag & drop a file anywhere, or enter a URL or path above.");
        ui.add_space(4.0);

        // Fill whatever space is left in the panel rather than a fixed row
        // count, so the box grows/shrinks with the window instead of leaving
        // dead space below it. Captured before opening the ScrollArea below
        // (rather than calling `ui.available_size()` from inside it) so a
        // short/empty paste still fills the visible panel instead of
        // shrinking to a single line -- a vertical ScrollArea reports an
        // effectively unbounded height for its content.
        let avail = ui.available_size();
        // A bare `TextEdit` has no scrolling of its own -- confirmed during
        // implementation that pasting a long single-line document (no
        // scrollbar, mouse wheel did nothing, even Ctrl+End didn't scroll
        // the cursor into view) needs this explicit ScrollArea to be
        // navigable at all.
        let resp = egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add_sized(
                    avail,
                    egui::TextEdit::multiline(&mut self.paste_text)
                        .code_editor()
                        .hint_text("Paste JSON here…"),
                )
            })
            .inner;
        text_menu::attach(&resp, &self.paste_text, text_menu::Kind::Typed);

        let pasted = resp.has_focus()
            && ui
                .ctx()
                .input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Paste(_))));
        let submit_shortcut = resp.has_focus()
            && ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Enter));
        if (pasted || submit_shortcut) && !self.paste_text.trim().is_empty() {
            let text = std::mem::take(&mut self.paste_text);
            self.open_text(text);
        }
    }

    fn query_bar(&mut self, ui: &mut egui::Ui) {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label("Query:");
            let quiet = self.auto_run.is_quiet(ui.input(|i| i.time));
            if self.query_running && !quiet {
                ui.spinner();
                if ui.button("Cancel").clicked() {
                    self.cancel_query();
                }
            } else {
                // (Ctrl+Enter is `handle_shortcuts`', so it works in every window.)
                let clicked = ui
                    .add_enabled(self.doc.is_some(), egui::Button::new("Run  (Ctrl+Enter)"))
                    .clicked();
                if clicked && self.doc.is_some() {
                    self.run_query();
                }
            }
            auto_run_button(ui, &mut self.settings.interface.auto_run);

            // With the workspace shown: the button that saves the query in it, and
            // where the query came from.
            if self.settings.interface.workspace != PaneView::Hidden {
                let room = ui.available_width() - QUERY_ROW_ENGINE_RESERVE;
                self.workspace_pane.query_row(ui, &self.query_text, room);
            }

            // Engine picker, pinned to the query box's top right, just left
            // of the pop-out icon that has the corner itself. None
            // selected (the default) means "auto" — `Kind::detect` picks a
            // dialect from the query text itself when the query runs.
            // `SelectableLabel` gives selected buttons a subtle tinted
            // background rather than a full button border, matching the
            // "small, subtly-highlighted" look the other toggle buttons
            // (theme, view mode) already use elsewhere in this bar.
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                self.pop_button(ui, Pane::Query);
                for kind in jsonquery_query::Kind::ALL.into_iter().rev() {
                    let selected = self.query_engine == Some(kind);
                    let resp =
                        ui.selectable_label(selected, egui::RichText::new(kind.label()).small());
                    if resp.clicked() {
                        self.query_engine = if selected { None } else { Some(kind) };
                    }
                    resp.on_hover_text(kind.example());
                }
                ui.weak(egui::RichText::new("Engine:").small());
            });
        });
        // The box takes whatever room the panel has left under the header and
        // scrolls inside it, so the panel's height is only ever what the user
        // dragged it to. (egui stores a panel's size as the rect of its
        // *content*, so a box that grew with a long query used to set the
        // panel's height too — taking the whole window, and undoing every drag
        // back to the query's full height.) The bottom margin is the gap the
        // box has always had to the panel's edge.
        egui::Frame::NONE
            .inner_margin(egui::Margin {
                bottom: (ui.spacing().item_spacing.y + 4.0).round() as i8,
                ..egui::Margin::ZERO
            })
            .show(ui, |ui| self.query_text_edit(ui));
    }

    /// The query box itself, plus its autocomplete popup
    /// (`jsonquery_query::suggest`, via `self.query_suggest`).
    ///
    /// Up/Down/Enter/Tab must be intercepted from the input queue *before*
    /// `TextEdit::show` runs, or the widget itself will consume them first
    /// (moving the cursor a line, inserting a newline/tab) — so a
    /// keyboard-driven accept splices `self.query_text` and repositions the
    /// widget's persisted cursor state a frame "early", ahead of `show`,
    /// rather than after it the way the popup's mouse-click handling does.
    fn query_text_edit(&mut self, ui: &mut egui::Ui) {
        let id = egui::Id::new("query_text_edit_box");
        self.step_through_history(ui.ctx(), id);

        if let Some(idx) = self.query_suggest.intercept_keys(ui.ctx(), id) {
            if let Some(item) = self.query_suggest.items.get(idx).cloned() {
                let new_cursor = apply_suggestion(&mut self.query_text, &item);
                set_text_edit_cursor(ui.ctx(), id, new_cursor);
                self.query_suggest.accepted(new_cursor);
            }
        }

        // Tints each step of the query, like the tutorial's examples. Reads
        // the text from the widget (`self.query_text` is borrowed by it) and
        // copies the engine choice out for the same reason.
        let engine = self.query_engine;
        let mut layouter = |ui: &egui::Ui, text: &dyn egui::TextBuffer, wrap_width: f32| {
            query_highlight::galley(ui, engine, text.as_str(), wrap_width)
        };

        // The `TextEdit` sits in a vertical scroll area that fills the room
        // the panel has left, so a long query scrolls (egui keeps the cursor
        // in view as it moves). The box's border is painted here, fixed to
        // that viewport — a `TextEdit`'s own frame would scroll away with the
        // text. It is sized in whole rows, the remainder going into the bottom
        // margin, so the editor — and the clickable area — fills the viewport.
        let viewport_h = ui.available_height();
        let line_height = ui.text_style_height(&egui::TextStyle::Monospace)
            + ui.spacing().extra_text_line_spacing;
        let rows = (((viewport_h - QUERY_BOX_MARGIN.sum().y) / line_height + 1e-3).floor()
            as usize)
            .max(1);
        let leftover = viewport_h - (rows as f32 * line_height + QUERY_BOX_MARGIN.sum().y);
        let margin = egui::Margin {
            bottom: QUERY_BOX_MARGIN.bottom + leftover.clamp(0.0, 100.0).floor() as i8,
            ..QUERY_BOX_MARGIN
        };
        let frame_slot = ui.painter().add(egui::Shape::Noop);
        let scroll = egui::ScrollArea::vertical()
            .id_salt("query_scroll")
            .auto_shrink([false, false])
            // Scrolling content would otherwise keep the area at least 64px
            // tall, so a long query couldn't be dragged below that.
            .min_scrolled_height(line_height)
            .show(ui, |ui| {
                let output = egui::TextEdit::multiline(&mut self.query_text)
                    .id(id)
                    .desired_rows(rows)
                    .desired_width(f32::INFINITY)
                    .code_editor()
                    .frame(egui::Frame::NONE.inner_margin(margin))
                    .layouter(&mut layouter)
                    .hint_text(
                        "e.g. .[] | select(.age > 21) | .name\n\
                         (auto-detects jq / JSON Pointer / JSONPath / JMESPath — \
                         or pick one at top right)",
                    )
                    .show(ui);
                text_menu::attach(&output.response, &self.query_text, text_menu::Kind::Typed);
                // `TextEdit` scrolls to its cursor the frame it is edited, but
                // by then the scroll area still has the old, shorter content:
                // typing grows it a line at a time and gets away with that, a
                // paste of many lines doesn't — the cursor is left far below
                // the view. So once more on the following frame, when the
                // content has its new height.
                if std::mem::take(&mut self.query_follow_cursor) {
                    if let Some(range) = output.cursor_range {
                        let caret = output
                            .galley
                            .pos_from_cursor(range.primary)
                            .translate(output.galley_pos.to_vec2());
                        ui.scroll_to_rect(caret, None);
                    }
                }
                if output.response.changed() {
                    self.query_follow_cursor = true;
                    ui.ctx().request_repaint();
                }
                output
            });
        let output = scroll.inner;
        let box_rect = scroll.inner_rect;
        {
            // What `TextEdit` paints for its own frame (hover/focus included).
            let visuals = ui.style().interact(&output.response);
            // A query file that is dragged over the window would land here.
            let stroke = if query_file_hovered(ui.ctx()) {
                egui::Stroke::new(1.5, ui.visuals().hyperlink_color)
            } else if output.response.has_focus() {
                ui.visuals().selection.stroke
            } else {
                visuals.bg_stroke
            };
            ui.painter().set(
                frame_slot,
                egui::epaint::RectShape::new(
                    box_rect.expand(visuals.expansion),
                    visuals.corner_radius,
                    ui.visuals().text_edit_bg_color(),
                    stroke,
                    egui::StrokeKind::Inside,
                ),
            );
        }

        // Captured *before* the focus check below: clicking anywhere on the
        // popup itself (a separate `egui::Area`, outside the `TextEdit`'s
        // own widget rect) makes `output.response.has_focus()` false this
        // same frame — egui clears a text edit's focus as soon as a click
        // lands outside it, before this method even learns *what* was
        // clicked. Gating the popup's own rendering/click-handling below on
        // `self.query_suggest.open` directly would mean the `else` branch's
        // `close()` (which clears `items`) always runs first and hides the
        // popup this exact frame — so a click on a suggestion row would
        // never reach that row's own `clicked()` check at all, silently
        // swallowing every mouse-driven accept. Using `was_open` instead
        // keeps rendering the popup (and checking for a click) this frame
        // regardless of the focus change the click itself just caused; if
        // nothing in it was clicked, next frame's `open` is already false
        // and it simply stays gone, same as today.
        let was_open = self.query_suggest.open;
        // Whether to actually close things out below: deferred rather than
        // done right here, since doing it here would run *before* the
        // popup gets a chance to check whether the very click that took
        // focus away landed on one of its own rows (see `was_open`'s own
        // comment) — clearing `items` this early would blank the rows out
        // from under that check.
        let mut lost_focus_this_frame = false;

        if output.response.has_focus() {
            let cursor_char = output.cursor_range.map(|r| r.primary.index.0);
            self.query_suggest.recompute(
                &self.query_text,
                cursor_char,
                output.response.changed(),
                self.query_engine,
                self.doc.as_ref().map(|d| d.suggestion_root()),
            );
        } else {
            lost_focus_this_frame = true;
        }

        if was_open {
            // A long candidate list (e.g. every index of a large array)
            // starts collapsed to a short preview rather than dumping
            // hundreds of rows straight into the window; keyboard
            // navigation past the fold, or clicking the trailing "N more"
            // row, reveals the rest inside a height-capped scroll area.
            const COLLAPSED_ROWS: usize = 10;
            const POPUP_MAX_HEIGHT: f32 = 320.0;

            let total = self.query_suggest.items.len();
            let show_all = self.query_suggest.expanded
                || total <= COLLAPSED_ROWS
                || self.query_suggest.selected >= COLLAPSED_ROWS;
            let visible_count = if show_all { total } else { COLLAPSED_ROWS };
            let row_count = visible_count + usize::from(!show_all);

            // Force a one-frame invisible "sizing pass" whenever the target
            // row count changes (see `QuerySuggest::popup_sized_for_rows`)
            // so the Area actually re-measures instead of reusing a stale
            // remembered rect from a previously-shown, differently-sized
            // popup.
            let force_resize = self.query_suggest.popup_sized_for_rows != Some(row_count);
            self.query_suggest.popup_sized_for_rows = Some(row_count);

            let anchor = box_rect.left_bottom();
            let mut clicked = None;
            let mut expand_clicked = false;
            egui::Area::new(id.with("suggest_popup"))
                .fixed_pos(anchor)
                .order(egui::Order::Foreground)
                // `egui::Area` remembers its rect by `Id` across frames —
                // including across a full close/reopen cycle, since
                // nothing clears that memory just because the popup wasn't
                // drawn for a few frames. So a popup last shown small (e.g.
                // 3 root-array items) that reopens later needing to be much
                // bigger (e.g. 50 items, collapsed to 10 + a "more" row)
                // would otherwise stay clamped at the old, wrong size
                // forever: the `ScrollArea` below only gets however much
                // room the Area's *stale* remembered rect hands it, no
                // matter how tall its own content wants to be. Forcing a
                // one-frame invisible "sizing pass" exactly when the
                // target row count changes (tracked in
                // `popup_sized_for_rows`) makes egui re-measure from a
                // generous default instead of reusing that stale rect.
                .sizing_pass(force_resize)
                .show(ui.ctx(), |ui| {
                    egui::Frame::popup(ui.style()).show(ui, |ui| {
                        ui.set_max_width(440.0);
                        let row_height = ui.text_style_height(&egui::TextStyle::Body)
                            + ui.spacing().item_spacing.y;
                        // Still worth reserving as a floor even with the
                        // sizing-pass fix above: it's what lets the list
                        // grow smoothly while a *single* popup stays
                        // continuously open (e.g. more candidates appearing
                        // as the user keeps typing), without waiting for a
                        // row-count-changed sizing pass on every keystroke.
                        ui.set_min_height((row_count as f32 * row_height).min(POPUP_MAX_HEIGHT));
                        egui::ScrollArea::vertical()
                            .max_height(POPUP_MAX_HEIGHT)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                for (i, item) in self
                                    .query_suggest
                                    .items
                                    .iter()
                                    .take(visible_count)
                                    .enumerate()
                                {
                                    let selected = i == self.query_suggest.selected;
                                    let row = format!("{}  —  {}", item.label, item.detail);
                                    let resp = ui.selectable_label(selected, row);
                                    if selected {
                                        resp.scroll_to_me(Some(egui::Align::Center));
                                    }
                                    if resp.clicked() {
                                        clicked = Some(i);
                                    }
                                }
                                if !show_all {
                                    let remaining = total - visible_count;
                                    let more = ui.selectable_label(
                                        false,
                                        egui::RichText::new(format!("…  {remaining} more"))
                                            .weak()
                                            .italics(),
                                    );
                                    if more.clicked() {
                                        expand_clicked = true;
                                    }
                                }
                            });
                    });
                });
            if expand_clicked {
                self.query_suggest.expanded = true;
            }
            if let Some(idx) = clicked {
                if let Some(item) = self.query_suggest.items.get(idx).cloned() {
                    let new_cursor = apply_suggestion(&mut self.query_text, &item);
                    set_text_edit_cursor(ui.ctx(), id, new_cursor);
                    self.query_suggest.accepted(new_cursor);
                }
            } else if expand_clicked {
                // Also took focus away from the `TextEdit` this same frame
                // (it's a click on the popup, same as a row click above),
                // so it needs the same explicit reclaim a row-click accept
                // gets from `set_text_edit_cursor` — otherwise the box
                // stays unfocused and the next keystroke goes nowhere.
                ui.ctx().memory_mut(|m| m.request_focus(id));
            } else if lost_focus_this_frame {
                // The click (or whatever else took focus away) wasn't on
                // one of the popup's own rows after all — a genuine
                // "clicked elsewhere" — so close it out now.
                self.query_suggest.close();
            }
        } else if lost_focus_this_frame {
            self.query_suggest.close();
        }
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        // `Sides` lays out the wrapped status text and the (i) button as two
        // independent child uis (left one unconstrained, right one sized to
        // whatever room is left after it) rather than fighting over one
        // `horizontal_wrapped` row: an earlier version tried to claim
        // `ui.available_width()` for the button *inside* that same wrapped
        // row, which silently wrapped it onto its own new line instead of
        // sharing the last one (the request didn't fit once `item_spacing`
        // was added before it) — a couple of pixels of unwanted extra height
        // that shifted every fixed pixel-coordinate the GUI test suite reads
        // above this panel. `shrink_right` sizes the left side first so the
        // status text wraps exactly as it always did.
        //
        // `status_bar_text` needs `&mut self` (it can call
        // `self.expand_results()`), which would otherwise conflict with the
        // second closure's separate `&mut self.info_window` borrow — taken
        // out for the duration and put back afterwards.
        //
        // The left side begins with the button that shows or hides the workspace
        // pane (which is at the left of the window, over it), and has the status
        // text after it.
        //
        // The right side is laid out right to left: the (i) first, so that it
        // stays in the corner, then the 🌐 that opens the website, and the ⚙ that
        // opens the Settings, where they are whether the Tools are docked or not.
        // Then the 🔌 of the MCP server, beside the ⚙ (but in the builds made
        // without it), then, docked, the 🗗 that undocks them (the one way out: the
        // row of tabs has none), the clock of the history pane (which is at the right of
        // the window), and on native Wayland the alert (⚠).
        //
        // With the page of a tool in front (the Tools docked), the status text is
        // the tool's: what the page says of its result, and the last thing it did.
        let mut info_window = std::mem::take(&mut self.info_window);
        let mut settings_window = std::mem::take(&mut self.settings_window);
        let mut x11_alert = std::mem::take(&mut self.x11_alert);
        let page = self.tools.page_in_front();
        let docked = self.tools.is_docked();
        let mut undock = false;
        let mut workspace_view = self.settings.interface.workspace;
        let mut history_view = self.settings.interface.history;
        #[cfg(feature = "mcp")]
        let (mut mcp, limits) = (std::mem::take(&mut self.mcp), self.settings.limits);
        egui::Sides::new().shrink_right().show(
            ui,
            |ui| {
                workspace_button(ui, &mut workspace_view);
                if page {
                    self.tools.status_bar(ui);
                } else {
                    self.status_bar_text(ui);
                }
            },
            |ui| {
                info_button(ui, &mut info_window);
                website_button(ui);
                settings_button(ui, &mut settings_window);
                #[cfg(feature = "mcp")]
                mcp.button(ui, limits);
                if docked && tools::undock_button(ui) {
                    undock = true;
                }
                history_pane::status_button(ui, &mut history_view);
                x11_alert.ui(ui);
                #[cfg(feature = "mcp")]
                mcp.spinner(ui);
            },
        );
        self.info_window = info_window;
        self.settings_window = settings_window;
        self.x11_alert = x11_alert;
        #[cfg(feature = "mcp")]
        {
            self.mcp = mcp;
        }
        self.settings.interface.workspace = workspace_view;
        self.settings.interface.history = history_view;
        if undock {
            self.tools.request_place(Place::Window);
        }
    }

    fn status_bar_text(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            if let Some(doc) = &self.doc {
                ui.label(format!(
                    "{} in {:.1?}",
                    if doc.is_lazy() { "Indexed" } else { "Parsed" },
                    doc.parse_time
                ))
                .on_hover_text(if doc.is_lazy() {
                    "This file is too big to hold in memory as a tree, so it stays on disk and is \
                     read as you look at it: the time is how long it took to check it and note \
                     where things are."
                } else {
                    "How long it took to read the file and parse it."
                });
                ui.separator();
                if doc.lazy().is_some_and(|tree| tree.damaged()) {
                    ui.colored_label(
                        error_color(ui),
                        "⚠ The file was changed on disk while it was open: open it again",
                    )
                    .on_hover_text(
                        "Another program cut the file short. What is shown past that point \
                         is not in the file, and what is saved or copied from it would be \
                         wrong, so those are refused.",
                    );
                    ui.separator();
                }
            }
            if let Some(err) = &self.load_error {
                message(ui, error_color(ui), format!("Load error: {err}"));
                ui.separator();
            }
            if let Some(err) = &self.save_error {
                message(ui, error_color(ui), format!("Save error: {err}"));
                ui.separator();
            } else if let Some(path) = &self.last_saved {
                ui.weak(format!("Saved to {}", path.display()));
                ui.separator();
            }
            if let Some(err) = &self.copy_error {
                message(ui, error_color(ui), format!("Copy error: {err}"));
                ui.separator();
            } else if self.last_copied {
                ui.weak("Copied to clipboard");
                ui.separator();
            }

            // Which engine actually ran — shown wherever the query's outcome
            // is, so a result or error is never ambiguous about which
            // dialect produced it, especially in "auto" mode.
            let engine_suffix = self.last_resolved_engine.map(|k| {
                if self.query_engine.is_none() {
                    format!(" [{} · auto]", k.label())
                } else {
                    format!(" [{}]", k.label())
                }
            });

            let quiet = self.auto_run.is_quiet(ui.input(|i| i.time));
            if self.query_running && !quiet {
                ui.label(format!(
                    "Query running…{}",
                    engine_suffix.as_deref().unwrap_or("")
                ));
            } else if let Some(elapsed) = self.last_query_elapsed {
                let shown = self.results.as_array().map(|a| a.len()).unwrap_or(0);
                let mut s = format!(
                    "Query ran in {:.1?} — {} result(s)",
                    elapsed, self.results_count_so_far
                );
                if self.results_truncated {
                    s.push_str(&format!(
                        ", {shown} shown (live preview capped at {LIVE_PREVIEW_CAP})"
                    ));
                }
                if self.last_query_cancelled {
                    s.push_str(" — cancelled");
                }
                s.push_str(engine_suffix.as_deref().unwrap_or(""));
                ui.label(s);
                if self.results_truncated
                    && ui
                        .add_enabled(!self.query_running, egui::Button::new("Expand All"))
                        .on_hover_text(
                            "Re-run the query without the live-preview cap, fetching all \
                             results into memory.",
                        )
                        .clicked()
                {
                    self.expand_results();
                }
            }

            if self.results_item_errors > 0 {
                ui.separator();
                let mut msg = format!("{} item error(s)", self.results_item_errors);
                if let Some(last) = &self.last_item_error {
                    msg.push_str(&format!(" (last: {last})"));
                }
                message(ui, Theme::of(ui.visuals()).warning(), msg);
            }
            if let Some(err) = &self.query_error {
                ui.separator();
                message(
                    ui,
                    error_color(ui),
                    format!(
                        "Query error: {err}{}",
                        engine_suffix.as_deref().unwrap_or("")
                    ),
                );
            }

            if self.finding {
                ui.separator();
                ui.spinner();
                ui.label("Locating in source…");
            } else if let Some(msg) = &self.find_message {
                ui.separator();
                ui.weak(msg);
            }
        });
    }

    fn results_panel(&mut self, ui: &mut egui::Ui) {
        let has_results = self.results.as_array().is_some_and(|a| !a.is_empty());
        ui.horizontal(|ui| {
            pane_header::title(ui, "Results");
            ui.selectable_value(&mut self.results_view, ViewMode::Tree, "Tree");
            ui.selectable_value(&mut self.results_view, ViewMode::Text, "Text");
            if self.results_format.is_tabular() {
                format_note(ui, self.results_format);
            }

            // Pinned to the right edge of the header, mirroring the Source
            // panel's "Save…" (and its pop-out icon in the corner).
            pane_header::pinned_right(ui, |ui| {
                self.pop_button(ui, Pane::Results);
                let mut save = ui.add_enabled(has_results, egui::Button::new("Save…"));
                if self.results_format.is_tabular() {
                    save = save.on_hover_text(format!(
                        "Save the results as {}: one row to a line.",
                        self.results_format.label()
                    ));
                }
                if save.clicked() {
                    self.save_results();
                }
            });
        });
        match self.results_view {
            ViewMode::Tree => {
                if let Some(action) = self
                    .results_tree
                    .ui(ui, "results_tree", &self.results, true)
                {
                    match action {
                        RowAction::Save(node_path) => self.save_results_node(node_path),
                        RowAction::Copy(node_path) => self.copy_results_node(node_path),
                        RowAction::FindInSource(node_path) => self.navigate_to_source(&node_path),
                        RowAction::OpenSearch => self.open_search_dialog(PanelKind::Results),
                        RowAction::Expanded { complete } => self.note_expanded(complete),
                    }
                }
            }
            ViewMode::Text => self.results_text_view(ui),
        }
    }

    /// Plain, selectable/copyable pretty-printed JSON — an alternative to the
    /// tree view for grabbing raw text with the mouse. Regenerated only when
    /// the results actually change (`results_text_dirty`), not every frame,
    /// and rendered on the worker thread, bounded to `TEXT_VIEW_NODE_BUDGET`
    /// nodes — a single query result can itself be arbitrarily large (e.g.
    /// `.` over a multi-GB document), so `LIVE_PREVIEW_CAP`'s item-count cap
    /// alone doesn't bound this. That node budget lifts too, to `usize::MAX`,
    /// once `results_cap` is unbounded (i.e. "Expand All" has run).
    fn results_text_view(&mut self, ui: &mut egui::Ui) {
        let node_budget = if self.results_cap == usize::MAX {
            usize::MAX
        } else {
            TEXT_VIEW_NODE_BUDGET
        };
        if self.results_text_dirty && !self.results_text_pending {
            self.results_text_pending = true;
            self.results_text_dirty = false;
            let _ = self.cmd_tx.send(Command::RenderText {
                target: worker::TextTarget::Results(self.results.clone()),
                node_budget,
                gen: self.results_text_gen,
                format: self.results_format,
            });
        }

        if self.results_text_pending {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Rendering…");
            });
            return;
        }

        if self.results_text_truncated {
            ui.horizontal(|ui| {
                ui.weak(format!(
                    "Showing the first {TEXT_VIEW_NODE_BUDGET} nodes — use Tree view, or Save… for the full results."
                ));
                if ui
                    .add_enabled(!self.query_running, egui::Button::new("Expand All"))
                    .on_hover_text(
                        "Re-run the query without the node-count cap, rendering the complete \
                         text.",
                    )
                    .clicked()
                {
                    self.expand_results();
                }
            });
        }
        egui::ScrollArea::both()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                text_menu::read_only(ui, "results_text", &self.results_text_cache, false);
            });
    }

    /// Pretty-printed JSON for the source document — the same Tree/Text
    /// toggle as the results panel. For a *pasted* document the text is
    /// directly editable ("Apply", or Ctrl+Enter, re-parses the edited
    /// buffer in place), rendered synchronously since typed/pasted input is
    /// inherently human-sized — an editable buffer must hold the full,
    /// exact text anyway, so there's nothing to bound. Opened files and URL
    /// downloads are read-only and potentially huge, so those render on the
    /// worker thread, bounded to `TEXT_VIEW_NODE_BUDGET` nodes, instead of
    /// blocking the UI thread on a full-document stringify.
    fn source_text_view(&mut self, ui: &mut egui::Ui, doc: &Arc<Document>) {
        if matches!(&doc.source, DocumentSource::Pasted) {
            if self.source_text_dirty {
                // A pasted document is always a parsed one.
                self.source_text_cache = doc
                    .tree()
                    .map(serde_json::to_string_pretty)
                    .unwrap_or_else(|| Ok(String::new()))
                    .unwrap_or_else(|e| format!("<failed to render source as text: {e}>"));
                self.source_text_dirty = false;
            }

            let mut apply = false;
            ui.horizontal(|ui| {
                ui.weak("Editable — change the JSON below, then apply.");
                ui.add_space(8.0);
                if ui
                    .add_enabled(
                        !self.source_text_cache.trim().is_empty(),
                        egui::Button::new("Apply  (Ctrl+Enter)"),
                    )
                    .clicked()
                {
                    apply = true;
                }
            });
            // See the same-shaped fix in `paste_area` -- a bare `TextEdit`
            // doesn't scroll on its own, so a long pasted/edited document had
            // no way to reveal anything past the first screenful.
            let avail = ui.available_size();
            let resp = egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.add_sized(
                        avail,
                        egui::TextEdit::multiline(&mut self.source_text_cache).code_editor(),
                    )
                })
                .inner;
            text_menu::attach(&resp, &self.source_text_cache, text_menu::Kind::Typed);
            if resp.has_focus()
                && ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Enter))
            {
                apply = true;
            }
            if apply && !self.source_text_cache.trim().is_empty() {
                let text = self.source_text_cache.clone();
                self.open_text(text);
            }
        } else {
            if self.source_text_dirty && !self.source_text_pending {
                self.source_text_pending = true;
                self.source_text_dirty = false;
                let _ = self.cmd_tx.send(Command::RenderText {
                    target: worker::TextTarget::Source(doc.clone()),
                    node_budget: TEXT_VIEW_NODE_BUDGET,
                    gen: self.source_text_gen,
                    format: OutputFormat::Json,
                });
            }

            if self.source_text_pending {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Rendering…");
                });
                return;
            }

            if self.source_text_truncated {
                ui.weak(format!(
                    "Showing the first {TEXT_VIEW_NODE_BUDGET} nodes — use Tree view, or Save… for the full document."
                ));
            }
            egui::ScrollArea::both()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    text_menu::read_only(ui, "source_text", &self.source_text_cache, false);
                });
        }
    }
}

/// A note in the Results header while the results are rows of CSV or TSV text,
/// saying that Copy to Clipboard, Save… and the Text view write them that way
/// rather than as JSON.
fn format_note(ui: &mut egui::Ui, format: OutputFormat) {
    let note =
        egui::Label::new(egui::RichText::new(format.label()).weak()).sense(egui::Sense::hover());
    ui.add(note).on_hover_text(format!(
        "The query ends in @{ext}, so each result is a row of {label} text. Copy to \
         Clipboard, Save… and the Text view write the rows as {label}, not as JSON.",
        ext = format.extension(),
        label = format.label()
    ));
}

/// Reposition a `TextEdit`'s cursor from outside the widget itself (used
/// after `apply_suggestion` splices its text), and give it focus. Egui
/// keys a `TextEdit`'s cursor/selection state by widget `Id` in its own
/// persisted memory, separate from the string it's editing, so moving the
/// cursor after a programmatic edit means writing that state back directly
/// rather than through anything `TextEdit`'s own builder exposes.
fn set_text_edit_cursor(ctx: &egui::Context, id: egui::Id, char_idx: usize) {
    select_text_edit_range(ctx, id, char_idx, char_idx);
}

/// Like [`set_text_edit_cursor`], selecting the chars from `start` to `end`
/// (both char offsets) — an empty range is just a cursor.
fn select_text_edit_range(ctx: &egui::Context, id: egui::Id, start: usize, end: usize) {
    use egui::text::{CCursor, CCursorRange};
    use egui::widgets::text_edit::TextEditState;

    let mut state = TextEditState::load(ctx, id).unwrap_or_default();
    state.cursor.set_char_range(Some(CCursorRange::two(
        CCursor::new(start),
        CCursor::new(end),
    )));
    state.store(ctx, id);
    ctx.memory_mut(|m| m.request_focus(id));
}

/// The language of the query that the file at `path` is, if what its name ends in says it
/// is one.
fn query_language_of_path(path: &std::path::Path) -> Option<jsonquery_query::Kind> {
    path.file_name()
        .and_then(|name| name.to_str())
        .and_then(crate::workspace::query_language_of)
}

/// Whether what is dragged over the window is one file that is a query, which dropped, goes
/// in the query box (`take_dropped_file`).
fn query_file_hovered(ctx: &egui::Context) -> bool {
    ctx.input(|i| match i.raw.hovered_files.as_slice() {
        [file] => file
            .path
            .as_deref()
            .is_some_and(|path| query_language_of_path(path).is_some()),
        _ => false,
    })
}

/// A line of text in a colour (an error, mostly) that a right click copies.
fn message(ui: &mut egui::Ui, color: egui::Color32, text: String) {
    let label = ui.colored_label(color, &text);
    text_menu::copy_only(&label, &text);
}

/// Small ⚡ button beside Run that has the query run as it is typed, dimmed while it is off,
/// as the 💡 is.
fn auto_run_button(ui: &mut egui::Ui, on: &mut bool) {
    let icon = egui::RichText::new("⚡");
    let (icon, does) = if *on {
        (icon, "On: click to turn off.")
    } else {
        let dimmed = icon.color(ui.visuals().weak_text_color());
        (dimmed, "Off: click to turn on.")
    };
    let tooltip = format!("Auto-run — runs the query as you type\n{does}");
    if ui.button(icon).on_hover_text(tooltip).clicked() {
        *on = !*on;
    }
}

/// Small 💡 button for the (experimental) query-box autocomplete feature —
/// same single-icon-plus-hover-text shape as `App::theme_button`, but
/// dimmed rather than swapped for a different glyph when off: there's no
/// obvious "unlit bulb" icon to pair it with the way each theme has its own.
fn autocomplete_toggle_button(ui: &mut egui::Ui, suggest: &mut QuerySuggest) {
    let enabled = suggest.enabled;
    let icon = egui::RichText::new("💡");
    let icon = if enabled {
        icon
    } else {
        icon.color(ui.visuals().weak_text_color())
    };
    let tooltip = if enabled {
        "Autocomplete suggestions — experimental\n\
         On: click to turn off. Esc closes the list that's showing; the next \
         keystroke brings suggestions back. Right after a space/tab, the \
         list doesn't pop up on its own — Ctrl+Space (or Esc) shows it."
    } else {
        "Autocomplete suggestions — experimental\n\
         Off: click to turn on."
    };
    if ui.button(icon).on_hover_text(tooltip).clicked() {
        suggest.set_enabled(!enabled);
    }
}

/// Small 📖 button that opens the tutorial window (or brings it to the front
/// if it's already open) — same single-icon-plus-hover-text shape as the
/// autocomplete and theme buttons beside it. F1 does the same.
fn tutorial_button(ui: &mut egui::Ui, tutorial: &mut Tutorial) {
    if ui
        .button("📖")
        .on_hover_text(
            "Tutorial — learn jq, JSON Pointer, JSONPath and JMESPath, with examples you can \
             load and run here.\nF1 also opens it.",
        )
        .clicked()
    {
        tutorial.open_or_focus(ui.ctx());
    }
}

/// Small 🌐 button between the (i) and the ⚙ — opens the website in the web
/// browser. Hovering it says in a line what is there, and the address it goes to.
fn website_button(ui: &mut egui::Ui) {
    let response = ui.small_button(WEBSITE_ICON).on_hover_ui(|ui| {
        ui.label(format!(
            "{WEBSITE_NAME} — queries, tools and lessons in your browser\n\
             Click to open {WEBSITE_URL}"
        ));
    });
    if response.clicked() {
        ui.ctx().open_url(egui::OpenUrl::new_tab(WEBSITE_URL));
    }
}

/// Make the side panel `id` this wide, if it has been drawn: egui keeps the width it had,
/// whatever becomes of the room around it.
fn set_panel_width(ctx: &egui::Context, id: &str, width: f32) {
    use egui::containers::panel::PanelState;
    let id = egui::Id::new(id);
    if let Some(mut state) = PanelState::load(ctx, id) {
        state.outer_rect.set_width(width);
        ctx.data_mut(|data| data.insert_persisted(id, state));
    }
}

/// Whether the window has room for the history pane.
fn history_has_room(ctx: &egui::Context) -> bool {
    ctx.viewport_rect().width() >= history_pane::MIN_WINDOW_WIDTH
}

/// The most a pane at one side of a window can be dragged to: half of it, and with a pane
/// `beside` it at the other side, no more than leaves room for what is between them.
fn widest_pane(window_width: f32, beside: Option<f32>) -> f32 {
    let left = beside.map_or(f32::INFINITY, |beside| {
        window_width - beside - history_pane::MIDDLE_WIDTH
    });
    (window_width * 0.5)
        .min(left)
        .max(workspace_pane::MIN_WIDTH)
}

/// Whether an arrow with these modifiers steps the query box through the history.
fn steps_through_history(modifiers: egui::Modifiers, mac: bool) -> bool {
    if mac {
        modifiers.alt && !modifiers.ctrl && !modifiers.shift && !modifiers.mac_cmd
    } else {
        modifiers.ctrl && !modifiers.alt && !modifiers.shift
    }
}

/// What the history calls the source of `doc`: a file, by its full path, or a web address;
/// none for what has neither (pasted, merged).
fn source_of(doc: &Document) -> Option<What> {
    match &doc.source {
        DocumentSource::File(path) => Some(What::File(
            std::path::absolute(path).unwrap_or_else(|_| path.clone()),
        )),
        DocumentSource::Url(url) => Some(What::Url(url.clone())),
        _ => None,
    }
}

/// Small button at the left end of the status bar, under the pane it is for — shows the
/// workspace pane, or hides it again.
fn workspace_button(ui: &mut egui::Ui, view: &mut PaneView) {
    let shown = *view != PaneView::Hidden;
    let tip = if shown {
        "Workspace — your saved queries, schemas and samples\nClick to hide it."
    } else {
        "Workspace — your saved queries, schemas and samples\nClick to show it at the left of the window."
    };
    if workspace_pane::status_button(ui, shown, tip) {
        *view = if shown {
            PaneView::Hidden
        } else {
            PaneView::Open
        };
    }
}

/// Show `path` in the system's file manager.
fn reveal_in_file_manager(path: &std::path::Path) {
    // (The tests, which click everything, must not start a program.)
    #[cfg(not(test))]
    {
        let folder = if path.is_dir() {
            path.to_path_buf()
        } else {
            path.parent()
                .map_or_else(|| path.to_path_buf(), std::path::Path::to_path_buf)
        };
        let program = if cfg!(target_os = "windows") {
            "explorer"
        } else if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        let _ = std::process::Command::new(program).arg(folder).spawn();
    }
    #[cfg(test)]
    let _ = path;
}

/// Small ⚙ button beside the 🌐 — opens the Settings window (or brings it to
/// the front if it's already open).
fn settings_button(ui: &mut egui::Ui, window: &mut SettingsWindow) {
    if ui
        .small_button("⚙")
        .on_hover_text("Settings — the limits on the size of files")
        .clicked()
    {
        window.open_or_focus(ui.ctx());
    }
}

/// Repo URL that the info window's links are built from — license, source,
/// issues/contact and the README's "Known limitations" section all live
/// under it.
const REPO_URL: &str = "https://github.com/nujufas/jsonquery_gui";

/// The jsonquery website: this app's query engine in a browser tab, with the
/// tools and the lessons. The 🌐 in the status bar and a line of the About
/// window go there.
const WEBSITE_URL: &str = "https://jsonquery.dev";

/// The website's name, as the 🌐's hover and the About window write it.
const WEBSITE_NAME: &str = "jsonquery.dev";

/// The button in the status bar that opens the website.
const WEBSITE_ICON: &str = "🌐";

fn info_viewport_id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("jsonquery_info_window")
}

/// How big the About window opens, and the smallest it can be made: it opens just
/// big enough for what it says, and not smaller. All of it has to fit in the
/// smallest (a text that wraps takes more height the narrower the window is), and
/// a test draws it there.
const INFO_SIZE: [f32; 2] = [380.0, 330.0];
const INFO_MIN_SIZE: [f32; 2] = [320.0, 330.0];

/// The (i) info window: license, source, website, issues/contact, privacy and
/// known limitations, and under a header that opens it, the known issues with jq
/// programs (`issues_view.rs`). A second native window rather than a tooltip/popup — same
/// shape as `Tutorial` — so its hyperlinks are ordinary click targets
/// instead of having to survive inside a hover region.
#[derive(Default)]
struct InfoWindow {
    open: bool,
    icon: Option<Arc<egui::IconData>>,
    /// The *Known issues* section: whether its list is open, and the window's size
    /// for it.
    issues: IssuesView,
}

impl InfoWindow {
    /// Open the window, or bring it to the front if it's already open.
    fn open_or_focus(&mut self, ctx: &egui::Context) {
        if self.open {
            ctx.send_viewport_cmd_to(info_viewport_id(), egui::ViewportCommand::Focus);
        } else {
            self.open = true;
            self.issues.reset();
        }
    }

    fn is_open(&self) -> bool {
        self.open
    }

    /// The window was closed (by the user): stop showing it.
    fn close(&mut self) {
        self.open = false;
    }

    /// The window the info is shown in. The same every frame it is open: egui
    /// patches the real window to match a builder that changed.
    fn builder(&mut self) -> egui::ViewportBuilder {
        let icon = self
            .icon
            .get_or_insert_with(|| Arc::new(crate::app_icon()))
            .clone();
        egui::ViewportBuilder::default()
            .with_title(crate::title_of("About"))
            .with_inner_size(INFO_SIZE)
            .with_min_inner_size(INFO_MIN_SIZE)
            .with_app_id(crate::APP_ID)
            .with_icon(icon)
    }

    /// Draw the window (if open) for this frame as an immediate viewport,
    /// inside the main window's frame — where there are no real windows to
    /// redraw by themselves (see `App::show_satellites`).
    fn show(&mut self, ctx: &egui::Context) {
        if !self.open {
            return;
        }

        let builder = self.builder();
        let mut close = false;
        ctx.show_viewport_immediate(info_viewport_id(), builder, |ui, _class| {
            close = ui.ctx().input(|i| i.viewport().close_requested());
            self.window_frame(ui);
        });
        if close {
            self.open = false;
        }
    }

    /// One frame of the window's content: the links and the limitations, and under
    /// them the *Known issues*, which scroll if they are more than the window holds.
    fn window_frame(&mut self, ui: &mut egui::Ui) {
        egui::CentralPanel::default().show(ui, |ui| {
            let shown = egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .min_scrolled_height(0.0)
                .show(ui, |ui| {
                    info_window_contents(ui);
                    ui.add_space(6.0);
                    self.issues.show(ui)
                });
            self.issues.fit_window(
                ui.ctx(),
                shown.inner,
                shown.content_size.y,
                shown.inner_rect.height(),
            );
        });
    }
}

fn info_window_contents(ui: &mut egui::Ui) {
    ui.add_space(4.0);
    let version = format!("jsonquery gui v{}", env!("CARGO_PKG_VERSION"));
    text_menu::copy_only(&ui.strong(&version), &version);
    ui.add_space(8.0);
    egui::Grid::new("info_window_grid")
        .num_columns(2)
        .spacing([8.0, 6.0])
        .show(ui, |ui| {
            ui.label("License:");
            link(ui, "MIT", format!("{REPO_URL}/blob/master/LICENSE"));
            ui.end_row();

            ui.label("Source:");
            link(ui, "GitHub", REPO_URL.to_owned());
            ui.end_row();

            ui.label("Website:");
            link(ui, WEBSITE_NAME, WEBSITE_URL.to_owned());
            ui.end_row();

            ui.label("Issues / contact:");
            link(ui, "Report an issue", format!("{REPO_URL}/issues"));
            ui.end_row();

            ui.label("Privacy:");
            link(
                ui,
                "Privacy policy",
                format!("{REPO_URL}/blob/master/PRIVACY.md"),
            );
            ui.end_row();
        });
    ui.add_space(8.0);
    ui.label("Known limitations:");
    const LIMITATIONS: &str =
        "Drag-and-drop doesn't work on native Wayland (use the Source field, or run \
         under XWayland); a file of 256 MB or more (the size is a setting, under ⚙) is \
         read from disk as you look at it, and a query that needs all of a long list as a \
         value, and the Tools window (but for Format), don't work on it.";
    text_menu::copy_only(&ui.label(LIMITATIONS), LIMITATIONS);
    link(
        ui,
        "More in the README",
        format!("{REPO_URL}#known-limitations"),
    );
}

/// A link that opens in the browser, and that a right click copies the address of.
/// A link to a web page, opened in the browser, with *Copy link* on a right click.
pub(crate) fn link(ui: &mut egui::Ui, text: &str, url: String) {
    let response = ui.hyperlink_to(text, &url);
    response.context_menu(|ui| {
        if ui.button("Copy link").clicked() {
            ui.ctx().copy_text(url.clone());
            ui.close();
        }
    });
}

/// Small "(i)" tag pinned to the bottom-right of the status bar — opens the
/// info window on click (or focuses it if already open), same as the
/// tutorial's 📖 button.
fn info_button(ui: &mut egui::Ui, info: &mut InfoWindow) {
    if ui.small_button("ℹ").clicked() {
        info.open_or_focus(ui.ctx());
    }
}

/// The app as eframe runs it: behind a lock, so that the windows panes are
/// popped out into can reach it too. eframe redraws such a window by itself,
/// and — unlike the main window's frame — that has to go on while the main
/// window is hidden: a compositor sends no redraw callbacks to a window that
/// is completely covered (GNOME does), so a pane maximized over the main
/// window would otherwise stop responding altogether.
pub struct Shared(Arc<Mutex<App>>);

impl Shared {
    /// The app, started as the command line asks (`launch`).
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        store: Store,
        settings: Settings,
        launch: crate::cli::Launch,
    ) -> Self {
        let mut app = App::new(cc, store, settings);
        app.launch(&cc.egui_ctx, launch);
        let app = Arc::new(Mutex::new(app));
        #[cfg(feature = "mcp")]
        mcp::Link::attach(&app, &cc.egui_ctx);
        Self(app)
    }
}

impl eframe::App for Shared {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        lock(&self.0).show_with(ui, Some(&self.0));
    }

    fn on_exit(&mut self) {
        lock(&self.0).flush_settings();
    }
}

/// The app, from behind its lock. (A panic in one window's frame must not make
/// every other frame panic too.)
fn lock(app: &Mutex<App>) -> MutexGuard<'_, App> {
    app.lock().unwrap_or_else(PoisonError::into_inner)
}

impl App {
    /// One frame of the main window, with nothing to share: popped-out panes
    /// are drawn inside it (as embedded windows, where there are no real ones).
    #[cfg(test)]
    fn show(&mut self, ui: &mut egui::Ui) {
        self.show_with(ui, None);
    }

    /// One frame of the main window. `shared` is the app behind its lock
    /// (`Shared`), which the windows of popped-out panes are given.
    fn show_with(&mut self, ui: &mut egui::Ui, shared: Option<&Arc<Mutex<App>>>) {
        let ctx = ui.ctx().clone();
        self.drain_events(&ctx);
        // The files dropped on the window are the page's, not the main window's,
        // while the page of a tool is in front.
        let hovering_drop = self.handle_drag_and_drop(ui, !self.tools.page_in_front());
        // Shortcuts first, so Ctrl+F's dialog is drawn (and focused) in the
        // frame it was pressed rather than the one after.
        self.handle_shortcuts(&ctx, None);
        self.dialogs(&ctx, egui::ViewportId::ROOT);
        // What an assistant asks before it is done, over everything else.
        #[cfg(feature = "mcp")]
        self.mcp.questions(&ctx);
        if let Some(window) = self.raise_window.take() {
            ctx.send_viewport_cmd_to(window, egui::ViewportCommand::Focus);
        }

        // With the Tools docked, the top row is the row of tabs, and the source
        // field is the first row of the Json Query tab, under it.
        //
        // The status bar is drawn before the workspace pane, which stops above it,
        // and the pane before the rows it stands beside (the toolbar, unless that
        // is the row of tabs): where the pane is not shown, the order changes
        // nothing.
        let docked = self.tools.is_docked();
        if docked {
            egui::Panel::top("toolbar").show(ui, |ui| self.tab_strip(ui));
        }
        egui::Panel::bottom("status_bar").show(ui, |ui| self.status_bar(ui));
        self.workspace_panel(ui);
        self.history_panel(ui);
        self.seen_source_rect = None;
        self.seen_source_panel = None;
        if !docked {
            let bar = egui::Panel::top("toolbar").show(ui, |ui| self.toolbar(ui));
            self.seen_source_rect = Some(bar.response.rect);
        }
        // (A tab that was clicked just now is in front already.)
        let page = self.tools.page_in_front();
        if docked && !page {
            let bar = egui::Panel::top("source_bar").show(ui, |ui| self.toolbar(ui));
            self.seen_source_rect = Some(bar.response.rect);
        }
        if !page && !self.dock.is_popped(Pane::Query) {
            let query = egui::Panel::top("query_bar")
                .resizable(true)
                .default_size(
                    self.settings
                        .interface
                        .query_height
                        .unwrap_or(QUERY_PANEL_DEFAULT_HEIGHT),
                )
                .min_size(QUERY_PANEL_MIN_HEIGHT)
                .show(ui, |ui| self.query_pane(ui));
            self.dock.note_docked(Pane::Query, query.response.rect);
            self.seen_query_height = Some(query.response.rect.height());
            self.seen_query_rect = Some(query.response.rect);
        } else {
            self.seen_query_rect = None;
        }
        if page {
            // The page of a tool takes all the room there is.
            if let Some(request) = self.tools.docked_page(ui, self.doc.as_ref()) {
                self.apply_tools_request(&ctx, request);
            }
        } else {
            self.query_panels(ui, hovering_drop);
        }

        self.note_open_windows(&ctx);
        self.show_popped_panes(&ctx, shared);
        // Only now, so that every pane was drawn in one place this frame.
        self.dock.apply_requests();
        self.show_satellites(&ctx, shared);
        // And the Tools, which are a window or tabs of the main window, and not both.
        self.apply_tools_place(&ctx);
        // After the panes, so that what was typed in this frame is what counts.
        self.run_by_itself(&ctx);
        self.note_interface(&ctx);
    }

    /// What is under the rows of the Json Query tab: the list of hits, against the
    /// panes it lists, and Source and Results.
    fn query_panels(&mut self, ui: &mut egui::Ui, hovering_drop: bool) {
        let ctx = ui.ctx().clone();
        if self.hit_list.is_some() {
            egui::Panel::bottom("search_results_panel")
                .resizable(true)
                .default_size(180.0)
                .show(ui, |ui| self.hit_list_panel(ui));
        }

        // Whichever of Source and Results are still docked share what is left;
        // one that has been popped out gives its room to the other.
        match self.dock.central() {
            Central::Split => {
                // Matches `CentralPanel`'s inner margin (`Frame::central_panel`
                // uses `Margin::same(8)`) so the "Source" and "Results"
                // headers — and everything below them — line up; `Panel`'s own
                // default (`Margin::symmetric(8, 2)`) is 6px shorter on
                // top/bottom.
                let source_frame =
                    egui::Frame::side_top_panel(ui.style()).inner_margin(egui::Margin::same(8));
                let width = ui.available_width();
                let share = self.settings.interface.source_share.unwrap_or(0.5);
                // A pane that is shown at a side of the window, or is dragged wider, takes
                // its room from both, and not from Results alone.
                let sides = ctx.viewport_rect().width() - width;
                let moved = self
                    .seen_sides_width
                    .replace(sides)
                    .is_some_and(|seen| (seen - sides).abs() > 0.5);
                if let Some(share) = self.seen_source_share.filter(|_| moved) {
                    set_panel_width(&ctx, "source_panel", width * share);
                }
                let source = egui::Panel::left("source_panel")
                    .resizable(true)
                    .default_size(width * share)
                    .frame(source_frame)
                    .show(ui, |ui| self.source_pane(ui, hovering_drop));
                if width > 0.0 && !moved {
                    self.seen_source_share = Some(source.response.rect.width() / width);
                }
                let results = egui::CentralPanel::default().show(ui, |ui| self.results_pane(ui));
                self.seen_source_panel = Some(source.response.rect);
                self.dock.note_docked(Pane::Source, source.response.rect);
                self.dock.note_docked(Pane::Results, results.response.rect);
                self.note_panel_click(&ctx, PanelKind::Source, source.response.rect);
                self.note_panel_click(&ctx, PanelKind::Results, results.response.rect);
            }
            Central::SourceOnly => {
                let source = egui::CentralPanel::default()
                    .show(ui, |ui| self.source_pane(ui, hovering_drop));
                self.seen_source_panel = Some(source.response.rect);
                self.dock.note_docked(Pane::Source, source.response.rect);
                self.note_panel_click(&ctx, PanelKind::Source, source.response.rect);
            }
            Central::ResultsOnly => {
                let results = egui::CentralPanel::default().show(ui, |ui| self.results_pane(ui));
                self.dock.note_docked(Pane::Results, results.response.rect);
                self.note_panel_click(&ctx, PanelKind::Results, results.response.rect);
            }
            Central::Empty => {
                egui::CentralPanel::default().show(ui, |ui| self.nothing_docked_note(ui));
            }
        }
    }

    /// The workspace pane, at the left of what the window holds below the row of
    /// tabs: the pane itself, or, folded (or in a window too narrow for it), the
    /// strip that opens it. Not there at all while it is hidden.
    fn workspace_panel(&mut self, ui: &mut egui::Ui) {
        let view = self.settings.interface.workspace;
        if view == PaneView::Hidden {
            self.seen_workspace_width = None;
            return;
        }
        let ctx = ui.ctx().clone();
        let window_width = ctx.viewport_rect().width();
        // With the history at the other side there has to be more room.
        let history = self.settings.interface.history == PaneView::Open && history_has_room(&ctx);
        let narrowest = if history {
            history_pane::BOTH_WINDOW_WIDTH
        } else {
            workspace_pane::MIN_WINDOW_WIDTH
        };
        let room = window_width >= narrowest;
        let folded = (!room && history && window_width >= workspace_pane::MIN_WINDOW_WIDTH)
            .then_some("Fold the history, or make the window wider, to show the workspace");
        let env = workspace_env!(self);
        if view == PaneView::Open && room {
            let width = self
                .settings
                .interface
                .workspace_width
                .unwrap_or(workspace_pane::DEFAULT_WIDTH);
            let widest = widest_pane(window_width, self.seen_history_width.filter(|_| history));
            let frame = egui::Frame::side_top_panel(ui.style()).inner_margin(egui::Margin::same(8));
            let panel = egui::Panel::left("workspace_pane")
                .resizable(true)
                .default_size(width)
                .size_range(workspace_pane::MIN_WIDTH..=widest)
                .frame(frame)
                .show(ui, |ui| self.workspace_pane.pane(ui, &env));
            self.seen_workspace_width = Some(panel.response.rect.width());
        } else {
            self.seen_workspace_width = None;
            // (A margin as small as the strip allows: the button and the folder are 24
            // points wide, and what does not fit is cut off by the edge of the strip.)
            let frame = egui::Frame::side_top_panel(ui.style()).inner_margin(egui::Margin::same(1));
            egui::Panel::left("workspace_rail")
                .resizable(false)
                .exact_size(workspace_pane::RAIL_WIDTH)
                .frame(frame)
                .show(ui, |ui| self.workspace_pane.rail(ui, room, folded));
        }
        self.apply_workspace_actions(&ctx);
    }

    /// The history pane, at the right: the pane itself, or, folded (or in a window too narrow
    /// for it), the strip that opens it, as the workspace's. It is drawn after the workspace.
    fn history_panel(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let (view, room) = (self.settings.interface.history, history_has_room(&ctx));
        if view == PaneView::Open && room {
            let beside = self.seen_workspace_width;
            let width = self.settings.interface.history_width;
            let env = workspace_env!(self);
            let frame = egui::Frame::side_top_panel(ui.style()).inner_margin(egui::Margin::same(8));
            let panel = egui::Panel::right("history_pane")
                .resizable(true)
                .default_size(width.unwrap_or(history_pane::DEFAULT_WIDTH))
                .size_range(
                    history_pane::MIN_WIDTH..=widest_pane(ctx.viewport_rect().width(), beside),
                )
                .frame(frame)
                .show(ui, |ui| self.history_pane.pane(ui, &self.history, &env));
            self.seen_history_width = Some(panel.response.rect.width());
        } else {
            self.seen_history_width = None;
            if view != PaneView::Hidden {
                let frame =
                    egui::Frame::side_top_panel(ui.style()).inner_margin(egui::Margin::same(1));
                egui::Panel::right("history_rail")
                    .resizable(false)
                    .exact_size(workspace_pane::RAIL_WIDTH)
                    .frame(frame)
                    .show(ui, |ui| self.history_pane.rail(ui, room));
            }
        }
        // What is left beside the panes is where their items are put down.
        let any = view != PaneView::Hidden || self.settings.interface.workspace != PaneView::Hidden;
        self.seen_main_rect = any.then(|| ui.available_rect_before_wrap());
        self.apply_history_actions(&ctx);
    }

    /// Do what the history pane asked for.
    fn apply_history_actions(&mut self, ctx: &egui::Context) {
        for action in self.history_pane.take_actions() {
            match action {
                history_pane::Action::Open { what, run } => match what {
                    What::File(path) => {
                        self.do_workspace_action(ctx, workspace_pane::Action::OpenDocument(path));
                    }
                    What::Url(url) => {
                        self.do_workspace_action(ctx, workspace_pane::Action::OpenUrl(url));
                    }
                    What::Tool(past) => {
                        if let Some(request) = self.tools.open_past(ctx, &past, run) {
                            self.apply_tools_request(ctx, request);
                        }
                    }
                    query => {
                        self.put_past_query(&query);
                        if run {
                            self.run_query();
                        }
                    }
                },
                history_pane::Action::OpenIn { tool, title, path } => {
                    self.tools.open_document_in(ctx, tool, title, &path);
                }
                history_pane::Action::Save(query) => {
                    self.put_past_query(&query);
                    self.workspace_pane.ask_to_save();
                }
                history_pane::Action::Remove(what) => self.history.remove(&what),
                history_pane::Action::Clear => self.history.clear(),
                history_pane::Action::SetKeep(keep) => {
                    let mut settings = self.settings.clone();
                    settings.keep_history = keep;
                    self.apply_settings(settings);
                }
                history_pane::Action::SetView(view) => self.settings.interface.history = view,
            }
        }
    }

    /// Put a query of the history in the box, and show the box. What was in it is a
    /// Ctrl+Down away.
    fn put_past_query(&mut self, query: &What) {
        let opened = self
            .history
            .open(query, &self.query_text, self.query_engine);
        let Some((text, engine)) = opened else { return };
        self.tools.show_query();
        self.query_engine = engine;
        self.query_text = text;
        self.query_follow_cursor = true;
        self.query_suggest.close();
        self.workspace_pane.note_not_an_item();
    }

    /// Ctrl+Up and Ctrl+Down (⌥ and an arrow on a Mac, where Ctrl+Up is the system's) in the
    /// query box, whose id is `id`: the query that ran before the one it shows, or after.
    /// Taken before the box sees the keys, which go to the ends of its text there.
    fn step_through_history(&mut self, ctx: &egui::Context, id: egui::Id) {
        if !ctx.memory(|memory| memory.has_focus(id)) {
            return;
        }
        let mut steps = Vec::new();
        ctx.input_mut(|input| {
            input.events.retain(|event| {
                let egui::Event::Key {
                    key: key @ (egui::Key::ArrowUp | egui::Key::ArrowDown),
                    pressed: true,
                    modifiers,
                    ..
                } = event
                else {
                    return true;
                };
                if !steps_through_history(*modifiers, cfg!(target_os = "macos")) {
                    return true;
                }
                steps.push(*key == egui::Key::ArrowUp);
                false
            });
        });
        for older in steps {
            self.query_suggest.close();
            let stepped = self
                .history
                .step(older, &self.query_text, self.query_engine);
            if let Some((text, engine)) = stepped {
                set_text_edit_cursor(ctx, id, text.chars().count());
                self.query_text = text;
                self.query_engine = engine;
                self.query_follow_cursor = true;
            }
        }
    }

    /// Do what the workspace pane asked for.
    fn apply_workspace_actions(&mut self, ctx: &egui::Context) {
        for action in self.workspace_pane.take_actions() {
            self.do_workspace_action(ctx, action);
        }
    }

    fn do_workspace_action(&mut self, ctx: &egui::Context, action: workspace_pane::Action) {
        match action {
            workspace_pane::Action::OpenQuery {
                id,
                engine,
                text,
                sample,
            } => {
                self.put_query(engine, text.clone());
                self.workspace_pane.note_opened(id, text);
                if let Some(sample) = sample {
                    self.run_after_load = true;
                    self.open_file(sample);
                }
            }
            workspace_pane::Action::UseFiles { tool, path, sample } => {
                if let Some(request) =
                    self.tools
                        .use_workspace_files(ctx, tool, &path, sample.as_deref())
                {
                    self.apply_tools_request(ctx, request);
                }
            }
            workspace_pane::Action::OpenDocument(path) => {
                // With the page of a tool in front, the document is for that page.
                if self.tools.page_in_front() {
                    let tool = self.tools.current_tool();
                    self.tools.open_document(ctx, tool, &path);
                } else {
                    self.tools.show_query();
                    self.open_file(path);
                }
            }
            workspace_pane::Action::OpenDocumentIn { tool, title, path } => {
                self.tools.open_document_in(ctx, tool, title, &path);
            }
            workspace_pane::Action::OpenUrl(url) => {
                self.tools.show_query();
                // What was said of the last load is not said of this one.
                self.load_error = None;
                self.open_url(url);
            }
            workspace_pane::Action::WriteDocument { doc, to } => {
                let _ = self.cmd_tx.send(Command::SaveFile {
                    doc,
                    node_path: None,
                    path: to,
                });
            }
            workspace_pane::Action::SetFolder(folder) => {
                self.settings.workspace_folder.clone_from(&folder);
                self.save_settings();
                self.workspace_pane.use_folder(folder);
            }
            workspace_pane::Action::SetView(view) => {
                self.settings.interface.workspace = view;
            }
            workspace_pane::Action::Reveal(path) => reveal_in_file_manager(&path),
        }
    }

    /// Move the Tools to the other place if they asked to be, now that no frame is
    /// being drawn: from their window into the main window, or out of it.
    /// Whichever is to draw them next is told to. True when they moved.
    fn apply_tools_place(&mut self, ctx: &egui::Context) -> bool {
        let moved = self.tools.apply_place_request();
        if moved {
            ctx.request_repaint();
            ctx.request_repaint_of(egui::ViewportId::ROOT);
            ctx.request_repaint_of(tools::viewport_id());
        }
        moved
    }

    /// See what the interface looks like — the theme, whether the query box
    /// suggests, how big the window is and how big its panes are — and, once it
    /// has stayed as it is for a moment, write it to the settings, which the app
    /// starts with the next time.
    fn note_interface(&mut self, ctx: &egui::Context) {
        let time = ctx.input(|i| i.time);
        let mut now = self.settings.interface;
        now.autocomplete = self.query_suggest.enabled;
        now.tools_docked = self.tools.place() == Place::Docked;

        let (maximized, fullscreen, minimized, monitor) = ctx.input(|i| {
            let window = i.viewport();
            (
                window.maximized == Some(true),
                window.fullscreen == Some(true),
                window.minimized == Some(true),
                window.monitor_size,
            )
        });
        let size = ctx.viewport_rect().size();
        // Some window managers ignore a window that asks to be maximized as it
        // opens (and not one that is asked to be afterwards).
        if !std::mem::replace(&mut self.maximize_asked, true)
            && self.settings.interface.maximized
            && !maximized
            && !fullscreen
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
        }
        // The size of the window and of its panes are what they are when the window
        // is as the user sizes it. One that is minimized reports a size that means
        // nothing (and its panes are squeezed into it), and one that is maximized or
        // full screen has the size of the screen, which is not a size to start with
        // again: what was kept of the others stays.
        let sized = !minimized
            && !maximized
            && !fullscreen
            && size.x >= MIN_WINDOW[0] - 1.0
            && size.y >= MIN_WINDOW[1] - 1.0;
        if !minimized && !fullscreen {
            now.maximized = maximized;
        }
        if sized {
            let sample = Layout {
                window: [size.x.round(), size.y.round()],
                query_height: self.seen_query_height.map(f32::round),
                source_share: self
                    .seen_source_share
                    .map(|s| (s * 1000.0).round() / 1000.0),
                workspace_width: self.seen_workspace_width.map(f32::round),
                history_width: self.seen_history_width.map(f32::round),
            };
            let since = match self.layout_seen {
                Some((seen, since)) if seen == sample => since,
                _ => {
                    self.layout_seen = Some((sample, time));
                    time
                }
            };
            let mut proposed = now;
            let usual = (sample.window[0] - DEFAULT_WINDOW[0]).abs() < 0.5
                && (sample.window[1] - DEFAULT_WINDOW[1]).abs() < 0.5;
            proposed.window = (!usual).then_some(sample.window);
            if let Some(height) = sample.query_height {
                let usual = (height - QUERY_PANEL_DEFAULT_HEIGHT).abs() < 1.0;
                proposed.query_height = (!usual).then_some(height);
            }
            if let Some(share) = sample.source_share {
                let usual = (share - 0.5).abs() < 0.005;
                proposed.source_share = (!usual).then_some(share);
            }
            if let Some(width) = sample.workspace_width {
                let usual = (width - workspace_pane::DEFAULT_WIDTH).abs() < 1.0;
                proposed.workspace_width = (!usual).then_some(width);
            }
            if let Some(width) = sample.history_width {
                let usual = (width - history_pane::DEFAULT_WIDTH).abs() < 1.0;
                proposed.history_width = (!usual).then_some(width);
            }
            // Only a layout that is not the one that is kept has to hold still.
            if proposed != now {
                let held = time - since;
                if held >= LAYOUT_HOLD_SECS {
                    now = proposed;
                } else {
                    ctx.request_repaint_after(Duration::from_secs_f64(LAYOUT_HOLD_SECS - held));
                }
            }
        }
        // The size saved may be of a bigger screen than this one.
        if !self.window_checked {
            if let Some(monitor) = monitor {
                self.window_checked = true;
                let too_big = size.x > monitor.x + 1.0 || size.y > monitor.y + 1.0;
                if self.settings.interface.window.is_some() && !maximized && too_big {
                    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(
                        size.x.min(monitor.x),
                        size.y.min(monitor.y),
                    )));
                }
            }
        }

        self.settings.interface = now;
        if now == self.interface_kept {
            self.interface_pending = None;
            return;
        }
        // Wait for it to stop changing: each change starts the wait over.
        let since = match self.interface_pending {
            Some((seen, since)) if seen == now => since,
            _ => {
                self.interface_pending = Some((now, time));
                time
            }
        };
        let waited = time - since;
        if waited >= INTERFACE_SETTLE_SECS {
            self.save_settings();
        } else {
            // Nothing else may ask for a frame to see it through.
            ctx.request_repaint_after(Duration::from_secs_f64(INTERFACE_SETTLE_SECS - waited));
        }
    }

    /// Write the settings, all of them, as they are.
    fn save_settings(&mut self) {
        self.store.save(&self.settings);
        self.interface_kept = self.settings.interface;
        self.interface_pending = None;
    }

    /// The app is closing: write what the interface looks like if it was changed
    /// too short a while ago to have been written.
    fn flush_settings(&mut self) {
        if self.settings.interface != self.interface_kept {
            self.save_settings();
        }
    }

    /// Note which windows this frame of the main window shows, for `wake_windows`.
    fn note_open_windows(&self, ctx: &egui::Context) {
        let panes = Pane::ALL
            .into_iter()
            .filter(|pane| self.dock.is_popped(*pane))
            .map(Pane::viewport_id);
        let others = Satellite::ALL
            .into_iter()
            .filter(|window| self.satellite_open(*window))
            .map(Satellite::viewport_id);
        let open: Vec<egui::ViewportId> = panes.chain(others).collect();
        ctx.data_mut(|data| data.insert_temp(open_windows(), open));
    }

    /// Make each pane that is in a window of its own show there.
    ///
    /// With real windows each is a *deferred* viewport: eframe redraws it by
    /// itself and calls back into the app through its lock (`Shared`), so it
    /// goes on working while the main window is not being redrawn — which is
    /// the case once the main window is hidden. Without real windows
    /// (embedded; the layout tests) it is an immediate viewport, drawn inside
    /// the main window's frame with the same `&mut self` the docked panes
    /// have. Either way a window the user closes docks its pane back (there
    /// is nowhere else for it to go).
    fn show_popped_panes(&mut self, ctx: &egui::Context, shared: Option<&Arc<Mutex<App>>>) {
        let shared = shared.filter(|_| !ctx.embed_viewports());
        for pane in Pane::ALL {
            if !self.dock.is_popped(pane) {
                continue;
            }
            let builder = self.dock.window_builder(pane);
            if let Some(shared) = shared {
                let shared = Arc::clone(shared);
                ctx.show_viewport_deferred(pane.viewport_id(), builder, move |ui, _class| {
                    lock(&shared).popped_window_frame(ui, pane);
                });
                // That window is redrawn on its own, so say that this frame
                // may have changed what it shows (the theme, the results).
                ctx.request_repaint_of(pane.viewport_id());
                continue;
            }
            let mut close = false;
            ctx.show_viewport_immediate(pane.viewport_id(), builder, |ui, class| {
                // An embedded window (no native windows on this backend) is
                // drawn inside the main window and shares its input.
                let native = class != egui::ViewportClass::EmbeddedWindow;
                if native {
                    close = ui.ctx().input(|i| i.viewport().close_requested());
                    let info = ui.ctx().input(|i| i.viewport().clone());
                    self.dock.note_window(pane, &info);
                }
                self.popped_pane_ui(ui, pane, native);
            });
            if close {
                self.dock.request_dock(pane);
            }
        }
    }

    /// One frame of a pane's window, redrawn by eframe on its own (see
    /// `show_popped_panes`). It does what the main window's frame would have
    /// done for it, since that frame doesn't happen while the main window is
    /// hidden.
    fn popped_window_frame(&mut self, ui: &mut egui::Ui, pane: Pane) {
        let ctx = ui.ctx().clone();
        self.drain_events(&ctx);
        if !self.dock.is_popped(pane) {
            self.wait_to_be_dropped(ui, pane);
            return;
        }

        let (info, clicked) = ctx.input(|i| (i.viewport().clone(), i.pointer.any_click()));
        self.dock.note_window(pane, &info);
        if info.close_requested() {
            self.dock.request_dock(pane);
        }
        self.popped_pane_ui(ui, pane, true);
        self.run_by_itself(&ctx);
        // Nothing else will apply what this frame asked for.
        self.dock.apply_requests();
        if let Some(window) = self.raise_window.take() {
            ctx.send_viewport_cmd_to(window, egui::ViewportCommand::Focus);
        }

        if self.dock.is_popped(pane) {
            if clicked {
                // What was done here may show in the main window (a row
                // revealed in its tree, a status message). Should that window
                // be hidden, the request stays open and eframe polls until
                // it is met; a frame of this window soon after ends the
                // polling.
                ctx.request_repaint_of(egui::ViewportId::ROOT);
                ctx.request_repaint_after(Duration::from_millis(150));
            }
            return;
        }
        // Docked from here. Only the main window's frame can end this
        // window; if the window covers the main window, uncover it.
        if info.fullscreen == Some(true) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
        }
        if info.maximized == Some(true) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(false));
        }
        ctx.request_repaint_of(egui::ViewportId::ROOT);
        ctx.request_repaint();
    }

    /// The window of a pane that is back in the main window, until the main
    /// window's next frame leaves it out and egui closes it. A main window
    /// that is hidden has no frames, so after a moment the window gets out of
    /// the way itself; the pane is already docked.
    fn wait_to_be_dropped(&mut self, ui: &mut egui::Ui, pane: Pane) {
        let ctx = ui.ctx().clone();
        egui::CentralPanel::default().show(ui, |ui| {
            ui.centered_and_justified(|ui| ui.weak("Back in the main window"));
        });
        ctx.request_repaint_of(egui::ViewportId::ROOT);
        if self.dock.waited_to_leave(pane, ctx.input(|i| i.time)) > WINDOW_DROP_GRACE_SECS {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        } else {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    /// One frame of a popped-out pane's window.
    fn popped_pane_ui(&mut self, ui: &mut egui::Ui, pane: Pane, native: bool) {
        let ctx = ui.ctx().clone();
        let hovering_drop = self.handle_drag_and_drop(ui, native);
        if native {
            self.handle_shortcuts(&ctx, panel_kind(pane));
        }
        // The same frames the panes have docked, so they look the same.
        let rect = match pane {
            Pane::Query => {
                let frame = egui::Frame::side_top_panel(ui.style());
                egui::CentralPanel::default()
                    .frame(frame)
                    .show(ui, |ui| self.query_pane(ui))
                    .response
                    .rect
            }
            Pane::Source => {
                // The toolbar's source field is in the main window, which this
                // pane has left: its window has a field of its own on top.
                egui::Panel::top("source_window_row").show(ui, |ui| self.popped_source_row(ui));
                egui::CentralPanel::default()
                    .show(ui, |ui| self.source_pane(ui, hovering_drop))
                    .response
                    .rect
            }
            Pane::Results => {
                egui::CentralPanel::default()
                    .show(ui, |ui| self.results_pane(ui))
                    .response
                    .rect
            }
        };
        if let Some(panel) = panel_kind(pane) {
            self.note_panel_click(&ctx, panel, rect);
        }
        self.dialogs(&ctx, pane.viewport_id());
    }

    /// What the main window shows in place of Source and Results while both
    /// are in windows of their own.
    fn nothing_docked_note(&mut self, ui: &mut egui::Ui) {
        ui.vertical_centered(|ui| {
            ui.add_space(40.0);
            ui.heading("Source and Results are in their own windows");
            ui.add_space(8.0);
            if ui.button("Bring them back into this window").clicked() {
                self.dock.request_dock_all();
            }
        });
    }

    /// The pane header's icon, in its top right corner: opens the pane in a
    /// window of its own, or — in that window — docks it back. A small dim
    /// glyph without a button's frame until the pointer is over it, so it stays
    /// out of the way of the header's own controls.
    fn pop_button(&mut self, ui: &mut egui::Ui, pane: Pane) {
        let popped = self.dock.is_popped(pane);
        let (icon, tip) = if popped {
            (
                "⬋",
                format!("Pop {} back into the main window", pane.label()),
            )
        } else {
            ("⬈", format!("Open {} in its own window", pane.label()))
        };
        let (rect, response) =
            ui.allocate_exact_size(egui::Vec2::splat(POP_BUTTON_SIZE), egui::Sense::click());
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), &tip)
        });
        if ui.is_rect_visible(rect) {
            let state = ui.style().interact(&response);
            let (color, backdrop) = if response.hovered() || response.has_focus() {
                (state.fg_stroke.color, Some(state.weak_bg_fill))
            } else {
                (ui.visuals().weak_text_color(), None)
            };
            if let Some(fill) = backdrop {
                ui.painter().rect_filled(rect, state.corner_radius, fill);
            }
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                icon,
                egui::FontId::proportional(POP_ICON_FONT_SIZE),
                color,
            );
        }
        if response.on_hover_text(tip).clicked() {
            if popped {
                self.dock.request_dock(pane);
            } else {
                let info = ui.ctx().input(|i| i.viewport().clone());
                self.dock
                    .request_pop_out(pane, info.inner_rect, info.monitor_size);
            }
        }
    }

    fn query_pane(&mut self, ui: &mut egui::Ui) {
        pane_scope(ui, Pane::Query, |ui| self.query_bar(ui));
    }

    fn results_pane(&mut self, ui: &mut egui::Ui) {
        pane_scope(ui, Pane::Results, |ui| self.results_panel(ui));
    }

    /// The Source pane: its Tree/Text header, and the document under it — or,
    /// while nothing is loaded, the paste area.
    fn source_pane(&mut self, ui: &mut egui::Ui, hovering_drop: bool) {
        pane_scope(ui, Pane::Source, |ui| match self.doc.clone() {
            Some(doc) => {
                ui.horizontal(|ui| {
                    pane_header::title(ui, "Source");
                    ui.selectable_value(&mut self.source_view, ViewMode::Tree, "Tree");
                    ui.selectable_value(&mut self.source_view, ViewMode::Text, "Text");

                    // Pinned to the right edge of the header, mirroring
                    // the toolbar's theme toggle — the pop-out icon in the
                    // corner itself, "Save…" just left of it.
                    pane_header::pinned_right(ui, |ui| {
                        self.pop_button(ui, Pane::Source);
                        if ui.button("Save…").clicked() {
                            self.save_source();
                        }
                    });
                });
                match self.source_view {
                    ViewMode::Tree => {
                        if let Some(action) =
                            self.source_tree.ui(ui, "source_tree", doc.root(), false)
                        {
                            match action {
                                RowAction::Save(node_path) => self.save_source_node(node_path),
                                RowAction::Copy(node_path) => self.copy_source_node(node_path),
                                RowAction::OpenSearch => self.open_search_dialog(PanelKind::Source),
                                RowAction::Expanded { complete } => self.note_expanded(complete),
                                RowAction::FindInSource(_) => {}
                            }
                        }
                    }
                    ViewMode::Text => self.source_text_view(ui, &doc),
                }
            }
            None => {
                ui.horizontal(|ui| {
                    pane_header::title(ui, "Source");
                    pane_header::pinned_right(ui, |ui| self.pop_button(ui, Pane::Source));
                });
                self.paste_area(ui, hovering_drop);
            }
        });
    }
}

/// Runs a pane's contents in a `Ui` whose id is the pane's own, not derived
/// from whatever panel or window it happens to be in — so everything inside
/// (scroll positions, the cursor in a text box) is still there when the pane
/// is popped out or docked back.
fn pane_scope<R>(
    ui: &mut egui::Ui,
    pane: Pane,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let id = egui::Id::new(("jsonquery_pane", pane.label()));
    ui.scope_builder(egui::UiBuilder::new().id(id), add_contents)
        .inner
}

/// Small 🗖 button, shown only while a pane is in a window of its own: docks
/// them all back. Closing a pane's window docks that one; this is for the
/// window that got lost behind others, and the all-popped-out case.
fn dock_all_button(ui: &mut egui::Ui, dock: &mut Dock) {
    if ui
        .button("🗖")
        .on_hover_text("Bring the Query, Source and Results windows back into this window")
        .clicked()
    {
        dock.request_dock_all();
    }
}

/// What the toolbar's source field (or the command line) asks to load.
#[derive(Debug, PartialEq)]
pub(crate) enum SourceInput {
    Url(String),
    Path(PathBuf),
}

/// Read the toolbar's source field: an `http://` or `https://` address is a
/// download, anything else a local path (see [`source_of_text`]). Surrounding
/// whitespace and one pair of quotes (which a file manager's "Copy as path"
/// adds) are dropped. `None` for a blank field.
fn parse_source_input(text: &str) -> Option<SourceInput> {
    let text = text.trim();
    let text = ['"', '\'']
        .into_iter()
        .find_map(|quote| text.strip_prefix(quote)?.strip_suffix(quote))
        .unwrap_or(text)
        .trim();
    if text.is_empty() {
        return None;
    }
    Some(source_of_text(text))
}

/// What `text` names: an `http://` or `https://` address is a download, anything
/// else a local path — a `file://` address is one (what a desktop's launcher may
/// hand over for a file), and a leading `~` means the home directory.
pub(crate) fn source_of_text(text: &str) -> SourceInput {
    if starts_with_ignoring_case(text, "http://") || starts_with_ignoring_case(text, "https://") {
        return SourceInput::Url(text.to_owned());
    }
    if let Some(path) = path_of_file_address(text) {
        return SourceInput::Path(path);
    }
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
    SourceInput::Path(expand_home(text, home.map(PathBuf::from)))
}

/// `text` without `prefix`, if it starts with it, in any case.
fn strip_prefix_ignoring_case<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    text.get(..prefix.len())
        .filter(|start| start.eq_ignore_ascii_case(prefix))
        .map(|_| &text[prefix.len()..])
}

fn starts_with_ignoring_case(text: &str, prefix: &str) -> bool {
    strip_prefix_ignoring_case(text, prefix).is_some()
}

/// The path of the file a `file://` address names (`file:///home/me/a%20b.json`,
/// or with `localhost` for its computer), or none if `text` is not one or names a
/// file on another computer. On Windows the drive follows the third slash
/// (`file:///C:/data/a.json`).
fn path_of_file_address(text: &str) -> Option<PathBuf> {
    let rest = strip_prefix_ignoring_case(text, "file://")?;
    let rest = strip_prefix_ignoring_case(rest, "localhost").unwrap_or(rest);
    if !rest.starts_with('/') {
        return None;
    }
    // A query or a fragment is not part of the file's name (a `?` or `#` in the
    // name is `%3F` or `%23`).
    let rest = rest.split(['?', '#']).next().unwrap_or(rest);
    let bytes = percent_decoded(rest);
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        Some(PathBuf::from(std::ffi::OsString::from_vec(bytes)))
    }
    #[cfg(not(unix))]
    {
        let text = String::from_utf8(bytes).ok()?;
        let drive = text.as_bytes();
        let text = if drive.len() > 2 && drive[1].is_ascii_alphabetic() && drive[2] == b':' {
            &text[1..]
        } else {
            &text[..]
        };
        Some(PathBuf::from(text))
    }
}

/// `text` with each `%` and the two hexadecimal digits after it put back as the
/// byte they stand for; a `%` that is not followed by two is left as it is.
fn percent_decoded(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |at: usize| bytes.get(at).and_then(|b| (*b as char).to_digit(16));
        match (bytes[i], hex(i + 1), hex(i + 2)) {
            (b'%', Some(high), Some(low)) => {
                decoded.push((high * 16 + low) as u8);
                i += 3;
            }
            (byte, ..) => {
                decoded.push(byte);
                i += 1;
            }
        }
    }
    decoded
}

/// `~` or `~/rest` → `home` or `home/rest`; anything else (including `~user`,
/// or `~` when there's no home directory to expand it to) is left as typed.
fn expand_home(path: &str, home: Option<PathBuf>) -> PathBuf {
    let rest = path
        .strip_prefix('~')
        .filter(|rest| rest.is_empty() || rest.starts_with(['/', '\\']));
    match (rest, home) {
        (Some(rest), Some(home)) => home.join(rest.trim_start_matches(['/', '\\'])),
        _ => PathBuf::from(path),
    }
}

fn default_filename_for_source(source: &DocumentSource) -> String {
    match source {
        DocumentSource::File(p) => p
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "data.json".to_string()),
        DocumentSource::Pasted | DocumentSource::Stdin => "data.json".to_string(),
        DocumentSource::Merged(_) => "merged.json".to_string(),
        DocumentSource::Derived { file_name, .. } => (*file_name).to_string(),
        DocumentSource::Url(url) => url
            .split(['?', '#'])
            .next()
            .unwrap_or(url)
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or("data.json")
            .to_string(),
    }
}

/// Default save-dialog filename for a single tree row, derived from its own
/// key/index — e.g. row `.users[3]` suggests `item_3.json`, `.address`
/// suggests `address.json`; the root, which has neither, `fallback` (with the
/// extension too). Just a suggestion the user can freely rename, so this
/// doesn't need to sanitize exotic key characters.
fn default_filename_for_node(node_path: &NodePath, fallback: &str, extension: &str) -> String {
    match node_path.last() {
        Some(PathSegment::Key(k)) => format!("{k}.{extension}"),
        Some(PathSegment::Index(i)) => format!("item_{i}.{extension}"),
        None => format!("{fallback}.{extension}"),
    }
}

/// Turn the worker's raw match paths into displayable `SearchMatch`es by
/// resolving each one against `root` for a preview snippet. `root` is `None`
/// only if the source document was cleared out from under an in-flight
/// source search — those paths just fall back to a placeholder rather than
/// being dropped, since `Event::SearchDone` is otherwise unconditionally
/// accepted once its `gen` matches.
fn build_search_matches(
    target: PanelKind,
    root: Option<Root<'_>>,
    paths: Vec<NodePath>,
) -> Vec<SearchMatch> {
    paths
        .into_iter()
        .map(|path| {
            let preview = root
                .and_then(|r| resolve(r, &path))
                .map(|node| preview_text(&node))
                .unwrap_or_else(|| "<value>".to_string());
            SearchMatch {
                target,
                path,
                preview,
            }
        })
        .collect()
}

/// Short one-line rendering of a value for the search-results list — mirrors
/// the tree view's own row text (Architecture: `tree_view::draw_row_visual`)
/// without needing a `Ui` to draw it.
fn preview_text<V: ValueView>(value: &V) -> String {
    match value.kind() {
        ValueKind::Array => format!("[…] ({} items)", value.child_count()),
        ValueKind::Object => format!("{{…}} ({} keys)", value.child_count()),
        _ => value.scalar_preview().unwrap_or_default(),
    }
}

pub(crate) fn human_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut size = bytes as f64;
    let mut unit = 0;
    while size >= 1024.0 && unit < UNITS.len() - 1 {
        size /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} {}", UNITS[unit])
    } else {
        format!("{size:.1} {}", UNITS[unit])
    }
}

#[cfg(test)]
mod layout_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn url(s: &str) -> Option<SourceInput> {
        Some(SourceInput::Url(s.to_owned()))
    }

    #[test]
    fn source_input_http_and_https_are_downloads() {
        assert_eq!(
            parse_source_input("https://example.com/a.json?x=1"),
            url("https://example.com/a.json?x=1")
        );
        assert_eq!(
            parse_source_input("  http://localhost:8000/a.json \n"),
            url("http://localhost:8000/a.json")
        );
        // The scheme is case-insensitive; the rest is kept exactly as typed.
        assert_eq!(
            parse_source_input("HTTPS://Example.com/A.json"),
            url("HTTPS://Example.com/A.json")
        );
    }

    #[test]
    fn source_input_anything_else_is_a_local_path() {
        assert_eq!(
            parse_source_input("/tmp/data.json"),
            Some(SourceInput::Path(PathBuf::from("/tmp/data.json")))
        );
        assert_eq!(
            parse_source_input("data/records.ndjson"),
            Some(SourceInput::Path(PathBuf::from("data/records.ndjson")))
        );
        // Not a scheme this app downloads, so it isn't treated as a URL.
        assert_eq!(
            parse_source_input("ftp://host/a.json"),
            Some(SourceInput::Path(PathBuf::from("ftp://host/a.json")))
        );
    }

    #[test]
    fn source_input_a_file_address_is_the_path_of_its_file() {
        let path = |p: &str| Some(SourceInput::Path(PathBuf::from(p)));
        let (address, file) = if cfg!(windows) {
            ("file:///C:/My%20Data/a%23b.json", "C:/My Data/a#b.json")
        } else {
            (
                "file:///home/me/My%20Data/a%23b.json",
                "/home/me/My Data/a#b.json",
            )
        };
        assert_eq!(parse_source_input(address), path(file));
        let local = address.replacen("file://", "FILE://localhost", 1);
        assert_eq!(parse_source_input(&local), path(file), "{local}");
        assert_eq!(
            parse_source_input(&format!("{address}#part")),
            path(file),
            "a fragment is not part of the name"
        );
        // A file on another computer is not one this one can open as a path.
        assert_eq!(
            parse_source_input("file://server/share/a.json"),
            path("file://server/share/a.json")
        );
        // A % that is not followed by two digits is left as it is.
        assert_eq!(percent_decoded("a%2"), b"a%2");
        assert_eq!(percent_decoded("100%25%zz"), b"100%%zz");
    }

    #[test]
    fn source_input_strips_one_pair_of_quotes() {
        assert_eq!(
            parse_source_input("\"/tmp/my data.json\""),
            Some(SourceInput::Path(PathBuf::from("/tmp/my data.json")))
        );
        assert_eq!(
            parse_source_input("'https://example.com/a.json'"),
            url("https://example.com/a.json")
        );
        // A lone quote is part of the name, not a pair.
        assert_eq!(
            parse_source_input("/tmp/it's.json"),
            Some(SourceInput::Path(PathBuf::from("/tmp/it's.json")))
        );
    }

    #[test]
    fn source_input_blank_is_nothing_to_load() {
        assert_eq!(parse_source_input(""), None);
        assert_eq!(parse_source_input("  \t "), None);
        assert_eq!(parse_source_input("\"\""), None);
    }

    #[test]
    fn a_save_suggests_a_name_that_fits_where_the_document_came_from() {
        let name = |source| default_filename_for_source(&source);
        assert_eq!(
            name(DocumentSource::File(PathBuf::from("/a/b.json"))),
            "b.json"
        );
        assert_eq!(name(DocumentSource::Pasted), "data.json");
        assert_eq!(name(DocumentSource::Merged(Vec::new())), "merged.json");
        assert_eq!(
            name(DocumentSource::Derived {
                label: "(patched)",
                file_name: "patched.json"
            }),
            "patched.json"
        );
        assert_eq!(
            name(DocumentSource::Url("https://x.org/a/c.json?q=1".to_owned())),
            "c.json"
        );
    }

    #[test]
    fn expand_home_only_touches_a_leading_tilde_directory() {
        let home = || Some(PathBuf::from("/home/me"));
        assert_eq!(
            expand_home("~/data/a.json", home()),
            PathBuf::from("/home/me/data/a.json")
        );
        assert_eq!(expand_home("~", home()), PathBuf::from("/home/me/"));
        assert_eq!(
            expand_home("~other/a.json", home()),
            PathBuf::from("~other/a.json")
        );
        assert_eq!(
            expand_home("/x/~/a.json", home()),
            PathBuf::from("/x/~/a.json")
        );
        assert_eq!(expand_home("~/a.json", None), PathBuf::from("~/a.json"));
    }
}

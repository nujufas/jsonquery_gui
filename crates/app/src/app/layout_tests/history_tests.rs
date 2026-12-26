//! The history pane in the whole app: the window as it was while it is not asked for, what
//! is put in it and what is not, opening, running, saving and removing what is in it,
//! dragging it out, stepping the query box through it with the keys, the room it takes
//! beside the workspace, and keeping it for the next time.

use super::workspace_drag_tests::{drag, let_go, lit, pick_up};
use super::workspace_tests::{click_button, press_last, row_at, start};
use super::*;
use crate::workspace_pane::button_id;
use jsonquery_query::Kind as Engine;

const SHOWN: &str = r#"{"history": {"pane": "open"}}"#;
const BOTH: &str = r#"{"history": {"pane": "open"}, "workspace": {"pane": "open"}}"#;

/// Where the clock of the status bar is.
pub(super) fn clock(h: &Harness) -> egui::Rect {
    h.ctx
        .read_response(button_id("history"))
        .expect("the clock is in the status bar")
        .rect
}

fn is_shown(h: &Harness) -> bool {
    is_drawn(h, "History")
}

fn jq(text: &str) -> What {
    What::Query {
        engine: Engine::Jq,
        text: text.to_owned(),
    }
}

/// What is in the history, the newest first.
fn listed(h: &Harness) -> Vec<String> {
    let entries = h.app.history.entries().iter();
    entries.map(|entry| entry.what.title()).collect()
}

/// The app with the history shown and these queries in it, the last the newest.
fn with_queries(name: &str, queries: &[&str]) -> Harness {
    let (mut h, _) = start(name, SHOWN);
    for query in queries {
        h.app.history.add(jq(query), None);
    }
    h.settle();
    h
}

/// The strip that the folded pane is.
fn strip_is_shown(h: &Harness) -> bool {
    h.ctx.read_response(button_id("history unfold")).is_some()
}

/// The keys that step through the history, on this system.
fn stepping() -> egui::Modifiers {
    if cfg!(target_os = "macos") {
        egui::Modifiers::ALT
    } else {
        egui::Modifiers::CTRL | egui::Modifiers::COMMAND
    }
}

fn focus_query_box(h: &mut Harness) {
    let at = h.query_box().left_top() + egui::vec2(20.0, 10.0);
    h.click(at.x, at.y);
}

fn step(h: &mut Harness, key: egui::Key) -> String {
    h.key(key, stepping());
    h.settle();
    h.app.query_text.clone()
}

fn open_and_wait(h: &mut Harness, path: &std::path::Path) {
    let before = h.app.doc.clone();
    h.app.open_file(path.to_owned());
    wait_for(h, "the file", |h| match (&before, &h.app.doc) {
        (Some(was), Some(now)) => !Arc::ptr_eq(was, now),
        (_, now) => now.is_some(),
    });
}

#[test]
fn the_pane_is_not_there_until_the_clock_is_clicked_and_goes_again() {
    let (mut h, file) = start("history-clock", "{}");
    assert!(!is_shown(&h));
    let before = layout_of(&h);
    let at = clock(&h).center();
    h.click(at.x, at.y);
    assert!(is_shown(&h));
    let pane = h.panel("history_pane").unwrap();
    assert_eq!(pane.width(), history_pane::DEFAULT_WIDTH);
    assert!((pane.right() - SCREEN.x).abs() < 1.0, "at the right");
    // It is remembered that it is shown.
    h.pause(3.0);
    let saved = std::fs::read_to_string(&file).unwrap();
    assert!(saved.contains(r#""history""#), "{saved}");
    let next = Harness::with_store(Store::at(Some(file.clone())));
    assert!(is_shown(&next));

    let at = clock(&h).center();
    h.click(at.x, at.y);
    h.pointer(600.0, 500.0);
    h.settle();
    assert_eq!(layout_of(&h), before, "as it was");
}

#[test]
fn the_button_in_the_header_folds_it_to_a_strip_and_the_menu_hides_it() {
    let (mut h, _) = start("history-hide", SHOWN);
    click_button(&mut h, "history fold");
    assert!(!is_shown(&h));
    assert_eq!(h.app.settings.interface.history, PaneView::Rail);
    // The strip is at the right edge, as high as the pane was, and opens it again.
    let strip = h.panel("history_rail").unwrap();
    assert!(strip.right() > h.screen.x - 1.0 && strip.width() < 40.0);
    assert!(strip.height() > 700.0, "{strip:?}");
    click_button(&mut h, "history unfold");
    assert!(is_shown(&h) && !strip_is_shown(&h));

    click_button(&mut h, "history menu");
    press(&mut h, "Hide the history");
    assert!(!is_shown(&h) && !strip_is_shown(&h));
    assert_eq!(h.app.settings.interface.history, PaneView::Hidden);
}

#[test]
fn the_clock_takes_the_strip_away_too() {
    let (mut h, _) = start("history-strip-clock", SHOWN);
    click_button(&mut h, "history fold");
    let at = clock(&h).center();
    h.click(at.x, at.y);
    assert!(!strip_is_shown(&h));
    h.click(at.x, at.y);
    assert!(is_shown(&h), "the pane, and not the strip");
}

#[test]
fn the_strip_of_a_narrow_window_waits_for_a_wider_one() {
    let (mut h, _) = start("history-strip-narrow", SHOWN);
    h.screen.x = 800.0;
    h.settle();
    assert!(!is_shown(&h) && strip_is_shown(&h));
    click_button(&mut h, "history unfold");
    assert!(!is_shown(&h), "there is no room for it");
    h.screen.x = 1200.0;
    h.settle();
    assert!(is_shown(&h));
}

#[test]
fn what_ran_is_listed_and_what_could_not_be_read_is_not() {
    let (mut h, _) = start("history-ran", SHOWN);
    assert!(is_drawn_containing(&h, "are listed here"));
    load(&mut h, r#"{"a": 1}"#);
    assert_eq!(listed(&h).len(), 0, "pasted text is not a file");
    run_and_wait(&mut h, ".a");
    run_and_wait(&mut h, ".a | (");
    assert!(h.app.query_error.is_some());
    // One whose items fail did run.
    run_and_wait(&mut h, ".a.b");
    run_and_wait(&mut h, ".a");
    run_and_wait(&mut h, "  ");
    assert_eq!(listed(&h), [".a", ".a.b"]);
    assert!(h.app.history_waiting.is_empty());
    assert!(is_drawn(&h, ".a.b") && is_drawn(&h, "just now"));
}

#[test]
fn a_query_that_another_took_the_place_of_is_listed_too() {
    let (mut h, _) = start("history-overtaken", SHOWN);
    load(&mut h, "[1]");
    h.app.query_text = ".[0]".to_owned();
    h.app.run_query();
    run_and_wait(&mut h, ".[1]");
    assert_eq!(listed(&h), [".[1]", ".[0]"]);
}

#[test]
fn a_place_that_validate_shows_is_not_a_query_of_the_users() {
    let (mut h, _) = start("history-pointer", SHOWN);
    load(&mut h, r#"{"a": 1}"#);
    let ctx = h.ctx.clone();
    h.app.show_pointer(&ctx, "/a".to_owned());
    wait_for(&mut h, "the pointer", |h| !h.app.query_running);
    assert!(listed(&h).is_empty());
    // Without a document nothing runs, and nothing of another query is lost.
    let (mut h, _) = start("history-pointer-none", SHOWN);
    h.app.history_waiting.push((0, jq(".a"), None));
    h.app.show_pointer(&ctx, "/a".to_owned());
    assert_eq!(h.app.history_waiting.len(), 1);
}

#[test]
fn a_file_is_listed_and_a_query_says_what_it_ran_on() {
    let (mut h, file) = start("history-file", SHOWN);
    let path = file.with_file_name("people.json");
    std::fs::write(&path, "[1]").unwrap();
    open_and_wait(&mut h, &path);
    run_and_wait(&mut h, ".[]");
    assert_eq!(listed(&h), [".[]", "people.json"]);
    assert_eq!(
        h.app.history.entries()[0].on.as_deref(),
        Some("people.json")
    );
    // A double click opens it again.
    load(&mut h, "{}");
    // (The lowest: the query's row says it too.)
    let at = text_rects(&h.shapes)
        .into_iter()
        .filter(|(t, _)| t == "people.json")
        .map(|(_, rect)| rect.center())
        .max_by(|a, b| a.y.total_cmp(&b.y))
        .unwrap();
    h.double_click(at.x, at.y);
    wait_for(&mut h, "the file", |h| {
        matches!(h.app.doc.as_ref().unwrap().source, DocumentSource::File(_))
    });
    assert_eq!(listed(&h), ["people.json", ".[]"], "on top again");
}

#[test]
fn a_file_that_is_gone_says_so() {
    let (mut h, file) = start("history-gone", SHOWN);
    let (here, gone) = (file.clone(), file.with_file_name("gone.json"));
    h.app.history.add(What::File(here.clone()), None);
    h.app.history.add(What::File(gone.clone()), None);
    let what = What::File(gone.clone());
    wait_for(&mut h, "the look at the files", |h| {
        h.app.history_pane.is_missing(&what)
    });
    assert!(is_drawn(&h, "Not found"));
    assert!(!h.app.history_pane.is_missing(&What::File(here)));
    // Opening it is tried, and says why it cannot be; the entry stays.
    let at = row_at(&h, "gone.json");
    h.double_click(at.x, at.y);
    wait_for(&mut h, "the error", |h| h.app.load_error.is_some());
    assert_eq!(listed(&h).len(), 2);
}

#[test]
fn a_double_click_puts_the_query_in_the_box_and_does_not_run_it() {
    let mut h = with_queries("history-open", &[".one", ".two"]);
    load(&mut h, "{}");
    h.app.query_text = "mine".to_owned();
    let at = row_at(&h, ".one");
    h.double_click(at.x, at.y);
    assert_eq!(h.app.query_text, ".one");
    assert_eq!(h.app.query_gen, 0, "not run");
    // What was in the box is still to be had.
    focus_query_box(&mut h);
    assert_eq!(step(&mut h, egui::Key::ArrowDown), ".two");
    assert_eq!(step(&mut h, egui::Key::ArrowDown), "mine");
}

/// The mouse's events come one to a frame or several, as the frames take their time.
#[test]
fn a_double_click_opens_a_row_however_its_events_fall_into_frames() {
    for cuts in 0..16_u32 {
        let mut h = with_queries("history-double", &[".one", ".two", ".three"]);
        let at = row_at(&h, ".two");
        h.pointer(300.0, 600.0);
        h.pause(1.0);
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let mut events = vec![egui::Event::PointerMoved(at)];
        for (i, pressed) in [true, false, true, false].into_iter().enumerate() {
            if cuts & (1 << i) != 0 {
                h.frame_with(std::mem::take(&mut events));
            }
            events.push(button(pressed));
        }
        h.frame_with(events);
        h.settle();
        assert_eq!(h.app.query_text, ".two", "cut as {cuts:04b}");
    }
}

#[test]
fn run_opens_it_and_runs_it_once_there_is_a_document() {
    let mut h = with_queries("history-run", &[".one"]);
    super::workspace_tests::pick(&mut h, ".one");
    assert_eq!(h.app.history_pane.selected(), Some(&jq(".one")));
    press_last(&mut h, "Run");
    assert_eq!(h.app.query_text, "", "nothing to run it on");
    load(&mut h, r#"{"one": 5}"#);
    press_last(&mut h, "Run");
    wait_for(&mut h, "the query", |h| {
        h.app.query_gen == 1 && !h.app.query_running
    });
    assert_eq!(h.app.results, serde_json::json!([5]));
}

#[test]
fn the_menu_of_a_row_copies_it_and_removes_it() {
    let mut h = with_queries("history-menu", &[".one\n| .x", ".two"]);
    let at = row_at(&h, ".one | .x");
    h.right_click(at.x, at.y);
    press(&mut h, "Copy the query");
    assert_eq!(h.copied, [".one\n| .x"], "as it was typed");
    h.right_click(at.x, at.y);
    press(&mut h, "Remove from the history");
    assert_eq!(listed(&h), [".two"]);
    assert_eq!(h.app.history_pane.selected(), None);
}

#[test]
fn save_to_workspace_opens_its_form_with_the_query() {
    let mut h = with_queries("history-save", &[".one"]);
    // An item of the workspace is in the box: it is not what is saved over.
    h.app
        .workspace_pane
        .note_opened("some-id".to_owned(), ".".to_owned());
    let at = row_at(&h, ".one");
    h.right_click(at.x, at.y);
    press(&mut h, "Save to Workspace…");
    assert_eq!(h.app.query_text, ".one");
    assert!(is_drawn_containing(&h, "Save"), "{:?}", h.texts());
    assert!(is_drawn(&h, "Name"), "the form: {:?}", h.texts());
}

#[test]
fn the_filter_and_the_chips_narrow_the_list() {
    let mut h = with_queries("history-filter", &[".Alpha", ".beta"]);
    h.app
        .history
        .add(What::Url("https://a.b/alpha.json".to_owned()), None);
    h.settle();
    press(&mut h, "Queries");
    assert!(is_drawn(&h, ".Alpha") && !is_drawn(&h, "https://a.b/alpha.json"));
    press(&mut h, "Files");
    assert!(!is_drawn(&h, ".Alpha") && is_drawn(&h, "https://a.b/alpha.json"));
    press(&mut h, "All");
    let filter = h
        .ctx
        .read_response(egui::Id::new("history_filter"))
        .unwrap()
        .rect
        .center();
    h.click(filter.x, filter.y);
    h.type_text("ALPHA");
    h.settle();
    assert!(is_drawn(&h, ".Alpha") && is_drawn(&h, "https://a.b/alpha.json"));
    assert!(!is_drawn(&h, ".beta"));
    h.type_text("zz");
    h.settle();
    assert!(is_drawn_containing(&h, "Nothing in the history matches"));
}

#[test]
fn a_row_is_dragged_to_the_query_box_and_to_the_source() {
    let mut h = with_queries("history-drag", &[".one"]);
    let to = h.query_box().center();
    let from = row_at(&h, ".one");
    pick_up(&mut h, from, to);
    assert_eq!(lit(&h), [h.query_panel().shrink(0.75)]);
    assert!(is_drawn(&h, "Open “.one” as the query"));
    let_go(&mut h, to);
    assert_eq!(h.app.query_text, ".one");

    // On Results, where it does not belong, nothing happens.
    h.app.query_text.clear();
    let results = h.app.seen_main_rect.unwrap().right_bottom() - egui::vec2(60.0, 60.0);
    drag(&mut h, from, results);
    assert_eq!(h.app.query_text, "");

    let url = "http://127.0.0.1:9/x.json";
    h.app.history.add(What::Url(url.to_owned()), None);
    h.settle();
    let from = row_at(&h, url);
    let source = h.app.seen_source_panel.unwrap().center();
    drag(&mut h, from, source);
    assert_eq!(h.app.source_input, url);
}

#[test]
fn a_file_goes_in_the_box_of_the_tools_page_it_is_put_down_on() {
    let (mut h, file) = start(
        "history-drag-tool",
        r#"{"history": {"pane": "open"}, "tools": "docked"}"#,
    );
    let path = file.with_file_name("a.json");
    std::fs::write(&path, r#"{"in the box": 1}"#).unwrap();
    h.app.history.add(What::File(path), None);
    open_tool(&mut h, Tool::Diff);
    let boxes = h
        .app
        .tools
        .box_areas(Tool::Diff, h.ctx.cumulative_frame_nr());
    let (title, area) = boxes[1];
    let from = row_at(&h, "a.json");
    pick_up(&mut h, from, area.center());
    assert!(is_drawn(&h, &format!("Open “a.json” in the {title} box")));
    let_go(&mut h, area.center());
    wait_for(&mut h, "the file in the box", |h| {
        is_drawn_containing(h, "in the box\"")
    });
    assert!(h.app.doc.is_none(), "not the Source");
}

#[test]
fn the_keys_step_the_query_box_through_what_ran() {
    let mut h = with_queries("history-keys", &[".one", ".two"]);
    h.app.query_text = "half".to_owned();
    // Not while something else has the keyboard.
    assert_eq!(step(&mut h, egui::Key::ArrowUp), "half");
    focus_query_box(&mut h);
    assert_eq!(step(&mut h, egui::Key::ArrowUp), ".two");
    assert_eq!(step(&mut h, egui::Key::ArrowUp), ".one");
    assert_eq!(step(&mut h, egui::Key::ArrowUp), ".one");
    // The cursor is at the end: what is typed goes there.
    assert_eq!(step(&mut h, egui::Key::ArrowDown), ".two");
    h.type_text("[0]");
    h.settle();
    assert_eq!(h.app.query_text, ".two[0]");
    // Changed, it is what is being typed.
    assert_eq!(step(&mut h, egui::Key::ArrowDown), ".two[0]");
    assert_eq!(step(&mut h, egui::Key::ArrowUp), ".two");
    assert_eq!(step(&mut h, egui::Key::ArrowDown), ".two[0]");
    // The arrows by themselves are the box's.
    h.key(egui::Key::ArrowUp, egui::Modifiers::NONE);
    h.settle();
    assert_eq!(h.app.query_text, ".two[0]");
}

#[test]
fn only_the_one_modifier_steps() {
    use egui::Modifiers as M;
    let ctrl = M::CTRL | M::COMMAND;
    assert!(steps_through_history(ctrl, false));
    assert!(steps_through_history(M::ALT, true));
    for (modifiers, mac) in [
        (M::NONE, false),
        (M::SHIFT, false),
        (M::ALT, false),
        (ctrl | M::SHIFT, false),
        (ctrl | M::ALT, false),
        (M::NONE, true),
        (M::CTRL, true),
        (M::ALT | M::SHIFT, true),
        (M::MAC_CMD | M::COMMAND, true),
    ] {
        assert!(!steps_through_history(modifiers, mac), "{modifiers:?}");
    }
}

#[test]
fn both_panes_leave_room_between_them_and_a_narrow_window_folds_the_workspace() {
    let (mut h, _) = start("history-both", BOTH);
    let (left, right) = (
        h.panel("workspace_pane").unwrap(),
        h.panel("history_pane").unwrap(),
    );
    assert!(right.left() - left.right() > 680.0);
    // Dragged as wide as it goes, the middle keeps its room.
    h.drag_x(right.left(), 400.0, 300.0);
    let right = h.panel("history_pane").unwrap();
    assert!(right.width() > 400.0, "{right:?}");
    let middle = h.app.seen_main_rect.unwrap();
    assert!(
        middle.width() >= history_pane::MIDDLE_WIDTH - 1.0,
        "{middle:?}"
    );

    h.screen.x = 1000.0;
    h.settle();
    assert!(is_shown(&h) && !is_drawn(&h, "Workspace"), "on its strip");
    let middle = h.app.seen_main_rect.unwrap();
    assert!(middle.width() >= history_pane::MIDDLE_WIDTH, "{middle:?}");
    // Without the history, the workspace has the room again.
    let at = clock(&h).center();
    h.click(at.x, at.y);
    assert!(!is_shown(&h) && is_drawn(&h, "Workspace"));
    // And in a window with room for neither, both are strips.
    h.click(at.x, at.y);
    h.screen.x = 800.0;
    h.settle();
    assert!(!is_shown(&h) && !is_drawn(&h, "Workspace"));
    assert!(h.panel("workspace_rail").is_some() && strip_is_shown(&h));
    assert_eq!(
        h.app.settings.interface.history,
        PaneView::Open,
        "for a wider window"
    );
}

#[test]
fn it_is_forgotten_when_the_app_closes_unless_it_is_to_be_remembered() {
    let (mut h, file) = start("history-keep", SHOWN);
    let kept = file.with_file_name("history.json");
    h.app.history.add(jq(".one"), None);
    h.settle();
    assert!(is_drawn(&h, "Kept until the app closes"));
    assert!(!kept.exists());
    click_button(&mut h, "history menu");
    press(&mut h, "Remember history after closing");
    assert!(kept.exists() && is_drawn_containing(&h, "Kept in "));
    let next = Harness::with_store(Store::at(Some(file.clone())));
    assert_eq!(listed(&next), [".one"]);

    click_button(&mut h, "history menu");
    press(&mut h, "Remember history after closing");
    assert!(!kept.exists());
    assert_eq!(listed(&h), [".one"], "until it closes");
    let next = Harness::with_store(Store::at(Some(file.clone())));
    assert!(listed(&next).is_empty());
}

#[test]
fn clearing_asks_first() {
    let mut h = with_queries("history-clear", &[".one", ".two"]);
    click_button(&mut h, "history menu");
    press(&mut h, "Clear history…");
    assert!(is_drawn(&h, "Clear the whole history?"));
    press(&mut h, "Cancel");
    assert_eq!(listed(&h).len(), 2);
    click_button(&mut h, "history menu");
    press(&mut h, "Clear history…");
    press_last(&mut h, "Clear");
    assert!(listed(&h).is_empty());
    assert!(is_drawn_containing(&h, "are listed here"));
}

#[test]
fn the_settings_window_remembers_and_clears_too() {
    let (mut h, file) = start("history-settings", "{}");
    let kept = file.with_file_name("history.json");
    h.app.history.add(jq(".one"), None);
    open_settings(&mut h);
    press(&mut h, "Remember history after closing");
    assert!(h.app.settings.keep_history && kept.exists());
    press(&mut h, "Clear history…");
    assert_eq!(listed(&h).len(), 1, "asked first");
    press_last(&mut h, "Clear");
    assert!(listed(&h).is_empty() && !kept.exists());
    assert!(h.app.settings.keep_history, "what comes next is kept");
}

#[test]
fn it_is_beside_the_page_of_a_tool_and_a_query_brings_the_query_tab_forward() {
    let (mut h, _) = start(
        "history-docked",
        r#"{"history": {"pane": "open"}, "tools": "docked"}"#,
    );
    h.app.history.add(jq(".one"), None);
    open_tool(&mut h, Tool::Format);
    assert!(is_shown(&h) && h.app.tools.page_in_front());
    let at = row_at(&h, ".one");
    h.double_click(at.x, at.y);
    assert!(!h.app.tools.page_in_front());
    assert_eq!(h.app.query_text, ".one");
}

#[test]
fn source_and_results_both_make_room_for_the_panes_at_the_sides() {
    let share = |h: &Harness| {
        let (source, query) = (h.panel("source_panel").unwrap(), h.query_panel());
        source.width() / query.width()
    };
    for start_share in [0.5, 0.35] {
        let settings = format!(r#"{{"panes": {{"source_share": {start_share}}}}}"#);
        let (mut h, _) = start("history-share", &settings);
        assert!((share(&h) - start_share).abs() < 0.005, "{}", share(&h));
        let at = clock(&h).center();
        h.click(at.x, at.y);
        assert!((share(&h) - start_share).abs() < 0.005, "{}", share(&h));
        click_button(&mut h, "status");
        assert!((share(&h) - start_share).abs() < 0.005, "{}", share(&h));
        let left = h.panel("history_pane").unwrap().left();
        h.drag_x(left, 400.0, left - 60.0);
        assert!((share(&h) - start_share).abs() < 0.005, "{}", share(&h));
        h.click(at.x, at.y);
        click_button(&mut h, "status");
        assert!((share(&h) - start_share).abs() < 0.005, "{}", share(&h));
        // Nor is it taken for the user's doing.
        h.pause(3.0);
        let kept = h.app.settings.interface.source_share.unwrap_or(0.5);
        assert!((kept - start_share).abs() < 0.005, "{kept}");
    }
}

const DOCKED: &str = r#"{"history": {"pane": "open"}, "tools": "docked"}"#;

/// The app with the Tools docked and the history shown, and a folder for files.
fn docked(name: &str) -> (Harness, PathBuf) {
    let (h, settings) = start(name, DOCKED);
    (h, settings.parent().unwrap().to_owned())
}

/// Press the button that runs the tool in front, and wait until `n` are in the history.
fn run_tool(h: &mut Harness, button: &str, n: usize) {
    press(h, button);
    wait_for(h, button, |h| h.app.history.entries().len() == n);
    h.settle();
}

#[test]
fn a_tool_that_ran_is_listed_and_opens_as_it_was() {
    let (mut h, folder) = docked("history-tool");
    let left = folder.join("left.json");
    std::fs::write(&left, r#"{"a": 1}"#).unwrap();
    open_tool(&mut h, Tool::Diff);
    h.app.tools.fill_file(Tool::Diff, "Left", &left);
    h.app.tools.fill(Tool::Diff, "Right", "{\"a\": 2}");
    h.settle();
    run_tool(&mut h, "Compare", 1);
    assert_eq!(listed(&h), ["left.json vs {\"a\": 2}"]);
    assert!(is_drawn(&h, "diff"), "its tag: {:?}", h.texts());

    // The page has something else in it since, and another tool is in front.
    h.app.tools.fill(Tool::Diff, "Left", "[]");
    h.app.tools.fill(Tool::Diff, "Right", "[]");
    open_tool(&mut h, Tool::Format);
    let at = row_at(&h, "left.json vs {\"a\": 2}");
    h.double_click(at.x, at.y);
    assert_eq!(h.app.tools.current_tool(), Tool::Diff);
    assert_eq!(h.app.tools.box_text(Tool::Diff, "Left"), r#"{"a": 1}"#);
    assert_eq!(h.app.tools.box_text(Tool::Diff, "Right"), r#"{"a": 2}"#);
    assert!(h.app.tools_waiting.is_empty(), "opened, and not run");

    // Run, it is the same entry again, and the newest.
    h.app.history.add(jq(".a"), None);
    h.settle();
    let at = row_at(&h, "left.json vs {\"a\": 2}");
    h.right_click(at.x, at.y);
    press(&mut h, "Run");
    wait_for(&mut h, "the comparison", |h| {
        h.app.history.entries()[0].what != jq(".a")
    });
    assert_eq!(listed(&h).len(), 2);
    assert!(is_drawn_containing(&h, "1 changed"), "{:?}", h.texts());
}

#[test]
fn every_tool_is_put_back_as_it_was_set() {
    use crate::tools::past::{PastInput, PastRun};
    use crate::tools::PageSetting;
    let (mut h, folder) = docked("history-tools-all");
    let file = folder.join("a.json");
    std::fs::write(&file, "[1]").unwrap();
    let text = |text: &str| PastInput::Text(Arc::from(text));
    let there = || PastInput::File(file.clone());
    let runs = [
        PastRun {
            setting: PageSetting::Merge {
                filter: "length".to_owned(),
            },
            inputs: vec![there()],
        },
        PastRun {
            setting: PageSetting::Format(jsonquery_query::reformat::Options {
                indent: jsonquery_query::reformat::Indent::Tab,
                sort_keys: true,
                ascii_only: true,
            }),
            inputs: vec![there()],
        },
        PastRun {
            setting: PageSetting::Patch { merge_patch: true },
            inputs: vec![text("{\"a\": 1}"), text("{\"a\": null}")],
        },
        PastRun {
            setting: PageSetting::Validate {
                check_formats: false,
            },
            inputs: vec![there(), text("{\"type\": \"string\"}")],
        },
        PastRun {
            setting: PageSetting::Create(jsonquery_query::infer::Options {
                closed: true,
                enums: false,
                ..Default::default()
            }),
            inputs: vec![there()],
        },
    ];
    let ctx = h.ctx.clone();
    for (n, run) in runs.iter().enumerate() {
        let request = h.app.tools.open_past(&ctx, run, true);
        h.app
            .apply_tools_request(&ctx, request.expect("there is all it needs"));
        // What the page is now is what was put back, and what is remembered of it.
        assert_eq!(h.app.tools.past_run(run.tool()), *run);
        wait_for(&mut h, "the tool", |h| {
            h.app.history.entries().len() == n + 1
        });
        assert_eq!(h.app.history.entries()[0].what, What::Tool(run.clone()));
    }
    h.settle();
    press(&mut h, "Tools");
    for tag in ["merge", "format", "patch", "validate", "create"] {
        assert!(is_drawn(&h, tag), "{tag}: {:?}", h.texts());
    }
    press(&mut h, "Files");
    assert!(!is_drawn(&h, "validate"), "a chip of their own");
}

#[test]
fn a_tool_that_could_not_do_it_is_not_listed_and_a_step_of_a_comparison_is_not_either() {
    let (mut h, _) = docked("history-tool-failed");
    open_tool(&mut h, Tool::Diff);
    h.app.tools.fill(Tool::Diff, "Left", "{\"a\": ");
    h.app.tools.fill(Tool::Diff, "Right", "{\"a\": 2}");
    h.settle();
    press(&mut h, "Compare");
    wait_for(&mut h, "the error", |h| h.app.tools_waiting.is_empty());
    assert!(listed(&h).is_empty());

    h.app.tools.fill(Tool::Diff, "Left", "{\"a\": 1}");
    h.settle();
    run_tool(&mut h, "Compare", 1);
    let arrow = h
        .app
        .tools
        .diff_arrow(0, jsonquery_query::diff::Side::Left)
        .expect("the arrow is drawn");
    h.click(arrow.x, arrow.y);
    wait_for(&mut h, "the move", |h| {
        is_drawn_containing(h, "No differences")
            || is_drawn_containing(h, "equal")
            || is_drawn_containing(h, "Moved")
    });
    assert_eq!(listed(&h).len(), 1, "one comparison: {:?}", listed(&h));
}

#[test]
fn what_is_gone_of_a_tools_run_is_said_and_not_made_up() {
    use crate::tools::past::{PastInput, PastRun};
    use crate::tools::PageSetting;
    let (mut h, folder) = docked("history-tool-gone");
    let run = PastRun {
        setting: PageSetting::Diff,
        inputs: vec![
            PastInput::File(folder.join("gone.json")),
            PastInput::Gone("a.b".to_owned()),
        ],
    };
    h.app.history.add(What::Tool(run), None);
    open_tool(&mut h, Tool::Diff);
    h.app.tools.fill(Tool::Diff, "Left", "[\"mine\"]");
    wait_for(&mut h, "the look for the files", |h| {
        is_drawn(h, "Not found: gone.json")
    });
    let at = row_at(&h, "gone.json vs a.b");
    h.double_click(at.x, at.y);
    assert_eq!(h.app.tools.box_text(Tool::Diff, "Left"), "", "not another");
    assert!(is_drawn_containing(&h, "Could not read gone.json"));
    assert!(is_drawn(&h, "Not in the history: a.b"));
}

#[test]
fn the_open_document_is_remembered_by_its_file_or_its_text() {
    use crate::tools::past::PastInput;
    let (mut h, folder) = docked("history-tool-open-doc");
    load(&mut h, "{\"pasted\":true}");
    let doc = h.app.doc.clone().unwrap();
    open_tool(&mut h, Tool::Format);
    press(&mut h, "Open document");
    let input = |h: &Harness| h.app.tools.past_run(Tool::Format).inputs[0].clone();
    assert_eq!(
        input(&h),
        PastInput::Text(Arc::from("{\n  \"pasted\": true\n}"))
    );
    assert!(doc.tree().is_some());

    let file = folder.join("a.json");
    std::fs::write(&file, "[1]").unwrap();
    open_and_wait(&mut h, &file);
    open_tool(&mut h, Tool::Format);
    press(&mut h, "Open document");
    assert_eq!(input(&h), PastInput::File(file));
}

#[test]
fn a_run_of_a_tool_is_dragged_into_the_window() {
    let (mut h, _) = start("history-tool-drag", SHOWN);
    h.app.tools.use_place(crate::tools::Place::Docked);
    open_tool(&mut h, Tool::Format);
    h.app.tools.fill(Tool::Format, "Input", "[1]");
    h.settle();
    run_tool(&mut h, "Format", 1);
    h.app.tools.fill(Tool::Format, "Input", "");
    h.app.tools.show_query();
    h.settle();
    let from = row_at(&h, "[1]");
    let to = h.query_box().center();
    pick_up(&mut h, from, to);
    assert!(is_drawn(&h, "Open “[1]” in Format JSON"), "{:?}", h.texts());
    let_go(&mut h, to);
    assert!(h.app.tools.page_in_front());
    assert_eq!(h.app.tools.box_text(Tool::Format, "Input"), "[1]");
}

#[test]
fn how_much_it_may_take_is_set_in_the_settings_window() {
    let (mut h, file) = start("history-limit", r#"{"history": {"keep": true}}"#);
    let kept = file.with_file_name("history.json");
    for i in 0..40 {
        let text = format!(".q{i} | \"{}\"", "x".repeat(400));
        h.app.history.add(jq(&text), None);
    }
    let size = || std::fs::metadata(&kept).unwrap().len();
    assert!(size() > 16 * 1024);
    open_settings(&mut h);
    assert_eq!(limit_text(&h, Limit::History), "10 MB");
    assert!(is_drawn_containing(&h, "KB used"), "{:?}", h.texts());
    set_limit(&mut h, Limit::History, "8 KB");
    assert!(size() <= 8 * 1024, "{}", size());
    assert!(listed(&h)[0].starts_with(".q39"), "the newest stay");
    let saved = std::fs::read_to_string(&file).unwrap();
    assert!(saved.contains(r#""history": "8 KB""#), "{saved}");
    let next = Harness::with_store(Store::at(Some(file.clone())));
    assert_eq!(listed(&next), listed(&h));
}

//! *Auto-run* in the whole app: off until its ⚡ is pressed, and then the query runs once it is
//! left alone for a moment, on a new document too; what was typed on the way is not in the
//! history; and a query that cannot be read leaves the results as they were.

use super::workspace_tests::start;
use super::*;

const ON: &str = r#"{"auto_run": true}"#;

fn in_history(h: &Harness) -> Vec<String> {
    let entries = h.app.history.entries().iter();
    entries.map(|entry| entry.what.title()).collect()
}

/// The app with `document` in it.
fn with_document(name: &str, settings: &str, document: &str) -> (Harness, PathBuf) {
    let (mut h, file) = start(name, settings);
    load(&mut h, document);
    (h, file)
}

/// The colour the icon `icon` is drawn in.
fn color_of(h: &Harness, icon: &str) -> egui::Color32 {
    super::workspace_drag_tests::color_near(h, icon, rect_of(h, icon).center())
}

/// Put `text` in the query box, as typing would, and let the pause go by.
fn type_query(h: &mut Harness, text: &str) {
    h.app.query_text = text.to_owned();
    h.settle();
    h.pause(0.5);
}

fn results_are(h: &mut Harness, results: serde_json::Value) {
    wait_for(h, "the results", |h| {
        !h.app.query_running && h.app.results == results
    });
    h.settle();
}

#[test]
fn it_is_off_until_it_is_turned_on_and_then_runs_what_is_there() {
    let (mut h, file) = with_document("auto-off", "{}", r#"{"a": 1}"#);
    // Dimmed while it is off, as the bulb is, and as bright as the book while it is on.
    let dimmed = h.ctx.global_style().visuals.weak_text_color();
    assert_eq!(color_of(&h, "⚡"), dimmed);
    type_query(&mut h, ".a");
    h.pause(5.0);
    assert!(!h.app.query_running && h.app.last_query_elapsed.is_none());

    press(&mut h, "⚡");
    results_are(&mut h, serde_json::json!([1]));
    h.pointer(600.0, 500.0);
    h.settle();
    assert_eq!(color_of(&h, "⚡"), color_of(&h, "📖"));
    assert_ne!(color_of(&h, "⚡"), dimmed);
    // It is as it was left the next time.
    h.pause(3.0);
    let saved = std::fs::read_to_string(&file).unwrap();
    assert!(saved.contains(r#""auto_run": true"#), "{saved}");
    let next = Harness::with_store(Store::at(Some(file.clone())));
    assert!(next.app.settings.interface.auto_run);

    press(&mut h, "⚡");
    type_query(&mut h, ".b");
    h.pause(2.0);
    assert_eq!(h.app.results, serde_json::json!([1]), "off again");
}

#[test]
fn it_runs_after_a_pause_and_once() {
    let (mut h, _) = with_document("auto-pause", ON, r#"{"a": 1, "ab": 2}"#);
    let before = h.app.query_gen;
    h.app.query_text = ".a".to_owned();
    h.settle();
    h.app.query_text = ".ab".to_owned();
    h.settle();
    assert_eq!(h.app.query_gen, before, "it is being typed");
    h.pause(0.5);
    results_are(&mut h, serde_json::json!([2]));
    h.pause(5.0);
    assert_eq!(h.app.query_gen, before + 1);
}

#[test]
fn a_query_that_cannot_be_read_leaves_the_results() {
    let (mut h, _) = with_document("auto-error", ON, r#"{"a": 1}"#);
    type_query(&mut h, ".a");
    results_are(&mut h, serde_json::json!([1]));
    type_query(&mut h, ".a | (");
    wait_for(&mut h, "the error", |h| h.app.query_error.is_some());
    assert_eq!(h.app.results, serde_json::json!([1]));
    type_query(&mut h, ".a | (. + 1)");
    results_are(&mut h, serde_json::json!([2]));
    assert!(h.app.query_error.is_none());
}

#[test]
fn a_new_document_is_run_on_at_once() {
    let (mut h, _) = with_document("auto-doc", ON, r#"{"a": 1}"#);
    type_query(&mut h, ".a");
    results_are(&mut h, serde_json::json!([1]));
    load(&mut h, r#"{"a": 7}"#);
    results_are(&mut h, serde_json::json!([7]));
}

#[test]
fn only_a_query_that_is_left_alone_is_in_the_history() {
    let (mut h, _) = with_document("auto-history", ON, r#"{"a": {"b": 3}}"#);
    type_query(&mut h, ".a");
    results_are(&mut h, serde_json::json!([{"b": 3}]));
    type_query(&mut h, ".a.b");
    results_are(&mut h, serde_json::json!([3]));
    assert!(in_history(&h).is_empty(), "yet");
    h.pause(4.0);
    assert_eq!(in_history(&h), [".a.b"]);
    // Asked for, it is there right away.
    h.app.query_text = ".".to_owned();
    h.app.run_query();
    wait_for(&mut h, "the query", |h| !h.app.query_running);
    assert_eq!(in_history(&h), [".", ".a.b"]);
}

#[test]
fn stepping_through_the_history_goes_on_from_where_it_is() {
    let (mut h, _) = with_document("auto-step", ON, r#"{"a": 1, "b": 2}"#);
    for text in [".a", ".b"] {
        h.app.query_text = text.to_owned();
        h.app.run_query();
        wait_for(&mut h, "the query", |h| !h.app.query_running);
    }
    h.app.query_text = "[.".to_owned();
    let step = |h: &mut Harness, older| {
        let text = h.app.query_text.clone();
        let (text, engine) = h.app.history.step(older, &text, None).unwrap();
        (h.app.query_text, h.app.query_engine) = (text, engine);
        h.settle();
        h.pause(0.5);
        h.pause(5.0);
        h.app.query_text.clone()
    };
    assert_eq!(step(&mut h, true), ".b");
    assert_eq!(step(&mut h, true), ".a", "each ran, and none moved up");
    results_are(&mut h, serde_json::json!([1]));
    assert_eq!(step(&mut h, false), ".b");
    assert_eq!(step(&mut h, false), "[.", "what was typed is still there");
}

#[test]
fn it_is_beside_run_with_both_panes_open_too() {
    let settings = r#"{"history": {"pane": "open"}, "workspace": {"pane": "open"}}"#;
    let (mut h, _) = start("auto-narrow", settings);
    for width in [1500.0, 1200.0, 900.0, 700.0] {
        h.screen.x = width;
        h.settle();
        let run = rect_of(&h, "Run  (Ctrl+Enter)");
        let (icon, engines) = (rect_of(&h, "⚡"), rect_of(&h, "Engine:"));
        assert!(
            run.right() < icon.left() && icon.left() - run.right() < 20.0,
            "{width}: {run:?} {icon:?}"
        );
        assert!((run.center().y - icon.center().y).abs() < 3.0, "{width}");
        assert!(
            icon.right() < engines.left(),
            "{width}: {icon:?} {engines:?}"
        );
    }
}

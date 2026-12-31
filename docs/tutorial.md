# Tutorial

jsonquery ships with a built-in tutorial for all four query dialects — jq,
JSON Pointer, JSONPath and JMESPath — and for the [Tools](tools.md). Click the
📖 icon in the toolbar (next to the 💡 autocomplete toggle) or press `F1`; it
opens in its own window so it can sit beside the main one.

## What you see

- **Seven tabs** across the top — **jq** (the default), **JSON Pointer**,
  **JSONPath**, **JMESPath**, **Tools** (see [The Tools tab](#the-tools-tab)),
  **AI assistants** and **General** (see [The help tabs](#the-help-tabs)). Each
  tab remembers the lesson you were on. In a window too narrow for all of them,
  the tabs take two rows.
- **A topic tree** on the left: topics (expand/collapse) containing lessons.
  The filter box narrows it by lesson title, summary or example query.
- **The lesson** on the right: a one- or two-sentence summary, one to three
  short examples, and a few *Good to know* tips, with **Previous / Next**
  buttons that walk the whole tab in order.

Each example shows:

| Piece | What it is |
|---|---|
| **Query** | The query text, with each explained fragment on a tinted background. |
| **Result** | The *live* result, computed by the real engine — never a pasted copy. |
| **Explanation** | One row per highlighted fragment, colour-matched to the query. Hover a row to brighten its fragment. |
| **Sample data** | The JSON the query runs on (collapsible; shared by the lesson's examples when they use the same document). |

Related concepts share an example rather than one example per keyword — for
instance `.langs[0], .langs[-1], .langs[1:3]` covers indexing, negative
indexes and slicing in one query, with a row explaining each.

Examples that fail on purpose (a JSON Pointer to a value that isn't there)
say so in the result heading and show the engine's real error message.

## Practising in the main window

Every example has four buttons:

| Button | Effect in the main window |
|---|---|
| **▶ Try it** | Replaces the source document with the example's data, puts the query in the query box, pins the engine, and runs it. |
| **Load query** | Puts the query in the box and pins the engine; keeps whatever data is open. |
| **Load data** | Opens the example's data as the source document; leaves the query alone. |
| **Copy query** | Copies the query text to the clipboard. |

The engine is *pinned* (not left on auto-detect) whenever a query is loaded,
because a plain JMESPath path such as `office.city` is otherwise
auto-detected as jq. Loading brings the main window to the front and shows a
confirmation in the tutorial's status bar. The last lesson of each dialect is
a **cheat sheet** whose rows each have their own ▶.

## The help tabs

Two tabs help with what only the desktop app has, in lessons of words, commands
to copy (each with a **Copy** button) and pictures:

- **AI assistants** — what MCP is and JsonQuery's 27 tools, starting the server,
  Read and Edit, adding it to Claude Code, Claude Desktop, VS Code, QuickAI (which
  needs Qwen3.5-9B-Q4_K_M or better, with 32K tokens of context or more; with a link
  to get it), [Jinson](https://jinson.everybodyai.dev) (an assistant you talk to) and
  other assistants, with pictures of Claude Code, VS Code, QuickAI and Jinson set up and
  at work, what to ask, and large documents. Only in a build that has the
  server (every download has it).
- **General** — the [command line](command-line.md) (opening a document, running a
  query as it opens, opening a tool, help and mistakes), the keys, big files, the
  Workspace, and where to read more.

Their lessons are in the app (`crates/app/src/tutorial/help.rs`), not with the
query and Tools lessons of `crates/query`: they are about the desktop app alone.
Every command line a lesson shows is one that the app's parser takes (a test says
so), and the Claude Code lesson shows the command that the panel's button copies.

## The Tools tab

A topic for each tool — **Merge JSON**, **Format JSON**, **Diff JSON**, **Patch
JSON**, **Validate Schema** and **Create Schema** — after a first page on the Tools
window itself. Each lesson has one or two examples, and each example shows:

| Piece | What it is |
|---|---|
| **The tool and its options** | Which page, and how it is set: a Merge's filter, Format's indent, the kind of patch, the options of Create Schema. |
| **The samples** | The documents the page takes, under the name of the box they go in (*Left*, *Schema*…) — or, for Merge, of the file. |
| **Result** | What the tool makes of them, *live*: the same code the page runs — a merged document, the differences and their patch, the problems, a schema and the patterns found. An example that fails on purpose (a patch whose `test` does not hold) says so. |
| **What to look at** | A few points on the result. |

| Button | Effect |
|---|---|
| **▶ Try it** | Puts the samples in the tool's page, sets the page as the example has it, shows the page (its window, or its tab when the Tools are docked) and runs it. |
| **Load samples** | The same, without running it — to change something first. |

Merge works on files, so its samples are written first, a folder for each example
in the system's temporary folder (`jsonquery-tutorial/<the example>/`), and the
files go in the Merge list. The lessons:

| Topic | Lessons |
|---|---|
| Getting started | The Tools window |
| Merge JSON | Append files · Deep-merge settings · Your own filter (`group_by`, `$files`) |
| Format JSON | Pretty-print and minify · Sort keys and ASCII only |
| Diff JSON | Two versions of a document · Arrays and the order of keys |
| Patch JSON | Operations (RFC 6902) · All or nothing · Merge patch (RFC 7386) |
| Validate Schema | A document that fits · What does not fit · References with `$defs` |
| Create Schema | From a document to a schema · Patterns in strings · Lists, maps and numbered keys · Enums and bounds |

## Where the content lives

| | |
|---|---|
| `crates/query/src/tutorial/mod.rs` | The content model (`Topic` → `Lesson` → `Example`), the shared sample documents, and the pure helpers: running an example, formatting a result, splitting a query into highlighted segments, and the tiny inline-markup parser. No egui. |
| `crates/query/src/tutorial/{jq,pointer,jsonpath,jmespath}.rs` | One `static TOPICS` per dialect — the lessons themselves. |
| `crates/query/src/tutorial/tools.rs` | The Tools tab: its `TOPICS` (`ToolTopic` → `ToolLesson` → `ToolExample`, each with a `Setting` and its `Sample`s) and `run`, which runs an example's tool on its samples. No egui. |
| `crates/app/src/tutorial.rs` | The window: tabs, tree, lesson view, and the hand-off to the main window. |
| `crates/app/src/tutorial/tools_tab.rs` | The Tools tab's lesson view. `Tools::try_example` (in `tools.rs`) puts an example's samples in its page; `App::apply_tutorial_request` hands it over. |
| `crates/app/src/tutorial/help.rs`, `help_tab.rs` | The help tabs (AI assistants, General): their lessons (`HelpTopic` → `HelpLesson`, with `Snippet`s to copy and `Picture`s from `assets/help/`) and their view. |
| `crates/app/src/query_highlight.rs` | The chip palette (`part_color`), shared with the main window's query box, which tints the query you type the same way — its steps come from `jsonquery_query::highlight` instead of a lesson's hand-written fragments. |
| `App::apply_tutorial_request` in `app.rs` | Applies a load request. *▶ Try it* sets `run_after_load`, because loading a document is asynchronous and finishing a load cancels any query already running — so the query is started from the `Loaded` event. |

The split mirrors `suggest.rs` / `query_suggest.rs`: pure, unit-tested logic
in the query crate; egui glue in the app crate.

## Adding or editing a lesson

Lessons are plain `const`-constructed data:

```rust
Lesson::new(
    "select & comparisons",
    "`select(condition)` lets a value through only when the condition is true.",
    &[Example::new(
        "Members older than 30",          // one plain-English line
        TEAM,                              // the sample document
        ".members[] | select(.age > 30) | .name",
        &[                                 // fragments, in query order
            (".members[]", "Stream the members."),
            ("select(.age > 30)", "Pass a member on only when the condition is true."),
            ("| .name", "Read the name of those that passed."),
        ],
    )],
)
.tips(&["Comparison operators: `==`, `!=`, `<`, `<=`, `>`, `>=`."])
```

- **Fragments** are matched against the query in order, so each must appear
  after the previous one. Text between fragments is simply not highlighted —
  except that a fragment which opens a bracket it doesn't close (`map(`, `[`,
  `{name`) also tints the bracket that closes it, in the same colour, so you
  don't need a fragment for the closing `)`.
- **Prose** (`summary`, tips, notes) understands `` `code` `` and `*emphasis*`.
  JMESPath's own literals use backticks, so a code span that contains one is
  fenced with doubled backticks: `` `` `30` `` ``.
- Mark an example that is *supposed* to fail with `.failing()`.
- Use `Lesson::cheat_sheet(...)` for a syntax table, or `Lesson::new(title,
  summary, &[])` with `.tips(...)` for a text-only page.
- Avoid characters missing from egui's bundled fonts (see below); `→` and `←`
  are fine in prose — they are rendered specially.

`cargo test -p jsonquery-query tutorial` then checks that every example
**runs as declared** against the real engines, that every highlighted
fragment occurs in its query in order, that all sample data is valid JSON,
and that lesson titles are unique per dialect. Tips are prose, so nothing runs
them: when a tip states something about the engine that no example shows (the
table and stream lessons do), pin it in a test, as
`claims_made_in_the_table_and_stream_tips_hold` does. To proof-read the prose
("→ `37.5`", "four results") against what the engines actually return:

```sh
cargo test -p jsonquery-query tutorial::tests::dump_every_example -- --ignored --nocapture
```

A Tools example is a `ToolExample`: a caption, a `Setting` (the tool and its
options), its samples, named as the page's boxes are (`Tool::boxes`) — or as
files, for Merge — and the notes on what to look at. `cargo test -p
jsonquery-query tutorial::tools` checks that every example runs as declared, that
every sample is JSON and goes in a box of its page, that every tool has a topic,
and, in `what_the_notes_say_is_what_comes_out`, that what the notes say of the
results is what the tools make. The app's `every_tools_lesson_of_the_tutorial_fills_its_page_as_it_says_and_runs_it`
checks that ▶ Try it fills each page as the example says. To proof-read:

```sh
cargo test -p jsonquery-query tutorial::tools::tests::dump_every_tool_example -- --ignored --nocapture
```

## Known gaps the lessons work around

These were found by running candidate examples through the real engines, and
are pinned by the `documented_gaps_are_still_real` test so the matching tips
get removed when an upgrade fixes them:

- **jq (jaq)** lacks `$ENV`, `input`, `leaf_paths` and `toarray`, and can't
  create several missing path levels in one assignment (`{} | .a.b.c = 1`). The
  *jq here vs jq 1.7* lesson lists them. (jaq also lacks `@csv`, `@tsv`, `IN`,
  `INDEX`, `JOIN`, `tostream`, `fromstream` and `truncate_stream`; jsonquery adds
  those itself, in `crates/query/src/jq_ext.rs`. The *Tables & lookups* topic
  (CSV & TSV, Records to a table, Quoting & escaping, Copy & save as CSV or
  TSV, IN, INDEX & JOIN) and the *Event streams* topic (tostream, fromstream &
  truncate_stream) teach them, and `every_filter_jsonquery_adds_has_a_lesson`
  fails if one of them loses its page.)
- **JMESPath decimal literals are broken.** `` `9.5` `` evaluates to
  `{"$serde_json::private::Number":"9.5"}`, so ``items[?price > `9.5`]``
  silently returns `[]`. Whole numbers, strings, booleans and `null` work. The
  cause is the same `serde_json` `arbitrary_precision` trap described in
  [Query Engines](query-engines.md), this time on the `jmespath` crate's own
  literal parser rather than on the input document.

## Implementation notes

- **A deferred viewport.** The window is opened with
  `Context::show_viewport_deferred`: eframe redraws it by itself and calls
  back into the app, which `Shared` keeps behind a lock, so it keeps
  responding while it is maximized over the main window (a Wayland compositor
  sends a completely covered window no redraw callbacks, so a window drawn
  inside the main window's frame would freeze with it; see
  [Architecture](architecture.md)). Where there are no real windows
  (embedded viewports, the headless tests) it is an immediate viewport
  instead, drawn inside the main window's frame, which egui shows as a
  floating window.
- **Missing glyphs.** egui's bundled *proportional* font has no `→`, `←` or
  `✓` (they draw as empty boxes); its monospace font has the arrows. Prose
  therefore draws arrows through `push_text` in `tutorial.rs`, and the UI
  avoids `✓`. Check a new symbol on screen before relying on it.
- **No `egui::Grid` for wrapped text.** A grid feeds each frame's column
  widths back into the next frame's wrapping; with wrapping labels in its
  cells, rows settled at wildly wrong heights (visible in the cheat sheet).
  The explanation list and cheat sheet use fixed-width rows instead.
- **Testing under Xvfb + fluxbox.** A bare `F1` is swallowed by fluxbox's
  key grabs there (the app sees a phantom `Alt` press and only the release),
  so the shortcut looks broken; it works with no window manager, and on real
  desktops. Click the 📖 icon to exercise the window under the harness.

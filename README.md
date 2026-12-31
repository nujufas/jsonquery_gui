# jsonquery gui

A native desktop tool for browsing and querying large JSON files — drag in a
file (or paste JSON directly) and query it with **jq**, **JSON Pointer**,
**JSONPath**, or **JMESPath**. A **Tools** window merges, formats, diffs,
patches and validates documents too, and an AI assistant — even one that runs
on your own computer, such as [QuickAI](#ai-assistants-mcp) — can work with what
the app has open, through its MCP server. Built in Rust with
[egui](https://github.com/emilk/egui)/[eframe](https://github.com/emilk/egui).

**Try it in your browser, no install:** [jsonquery.dev](https://jsonquery.dev) runs the same engine as a web playground.

**Get the app:** [GitHub Releases](https://github.com/nujufas/jsonquery_gui/releases) (Windows, Linux, macOS) · [Microsoft Store](https://apps.microsoft.com/detail/9p6vcjbvxlcp) · [Snap Store](https://snapcraft.io/jsonquery-gui) · [Scoop](#scoop-windows) · [Homebrew](#homebrew-macos-linux)

<img src="docs/images/screenshot.png" width="800" alt="jsonquery: a multi-line jq query that filters, groups and reshapes a list of users, every step of it tinted, with the source and the results side by side">

## Features

- **Four query dialects, one box** — [jq](https://jqlang.github.io/jq/) (via
  embedded [jaq](https://github.com/01mf02/jaq)), JSON Pointer (RFC 6901),
  JSONPath (RFC 9535), and JMESPath. Pick one from the toolbar or let the app
  auto-detect it from what you type. jaq is not jq, and a few programs run
  differently: see [Known issues](docs/known-issues.md).
- **Inline autocomplete** — as-you-type suggestions for each dialect's
  built-in functions (with a short doc string) and for the loaded document's
  own keys and array indices — type `.` or `[` to see what's there, with a
  sample value next to each key. In jq it follows pipes and calls too: inside
  `.[] | select(.` it offers the fields of each record. Accepted text is
  spelled for the dialect (`.["first name"]` in jq, `$["first name"]` in
  JSONPath, `."first name"` in JMESPath). Off by default — switch it on with
  the 💡 button in the toolbar.

  <img src="docs/images/screenshot-autocomplete.png" width="800" alt="Autocomplete inside select( offering the fields of each record, with a sample value for each">

- **Colour-coded queries** — the query box tints each step of what you type
  (`.[]`, `select(…)`, `sort_by(…)`, `.user.name`; a Pointer's `/segments`)
  in the same palette the tutorial uses, leaving pipes, commas and operators
  plain, so a long query's structure is visible at a glance — see the query
  at the top of this page. A call inside a call gets its own tint, the
  colours follow the selected dialect, and half-typed queries are fine.
- **Built-in tutorial** — the 📖 icon in the toolbar (or `F1`) opens a
  separate window with a lesson tree for each dialect. Every lesson has short
  examples with the query broken down piece by piece and a live result;
  **▶ Try it** loads an example's data and query into the main window so you
  can edit and experiment. A **Tools** tab teaches each tool with samples, and its
  ▶ Try it puts them in the tool's page and runs it. See [Tutorial](docs/tutorial.md).

  <img src="docs/images/screenshot-tutorial.png" width="800" alt="The tutorial window on the jq lesson about select">

- **Tools** — the 🛠 icon next to the tutorial opens the Tools window, with a
  tab for each of six utilities that go with the viewer: **Merge JSON**,
  **Format JSON**, **Diff JSON**, **Patch JSON**, **Validate Schema** and
  **Create Schema**. Each is described under [Tools](#tools) below. They open in a
  window of their own, or **docked** in the main window — the **⚓** button in their
  row of tabs gives the main window a row of tabs: **Json Query** itself, then the
  six tools.
- **Workspace** — the button at the left end of the status bar shows a
  pane at the left of the window that keeps your own **queries, schemas, patches,
  documents and web addresses**, each (but an address) with an optional **sample**, in
  folders you make. **Open** puts a query in the query box, a schema in Validate Schema
  and a patch in Patch JSON, and **Load from the web** loads an address as the Source;
  **Open with sample** opens its sample as well and runs it. **💾** (and **Save…** beside
  Run) saves what is in the box, with the Source as its sample if you want. It is a
  plain folder (`~/.jsonquery/workspace`, or one you choose) of ordinary files, so an
  editor, a file manager and `git` work on it; **drag** a row onto a folder to move it
  there, or an item out onto the window to open it where it belongs (a query on the query box, a document on the Source, a schema or a patch in its tool); **Export** and **Import** move it
  between computers, and each item keeps an id and a SHA-256, not shown, for what
  comes later. Until you show it the window is as it always was. See
  [docs/workspace.md](docs/workspace.md).

  <img src="docs/images/screenshot-workspace.png" width="800" alt="The Workspace pane at the left of the window: folders of queries, schemas, patches and documents, each item with its kind and a paperclip when it has a sample, and under the list the one that is picked; beside it the query that was opened with its sample, run, with the source and the results">

  <img src="docs/images/screenshot-workspace-drag.png" width="400" alt="A query being dragged onto a folder of the pane: the folder is outlined and a label says where the query will go">

- **Auto-run** — the ⚡ beside **Run**: turn it on and the query runs as you type it. While
  what you typed can't be read yet, the last results stay. It is off until you turn it on.
- **History** — the clock at the right of the status bar shows the queries and tools you ran
  and the files and web addresses you opened, the newest first. Double-click one to open it
  again, or step through the queries with `Ctrl+Up` and `Ctrl+Down` in the query box. It
  is forgotten when the app closes, unless you ask for it to be remembered. See
  [docs/history.md](docs/history.md).
- **Streamed, cancellable queries** — results appear as jq produces them, so
  `first(...)`/`limit(...)` genuinely stop early; starting a new query aborts
  whatever was still running.
- **Exact number round-tripping** — big integers (snowflake IDs, Postgres
  bigints) survive a query byte-for-byte instead of quietly rounding through
  an `f64`.
- **NDJSON support** — one JSON value per line loads as a single queryable
  document, no separate format to pick.
- **Tree or raw text views** — toggle either the source document or the
  query results between a virtualized, expand/collapse tree and
  plain, selectable/copyable pretty-printed text.
- **CSV and TSV out** — end a jq query with `@csv` or `@tsv`, for example
  `.[] | [.name, .age] | @csv`, and the results are rows of text:
  **Copy to Clipboard**, **Save…** and the Text view write them as CSV or TSV,
  a line per result, not as quoted JSON strings. A `CSV`/`TSV` note beside the
  Tree and Text buttons says when that applies. (jaq has neither filter;
  jsonquery adds them, with `IN`, `INDEX`, `JOIN`, `tostream`, `fromstream`
  and `truncate_stream`.) The tutorial teaches them on the pages of its
  *Tables & lookups* and *Event streams* topics. Below, the Text view of an
  `@csv` query, and the file **Save…** wrote from it, open beside the window in
  a spreadsheet; end the query in `@tsv` and the rows are tab-separated.

  <img src="docs/images/screenshot-csv.png" width="800" alt="A jq query that ends in @csv: its rows in the Results pane's Text view, and the users.csv that Save… wrote from them, opened in a spreadsheet beside the window">

- **Search** — `Ctrl+F` opens a Notepad++-style Find dialog with the cursor
  already in its field: a case-insensitive substring or regex search across
  the source or the results tree. **Find** (or `Enter`) jumps to each match in
  turn — expanded, scrolled to and highlighted — with a running "2 of 3",
  wrapping past the last one; **Find All** lists every match in a panel below,
  where a click reveals it.

  <img src="docs/images/screenshot-search.png" width="800" alt="The Find dialog and its Find All list, with the selected match revealed in the source tree">

- **Find in Source** — right-click a result row to see where it came from.
  The row's key and value are matched against the source, and for array
  elements their position: one hit is revealed directly, several are listed
  with the best guess selected, and a computed value falls back to a text
  search.
- **Right-click row menus** — copy a node's path or its JSON to the
  clipboard, search from that scope, save just that node to a file, or
  expand a whole subtree at once (**Expand All**, up to 10,000 rows).
- **Right-click Cut, Copy and Paste** — every box you can type in (the
  query, the Source field, the paste area, the boxes of the Tools, a line
  of Diff being typed over) has a right-click menu of Cut, Copy, Paste and
  Select All; the Text views, the Tools' results and the error messages
  have Copy and Select All, and the lines of the Tools' lists copy
  themselves, or their path.
- **Save to file** — the whole source document, the whole result set, or a
  single node, independently.
- **Load however's convenient** — drag-and-drop (several files at once are
  offered to **Merge JSON**; a query file — `.jq`, `.jsonpath`, `.jmespath` or
  `.jsonptr` — goes in the query box instead), a **Source** field that takes a URL or a local
  path (type it or paste it, or browse with **…**), or pasting JSON straight
  into the text area.
- **Resizable query box that scrolls** — drag the query panel's bottom edge to
  make it any height; a long query scrolls inside it (the cursor stays in
  view) instead of taking over the window.
- **Pop-out panes** — the Query, Source and Results panes each have a small
  **⬈** icon in the top right corner of their header that opens the pane in a
  window of its own — a big query on a second monitor, or the results beside a
  full-height source. The main window gives the room to whatever is left. The
  **⬋** icon in that window, or just closing it, docks the pane back, and a
  **🗖** button in the toolbar (there while anything is out) brings every
  window back at once. The Source pane's window has a **Source** field of its
  own on top (with **…**, **Load** and **Clear**), so a document can be opened
  from there. Shortcuts and search work in each window.

  <img src="docs/images/screenshot-popout.png" width="800" alt="The Results pane popped out into a window of its own; the main window gives the Source pane the full width">

- **Four themes** — Dark, Dim, Soft and Light. The button at the right end of the toolbar
  goes from dark to light and back again.
- **Settings and a memory** — the ⚙ at the right end of the status bar opens a
  small window with the **limit on file sizes** that matters: from what size a
  file is memory-mapped and kept on disk instead of being loaded. Under
  *Advanced* are the others: how much the Tools window takes, how big a
  download or a copy may be, how much a query on a huge file may hold. Hover a
  name for what it does and its default, which is what the app has always used.
  The app also starts as you left it: the theme, whether autocomplete is on, the
  size of the window (maximized or not) and of its panes, whether the Tools
  are docked, and how the workspace and history panes are shown. All of it is in one small file,
  `~/.jsonquery/settings.json`. See
  [docs/settings.md](docs/settings.md).
- **On the web** — the 🌐 in the status bar, between the ⓘ and the ⚙, opens
  [jsonquery.dev](https://jsonquery.dev) in your web browser: this app's query
  engine in a browser tab, with nothing to install — jq, JSONPath, JMESPath and
  JSON Pointer queries, the five tools, and short lessons for each language.
  The ⓘ window links to the site too. The app never contacts the site by
  itself: the 🌐 only hands the address to your browser when you click it.
- **For AI assistants (MCP)** — the 🔌 at the right of the status bar starts a
  [Model Context Protocol](https://modelcontextprotocol.io) server, so that an
  AI assistant (Claude Code, Claude Desktop, VS Code, Cursor, QuickAI, Jinson…) can
  read and query what the app has open — or any JSON file, out of sight — and
  use the six Tools; if you allow it (Edit), it also shows you its queries in
  the window and saves in the workspace, asking you first before anything is
  deleted or replaced, unless you always allow it. Answers come a page at a
  time, of a size you set: small for a model that runs on your own computer.
  The server listens on this computer only, runs only once you start it, and by
  default may only look. See [AI assistants (MCP)](#ai-assistants-mcp) below,
  [MCP server](docs/mcp.md), and the 📖 tutorial's **AI assistants** tab.
- **Keyboard shortcuts** — `Ctrl+Enter` run/apply, `Ctrl+F` search,
  `Ctrl+S` save (both scoped to whichever panel you last clicked), `Ctrl+Up` and
  `Ctrl+Down` past queries in the query box (`Option` and the arrow on a Mac), `F1`
  tutorial.

## AI assistants (MCP)

Start JsonQuery's [MCP](https://modelcontextprotocol.io) server from the 🔌 in the status bar, and an
AI assistant can read and query what the app has open — documents of any size, a page at a time —
use the six Tools, and, if you allow it, put its query in the window for you to see.

**With [QuickAI](https://quickai.everybodyai.dev), on your own computer.** QuickAI runs the model on
your computer, so your documents stay on it. Here Qwen3.5-9B answers from the document open in
JsonQuery, through JsonQuery's tools, then puts its query in JsonQuery's query box and runs it:

<img src="docs/images/mcp-quickai-chat.png" width="800" alt="QuickAI, with Qwen3.5-9B running on this computer, answers from the document open in JsonQuery: 50 orders are open, 15,701.5 in all; then, asked to show them, it puts its jq query in JsonQuery's query box and runs it, and the JsonQuery window behind it shows the query and its 50 results">

To set it up:

1. In JsonQuery, click the 🔌 and **Start** the server (tick *Start it with JsonQuery* to have it
   start with the app; allow *Edit* if the assistant may put queries in the window).
2. Click the panel's **QuickAI** button: it copies the server's entry.
3. In QuickAI's **MCP servers**, choose *Paste the JSON of a server's instructions*, paste it, and
   **Add these**.

<img src="docs/images/mcp-quickai-config.png" width="800" alt="QuickAI's MCP servers: the entry that JsonQuery's QuickAI button copied, pasted under &quot;Paste the JSON of a server's instructions&quot;, before Add these">

Use Qwen3.5-9B-Q4_K_M or better (a bigger model, or one less quantized), with a context of 32K
tokens or more: the tools take about 7K tokens before the first question, and an answer up to 6K
more with the panel's *Answers* at 24 KB (choose 8 KB for a smaller context).

Claude Code, Claude Desktop, VS Code and others are added the same way, each with its button in
the panel: see [MCP server](docs/mcp.md), and the 📖 tutorial's **AI assistants** tab.

## Tools

The 🛠 icon in the toolbar opens the **Tools** window: six small utilities,
each on a tab of its own, laid out like the main window — a command row with
the tool's main button and its options, what goes in on the left, what came
out on the right, and a status bar that says what happened. JSON goes into a
box by pasting, by dropping a file on the window, with **Open file…**, or with
**Open document** (the one in the main window). A result can be copied, saved,
or opened in the main window as a document of its own, to query like any
other. `Ctrl+Enter` runs the tab's main button and **Cancel** stops a job. The
tools work in memory, so they are for documents that are not very large (what
a run is given may add up to 128 MB, which is a setting). Details in
[docs/tools.md](docs/tools.md).

The Tools can also be **docked** into the main window, so that the whole app is one
window: the **⚓** button at the right end of their row of tabs gives the main window
a row of tabs — **Json Query** first, which is the window as it has always been (the
source field, the query, Source and Results), then one tab for each tool — and what
the tab in front holds takes the window. The theme and the tutorial stay at the right
end of the row; the **🗗** at the bottom right, in the status bar beside the ⚙, undocks
the Tools into a window of their own again.
`Ctrl+Enter` and a file dropped on the window go to what is in front: a tool's tab runs
and takes the file in one of its boxes, **Json Query** runs the query and opens the file
as the document (several files go to Merge, whose tab comes to the front). Where the
Tools are is remembered.

<img src="docs/images/screenshot-tools-docked.png" width="800" alt="The Tools docked in the main window: the row of tabs with Json Query first and Create Schema last, and Diff JSON in front">

### Merge JSON

Combines several files into one document with a jq filter, the way `jq -s`
does: the files are read in the order listed and slurped into one array, which
is the filter's input, and `$files` holds their names. Drop the files on the
window (or several at once on the main window), or press **Add files…**; pick a
ready-made filter from **Merge as** — append arrays, append sorted and
de-duplicated, deep-merge objects, bundle by file name — or edit it into your
own, and press **Merge**. The result can be saved, or opened in the main
window.

<img src="docs/images/screenshot-tools-merge.png" width="800" alt="Merge JSON: three monthly order files appended into one array of ten orders">

**Deep-merge objects** lays each file over the one before it, key by key all the
way down: a later file wins a clash between plain values, a key that only one file
has is kept, and an array is replaced as a whole. Below, a `defaults.json`, a
`production.json` and a `local.json` become one configuration. A filter of your
own can merge differently — [docs/tools.md](docs/tools.md#how-the-filter-sees-the-files)
has one that joins the arrays too.

<img src="docs/images/screenshot-tools-merge-deep.png" width="800" alt="Merge JSON with Deep-merge objects: defaults.json, production.json and local.json laid over each other into one configuration, the nested keys merged, the later file's value winning, the array replaced">

### Format JSON

Pretty-prints with 2 or 4 spaces or a tab, minifies, sorts the keys at every
depth, and can write everything outside ASCII as `\uXXXX` escapes. Numbers come
out exactly as they went in, however many digits they have.

<img src="docs/images/screenshot-tools-format.png" width="800" alt="Format JSON: a minified document pretty-printed with its keys sorted">

### Diff JSON

Compares a Left and a Right document the way a file-comparison tool does.
**Side by side** shows both pretty-printed, line by line: what only Left has in
red, what only Right has in green, what changed in amber with the differing
characters picked out. The sides scroll together, the strip at the right edge
has a tick for every difference, ▲/▼ (`Alt+Up`, `Alt+Down`) step through them,
and **Differences only** folds what is the same. Its tab compares the two
documents by itself — **Compare** is for comparing again. **Changes** lists each
change with its JSON Pointer, and **Patch** is the RFC 6902 JSON Patch that turns
Left into Right — **Copy patch** or **Save patch…** it. Key order is not a
difference, numbers are compared by value with their exact digits, and arrays
are aligned by content, so an inserted element is one change rather than a
change to every element after it.

A key that an object has more than once is valid JSON, and its members are
compared one by one: the first with the first, the second with the second, and
one the other lacks is a red or a green line with a blank across. **Changes**
names a member after the first `/name#2`; **Patch** leaves those out, as a JSON
Pointer cannot say which of several members of a name it means, and says how many.

Each difference has two arrows between the sides, one over the other, at its first
line: press one and the document it points at takes what the other has there, as a
file-comparison tool's "copy to left/right" does; the comparison runs again and the
view stays where it was. Not the whole difference? Click a line to pick it
(`Ctrl` adds one, `Shift` picks a run, a drag runs over several, `Esc` lets go):
the arrows, **⏴** and **⏵** (`Alt+Left`, `Alt+Right`) and the right-click menu of a
line then move only the lines picked. Either side can also be edited in place:
double-click a line to put a caret in it — type, press `Enter`, and what you
typed (a value, a member, nothing to take the line out, several to put them in) is
in the document and compared again. A document that a move or an edit changed says
so, and the **Save…** over its column writes it to a file — either, or both.

<img src="docs/images/screenshot-tools-diff.png" width="800" alt="Diff JSON: two versions of a configuration side by side, with the added, removed and changed lines marked and two arrows one over the other between the sides at every difference">

### Patch JSON

Applies an RFC 6902 JSON Patch (a list of operations) or an RFC 7386 JSON Merge
Patch to a document. A patch is all or nothing, and an error names the
operation that failed.

<img src="docs/images/screenshot-tools-patch.png" width="800" alt="Patch JSON: six operations applied to a document, the result on the right">

### Validate Schema

Checks a document against a JSON Schema (drafts 4, 6, 7, 2019-09 and 2020-12,
read from `$schema`) and lists every problem with its pointer and what is
wrong; click one to find it in the document and the schema. For the document
that is open in the main window, **Show in main window** reveals a problem
there. Nothing is ever fetched: a `$ref` has to
point inside the schema.

<img src="docs/images/screenshot-tools-validate.png" width="800" alt="Validate Schema: a document checked against a schema, six problems listed with their pointers; the first one is picked, and the value that is wrong is highlighted in the document and the keyword that said so in the schema">

### Create Schema

Makes a JSON Schema of a document: the types of its values, the members of its
objects and which every one has, and what its strings are — a date, a uuid, an
email or IP address, a code of one shape (`ORD-2024-00017` →
`^ORD-[0-9]{4}-[0-9]{5}$`), a list with commas between — as a `format` and a
`pattern`. Objects keyed by ids or dates become maps, and `phone1`, `phone2` one
pattern. The patterns found are listed under the schema; the schema is checked
against the document, and **Use in Validate** checks it there. Click a pattern to
see where it is in the document and the schema, and to change it, make it a plain
string, or restore it; click an enum to leave values out, add others, or make it a
plain string — or edit the schema's text itself.

<img src="docs/images/screenshot-tools-create.png" width="800" alt="Create Schema: a list of orders and the schema made of it, with a pattern for the order ids, a date-time, a uuid, an email and an IPv4 address among the patterns and enums listed under it; the ids' pattern is open under the list, and highlighted in the schema and, at its first place, in the document">

## Known limitations

- **A few jq programs run differently** — jq is run by
  [jaq](https://github.com/01mf02/jaq), a re-implementation of it: some builtins
  and forms of syntax are missing, and some results differ from jq 1.8's.
  [Known issues](docs/known-issues.md) lists them, each with an example and, where
  there is one, a way round; the ⓘ window has the same list under **Known
  issues**, and opens wider to show it.
- **Drag-and-drop doesn't work on native Wayland** — the
  app is built with version 0.30 of
  [`winit`](https://github.com/rust-windowing/winit) (`eframe`'s windowing
  library), which takes dropped files only on Windows, macOS and X11. `winit`
  has since added it for Wayland
  ([rust-windowing/winit#1881](https://github.com/rust-windowing/winit/issues/1881)),
  but not in a 0.30 release yet, so the app can't use it so far.
  The **Source** field (and its **…** file picker), the Tools window's **Add
  files…** and **Open file…** buttons and pasting all work fine everywhere.
  Workaround: run under XWayland instead, one click away once it is set up;
  see [Dropping files on a Wayland desktop](#dropping-files-on-a-wayland-desktop).
- **Pop-out windows open wherever the compositor puts them on native
  Wayland** — `winit` can neither set nor read a window's position there, so
  a popped-out pane can't open over the spot it left or reopen where you
  moved it. (Windows, macOS and X11 can; only X11 has been tried — the
  XWayland entry above gets you there on a Wayland desktop.)
- **A file of 256 MiB or more is not parsed but kept on disk and read as you look
  at it** (that size is a setting; memory-mapped, and indexed once when it opens; a
  download and the result of a Merge that big are kept in a temporary file the same
  way), so that a gigabyte of
  JSON takes megabytes, not the twelve to seventeen times its size that a parsed
  tree does. Long lists are shown in runs of a thousand; jq queries read the file
  as they go, so `.[] | select(…) | .name`, `map(…)`, `length`, `.[1234567]`,
  `first(…)`, `..`, `sort_by(…)`, `group_by(…)` and `min_by(…)` work on any size
  (a sort takes some memory for the keys, about the size of the file at the most),
  but a program that needs the whole of a list as a value (`add` on the document,
  `to_entries`, `flatten`) says so instead of running. JSONPath and JMESPath
  work the same way (`$[?(@.qty > 48)].id`, ``[?qty > `48`].id``), apart from
  functions that need a whole big list (`sort_by`, `max`). Format in the Tools
  window writes such a file indented or minified without holding it; the rest of
  the Tools window, and Copy of more than 64 MiB (a setting too), don't work on one, and the file
  should stay as it is while it is open (if another program
  cuts it short, the app says so and refuses to answer from what is gone, rather
  than closing). See
  [Scaling beyond in-memory](docs/architecture.md#scaling-beyond-in-memory).

## Getting started

### Homebrew (macOS, Linux)

```sh
brew tap nujufas/jsonquery-gui
brew install jsonquery-gui
```

It has builds for Apple silicon and Intel Macs, and for x86-64 and ARM Linux; start it with
`jsonquery_gui`. If Homebrew refuses the formula as an untrusted tap, run
`brew trust nujufas/jsonquery-gui` first.

### Snap (Linux)

```sh
sudo snap install jsonquery-gui
```

Also available on the [Snap Store](https://snapcraft.io/jsonquery-gui), for
both x86-64 (amd64) and ARM (arm64) machines. The snap is sandboxed: it reads
files in your home folder directly. For files on an external drive or under
`/mnt`, run `sudo snap connect jsonquery-gui:removable-media` once (the **…**
file picker works for any file without it). To drop files on its window under
Wayland, see [Dropping files on a Wayland desktop](#dropping-files-on-a-wayland-desktop).

### Scoop (Windows)

```pwsh
scoop bucket add jsonquery-gui https://github.com/nujufas/scoop-jsonquery-gui
scoop install jsonquery-gui/jsonquery-gui
```

This installs the release's Windows zip with a Start-menu shortcut and a
`jsonquery-gui` command; `scoop update jsonquery-gui` follows new releases. The
executable is not code-signed, so Windows SmartScreen may warn the first time
it runs.

### Download a build

Prebuilt Linux, Windows and macOS binaries are attached to each
[GitHub Release](https://github.com/nujufas/jsonquery_gui/releases). Those for
macOS (Apple silicon and Intel) are not signed by Apple, so macOS stops them the
first time: in the folder you unpacked, run
`xattr -d com.apple.quarantine jsonquery_gui jsonquery-mcp` once.
([Homebrew](#homebrew-macos-linux) needs no such step.) An AUR
package (`jsonquery-gui-bin`) is also available for Arch-based distros. To
build the app yourself, see [Build from source](#build-from-source) below.

The AppImage is desktop-pinnable out of the box: it self-registers a
`.desktop` entry and icon on first launch (no `appimaged`/AppImageLauncher
required), so right-click → Pin works from the taskbar/dock immediately. It
embeds the static type 2 runtime (no libfuse2 needed to start it), carries
fallback copies of the xkbcommon libraries for systems that lack them, and
embeds update information, so AppImageUpdate (or a launcher built on it) can
fetch newer releases. On a Wayland desktop it also adds a **jsonquery (X11)**
entry, for dropping files on the window (see
[Dropping files on a Wayland desktop](#dropping-files-on-a-wayland-desktop)).

### Without the MCP server

Every build has the [MCP server](docs/mcp.md) for AI assistants, which runs only once you start it.
For a computer where no assistant should be able to reach the app, build it without the server (see
[Building](#building)).

### Dropping files on a Wayland desktop

Most current Linux desktops (Ubuntu, Fedora and others) run Wayland, where
jsonquery can't take a file dropped on its window (see
[Known limitations](#known-limitations)). Everything else works. To be able to
drop files, start jsonquery under X11 instead (XWayland, which the desktop
provides on request). Which one you have:

```sh
echo $XDG_SESSION_TYPE    # wayland: read on. x11: nothing to do
```

What you need is a **jsonquery (X11)** entry in your application menu, next to
the regular **jsonquery**: click that one, and drop files on its window.

- **AppImage:** nothing to do. On a Wayland desktop the AppImage adds that entry
  by itself the first time you start it, and again if you move it or replace it
  with a newer one. (AppImages made before this was added don't: use the script
  below.) To get rid of it, delete
  `~/.local/share/applications/jsonquery-gui-x11.desktop`; it stays gone until
  you move or replace the AppImage.
- **Everything else** (the tar.gz, the snap, the Arch package, an older
  AppImage): [`scripts/jsonquery-x11.sh`](scripts/jsonquery-x11.sh) adds the
  entry (and, if you ask, a shortcut on the Desktop) with one command. The
  tar.gz has the script inside. For the others, the program carries it: when it
  is running on native Wayland, a **⚠** appears at the bottom right, beside the
  **⚙**. Click it, then **Download jsonquery-x11.sh**, and choose where to save
  it; the popup then shows the command to run, with a **Copy command** button.
  Or download it yourself:

```sh
curl -fLO https://raw.githubusercontent.com/nujufas/jsonquery_gui/master/scripts/jsonquery-x11.sh
bash jsonquery-x11.sh              # add "jsonquery (X11)" to the application menu
bash jsonquery-x11.sh --desktop    # ... and put a shortcut on the Desktop too
```

Then press the Super key, type `jsonquery`, click **jsonquery (X11)**, and drop
files on its window.

- The script finds jsonquery by itself: the program next to it, the snap, or
  the Arch package. If you keep an AppImage somewhere, name it (make it
  executable first with `chmod +x`):
  `bash jsonquery-x11.sh ~/Apps/jsonquery_gui-0.5.3-x86_64.AppImage`
- **Moved or updated the program?** Run the script again; it rewrites the
  entry.
- `bash jsonquery-x11.sh run` starts jsonquery under X11 once, without adding
  anything; `remove` takes the entry and the shortcut away; `check` says what
  it found. On a desktop that is not Wayland the script does nothing.
- With no script at all, the same thing from a terminal: `env -u
  WAYLAND_DISPLAY -u WAYLAND_SOCKET jsonquery_gui` (for an AppImage, its file
  instead; the snap's program is `/snap/bin/jsonquery-gui`; from source,
  `env -u WAYLAND_DISPLAY -u WAYLAND_SOCKET cargo run --release -p jsonquery_gui`).
- It needs XWayland. If the script says `DISPLAY` is not set, your desktop has
  it switched off: look for an XWayland or "X11 apps" setting, then log in
  again.

### Build from source

Requires a [Rust toolchain](https://rustup.rs/) (stable).

```sh
git clone https://github.com/nujufas/jsonquery_gui.git
cd jsonquery_gui
cargo run --release -p jsonquery_gui
```

## Usage

1. Get JSON in: drag a file onto the window, type or paste a URL or file path
   into the **Source** field and press **Load** (**…** browses for a file), or
   paste JSON into the text area.
2. Pick a query engine (or leave it on auto-detect) and write a query, e.g.
   `.users[] | select(.active) | {name, roles}` for jq, `/users/0` for
   Pointer, `$.users[*].name` for JSONPath, or `users[?active].name` for
   JMESPath. New to one of them? The 📖 tutorial has short lessons for all
   four, and the 💡 autocomplete knows the document's keys.
3. Press **Run** (or `Ctrl+Enter`), or turn on **Auto-run** (⚡). Results stream into the right-hand
   panel — toggle it between **Tree** and **Text**, search it, pop it out
   into its own window, or save it.
4. To merge, format, diff, patch or validate documents instead, open the 🛠
   [Tools](#tools) window.

From a terminal, the app opens what it is given, runs a query on it, or fills a tool
and runs it ([Command line](docs/command-line.md); `jsonquery_gui --help`):

```sh
jsonquery_gui data.json --query ".items[] | .name"
curl -s https://api.github.com/repos/jqlang/jq | jsonquery_gui -
jsonquery_gui --diff old.json new.json
jsonquery_gui --validate order.json order.schema.json
```

## Building

Native release build for the current platform, with `jsonquery-mcp` beside the app (the
[MCP server](docs/mcp.md)'s program, for an assistant that starts its servers itself):

```sh
cargo build --release -p jsonquery_gui -p jsonquery-mcp
# binaries at target/release/jsonquery_gui and target/release/jsonquery-mcp
```

Without the MCP server:

```sh
cargo build --release -p jsonquery_gui --no-default-features
```

## Development

```sh
cargo test --workspace     # unit tests: parsing and tree logic, the query engines and tools, headless window tests
cargo test -p jsonquery_gui --no-default-features    # the app's tests again, without the MCP server
cargo clippy --workspace --all-targets
```

The workspace is split into four crates so the non-GUI logic can be tested
without pulling in a GUI toolkit:

- **`crates/core`** — file ingest (parse, or mmap + index for a file of 256 MiB or more) and the virtualized-tree data layer.
- **`crates/query`** — the four query engines, dispatched through a shared
  `QueryEngine` trait, plus the merge, format, diff, patch and schema logic
  behind the Tools window.
- **`crates/mcp`** — the MCP server: the protocol, its HTTP server on the
  loopback address, the tools and their answers, and `jsonquery-mcp`; the app
  plugs into it through its cargo feature `mcp`, a default one.
- **`crates/app`** — the eframe/egui application itself.
- **`third_party/jaq-json`** — jaq-json 2.0.3 with a few changes, so that an assignment
  makes the place it writes to (`null | .a.b = 1`), as jq's does. It is not part of the
  workspace, and `cargo test --workspace` leaves it alone; its
  [JSONQUERY.md](third_party/jaq-json/JSONQUERY.md) lists the changes and how to test them.
- **`third_party/sctk-adwaita`** — sctk-adwaita 0.10.1, which draws the title bar on a Wayland
  desktop such as GNOME's, with a change that lets the app choose its colours. It is not part of
  the workspace either; see its [JSONQUERY.md](third_party/sctk-adwaita/JSONQUERY.md).

### GUI tests: jsonquery_test

The end-to-end tests live in their own repository,
[**jsonquery_test**](https://github.com/nujufas/jsonquery_test): a
[Robot Framework](https://robotframework.org) suite that starts the real
application on a virtual display of its own and drives it the way a person
would. Its README says what it covers and how to run it; clone it beside this
checkout (it finds the app as `../jsonquery_gui`, or wherever `JQ_APP_DIR`
points) and start with `./run.sh`.

The CI workflow ([`ci.yml`](.github/workflows/ci.yml)) runs fmt, clippy, the
unit tests and a release build on Linux, Windows and macOS for every push and
pull request. The GUI suite runs on Linux from the Actions tab (**Run
workflow**, optionally just one suite) and every Monday; its report is kept as
the `gui-test-results` artifact.

## Architecture

The design — pipeline, concurrency model, crate layout — is written up in
[`docs/`](docs/index.md):

- [`docs/index.md`](docs/index.md) — problem statement, goals, high-level shape.
- [`docs/architecture.md`](docs/architecture.md) — the full system design.
- [`docs/query-engines.md`](docs/query-engines.md) — the query-dialect landscape and why these four were picked.
- [`docs/tools.md`](docs/tools.md) — the Tools window, tool by tool.

## License

[MIT](LICENSE). The app has no accounts, telemetry, crash reporting or update
checks of its own — see [PRIVACY.md](PRIVACY.md).

Built with the help of [Claude](https://claude.com) — see
[`docs/`](docs/index.md) for the architecture docs behind it.

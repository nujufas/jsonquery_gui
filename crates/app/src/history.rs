//! What the user has opened and run: the files and web addresses that loaded, and the
//! queries and the tools that ran, the newest first (`history_pane.rs` shows them, and Ctrl+Up and
//! Ctrl+Down in the query box step through the queries).
//!
//! It is held in memory and gone when the app closes, unless the user asks for it to be
//! kept ([`History::set_keep`]): then it is also in a file, `history.json`, beside the
//! settings. A web address that has a password or parameters (`?…`), which are where keys
//! are, is never written to it. Turning the keeping off deletes the file.
//!
//! It takes no more than the user lets it ([`History::set_limit`]): neither the file nor
//! what is in memory. The oldest go first.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use jsonquery_query::Kind as Engine;
use serde_json::{json, Map, Value};

use crate::tools::past::PastRun;
use crate::workspace::ItemKind;

/// The name of the file, in the folder of the settings.
const FILE: &str = "history.json";

/// How many are remembered at most of the queries, of the files and web addresses, and of
/// the tools that ran, whatever they take: a list that is of use, and quick to go through.
pub const MOST_OF_EACH: usize = 5_000;

/// One entry takes no more than this part of what the history may take, or it would push
/// everything else out.
const SHARE_OF_ONE: u64 = 4;

/// What the file has around the entries, at most, and between two of them.
const AROUND: u64 = 64;
const BETWEEN: u64 = 2;

/// Something that was opened or run, which is remembered once however often it was.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum What {
    Query {
        engine: Engine,
        text: String,
    },
    File(PathBuf),
    Url(String),
    /// A tool, with what it ran on.
    Tool(PastRun),
}

impl What {
    /// The sort of item of the workspace it would be: the tag and the places to put it
    /// down on are that one's. A run of a tool is none.
    pub fn kind(&self) -> Option<ItemKind> {
        match self {
            What::Query { engine, .. } => Some(ItemKind::Query(*engine)),
            What::File(_) => Some(ItemKind::Document),
            What::Url(_) => Some(ItemKind::Url),
            What::Tool(_) => None,
        }
    }

    pub fn is_query(&self) -> bool {
        matches!(self, What::Query { .. })
    }

    /// All of it, as text: the query, the path or the address; of a tool, what it ran on,
    /// with no more than `most` bytes of each text.
    pub fn text(&self, most: usize) -> String {
        match self {
            What::Query { text, .. } => text.clone(),
            What::File(path) => path.display().to_string(),
            What::Url(url) => url.clone(),
            What::Tool(run) => run.text(most),
        }
    }

    /// The files it is about.
    pub fn files(&self) -> Vec<&Path> {
        match self {
            What::File(path) => vec![path],
            What::Tool(run) => run.files().collect(),
            What::Query { .. } | What::Url(_) => Vec::new(),
        }
    }

    /// What a row calls it: a query on one line, a file's name, an address.
    pub fn title(&self) -> String {
        match self {
            // (Only the start of it: a row shows no more.)
            What::Query { text, .. } => {
                let start: String = text.chars().take(400).collect();
                start.split_whitespace().collect::<Vec<_>>().join(" ")
            }
            What::File(path) => path.file_name().map_or_else(
                || path.display().to_string(),
                |name| name.to_string_lossy().into_owned(),
            ),
            What::Url(url) => url.clone(),
            What::Tool(run) => run.title(),
        }
    }

    /// Whether it may be written to the file.
    fn may_be_kept(&self) -> bool {
        match self {
            What::Query { .. } => true,
            What::File(path) => path.to_str().is_some(),
            What::Url(url) => !may_hold_a_secret(url),
            What::Tool(run) => run.files().all(|path| path.to_str().is_some()),
        }
    }
}

/// Whether a web address has a part where a key or a password is put: a user before the
/// host, or anything after a `?` or a `#`.
fn may_hold_a_secret(url: &str) -> bool {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let host = rest.split(['/', '\\']).next().unwrap_or_default();
    host.contains('@') || url.contains(['?', '#'])
}

/// The host of a web address, without the user that may be before it.
pub fn host_of(url: &str) -> Option<String> {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let host = rest.split(['/', '\\', '?', '#']).next()?;
    let host = host.rsplit('@').next()?;
    (!host.is_empty()).then(|| host.to_owned())
}

/// What a query ran on, in a word: a file's name or the host of a web address.
pub fn short_name(source: &What) -> Option<String> {
    match source {
        What::File(_) => Some(source.title()),
        What::Url(url) => host_of(url),
        What::Query { .. } | What::Tool(_) => None,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub what: What,
    /// What a query ran on, the last time ([`short_name`]).
    pub on: Option<String>,
    /// When, in milliseconds since 1970.
    pub at: u64,
    /// How much of the file it takes, in bytes.
    size: u64,
}

impl Entry {
    fn new(what: What, on: Option<String>, at: u64) -> Self {
        let mut entry = Self {
            what,
            on,
            at,
            size: 0,
        };
        entry.size = entry.to_json().to_string().len() as u64 + BETWEEN;
        entry
    }

    fn to_json(&self) -> Value {
        match &self.what {
            What::Query { engine, text } => {
                let mut entry =
                    json!({"query": text, "engine": engine_name(*engine), "at": self.at});
                if let Some(on) = &self.on {
                    entry["on"] = Value::from(on.as_str());
                }
                entry
            }
            What::File(path) => json!({"file": path.to_str(), "at": self.at}),
            What::Url(url) => json!({"url": url, "at": self.at}),
            What::Tool(run) => {
                let mut entry = Map::new();
                run.write(&mut entry);
                entry.insert("at".to_owned(), Value::from(self.at));
                Value::Object(entry)
            }
        }
    }

    fn read(value: &Value) -> Option<Self> {
        let text = |name: &str| value.get(name).and_then(Value::as_str);
        let what = if let Some(query) = text("query") {
            What::Query {
                engine: engine_named(text("engine")?)?,
                text: query.to_owned(),
            }
        } else if let Some(path) = text("file") {
            What::File(PathBuf::from(path))
        } else if value.get("tool").is_some() {
            What::Tool(PastRun::read(value)?)
        } else {
            What::Url(text("url")?.to_owned())
        };
        let at = value.get("at")?.as_u64()?;
        Some(Self::new(what, text("on").map(str::to_owned), at))
    }
}

/// What the file calls each language.
fn engine_name(engine: Engine) -> &'static str {
    match engine {
        Engine::Jq => "jq",
        Engine::JsonPointer => "pointer",
        Engine::JsonPath => "jsonpath",
        Engine::JmesPath => "jmespath",
    }
}

fn engine_named(name: &str) -> Option<Engine> {
    Engine::ALL
        .into_iter()
        .find(|engine| engine_name(*engine) == name)
}

/// The query box while it is stepped through the queries.
#[derive(Debug)]
struct Walk {
    /// Which query the box shows, counted from the newest.
    at: usize,
    /// The newest one that is stepped to: the one before it is what was in the box.
    first: usize,
    /// The text the box was given. If it has another, it was typed in since, and the
    /// walk is over.
    shown: String,
    /// What was in the box, and the language that was chosen for it.
    draft: (String, Option<Engine>),
}

/// What the query box is given: a text, and the language that is chosen for it (none for
/// the one its text says).
pub type InBox = (String, Option<Engine>);

/// Tells a file from one that took its place, or that was written to.
#[derive(Debug, PartialEq, Eq)]
struct Stamp {
    changed: SystemTime,
    size: u64,
    /// The file's own number, which one that takes its place does not have.
    number: u64,
}

impl Stamp {
    fn of(path: &Path) -> Option<Self> {
        let file = std::fs::metadata(path).ok()?;
        Some(Self {
            changed: file.modified().ok()?,
            size: file.len(),
            #[cfg(unix)]
            number: std::os::unix::fs::MetadataExt::ino(&file),
            #[cfg(not(unix))]
            number: 0,
        })
    }
}

#[derive(Debug)]
pub struct History {
    /// The newest first.
    entries: Vec<Entry>,
    /// The file, if there is a folder for it.
    path: Option<PathBuf>,
    keep: bool,
    /// The file had what is here when it was last read or written: what it has not any
    /// more, another window of the app took out.
    synced: bool,
    /// The file as it was then. While it is still that, there is nothing to read.
    stamp: Option<Stamp>,
    /// The most it may take, in bytes.
    limit: u64,
    /// Counts the changes, for who has to look at the entries again.
    revision: u64,
    walk: Option<Walk>,
    /// Why the file could not be written or deleted, the last time.
    error: Option<String>,
}

impl Default for History {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            path: None,
            keep: false,
            synced: false,
            stamp: None,
            limit: crate::settings::DEFAULT_HISTORY_BYTES,
            revision: 0,
            walk: None,
            error: None,
        }
    }
}

impl History {
    /// A history in `folder` (the settings'), read from its file there if it is kept, and
    /// that takes no more than `limit` bytes.
    pub fn new(folder: Option<&Path>, keep: bool, limit: u64) -> Self {
        let mut history = Self {
            path: folder.map(|folder| folder.join(FILE)),
            keep,
            limit,
            ..Self::default()
        };
        // One that is bigger than it may be (the settings were changed by hand) is not
        // left so.
        if keep && history.take_in_file() {
            history.write_file();
        }
        history
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// What it takes, in bytes: the file, if it is kept, and otherwise what the file would.
    pub fn size(&self) -> u64 {
        let entries: u64 = self.entries.iter().map(|entry| entry.size).sum();
        if entries == 0 {
            0
        } else {
            entries + AROUND
        }
    }

    /// The most it may take ([`Self::set_limit`]).
    pub fn limit(&self) -> u64 {
        self.limit
    }

    /// Another number once anything in it has changed.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn is_kept(&self) -> bool {
        self.keep
    }

    /// The file it is kept in, or would be.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// `what` was opened, or ran (on what `on` says): it is the newest.
    pub fn add(&mut self, what: What, on: Option<String>) {
        if matches!(&what, What::Query { text, .. } if text.trim().is_empty()) {
            return;
        }
        // One that takes too much is there without its text, if it is more than that.
        let most = self.limit / SHARE_OF_ONE;
        let mut entry = Entry::new(what, on, now());
        if entry.size > most {
            let What::Tool(run) = entry.what else { return };
            entry = Entry::new(What::Tool(run.without_text()), None, entry.at);
            if entry.size > most {
                return;
            }
        }
        self.walk = None;
        self.change(|entries| {
            entries.retain(|known| known.what != entry.what);
            // A clock that was put back doesn't put it below what is older.
            entry.at = entry
                .at
                .max(entries.first().map_or(0, |newest| newest.at + 1));
            entries.insert(0, entry);
        });
    }

    pub fn remove(&mut self, what: &What) {
        self.walk = None;
        self.change(|entries| entries.retain(|entry| entry.what != *what));
    }

    /// Forget all of it, and delete the file.
    pub fn clear(&mut self) {
        self.walk = None;
        self.revision += 1;
        self.entries.clear();
        self.delete_file();
    }

    /// Keep it for the next time the app is started, or no longer: then the file is
    /// deleted, and what is in memory stays until the app closes.
    pub fn set_keep(&mut self, keep: bool) {
        if keep == self.keep {
            return;
        }
        self.keep = keep;
        if keep {
            self.change(|_| {});
        } else {
            self.delete_file();
        }
    }

    /// It may take `limit` bytes from now on: what is too much goes.
    pub fn set_limit(&mut self, limit: u64) {
        if limit != self.limit {
            self.limit = limit;
            self.change(|_| {});
        }
    }

    /// Change the entries, in the file too if they are kept. Another window of the app
    /// may have written to it since: what it added or took out is, first, here too.
    fn change(&mut self, change: impl FnOnce(&mut Vec<Entry>)) {
        if self.keep {
            self.take_in_file();
        }
        change(&mut self.entries);
        self.trim();
        self.revision += 1;
        if self.keep {
            self.write_file();
        }
    }

    /// Leave out the oldest of what there is too much of. Whether there was any.
    fn trim(&mut self) -> bool {
        let before = self.entries.len();
        let (mut queries, mut sources, mut runs) = (0, 0, 0);
        let (mut size, mut full) = (AROUND, false);
        let limit = self.limit;
        self.entries.retain(|entry| {
            let count = match entry.what {
                What::Query { .. } => &mut queries,
                What::File(_) | What::Url(_) => &mut sources,
                What::Tool(_) => &mut runs,
            };
            *count += 1;
            if *count > MOST_OF_EACH || full {
                return false;
            }
            size += entry.size;
            full = size > limit;
            !full
        });
        self.entries.len() != before
    }

    /// Whether the file had more than there may be.
    fn take_in_file(&mut self) -> bool {
        let Some(path) = &self.path else { return false };
        let stamp = Stamp::of(path);
        if self.synced && stamp.is_some() && stamp == self.stamp {
            return false;
        }
        let read = match std::fs::read_to_string(path) {
            // One that is not what the app writes is written over.
            Ok(text) => serde_json::from_str::<Value>(&text).unwrap_or_default(),
            // Cleared by another window, if it was there.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({"entries": []}),
            Err(_) => return false,
        };
        let Some(read) = read["entries"].as_array() else {
            return false;
        };
        if self.synced {
            self.entries.retain(|entry| !entry.what.may_be_kept());
        }
        // (The file has nothing twice: what it has is compared only with what was here.)
        let here = self.entries.len();
        for entry in read {
            let Some(entry) = Entry::read(entry) else {
                continue;
            };
            let known = self.entries[..here]
                .iter_mut()
                .find(|known| known.what == entry.what);
            match known {
                Some(known) if known.at >= entry.at => {}
                Some(known) => *known = entry,
                None => self.entries.push(entry),
            }
        }
        self.entries
            .sort_by_key(|entry| std::cmp::Reverse(entry.at));
        self.synced = true;
        self.stamp = stamp;
        self.revision += 1;
        self.trim()
    }

    fn write_file(&mut self) {
        self.error = None;
        let Some(path) = &self.path else { return };
        // An entry to a line.
        let mut text = String::from("{\"version\": 1, \"entries\": [");
        let kept = self.entries.iter().filter(|e| e.what.may_be_kept());
        for (i, entry) in kept.enumerate() {
            text.push_str(if i == 0 { "\n" } else { ",\n" });
            text.push_str(&entry.to_json().to_string());
        }
        text.push_str("\n]}\n");
        let written = write_private(path, &text);
        self.synced = written.is_ok();
        self.stamp = Stamp::of(path);
        if let Err(e) = written {
            self.error = Some(format!("Could not save to {}: {e}", path.display()));
        }
    }

    fn delete_file(&mut self) {
        self.error = None;
        self.synced = false;
        let Some(path) = &self.path else { return };
        match std::fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                self.error = Some(format!("Could not delete {}: {e}", path.display()));
            }
            _ => {}
        }
    }

    /// The queries, the newest first.
    fn queries(&self) -> impl Iterator<Item = (Engine, &str)> {
        self.entries.iter().filter_map(|entry| match &entry.what {
            What::Query { engine, text } => Some((*engine, text.as_str())),
            _ => None,
        })
    }

    /// The query box, with `text` in it, is being stepped through the queries, or was given
    /// this one from the list.
    pub fn is_walking(&self, text: &str) -> bool {
        self.walk.as_ref().is_some_and(|walk| walk.shown == text)
    }

    /// Step the query box, which has `text` in it with `chosen` as its language, to the
    /// query before (`older`) or after the one it shows. What it is to have; none if there
    /// is no further to go. After the newest comes what was in the box before.
    pub fn step(&mut self, older: bool, text: &str, chosen: Option<Engine>) -> Option<InBox> {
        if self.walk.as_ref().is_some_and(|walk| walk.shown != text) {
            self.walk = None;
        }
        let at = match (&self.walk, older) {
            (None, false) => return None,
            // The box still has the newest one: the one before is what is asked for.
            (None, true) => usize::from(self.queries().next().is_some_and(|(_, q)| q == text)),
            (Some(walk), true) => walk.at + 1,
            (Some(walk), false) if walk.at == walk.first => {
                return self.walk.take().map(|walk| walk.draft);
            }
            (Some(walk), false) => walk.at - 1,
        };
        self.show(at, at, text, chosen)
    }

    /// The query `what` is put in the box from the list: what was in it is a step (or
    /// more) after it.
    pub fn open(&mut self, what: &What, text: &str, chosen: Option<Engine>) -> Option<InBox> {
        if self.walk.as_ref().is_some_and(|walk| walk.shown != text) {
            self.walk = None;
        }
        let at = self
            .entries
            .iter()
            .filter(|entry| entry.what.is_query())
            .position(|entry| entry.what == *what)?;
        self.show(at, 0, text, chosen)
    }

    /// Walk to the query `at`; `first` is the newest one of a walk that begins here.
    fn show(
        &mut self,
        at: usize,
        first: usize,
        text: &str,
        chosen: Option<Engine>,
    ) -> Option<InBox> {
        let (engine, query) = self.queries().nth(at).map(|(e, q)| (e, q.to_owned()))?;
        let (first, draft) = match self.walk.take() {
            Some(walk) => (walk.first.min(at), walk.draft),
            None => (first, (text.to_owned(), chosen)),
        };
        // The choice of language is left alone where it gives the query's.
        let chosen = match draft.1 {
            Some(own) if own == engine => Some(own),
            None if Engine::detect(&query) == engine => None,
            _ => Some(engine),
        };
        self.walk = Some(Walk {
            at,
            first,
            shown: query.clone(),
            draft,
        });
        Some((query, chosen))
    }
}

/// The time, in milliseconds since 1970.
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
}

/// How long ago `at` was, in a few letters.
pub fn ago(at: u64, now: u64) -> String {
    let minutes = now.saturating_sub(at) / 60_000;
    match minutes {
        0 => "just now".to_owned(),
        1..=59 => format!("{minutes} min ago"),
        60..=1439 => format!("{} h ago", minutes / 60),
        1440..=2879 => "1 day ago".to_owned(),
        _ => format!("{} days ago", minutes / 1440),
    }
}

/// Write `text` to `path`, readable by the user only where the system has file modes, in
/// one step: to a file beside it that then takes its place.
fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let beside = path.with_extension("json.tmp");
    // One that was left behind may have another mode.
    let _ = std::fs::remove_file(&beside);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let written = options
        .open(&beside)
        .and_then(|mut file| file.write_all(text.as_bytes()))
        .and_then(|()| std::fs::rename(&beside, path));
    written.inspect_err(|_| {
        let _ = std::fs::remove_file(&beside);
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scratch_dir::ScratchDir;
    use crate::tools::past::PastInput;
    use crate::tools::PageSetting;
    use std::sync::Arc;

    const KB: u64 = 1024;
    const MB: u64 = 1024 * KB;

    fn jq(text: &str) -> What {
        What::Query {
            engine: Engine::Jq,
            text: text.to_owned(),
        }
    }

    fn titles(history: &History) -> Vec<String> {
        history.entries().iter().map(|e| e.what.title()).collect()
    }

    fn with(queries: &[&str]) -> History {
        let mut history = History::default();
        for query in queries {
            history.add(jq(query), None);
        }
        history
    }

    #[test]
    fn the_newest_is_first_and_nothing_is_there_twice() {
        let mut history = with(&[".a", ".b", ".a", "  \n"]);
        assert_eq!(titles(&history), [".a", ".b"]);
        // The same text in another language is another query.
        history.add(
            What::Query {
                engine: Engine::JmesPath,
                text: ".a".to_owned(),
            },
            None,
        );
        assert_eq!(titles(&history), [".a", ".a", ".b"]);
        assert!(history.entries().windows(2).all(|w| w[0].at > w[1].at));
    }

    /// A comparison of a file with a text.
    fn diff(path: &str, text: &str) -> What {
        What::Tool(PastRun {
            setting: PageSetting::Diff,
            inputs: vec![
                PastInput::File(path.into()),
                PastInput::Text(Arc::from(text)),
            ],
        })
    }

    #[test]
    fn there_are_so_many_of_each_and_no_more() {
        let mut history = History::default();
        history.add(What::File("/first.json".into()), None);
        history.add(diff("/a.json", "[]"), None);
        // (As one change: adding them one by one takes the test a while.)
        history.change(|entries| {
            for i in 0..MOST_OF_EACH + 5 {
                entries.insert(0, Entry::new(jq(&format!(".q{i}")), None, now()));
            }
        });
        assert_eq!(history.entries().len(), MOST_OF_EACH + 2);
        assert_eq!(titles(&history).last().unwrap(), "first.json");
        assert_eq!(titles(&history)[0], format!(".q{}", MOST_OF_EACH + 4));
    }

    #[test]
    fn it_takes_no_more_than_it_may_and_the_oldest_go_first() {
        let dir = ScratchDir::new("history", "limit");
        let size = || std::fs::metadata(dir.join(FILE)).unwrap().len();
        let mut history = History::new(Some(&dir), true, 8 * KB);
        assert_eq!(history.size(), 0);
        for i in 0..40 {
            history.add(jq(&format!(".q{i} | \"{}\"", "é".repeat(200))), None);
            assert!(size() <= 8 * KB && history.size() <= 8 * KB, "{}", size());
            // What it says it takes is what the file takes.
            assert!(history.size().abs_diff(size()) < AROUND);
        }
        let kept = history.entries().len();
        assert!((14..20).contains(&kept), "{kept}");
        assert!(titles(&history)[0].starts_with(".q39 "));
        assert!(titles(&history)[kept - 1].starts_with(&format!(".q{} ", 40 - kept)));

        // Less of it from now on, in the file too; and more brings nothing back.
        history.set_limit(4 * KB);
        assert!(size() <= 4 * KB, "{}", size());
        let fewer = history.entries().len();
        assert!(fewer < kept);
        history.set_limit(MB);
        assert_eq!(history.entries().len(), fewer);
        // The limit was made lower while the app was closed.
        let next = History::new(Some(&dir), true, 2 * KB);
        assert!(next.entries().len() < fewer);
        assert!(size() <= 2 * KB, "{}", size());
    }

    #[test]
    fn what_is_not_kept_in_a_file_has_the_same_limit() {
        let mut history = History::new(None, false, 8 * KB);
        for i in 0..40 {
            history.add(diff(&format!("/{i}"), &"x".repeat(500)), None);
        }
        assert!(history.size() <= 8 * KB);
        assert!(titles(&history)[0].starts_with("39 vs "));
    }

    #[test]
    fn one_that_takes_too_much_does_not_push_the_others_out() {
        let mut history = History::new(None, false, 8 * KB);
        history.add(jq(".a"), None);
        history.add(diff("/b.json", &"x".repeat(3000)), None);
        assert_eq!(titles(&history), ["b.json vs Typed text, 2.9 KB", ".a"]);
        // A query without its text is nothing.
        history.add(jq(&".x".repeat(3000)), None);
        assert_eq!(history.entries().len(), 2);
    }

    #[test]
    fn a_tool_that_ran_is_kept_and_is_there_once() {
        let dir = ScratchDir::new("history", "tools");
        let mut history = History::new(Some(&dir), true, MB);
        history.add(diff("/a.json", "{\"b\": \"é\"}"), None);
        history.add(jq(".a"), None);
        history.add(diff("/a.json", "{\"b\": \"é\"}"), None);
        history.add(diff("/a.json", "{}"), None);
        assert_eq!(titles(&history).len(), 3);
        let next = History::new(Some(&dir), true, MB);
        assert_eq!(next.entries(), history.entries());
        // The queries are stepped through as if it were not there.
        assert_eq!(history.step(true, "", None).unwrap().0, ".a");
    }

    #[test]
    fn stepping_goes_back_to_the_oldest_and_forward_to_what_was_typed() {
        let mut history = with(&[".one", ".two", ".three"]);
        let mut text = "half a que".to_owned();
        let mut chosen = Some(Engine::JmesPath);
        let mut seen = Vec::new();
        for older in [true, true, true, true, false, false, false, false] {
            if let Some((t, c)) = history.step(older, &text, chosen) {
                (text, chosen) = (t, c);
            }
            seen.push(text.clone());
        }
        assert_eq!(
            seen,
            [
                ".three",
                ".two",
                ".one",
                ".one",
                ".two",
                ".three",
                "half a que",
                "half a que"
            ]
        );
        assert_eq!(chosen, Some(Engine::JmesPath), "and its language");
    }

    #[test]
    fn stepping_begins_before_the_query_that_is_in_the_box() {
        let mut history = with(&[".one", ".two"]);
        assert_eq!(history.step(true, ".two", None).unwrap().0, ".one");
        // And comes straight back to it: it is not shown twice.
        assert_eq!(history.step(false, ".one", None).unwrap().0, ".two");
        assert_eq!(history.step(false, ".two", None), None);
        // Alone in the history, there is nothing before it.
        assert_eq!(with(&[".one"]).step(true, ".one", None), None);
        assert_eq!(History::default().step(true, "", None), None);
    }

    #[test]
    fn a_query_that_was_changed_is_the_draft_of_the_next_walk() {
        let mut history = with(&[".one", ".two"]);
        history.step(true, "", None);
        assert_eq!(history.step(false, ".two | x", None), None);
        assert_eq!(history.step(true, ".two | x", None).unwrap().0, ".two");
        assert_eq!(history.step(false, ".two", None).unwrap().0, ".two | x");
    }

    #[test]
    fn the_language_is_chosen_only_where_the_text_does_not_say_it() {
        let mut history = History::default();
        let query = |engine, text: &str| What::Query {
            engine,
            text: text.to_owned(),
        };
        history.add(query(Engine::JmesPath, "office.city"), None);
        history.add(query(Engine::JsonPath, "$.a"), None);
        assert_eq!(history.step(true, "", None).unwrap().1, None);
        assert_eq!(
            history.step(true, "$.a", None).unwrap().1,
            Some(Engine::JmesPath)
        );
        // A language that was chosen, and is the wrong one, gives way.
        let mut history = with(&[".a"]);
        assert_eq!(
            history.step(true, "", Some(Engine::JsonPath)).unwrap().1,
            Some(Engine::Jq)
        );
    }

    #[test]
    fn a_query_opened_from_the_list_leaves_what_was_in_the_box_a_step_away() {
        let mut history = with(&[".one", ".two", ".three"]);
        let opened = history.open(&jq(".two"), "mine", None).unwrap();
        assert_eq!(opened.0, ".two");
        assert_eq!(history.step(false, ".two", None).unwrap().0, ".three");
        assert_eq!(history.step(false, ".three", None).unwrap().0, "mine");
        assert_eq!(history.open(&jq(".gone"), "mine", None), None);
    }

    #[test]
    fn nothing_is_written_unless_it_is_asked_for() {
        let dir = ScratchDir::new("history", "off");
        let file = dir.join(FILE);
        let mut history = History::new(Some(&dir), false, MB);
        history.add(jq(".a"), None);
        assert!(!file.exists());

        history.set_keep(true);
        assert!(file.exists(), "what there is, is kept from now on");
        let next = History::new(Some(&dir), true, MB);
        assert_eq!(next.entries(), history.entries());

        history.set_keep(false);
        assert!(!file.exists());
        assert_eq!(titles(&history), [".a"], "until the app closes");
        assert!(History::new(Some(&dir), false, MB).entries().is_empty());
    }

    #[test]
    fn what_is_kept_is_read_again_as_it_was() {
        let dir = ScratchDir::new("history", "kept");
        let mut history = History::new(Some(&dir), true, MB);
        history.add(What::File("/data/people.json".into()), None);
        history.add(What::Url("https://a.b/c.json".to_owned()), None);
        for engine in Engine::ALL {
            let what = What::Query {
                engine,
                text: "\"é\"\n| x".to_owned(),
            };
            history.add(what, Some("people.json".to_owned()));
        }
        let next = History::new(Some(&dir), true, MB);
        assert_eq!(next.entries().len(), 6);
        assert_eq!(next.entries(), history.entries());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.join(FILE))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600, "the user's only");
        }
        history.clear();
        assert!(!dir.join(FILE).exists());
        assert!(history.is_kept(), "what comes next is kept again");
    }

    #[test]
    fn an_address_that_may_hold_a_key_is_never_written() {
        let dir = ScratchDir::new("history", "secrets");
        let mut history = History::new(Some(&dir), true, MB);
        for url in [
            "https://me:hunter2@a.b/c.json",
            "https://a.b/c.json?key=hunter2",
            "https://a.b/c.json#hunter2",
            "me:hunter2@a.b/c.json",
        ] {
            history.add(What::Url(url.to_owned()), None);
            history.add(jq(".a"), short_name(&What::Url(url.to_owned())));
        }
        history.add(What::Url("https://a.b/@me/c.json".to_owned()), None);
        assert_eq!(history.entries().len(), 6, "all of them until it closes");
        let text = std::fs::read_to_string(dir.join(FILE)).unwrap();
        assert!(!text.contains("hunter2"), "{text}");
        assert!(text.contains("https://a.b/@me/c.json"), "{text}");
        assert_eq!(History::new(Some(&dir), true, MB).entries().len(), 2);
    }

    #[test]
    fn two_windows_of_the_app_add_to_one_history() {
        let dir = ScratchDir::new("history", "two");
        let mut one = History::new(Some(&dir), true, MB);
        let mut two = History::new(Some(&dir), true, MB);
        one.add(jq(".one"), None);
        two.add(jq(".two"), None);
        one.add(jq(".three"), None);
        let next = History::new(Some(&dir), true, MB);
        assert_eq!(titles(&next), [".three", ".two", ".one"]);
        // What one takes out stays out.
        two.add(jq(".four"), None);
        one.remove(&jq(".two"));
        two.add(jq(".five"), None);
        assert_eq!(titles(&two), [".five", ".four", ".three", ".one"]);
        // And what one clears is gone, but for what is only the other's to know.
        two.add(What::Url("https://a.b/?key=1".to_owned()), None);
        one.clear();
        two.add(jq(".six"), None);
        assert_eq!(titles(&two), [".six", "https://a.b/?key=1"]);
    }

    #[test]
    fn a_file_that_is_damaged_does_not_matter() {
        let dir = ScratchDir::new("history", "damaged");
        for text in ["", "{", "[]", "{\"entries\": 3}", "{\"entries\": [1, {\"query\": 2}, {\"query\": \".a\", \"engine\": \"sql\", \"at\": 1}]}"] {
            std::fs::write(dir.join(FILE), text).unwrap();
            let mut history = History::new(Some(&dir), true, MB);
            assert!(history.entries().is_empty(), "{text}");
            history.add(jq(".a"), None);
            assert_eq!(History::new(Some(&dir), true, MB).entries().len(), 1);
        }
    }

    #[test]
    fn a_file_that_cannot_be_written_is_said() {
        let dir = ScratchDir::new("history", "blocked");
        std::fs::write(dir.join("in the way"), "").unwrap();
        let mut history = History::new(Some(&dir.join("in the way")), true, MB);
        history.add(jq(".a"), None);
        assert!(history.error().unwrap().starts_with("Could not save to"));
        assert_eq!(titles(&history), [".a"]);
    }

    #[test]
    fn how_long_ago_is_a_few_letters() {
        let minute = 60_000;
        for (minutes, said) in [
            (0, "just now"),
            (1, "1 min ago"),
            (59, "59 min ago"),
            (60, "1 h ago"),
            (1439, "23 h ago"),
            (1440, "1 day ago"),
            (2880, "2 days ago"),
        ] {
            assert_eq!(ago(5, 5 + minutes * minute), said);
        }
        assert_eq!(ago(9, 5), "just now", "a clock that was put back");
    }

    #[test]
    fn a_row_calls_things_by_a_short_name() {
        assert_eq!(jq(".a\n  | .b").title(), ".a | .b");
        assert_eq!(What::File("/data/a b.json".into()).title(), "a b.json");
        let host = |url: &str| short_name(&What::Url(url.to_owned()));
        assert_eq!(host("https://me:pw@a.b:80/c").as_deref(), Some("a.b:80"));
        assert_eq!(host("https://a.b?key=1").as_deref(), Some("a.b"));
    }
}

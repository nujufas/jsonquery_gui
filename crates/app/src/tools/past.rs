//! A tool as it was when it ran: how its page was set and what was in its boxes. It is
//! what the history remembers of a run (`history.rs`), and enough to put the page back as
//! it was ([`Tools::open_past`](super::Tools::open_past)).
//!
//! A file is remembered by where it is, and is read again; text that was typed or pasted
//! is remembered itself. The document open in the main window is one or the other, but
//! for a big one that is no file: only its name is left of that ([`PastInput::Gone`]).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use jsonquery_query::infer::{self, Draft};
use jsonquery_query::merge;
use jsonquery_query::reformat::{self, Indent};
use serde_json::{json, Map, Value};

use super::widgets::file_name;
use super::{PageSetting, Tool};
use crate::app::human_bytes;

/// How much of a typed text a row of the history shows.
const TITLE_CHARS: usize = 40;

/// What was in one box.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PastInput {
    File(PathBuf),
    Text(Arc<str>),
    /// Something that is not remembered, by its name.
    Gone(String),
}

impl PastInput {
    fn title(&self) -> String {
        match self {
            PastInput::File(path) => file_name(path),
            PastInput::Text(text) => {
                // (Only the start of it is looked at: it may be long.)
                let start: String = text.chars().take(4 * TITLE_CHARS).collect();
                let line = start.split_whitespace().collect::<Vec<_>>().join(" ");
                match line.char_indices().nth(TITLE_CHARS) {
                    Some((end, _)) => format!("{}…", &line[..end]),
                    None => line,
                }
            }
            PastInput::Gone(name) => name.clone(),
        }
    }

    fn to_json(&self) -> Value {
        match self {
            PastInput::File(path) => json!({"file": path.to_str()}),
            PastInput::Text(text) => json!({"text": &**text}),
            PastInput::Gone(name) => json!({"gone": name}),
        }
    }

    fn read(value: &Value) -> Option<Self> {
        let text = |name: &str| value.get(name).and_then(Value::as_str);
        if let Some(path) = text("file") {
            Some(PastInput::File(PathBuf::from(path)))
        } else if let Some(typed) = text("text") {
            Some(PastInput::Text(Arc::from(typed)))
        } else {
            Some(PastInput::Gone(text("gone")?.to_owned()))
        }
    }
}

/// A tool as it was when it ran. (Two that are equal are the same run made again.)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PastRun {
    pub setting: PageSetting,
    /// What was in the boxes of the page, in their order; the files, for Merge.
    pub inputs: Vec<PastInput>,
}

impl PastRun {
    pub fn tool(&self) -> Tool {
        self.setting.tool()
    }

    /// What a row calls it: what it ran on.
    pub fn title(&self) -> String {
        let between = if self.tool() == Tool::Diff {
            " vs "
        } else {
            " + "
        };
        let titles: Vec<String> = self.inputs.iter().map(PastInput::title).collect();
        titles.join(between)
    }

    /// How the page was set, in a few words: only what is not as it starts.
    pub fn about(&self) -> String {
        match &self.setting {
            PageSetting::Merge { filter } => merge::preset_for(filter)
                .map_or_else(|| filter.clone(), |preset| preset.label.to_owned()),
            PageSetting::Format(options) => {
                let mut said = vec![match options.indent {
                    Indent::Spaces(n) => format!("{n} spaces"),
                    Indent::Tab => "Tab".to_owned(),
                    Indent::Minified => "Minified".to_owned(),
                }];
                if options.sort_keys {
                    said.push("sorted keys".to_owned());
                }
                if options.ascii_only {
                    said.push("ASCII only".to_owned());
                }
                said.join(", ")
            }
            PageSetting::Patch { merge_patch: true } => "Merge patch".to_owned(),
            PageSetting::Validate {
                check_formats: false,
            } => "Formats not checked".to_owned(),
            PageSetting::Create(options) => options.draft.name().to_owned(),
            PageSetting::Diff | PageSetting::Patch { .. } | PageSetting::Validate { .. } => {
                String::new()
            }
        }
    }

    /// All of it, as text, but no more than `most` bytes of what was in a box.
    pub fn text(&self, most: usize) -> String {
        let names: &[&str] = match self.tool() {
            Tool::Merge => &[],
            Tool::Format => &["Input"],
            Tool::Diff => &["Left", "Right"],
            Tool::Patch => &["Document", "Patch"],
            Tool::Validate => &["Document", "Schema"],
            Tool::Create => &["Document"],
        };
        let mut lines = vec![self.tool().label().to_owned()];
        match &self.setting {
            PageSetting::Merge { filter } => lines.push(format!("Filter: {filter}")),
            _ => {
                let about = self.about();
                if !about.is_empty() {
                    lines.push(about);
                }
            }
        }
        for (i, input) in self.inputs.iter().enumerate() {
            let held = match input {
                PastInput::File(path) => path.display().to_string(),
                PastInput::Text(text) if text.len() > most => {
                    format!("{}…", &text[..text.floor_char_boundary(most)])
                }
                PastInput::Text(text) => text.to_string(),
                PastInput::Gone(name) => format!("{name} (not remembered)"),
            };
            lines.push(match names.get(i) {
                Some(name) => format!("{name}: {held}"),
                None => held,
            });
        }
        lines.join("\n")
    }

    /// Whether `has` finds something in what the run is called, or in what it ran on.
    pub fn any(&self, has: impl Fn(&str) -> bool) -> bool {
        has(self.tool().label())
            || has(&self.about())
            || self.inputs.iter().any(|input| match input {
                PastInput::File(path) => has(&path.display().to_string()),
                PastInput::Text(text) => has(text),
                PastInput::Gone(name) => has(name),
            })
    }

    /// The files it ran on.
    pub fn files(&self) -> impl Iterator<Item = &Path> {
        self.inputs.iter().filter_map(|input| match input {
            PastInput::File(path) => Some(path.as_path()),
            _ => None,
        })
    }

    /// The same without the text that was typed, for one that has too much of it.
    pub fn without_text(mut self) -> Self {
        for input in &mut self.inputs {
            if let PastInput::Text(text) = input {
                let size = human_bytes(text.len() as u64);
                *input = PastInput::Gone(format!("Typed text, {size}"));
            }
        }
        self
    }

    /// Adds what it is to `entry`, an entry of the file of the history.
    pub fn write(&self, entry: &mut Map<String, Value>) {
        let (tool, options) = match &self.setting {
            PageSetting::Merge { filter } => ("merge", json!({"filter": filter})),
            PageSetting::Format(options) => (
                "format",
                json!({
                    "indent": match options.indent {
                        Indent::Spaces(n) => Value::from(n),
                        Indent::Tab => Value::from("tab"),
                        Indent::Minified => Value::from("minified"),
                    },
                    "sort_keys": options.sort_keys,
                    "ascii_only": options.ascii_only,
                }),
            ),
            PageSetting::Diff => ("diff", json!({})),
            PageSetting::Patch { merge_patch } => ("patch", json!({"merge_patch": merge_patch})),
            PageSetting::Validate { check_formats } => {
                ("validate", json!({"check_formats": check_formats}))
            }
            PageSetting::Create(options) => (
                "create",
                json!({
                    "draft": options.draft.name(),
                    "required": options.required,
                    "closed": options.closed,
                    "patterns": options.patterns,
                    "enums": options.enums,
                    "bounds": options.bounds,
                }),
            ),
        };
        entry.insert("tool".to_owned(), Value::from(tool));
        entry.insert("options".to_owned(), options);
        let inputs = self.inputs.iter().map(PastInput::to_json).collect();
        entry.insert("inputs".to_owned(), Value::Array(inputs));
    }

    /// What [`Self::write`] wrote. An option that is not there is as the page starts with
    /// it.
    pub fn read(entry: &Value) -> Option<Self> {
        let options = &entry["options"];
        let is = |name: &str, otherwise: bool| options[name].as_bool().unwrap_or(otherwise);
        let setting = match entry["tool"].as_str()? {
            "merge" => PageSetting::Merge {
                filter: options["filter"].as_str()?.to_owned(),
            },
            "format" => {
                let start = reformat::Options::default();
                PageSetting::Format(reformat::Options {
                    indent: match &options["indent"] {
                        Value::String(name) if name == "tab" => Indent::Tab,
                        Value::String(name) if name == "minified" => Indent::Minified,
                        // (What the page has: another number would be shown as none.)
                        Value::Number(n) if n.as_u64() == Some(4) => Indent::Spaces(4),
                        _ => start.indent,
                    },
                    sort_keys: is("sort_keys", start.sort_keys),
                    ascii_only: is("ascii_only", start.ascii_only),
                })
            }
            "diff" => PageSetting::Diff,
            "patch" => PageSetting::Patch {
                merge_patch: is("merge_patch", false),
            },
            "validate" => PageSetting::Validate {
                check_formats: is("check_formats", true),
            },
            "create" => {
                let start = infer::Options::default();
                let draft = options["draft"].as_str();
                PageSetting::Create(infer::Options {
                    draft: Draft::ALL
                        .into_iter()
                        .find(|d| Some(d.name()) == draft)
                        .unwrap_or(start.draft),
                    required: is("required", start.required),
                    closed: is("closed", start.closed),
                    patterns: is("patterns", start.patterns),
                    enums: is("enums", start.enums),
                    bounds: is("bounds", start.bounds),
                })
            }
            _ => return None,
        };
        let inputs = entry["inputs"].as_array()?;
        Some(Self {
            setting,
            inputs: inputs.iter().map(PastInput::read).collect::<Option<_>>()?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(text: &str) -> PastInput {
        PastInput::Text(Arc::from(text))
    }

    fn file(path: &str) -> PastInput {
        PastInput::File(path.into())
    }

    fn every_setting() -> Vec<PageSetting> {
        vec![
            PageSetting::Merge {
                filter: "add | {a: .}".to_owned(),
            },
            PageSetting::Format(reformat::Options {
                indent: Indent::Spaces(4),
                sort_keys: true,
                ascii_only: true,
            }),
            PageSetting::Format(reformat::Options {
                indent: Indent::Tab,
                ..Default::default()
            }),
            PageSetting::Format(reformat::Options {
                indent: Indent::Minified,
                ..Default::default()
            }),
            PageSetting::Format(reformat::Options::default()),
            PageSetting::Diff,
            PageSetting::Patch { merge_patch: true },
            PageSetting::Patch { merge_patch: false },
            PageSetting::Validate {
                check_formats: false,
            },
            PageSetting::Validate {
                check_formats: true,
            },
            PageSetting::Create(infer::Options {
                draft: Draft::D7,
                required: false,
                closed: true,
                patterns: false,
                enums: false,
                bounds: true,
            }),
            PageSetting::Create(infer::Options::default()),
        ]
    }

    #[test]
    fn a_run_is_read_again_as_it_was_written() {
        for setting in every_setting() {
            let run = PastRun {
                setting,
                inputs: vec![
                    file("/data/é.json"),
                    text("{\"a\":\n1}"),
                    PastInput::Gone("a.b".to_owned()),
                ],
            };
            let mut entry = Map::new();
            run.write(&mut entry);
            let entry = Value::Object(entry).to_string();
            let read = PastRun::read(&serde_json::from_str(&entry).unwrap());
            assert_eq!(read, Some(run), "{entry}");
        }
    }

    #[test]
    fn what_is_not_a_run_is_not_read() {
        for entry in [
            json!({}),
            json!({"tool": "sql", "inputs": []}),
            json!({"tool": "diff"}),
            json!({"tool": "diff", "inputs": [3]}),
            json!({"tool": "merge", "inputs": []}),
        ] {
            assert_eq!(PastRun::read(&entry), None, "{entry}");
        }
        // Without its options a page is as it starts.
        let read = PastRun::read(&json!({"tool": "validate", "inputs": []})).unwrap();
        assert_eq!(
            read.setting,
            PageSetting::Validate {
                check_formats: true
            }
        );
    }

    #[test]
    fn a_run_is_called_by_what_it_ran_on() {
        let run = |setting, inputs| PastRun { setting, inputs };
        let diff = run(
            PageSetting::Diff,
            vec![file("/a/old.json"), text("{\n  \"a\": 1\n}")],
        );
        assert_eq!(diff.title(), "old.json vs { \"a\": 1 }");
        assert_eq!(diff.about(), "");
        assert_eq!(
            diff.text(100),
            "Diff JSON\nLeft: /a/old.json\nRight: {\n  \"a\": 1\n}"
        );
        let long = run(PageSetting::Diff, vec![text(&"é".repeat(500))]);
        assert_eq!(long.title().chars().count(), TITLE_CHARS + 1);
        assert_eq!(long.text(5), "Diff JSON\nLeft: éé…");

        let merge = |filter: &str| {
            let filter = filter.to_owned();
            run(PageSetting::Merge { filter }, vec![file("/a"), file("/b")])
        };
        assert_eq!(merge("add").title(), "a + b");
        assert_eq!(
            merge(merge::PRESETS[0].filter).about(),
            merge::PRESETS[0].label
        );
        assert_eq!(merge(".[0]").about(), ".[0]");
        assert_eq!(merge(".[0]").text(9), "Merge JSON\nFilter: .[0]\n/a\n/b");
    }

    #[test]
    fn too_much_text_is_left_out_and_said() {
        let run = PastRun {
            setting: PageSetting::Diff,
            inputs: vec![file("/a.json"), text(&"x".repeat(2048))],
        };
        let without = run.without_text();
        assert_eq!(without.inputs[0], file("/a.json"));
        assert_eq!(without.title(), "a.json vs Typed text, 2.0 KB");
    }
}

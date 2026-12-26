//! Running the query by itself as it is typed (*Auto-run*, beside Run; off until it is
//! ticked): when it is time to, and which of the queries that ran so are put in the history.
//!
//! A query runs once it has been left alone for a moment. It is then only remembered once it
//! has been left alone for a while longer: what was typed on the way to it is not.

use jsonquery_query::Kind as Engine;

use crate::history::What;

/// How long the query has to be left alone before it runs, in seconds.
const PAUSE: f64 = 0.3;

/// How long one that ran by itself has to be left alone before it is in the history.
const SETTLED: f64 = 3.0;

/// How long one may take before it is said that it is running: less than that is a flicker.
const SLOW: f64 = 0.25;

/// What the results are made of, but for the document: the text, and the language that is
/// chosen for it.
type Asked = (String, Option<Engine>);

#[derive(Default)]
pub struct AutoRun {
    /// What is in the box, and since when.
    seen: Option<(Asked, f64)>,
    /// What ran last on this document, by itself or not.
    ran: Option<Asked>,
    /// When the query that is running began, if it began by itself.
    began: Option<f64>,
    /// One that ran by itself, and when: it is not in the history yet.
    settling: Option<(What, Option<String>, f64)>,
}

/// What is to be done now.
#[derive(Debug, Default)]
pub struct Due {
    pub run: bool,
    pub remember: Option<(What, Option<String>)>,
    /// In how many seconds there may be something else to do.
    pub again_in: Option<f64>,
}

impl AutoRun {
    /// The query in the box is run, by itself (at `began`) or because it was asked for.
    pub fn runs(&mut self, text: &str, engine: Option<Engine>, began: Option<f64>) {
        self.ran = Some((text.to_owned(), engine));
        self.began = began;
        self.settling = None;
    }

    /// The document is another one, or there is none: nothing ran on it yet.
    pub fn new_document(&mut self) {
        self.ran = None;
        self.began = None;
        self.settling = None;
    }

    /// The query that began by itself ran.
    pub fn ran_by_itself(&mut self, what: What, on: Option<String>, now: f64) {
        self.settling = Some((what, on, now));
    }

    /// Whether what is running began by itself so short a time ago that nothing is said of it.
    pub fn is_quiet(&self, now: f64) -> bool {
        self.began.is_some_and(|began| now - began < SLOW)
    }

    /// Look at what is in the box. `on` is whether it is to run by itself, and can.
    pub fn look(&mut self, on: bool, text: &str, engine: Option<Engine>, now: f64) -> Due {
        let mut due = Due::default();
        let is_this = |asked: &Asked| asked.0 == text && asked.1 == engine;
        let since = match &self.seen {
            Some((seen, since)) if is_this(seen) => *since,
            _ => {
                self.seen = Some(((text.to_owned(), engine), now));
                now
            }
        };
        let ran = self.ran.as_ref().is_some_and(is_this);

        if on && !ran && !text.trim().is_empty() {
            let left = PAUSE - (now - since);
            if left <= 0.0 {
                due.run = true;
            } else {
                due.again_in = Some(left);
            }
        }
        if let Some((_, _, at)) = &self.settling {
            let left = SETTLED - (now - at);
            if !ran {
                self.settling = None;
            } else if left <= 0.0 {
                due.remember = self.settling.take().map(|(what, on, _)| (what, on));
            } else {
                due.again_in = Some(left);
            }
        }
        due
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn query(text: &str) -> What {
        What::Query {
            engine: Engine::Jq,
            text: text.to_owned(),
        }
    }

    #[test]
    fn it_runs_once_the_query_is_left_alone_and_then_not_again() {
        let mut auto = AutoRun::default();
        assert!(!auto.look(true, ".a", None, 10.0).run);
        assert!(!auto.look(true, ".ab", None, 10.2).run, "typed in since");
        let due = auto.look(true, ".ab", None, 10.4);
        assert!(!due.run && due.again_in.is_some_and(|s| s < PAUSE));
        assert!(auto.look(true, ".ab", None, 10.6).run);
        auto.runs(".ab", None, Some(10.6));
        assert!(!auto.look(true, ".ab", None, 20.0).run);
        // Another language, and another document, are something else to run.
        auto.look(true, ".ab", Some(Engine::JmesPath), 21.0);
        assert!(auto.look(true, ".ab", Some(Engine::JmesPath), 22.0).run);
        auto.new_document();
        assert!(auto.look(true, ".ab", Some(Engine::JmesPath), 22.1).run);
    }

    #[test]
    fn it_does_not_run_while_it_is_off_nor_what_is_blank() {
        let mut auto = AutoRun::default();
        for (on, text) in [(false, ".a"), (true, " \n")] {
            auto.look(on, text, None, 1.0);
            let due = auto.look(on, text, None, 9.0);
            assert!(!due.run && due.again_in.is_none(), "{text:?}");
        }
        // Turned on, what is in the box runs at once.
        auto.look(false, ".a", None, 10.0);
        assert!(auto.look(true, ".a", None, 12.0).run);
    }

    #[test]
    fn what_ran_by_itself_is_remembered_only_if_it_is_left_alone() {
        let mut auto = AutoRun::default();
        auto.runs(".a", None, Some(1.0));
        auto.ran_by_itself(query(".a"), None, 1.1);
        assert!(auto.look(true, ".a", None, 2.0).remember.is_none());
        assert!(auto.look(true, ".ab", None, 2.1).remember.is_none());
        assert!(auto.look(true, ".a", None, 9.0).remember.is_none(), "over");

        auto.runs(".ab", None, Some(10.0));
        auto.ran_by_itself(query(".ab"), Some("x.json".to_owned()), 10.1);
        let due = auto.look(true, ".ab", None, 13.2);
        assert_eq!(due.remember.unwrap().0, query(".ab"));
        assert!(
            auto.look(true, ".ab", None, 20.0).remember.is_none(),
            "once"
        );
    }

    #[test]
    fn only_one_that_takes_long_is_said_to_be_running() {
        let mut auto = AutoRun::default();
        auto.runs(".a", None, Some(5.0));
        assert!(auto.is_quiet(5.1) && !auto.is_quiet(5.5));
        auto.runs(".a", None, None);
        assert!(!auto.is_quiet(5.1), "it was asked for");
    }
}

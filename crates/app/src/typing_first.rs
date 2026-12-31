//! What is typed is read before an Escape that comes after it.
//!
//! egui looks through all of a frame's events before any widget is drawn, and an
//! Escape among them takes the keyboard from the box that has it. The letters
//! typed *before* the Escape in the same frame then reach no box and are lost. At
//! 60 frames a second nobody types that fast, but a window that was busy for a
//! moment gets everything pressed meanwhile in a single frame.
//!
//! So such an Escape, and all that came after it, waits for the next frame, which
//! is asked for at once. (Tab needs none of this: a box reads its letters before it
//! hands the keyboard on.) A plugin does it, rather than eframe's
//! `raw_input_hook`, because that is only called for the main window.

use std::collections::HashMap;

use egui::{Event, Key, RawInput, ViewportId};

/// See the module's documentation.
#[derive(Default)]
pub struct TypingFirst {
    /// What each window has still to be given, oldest first.
    waiting: HashMap<ViewportId, Vec<Event>>,
}

impl egui::Plugin for TypingFirst {
    fn debug_name(&self) -> &'static str {
        "typing_first"
    }

    fn input_hook(&mut self, ctx: &egui::Context, input: &mut RawInput) {
        if let Some(mut events) = self.waiting.remove(&input.viewport_id) {
            events.append(&mut input.events);
            input.events = events;
        }
        if let Some(at) = first_to_wait(&input.events) {
            let later = input.events.split_off(at);
            self.waiting.insert(input.viewport_id, later);
            ctx.request_repaint_of(input.viewport_id);
        }
    }
}

/// Where the first Escape is that has typing before it.
fn first_to_wait(events: &[Event]) -> Option<usize> {
    let typing = events.iter().position(is_typing)?;
    let escape = events[typing..].iter().position(is_escape)?;
    Some(typing + escape)
}

/// Whether a text box would do something with this: text, or a key that edits.
fn is_typing(event: &Event) -> bool {
    match event {
        Event::Text(_) | Event::Paste(_) | Event::Cut | Event::Ime(_) => true,
        Event::Key { pressed, .. } => *pressed && !is_escape(event),
        _ => false,
    }
}

/// Whether egui takes the keyboard from a box on this.
fn is_escape(event: &Event) -> bool {
    matches!(
        event,
        Event::Key { key: Key::Escape, pressed: true, modifiers, .. } if !modifiers.any()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::Modifiers;

    fn key(key: Key, pressed: bool, modifiers: Modifiers) -> Event {
        Event::Key {
            key,
            physical_key: Some(key),
            pressed,
            repeat: false,
            modifiers,
        }
    }

    fn press(k: Key) -> Event {
        key(k, true, Modifiers::NONE)
    }

    fn text(text: &str) -> Event {
        Event::Text(text.to_owned())
    }

    /// The events of each frame there is, when a window is given all of `events` in
    /// one, and whether a frame is asked for after each.
    fn frames(events: Vec<Event>) -> Vec<(Vec<Event>, bool)> {
        let ctx = egui::Context::default();
        ctx.add_plugin(TypingFirst::default());
        let mut next = events;
        let mut seen = Vec::new();
        for _ in 0..8 {
            let input = RawInput {
                events: std::mem::take(&mut next),
                ..Default::default()
            };
            let mut got = Vec::new();
            let mut output = ctx.run_ui(input, |ui| got = ui.input(|i| i.events.clone()));
            output.textures_delta.clear();
            let again = output.viewport_output[&ViewportId::ROOT]
                .repaint_delay
                .is_zero();
            seen.push((got, again));
        }
        while seen.last().is_some_and(|(events, _)| events.is_empty()) {
            seen.pop();
        }
        seen
    }

    fn events_of(events: Vec<Event>) -> Vec<Vec<Event>> {
        frames(events)
            .into_iter()
            .map(|(events, _)| events)
            .collect()
    }

    #[test]
    fn an_escape_waits_for_what_was_typed_before_it() {
        for typed in [text("a"), Event::Paste("a".into()), press(Key::Backspace)] {
            assert_eq!(
                events_of(vec![typed.clone(), press(Key::Escape), text("b")]),
                [vec![typed], vec![press(Key::Escape), text("b")]]
            );
        }
    }

    #[test]
    fn the_frame_after_is_asked_for_at_once() {
        let seen = frames(vec![text("a"), press(Key::Escape)]);
        assert_eq!(seen.len(), 2);
        assert!(seen[0].1, "nothing would give the window its Escape");
    }

    #[test]
    fn every_escape_waits_its_turn() {
        let (escape, released) = (press(Key::Escape), key(Key::Escape, false, Modifiers::NONE));
        assert_eq!(
            events_of(vec![
                text("a"),
                escape.clone(),
                released.clone(),
                text("b"),
                escape.clone(),
                released.clone(),
                text("c")
            ]),
            [
                vec![text("a")],
                vec![escape.clone(), released.clone(), text("b")],
                vec![escape, released, text("c")]
            ]
        );
    }

    #[test]
    fn nothing_else_waits() {
        for events in [
            vec![press(Key::Escape), text("a")],
            vec![key(Key::A, false, Modifiers::NONE), press(Key::Escape)],
            vec![press(Key::Escape), key(Key::Escape, false, Modifiers::NONE)],
            vec![text("a"), press(Key::Enter), press(Key::Tab), text("b")],
            // egui leaves the box alone on this one.
            vec![text("a"), key(Key::Escape, true, Modifiers::COMMAND)],
        ] {
            assert_eq!(events_of(events.clone()), [events]);
        }
    }

    #[test]
    fn a_window_is_not_given_what_another_was_sent() {
        let ctx = egui::Context::default();
        let mut plugin = TypingFirst::default();
        let other = ViewportId::from_hash_of("other");
        let mut give = |id: ViewportId, events: Vec<Event>| {
            let mut input = RawInput {
                viewport_id: id,
                events,
                ..Default::default()
            };
            egui::Plugin::input_hook(&mut plugin, &ctx, &mut input);
            input.events
        };
        assert_eq!(
            give(ViewportId::ROOT, vec![text("a"), press(Key::Escape)]),
            [text("a")]
        );
        assert_eq!(give(other, vec![text("b")]), [text("b")]);
        // What came since comes after what waited.
        assert_eq!(
            give(ViewportId::ROOT, vec![text("c")]),
            [press(Key::Escape), text("c")]
        );
    }
}

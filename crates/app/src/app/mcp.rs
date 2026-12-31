//! The MCP server in the app — built with the cargo feature `mcp`, a default one (the
//! builds named `_nomcp` are made without it): the 🔌 at the right of the status bar,
//! the panel it opens (start and stop the server, what the assistant may do, the
//! configuration to add it to an assistant with, `bridge.rs` for those that start
//! `jsonquery-mcp`), what is kept of it between runs (`settings.rs`), and what its
//! tools do in the app (`host.rs`).
//!
//! Nothing of it runs until the user starts the server (or has asked for it to start
//! with the app): until then it is the button and nothing more.

mod ask;
mod bridge;
mod host;
mod settings;
#[cfg(test)]
mod tests;

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};

use jsonquery_mcp::{url_of, Access, Config, Server, PAGE_SIZES, SERVER_NAME};

use self::host::AppHost;
use self::settings::McpSettings;
use super::{lock, App};
use crate::settings::{FileLimits, Store};

/// The status bar's icon for the server: a plug, as big as the bar's other glyphs, with a
/// small "AI" at its top right like an exponent. Laid out for the size of the
/// text of the button it is in, and painted in the colour the button gives its text.
pub(super) struct Icon {
    plug: std::sync::Arc<egui::Galley>,
    ai: std::sync::Arc<egui::Galley>,
    /// How high the bar's other glyphs are: the icon is as high.
    height: f32,
}

impl Icon {
    pub(super) fn new(ui: &egui::Ui, style: &egui::TextStyle) -> Self {
        let size = style.resolve(ui.style()).size;
        let layout = |text: &str, scale: f32| {
            ui.painter().layout_no_wrap(
                text.to_owned(),
                egui::FontId::proportional(size * scale),
                egui::Color32::PLACEHOLDER,
            )
        };
        Self {
            plug: layout("🔌", 1.0),
            ai: layout("AI", 0.58),
            height: ui.text_style_height(style),
        }
    }

    /// The room it takes: the plug, and "AI" beside its top.
    pub(super) fn size(&self) -> egui::Vec2 {
        egui::vec2(self.plug.size().x + self.ai.size().x, self.height)
    }

    pub(super) fn paint(&self, painter: &egui::Painter, rect: egui::Rect, color: egui::Color32) {
        let plug = egui::pos2(rect.left(), rect.bottom() - self.plug.size().y);
        painter.galley(plug, self.plug.clone(), color);
        let ai = egui::pos2(rect.right() - self.ai.size().x, rect.top());
        painter.galley(ai, self.ai.clone(), color);
    }
}

/// The icon as a label, as high as a line of text (the question's title has it).
pub(super) fn icon(ui: &mut egui::Ui) {
    let color = ui.visuals().text_color();
    icon_in(ui, color);
}

/// The icon as a label in `color`, as high as a line of text: where the tutorial's help
/// shows it instead of saying what it looks like.
pub(crate) fn icon_in(ui: &mut egui::Ui, color: egui::Color32) {
    let icon = Icon::new(ui, &egui::TextStyle::Body);
    let (rect, _) = ui.allocate_exact_size(icon.size(), egui::Sense::hover());
    icon.paint(ui.painter(), rect, color);
}

/// What the icon is drawn in while an assistant works with the app.
const ON_COLOR: egui::Color32 = egui::Color32::from_rgb(0x2e, 0xa0, 0x43);

/// How long the icon stays green after an assistant's last call: while it works with
/// the app, its calls come seconds, or a minute, apart.
const WORKING_FOR: std::time::Duration = std::time::Duration::from_secs(60);

/// Whether an assistant is working with the app — a call is being answered, or the
/// last one ended less than [`WORKING_FOR`] ago — and how much longer that holds
/// without another call.
fn working_left(
    status: &jsonquery_mcp::Status,
    now: std::time::SystemTime,
) -> Option<std::time::Duration> {
    if status.running > 0 {
        return Some(WORKING_FOR);
    }
    let last = status.recent.first()?;
    let since = now.duration_since(last.at).unwrap_or_default();
    WORKING_FOR
        .checked_sub(since)
        .filter(|left| !left.is_zero())
}

/// How long "Copied" is said after a configuration was copied, in seconds.
const COPIED_SECS: f64 = 4.0;

/// How many of the last calls the panel lists.
const SHOWN_CALLS: usize = 5;

/// How wide the panel is, always.
const PANEL_WIDTH: f32 = 380.0;

/// An assistant the panel copies a configuration for.
struct Client {
    name: &'static str,
    tip: &'static str,
    /// It starts `jsonquery-mcp` itself, and talks to it over stdin and stdout (the
    /// program reads the token from `mcp.json`: what is copied holds none).
    starts_bridge: bool,
    /// What the ⓘ in the button opens, if it has one.
    link: Option<Page>,
}

/// A page the ⓘ in an "Add to" button opens, and what it says of it.
struct Page {
    url: &'static str,
    tip: &'static str,
}

/// The ⓘ in an "Add to" button: the size of its letter, and the room it has.
const INFO_TEXT: f32 = 11.0;
const INFO_ROOM: egui::Vec2 = egui::vec2(11.0, 12.0);

/// The panel's "Add to" buttons, a row of them to a line: what each copies is
/// [`Link::configuration`]'s.
const CLIENTS: [&[Client]; 2] = [
    &[
        Client {
            name: "Claude Code",
            tip: "Copy the command that adds it to Claude Code\nIt holds the token: keep it to yourself",
            starts_bridge: false,
            link: None,
        },
        Client {
            name: "Claude Desktop",
            tip: "Copy the entry for claude_desktop_config.json",
            starts_bridge: true,
            link: None,
        },
        Client {
            name: "VS Code",
            tip: "Copy the entry for VS Code's mcp.json\nIt holds the token: keep it to yourself",
            starts_bridge: false,
            link: None,
        },
    ],
    &[
        Client {
            name: "QuickAI",
            tip: "Copy the entry to paste in QuickAI's MCP servers",
            starts_bridge: true,
            link: Some(Page {
                url: "https://quickai.everybodyai.dev",
                tip: "QuickAI's site\nquickai.everybodyai.dev",
            }),
        },
        Client {
            name: "Jinson",
            tip: "Copy the entry for Jinson: Settings, Extensions, Add an extension",
            starts_bridge: true,
            link: Some(Page {
                url: "https://jinson.everybodyai.dev",
                tip: "Jinson's site\njinson.everybodyai.dev",
            }),
        },
        Client {
            name: "JSON",
            tip: "Copy an mcpServers entry: .mcp.json, Cursor and others\nIt holds the token: keep it to yourself",
            starts_bridge: false,
            link: Some(Page {
                url: "https://github.com/nujufas/jsonquery_gui/blob/master/docs/mcp.md",
                tip: "JsonQuery's guide to its MCP server\ngithub.com/nujufas/jsonquery_gui/blob/master/docs/mcp.md",
            }),
        },
    ],
];

/// The ⓘ at the right end of an "Add to" button, in `icon` of the button's `whole`: a click on
/// it opens the assistant's page, and is not one on the button, which copies. It works in a
/// button that is greyed out too.
fn info_link(
    ui: &egui::Ui,
    id: egui::Id,
    icon: egui::Rect,
    whole: egui::Rect,
    page: &Page,
) -> egui::Response {
    // To the button's edges, so that a click just beside the small circle is one on it.
    let area = egui::Rect::from_min_max(egui::pos2(icon.min.x - 2.0, whole.min.y), whole.max);
    let info = ui
        .interact(area, id, egui::Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(page.tip);
    info.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Link, true, page.tip));
    let color = if info.hovered() || info.has_focus() {
        ui.visuals().hyperlink_color
    } else {
        ui.visuals().text_color().gamma_multiply(0.75)
    };
    ui.painter().text(
        icon.center(),
        egui::Align2::CENTER_CENTER,
        "ℹ",
        egui::FontId::proportional(INFO_TEXT),
        color,
    );
    if info.clicked() {
        ui.ctx().open_url(egui::OpenUrl::new_tab(page.url));
    }
    info
}

/// The server, as the app holds it.
#[derive(Default)]
pub(super) struct Link {
    settings: McpSettings,
    /// Where the settings are kept (none in the tests).
    file: Option<PathBuf>,
    server: Option<Server>,
    /// The app, for the server's tools (set once the app is behind its lock).
    me: Weak<Mutex<App>>,
    /// What went wrong last: starting, or reading or writing the settings.
    error: Option<String>,
    /// The port box, as typed.
    port_text: String,
    /// What was copied last, and when (egui's clock).
    copied: Option<(&'static str, f64)>,
    /// What the assistant asks the user before it is done.
    asks: ask::Asks,
    /// Where the status bar's button is (for the layout tests: it has no text to find).
    button_rect: Option<egui::Rect>,
    /// `jsonquery-mcp` installed in the settings' folder, as last looked for, and when
    /// (egui's clock): for a build without it beside the app.
    downloaded: Option<(f64, Option<bridge::Bridge>)>,
    /// The version that copy said it is, for the file as it was (its time and size).
    installed_version: Option<(Option<std::time::SystemTime>, u64, Result<String, String>)>,
    /// What the last Install… did (the version it put in place, or why not), and when.
    install_note: Option<(Result<String, String>, f64)>,
}

/// This app's version, which the `jsonquery-mcp` it starts should have too: that program
/// answers the assistant's list of tools itself, from its own.
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// How long "Installed" is said, in seconds.
const INSTALLED_SECS: f64 = 6.0;

/// Where `jsonquery-mcp` is for this app.
enum BridgeState {
    /// Beside the app, or the package's command for it: always this version.
    Beside(bridge::Bridge),
    /// The user's copy in the settings' folder, and the version it said (or why none).
    Installed(bridge::Bridge, Result<String, String>),
    /// Nowhere yet.
    Missing,
}

impl BridgeState {
    fn bridge(&self) -> Option<&bridge::Bridge> {
        match self {
            BridgeState::Beside(b) | BridgeState::Installed(b, _) => Some(b),
            BridgeState::Missing => None,
        }
    }

    /// The user's copy is there but not this version's (or does not run): a newer app
    /// came, and its own is to be downloaded and installed.
    fn outdated(&self) -> bool {
        matches!(self, BridgeState::Installed(_, version) if version.as_deref() != Ok(VERSION))
    }
}

impl Link {
    pub(super) fn new(store: &Store) -> Self {
        let file = store.path().map(|p| p.with_file_name(settings::FILE));
        let (settings, error) = settings::load(file.as_deref());
        Link {
            port_text: settings.port.to_string(),
            settings,
            file,
            error,
            ..Link::default()
        }
    }

    /// The app is behind its lock now: its server can reach it, and starts if the user
    /// asked for it to start with the app.
    pub(super) fn attach(app: &Arc<Mutex<App>>, ctx: &egui::Context) {
        let mut guard = lock(app);
        let app_ref: &mut App = &mut guard;
        app_ref.mcp.me = Arc::downgrade(app);
        if app_ref.mcp.settings.start_with_app {
            let limits = app_ref.settings.limits;
            app_ref.mcp.start(ctx, limits);
        }
    }

    /// What the assistant may do.
    pub(super) fn access(&self) -> Access {
        self.settings.access
    }

    /// The user is not asked before what Edit allows is done.
    pub(super) fn always_allow(&self) -> bool {
        self.settings.always_allow
    }

    /// The most an answer may hold, in bytes.
    pub(super) fn page(&self) -> usize {
        self.settings.page
    }

    /// The question an assistant waits on, if one does, over the main window. "Always
    /// allow" there is kept, as the panel's box is.
    pub(super) fn questions(&mut self, ctx: &egui::Context) {
        if self.asks.show(ctx) && !self.settings.always_allow {
            self.settings.always_allow = true;
            self.save();
        }
    }

    fn start(&mut self, ctx: &egui::Context, limits: FileLimits) {
        let host = Arc::new(AppHost::new(self.me.clone(), ctx.clone(), limits));
        let notify = {
            let ctx = ctx.clone();
            Arc::new(move || ctx.request_repaint())
        };
        let config = Config {
            port: self.settings.port,
            token: self.settings.token.clone(),
            access: self.settings.access,
            page: self.settings.page,
            notify,
        };
        match Server::start(config, host) {
            Ok(server) => {
                self.server = Some(server);
                self.error = None;
                self.save();
            }
            Err(e) => self.error = Some(start_error(&e, self.settings.port)),
        }
    }

    fn stop(&mut self) {
        self.server = None;
    }

    /// The port box's text, as the port if it is one (1 to 65535), kept; the box is
    /// given the port back either way.
    fn take_port(&mut self) {
        let typed = self.port_text.trim().parse::<u16>().ok().filter(|p| *p > 0);
        if let Some(port) = typed.filter(|p| *p != self.settings.port) {
            self.settings.port = port;
            self.save();
        }
        self.port_text = self.settings.port.to_string();
    }

    fn save(&mut self) {
        if let Some(file) = &self.file {
            if let Err(e) = settings::save(file, &self.settings) {
                self.error = Some(format!("{} could not be written: {e}", settings::FILE));
            }
        }
    }

    fn url(&self) -> String {
        match &self.server {
            Some(server) => server.url(),
            None => url_of(self.settings.port),
        }
    }

    /// What turns while the assistant's call runs. The status bar lays its right side out
    /// from the right: this comes after all the buttons, at their left, and so moves
    /// nothing.
    pub(super) fn spinner(&self, ui: &mut egui::Ui) {
        if self.server.as_ref().is_some_and(|s| s.status().running > 0) {
            ui.spinner()
                .on_hover_text("MCP server — the assistant's call is running");
        }
    }

    /// The 🔌 at the right of the status bar, and the panel it opens.
    pub(super) fn button(&mut self, ui: &mut egui::Ui, limits: FileLimits) {
        let outdated = self.bridge_state(ui.input(|i| i.time)).outdated();
        let status = self.server.as_ref().map(Server::status);
        let working = status
            .as_ref()
            .and_then(|status| working_left(status, std::time::SystemTime::now()));
        let tip = match (&self.server, working) {
            (Some(server), Some(_)) => format!(
                "MCP server — an assistant is working with the app\nAt {}: click for its settings",
                server.url()
            ),
            (Some(server), None) => format!(
                "MCP server — on, at {}\nClick for its settings",
                server.url()
            ),
            (None, _) => {
                "MCP server — lets an AI assistant work with the app\nClick to set it up".to_owned()
            }
        };
        let tip = if outdated && working.is_none() {
            format!("MCP server — jsonquery-mcp is not this version's ({VERSION})\nClick to download and install it")
        } else {
            tip
        };
        // A small button the size of the others' glyphs, the icon painted in it in the
        // colour the button gives its text: green while an assistant works with the app,
        // grey otherwise, whether the server is on or not.
        let id = egui::Id::new("mcp_icon");
        let icon = Icon::new(ui, &egui::TextStyle::Button);
        let atoms = egui::Button::new(egui::Atom::custom(id, icon.size()))
            .small()
            .atom_ui(ui);
        if let Some(rect) = atoms.rect(id) {
            let color = if working.is_some() {
                ON_COLOR
            } else if outdated {
                ui.visuals().warn_fg_color
            } else {
                ui.style().interact(&atoms.response).text_color()
            };
            icon.paint(ui.painter(), rect, color);
        }
        // Grey again once the assistant has stopped, with nothing else to draw the bar.
        if let Some(left) = working {
            ui.ctx().request_repaint_after(left);
        }
        self.button_rect = Some(atoms.response.rect);
        let response = atoms.response.on_hover_text(tip);
        egui::Popup::from_toggle_button_response(&response)
            .align(egui::RectAlign::TOP_END)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| self.panel(ui, limits));
    }

    /// The panel. It keeps one width and the same rows whatever happens, so that
    /// nothing moves under the pointer: it hangs above the 🔌 and grows upwards, and a
    /// row that came or went would move every button above it.
    fn panel(&mut self, ui: &mut egui::Ui, limits: FileLimits) {
        ui.set_width(PANEL_WIDTH);
        ui.horizontal(|ui| {
            ui.strong("MCP server");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if self.server.is_some() {
                    if ui
                        .button("Stop")
                        .on_hover_text("Stop it: assistants are disconnected")
                        .clicked()
                    {
                        self.stop();
                    }
                } else if ui
                    .button("Start")
                    .on_hover_text("Listen on this computer only (127.0.0.1)")
                    .clicked()
                {
                    // A port typed and not yet left is the one meant.
                    self.take_port();
                    self.start(ui.ctx(), limits);
                }
            });
        });
        let now = ui.input(|i| i.time);
        egui::Grid::new("mcp_panel")
            .num_columns(2)
            .spacing([8.0, 6.0])
            .show(ui, |ui| {
                ui.label("Address");
                ui.horizontal(|ui| {
                    // As tall whether the port's box is in it or not, so that the panel
                    // keeps its height when the server starts or stops.
                    ui.set_min_height(ui.text_style_height(&egui::TextStyle::Monospace) + 4.0);
                    if self.server.is_some() {
                        ui.monospace(self.url());
                    } else {
                        ui.monospace("http://127.0.0.1:");
                        let edit = egui::TextEdit::singleline(&mut self.port_text)
                            .desired_width(48.0)
                            .font(egui::TextStyle::Monospace);
                        let response = ui.add(edit).on_hover_text("The port: 1 to 65535");
                        // Taken when the box is left (or Start clicked), whole: while it is
                        // typed, "70000" goes through 7000, which is a port too.
                        if response.lost_focus() {
                            self.take_port();
                        }
                        ui.monospace(jsonquery_mcp::PATH);
                    }
                });
                ui.end_row();

                ui.label("Allow");
                ui.horizontal(|ui| {
                    for access in Access::ALL {
                        let tip = match access {
                            Access::Read => "Read — look at documents, queries, results and the workspace, out of sight\nNothing in the window changes",
                            Access::Edit => "Edit — also open files, set the query, show values and Tools pages, save and delete\nYou are asked before a delete, a replace, a save to a file or a web address",
                        };
                        if ui
                            .radio(self.settings.access == access, access.label())
                            .on_hover_text(tip)
                            .clicked()
                            && self.settings.access != access
                        {
                            self.settings.access = access;
                            if let Some(server) = &self.server {
                                server.set_access(access);
                            }
                            self.save();
                        }
                    }
                    ui.add_space(8.0);
                    let mut always = self.settings.always_allow;
                    let edit = self.settings.access == Access::Edit;
                    let response = ui.add_enabled(edit, egui::Checkbox::new(&mut always, "Always allow"));
                    let response = if edit {
                        response.on_hover_text(ask::ALWAYS_TIP.split('\n').next().unwrap_or_default())
                    } else {
                        response.on_disabled_hover_text("Always allow — only with Edit: Read asks nothing")
                    };
                    if response.changed() {
                        self.settings.always_allow = always;
                        self.save();
                    }
                });
                ui.end_row();

                ui.label("Answers");
                ui.horizontal(|ui| {
                    // A row of sizes, not a drop-down: egui keeps one popup open at a
                    // time, and a drop-down's list would close the panel.
                    ui.spacing_mut().item_spacing.x = 2.0;
                    for size in PAGE_SIZES {
                        let chosen = self.settings.page == size;
                        let response = ui
                            .selectable_label(chosen, (size / 1_000).to_string())
                            .on_hover_text(format!(
                                "Answers — at most {} each; the rest comes a page at a time\nSmaller for a model with a small context (a local one)",
                                kb(size)
                            ));
                        if response.clicked() && !chosen {
                            self.settings.page = size;
                            if let Some(server) = &self.server {
                                server.set_page(size);
                            }
                            self.save();
                        }
                    }
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label("KB");
                    ui.weak(format!("≈ {} tokens", tokens(self.settings.page)));
                });
                ui.end_row();

                let state = self.bridge_state(now);
                let bridge = state.bridge().cloned();
                for (row, clients) in CLIENTS.iter().enumerate() {
                    ui.label(if row == 0 { "Add to" } else { "" });
                    ui.horizontal(|ui| {
                        for client in *clients {
                            let usable = !client.starts_bridge || bridge.is_some();
                            let info = ui.id().with(("info", client.name));
                            let mut label = egui::Atoms::new(client.name);
                            if client.link.is_some() {
                                label.push_right(egui::Atom::custom(info, INFO_ROOM));
                            }
                            let shown = ui
                                .add_enabled_ui(usable, |ui| {
                                    egui::Button::new(label).small().atom_ui(ui)
                                })
                                .inner;
                            let icon = shown.rect(info);
                            let button = shown.response;
                            // (The ⓘ has a tooltip of its own.)
                            let on_info = client.link.as_ref().zip(icon).is_some_and(
                                |(page, icon)| {
                                    info_link(ui, info, icon, button.rect, page).hovered()
                                },
                            );
                            let button = if on_info {
                                button
                            } else if usable {
                                button.on_hover_text(client.tip)
                            } else {
                                button.on_disabled_hover_text(format!(
                                    "{} — needs jsonquery-mcp\nDownload it below, then Install… it",
                                    client.name
                                ))
                            };
                            if button.clicked() {
                                ui.ctx().copy_text(self.configuration(client.name, bridge.as_ref()));
                                self.copied = Some((client.name, now));
                            }
                        }
                        // Said where it moves nothing: at the end of the last row.
                        if row + 1 == CLIENTS.len() {
                            if let Some((_, at)) =
                                self.copied.filter(|(_, at)| now - at < COPIED_SECS)
                            {
                                ui.weak("✔ Copied");
                                ui.ctx().request_repaint_after(
                                    std::time::Duration::from_secs_f64(COPIED_SECS - (now - at)),
                                );
                            }
                        }
                    });
                    ui.end_row();
                }
                // A build without jsonquery-mcp beside it (the Microsoft Store's): the
                // user's own copy, installed from its download. The row is there for the
                // whole run: whether the program is beside the app does not change.
                if !matches!(state, BridgeState::Beside(_)) {
                    ui.label("");
                    ui.horizontal(|ui| self.bridge_row(ui, &state, now));
                    ui.end_row();
                }
            });
        let mut start_with_app = self.settings.start_with_app;
        if ui
            .checkbox(&mut start_with_app, "Start it with JsonQuery")
            .changed()
        {
            self.settings.start_with_app = start_with_app;
            self.save();
        }
        ui.separator();
        // What it is doing: the same rows, filled or not.
        let status = self.server.as_ref().map(Server::status);
        let waiting = self.asks.waiting();
        let (first, first_tip, first_color) = match (&self.error, &status) {
            (None, Some(_)) if waiting > 0 => (
                if waiting == 1 {
                    "An assistant waits for your answer".to_owned()
                } else {
                    format!("{waiting} questions wait for your answer")
                },
                None,
                Some(ui.visuals().warn_fg_color),
            ),
            (Some(error), _) => (
                error.clone(),
                Some(error.clone()),
                Some(crate::theme::error_color(ui)),
            ),
            (None, None) => ("Not running".to_owned(), None, None),
            (None, Some(s)) if s.clients.is_empty() => {
                ("No assistant has connected yet".to_owned(), None, None)
            }
            (None, Some(s)) => {
                let names = s.clients.join(", ");
                (format!("Connected: {names}"), Some(names), None)
            }
        };
        status_line(ui, &first, first_tip.as_deref(), first_color);
        let calls = match &status {
            Some(s) if s.calls == 1 => "1 call".to_owned(),
            Some(s) if s.calls > 1 => format!("{} calls", s.calls),
            Some(_) => "No calls yet".to_owned(),
            None => String::new(),
        };
        status_line(ui, &calls, None, None);
        let recent = status.map(|s| s.recent).unwrap_or_default();
        for row in 0..SHOWN_CALLS {
            match recent.get(row) {
                Some(call) => {
                    let mark = if call.ok { "✔" } else { "✖" };
                    let line = format!(
                        "{mark} {}  {} ms  {}",
                        call.tool,
                        call.took.as_millis(),
                        ago(call.at)
                    );
                    let color = (!call.ok).then_some(crate::theme::error_color(ui));
                    status_line(ui, &line, call.error.as_deref(), color);
                }
                None => status_line(ui, "", None, None),
            }
        }
        ui.separator();
        if ui
            .small_button("New token")
            .on_hover_text("Assistants added with the old token must be added again")
            .clicked()
        {
            self.settings.token = settings::new_token();
            self.save();
            if self.server.is_some() {
                self.stop();
                self.start(ui.ctx(), limits);
            }
        }
    }

    /// Listen on this port (0: any free one), for the layout tests.
    #[cfg(test)]
    pub(super) fn use_port(&mut self, port: u16) {
        self.settings.port = port;
        self.port_text = port.to_string();
    }

    #[cfg(test)]
    pub(super) fn is_running(&self) -> bool {
        self.server.is_some()
    }

    /// Where the status bar's button was drawn last.
    #[cfg(test)]
    pub(super) fn button_rect(&self) -> Option<egui::Rect> {
        self.button_rect
    }

    /// What adds the server to the assistant `name` (one of the panel's buttons);
    /// `bridge` starts `jsonquery-mcp`, for those that start it themselves.
    /// Where `jsonquery-mcp` is: beside the app, else the user's copy (with its version).
    fn bridge_state(&mut self, now: f64) -> BridgeState {
        if let Some(beside) = bridge::bridge() {
            return BridgeState::Beside(beside.clone());
        }
        match self.downloaded_bridge(now) {
            Some(installed) => {
                let version = self.installed_version(&installed.command);
                BridgeState::Installed(installed, version)
            }
            None => BridgeState::Missing,
        }
    }

    /// What `program` says its version is, asked again only when the file changed.
    fn installed_version(&mut self, program: &Path) -> Result<String, String> {
        let meta = std::fs::metadata(program).ok();
        let (time, size) = (meta.as_ref().and_then(|m| m.modified().ok()), meta.map_or(0, |m| m.len()));
        match &self.installed_version {
            Some((t, s, version)) if *t == time && *s == size => version.clone(),
            _ => {
                let version = bridge::version_of(program);
                self.installed_version = Some((time, size, version.clone()));
                version
            }
        }
    }

    /// The row of a build without `jsonquery-mcp` beside it: the user's copy and its
    /// version, where to download this version's, and Install… for what was downloaded.
    fn bridge_row(&mut self, ui: &mut egui::Ui, state: &BridgeState, now: f64) {
        let note = self.install_note.as_ref().filter(|(result, at)| result.is_err() || now - at < INSTALLED_SECS);
        match (note, state) {
            (Some((Ok(version), at)), _) => {
                ui.weak(format!("✔ Installed jsonquery-mcp {version}"));
                ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(INSTALLED_SECS - (now - at)));
            }
            (Some((Err(why), _)), _) => {
                let text = egui::RichText::new("✖ Not installed").color(crate::theme::error_color(ui));
                ui.label(text).on_hover_text(why.as_str());
            }
            (None, BridgeState::Installed(_, Ok(version))) if version == VERSION => {
                ui.weak(format!("jsonquery-mcp {version}"))
                    .on_hover_text("jsonquery-mcp — installed beside mcp.json\nThe same version as JsonQuery");
            }
            (None, BridgeState::Installed(_, Ok(version))) => {
                ui.colored_label(ui.visuals().warn_fg_color, format!("jsonquery-mcp {version}"))
                    .on_hover_text(format!(
                        "jsonquery-mcp — {version}, JsonQuery is {VERSION}\nDownload this version's, then Install… it"
                    ));
            }
            (None, BridgeState::Installed(_, Err(why))) => {
                ui.colored_label(crate::theme::error_color(ui), "jsonquery-mcp")
                    .on_hover_text(format!("jsonquery-mcp — {why}\nDownload it again, then Install… it"));
            }
            (None, _) => {
                ui.weak("jsonquery-mcp")
                    .on_hover_text("jsonquery-mcp — for Claude Desktop, QuickAI and Jinson\nDownload it, then Install… the zip");
            }
        }
        ui.hyperlink_to("Download", bridge::download_url()).on_hover_text(format!(
            "Download — jsonquery-mcp {VERSION}, from GitHub\nThen Install… the zip: no need to unzip it"
        ));
        let folder = self.file.as_deref().and_then(Path::parent).map(Path::to_owned);
        let install = ui
            .add_enabled(folder.is_some(), egui::Button::new("Install…").small())
            .on_hover_text("Install… — the downloaded zip, or jsonquery-mcp itself\nIt goes beside mcp.json: what assistants were given stays");
        if let (true, Some(folder)) = (install.clicked(), folder) {
            let mut dialog = rfd::FileDialog::new().set_title("Install jsonquery-mcp");
            if cfg!(windows) {
                dialog = dialog.add_filter("jsonquery-mcp", &["zip", "exe"]);
            }
            if let Some(picked) = dialog.pick_file() {
                self.install_note = Some((bridge::install(&picked, &folder), now));
                self.downloaded = None;
                self.installed_version = None;
            }
        }
    }

    /// [`bridge::downloaded`] in the settings' folder, looked for at most once a second.
    fn downloaded_bridge(&mut self, now: f64) -> Option<bridge::Bridge> {
        let folder = self.file.as_deref()?.parent()?.to_owned();
        if !matches!(self.downloaded, Some((at, _)) if (0.0..1.0).contains(&(now - at))) {
            self.downloaded = Some((now, bridge::downloaded(&folder)));
        }
        self.downloaded.as_ref()?.1.clone()
    }

    fn configuration(&self, name: &str, bridge: Option<&bridge::Bridge>) -> String {
        let url = self.url();
        let bearer = format!("Bearer {}", self.settings.token);
        let (command, args) = bridge.map_or_else(
            || (bridge::FILE_NAME.to_owned(), Vec::new()),
            |b| (b.command.display().to_string(), b.args.clone()),
        );
        match name {
            // QuickAI takes the entry as a server's read-me gives it for Claude Desktop
            // ("Paste the JSON of a server's instructions"), and Jinson has its fields from it.
            "Claude Desktop" | "QuickAI" | "Jinson" => pretty(&serde_json::json!({
                "mcpServers": {SERVER_NAME: {"command": command, "args": args}}
            })),
            "Claude Code" => format!(
                "claude mcp add --transport http {SERVER_NAME} {url} --header \"Authorization: {bearer}\""
            ),
            "VS Code" => pretty(&serde_json::json!({
                "servers": {SERVER_NAME: {"type": "http", "url": url, "headers": {"Authorization": bearer}}}
            })),
            _ => pretty(&serde_json::json!({
                "mcpServers": {SERVER_NAME: {"type": "http", "url": url, "headers": {"Authorization": bearer}}}
            })),
        }
    }
}

/// One line of what the server is doing, cut to the panel's width (the whole of it on
/// hover), so that a long one takes no second row. An empty one keeps its row.
fn status_line(ui: &mut egui::Ui, text: &str, tip: Option<&str>, color: Option<egui::Color32>) {
    let mut rich = egui::RichText::new(if text.is_empty() { " " } else { text });
    rich = match color {
        Some(color) => rich.color(color),
        None => rich.weak(),
    };
    let response = ui.add(egui::Label::new(rich).truncate());
    if let Some(tip) = tip {
        response.on_hover_text(tip);
    }
}

/// A page's size, as the panel says it: "24 KB".
fn kb(bytes: usize) -> String {
    format!("{} KB", bytes / 1_000)
}

/// About how many tokens of a model a page is (about four bytes make one): "6,000".
fn tokens(bytes: usize) -> String {
    let tokens = bytes / 4;
    if tokens >= 1_000 {
        format!("{},{:03}", tokens / 1_000, tokens % 1_000)
    } else {
        tokens.to_string()
    }
}

fn pretty(value: &serde_json::Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_default()
}

/// What the panel says when the server could not start.
fn start_error(e: &io::Error, port: u16) -> String {
    match e.kind() {
        io::ErrorKind::AddrInUse => format!(
            "Port {port} is taken (by another JsonQuery?): stop that, or choose another port"
        ),
        io::ErrorKind::PermissionDenied => {
            format!("Port {port} may not be listened on here: choose another port")
        }
        _ => format!("The server could not start: {e}"),
    }
}

/// How long ago `at` was, in a few characters.
fn ago(at: std::time::SystemTime) -> String {
    let secs = at.elapsed().map_or(0, |d| d.as_secs());
    match secs {
        0..=59 => format!("{secs} s ago"),
        60..=3599 => format!("{} min ago", secs / 60),
        _ => format!("{} h ago", secs / 3600),
    }
}

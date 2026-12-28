//! The Agents tab: connecting agents, what they did and are doing, pausing them, and looking at their drafts.
//! Also shows on the map what they changed and pointed out.

use crate::{Chosen, Editor, history::ago, layers, server::Server, theme};
use eframe::egui::*;
use egui_phosphor::regular as icon;
use map_core::{Command, Map, StepInfo, file::MapFile, together::{self, Draft}};
use map_render::{export, library::Library};
use mapmaker::mcp::Now;
use std::{sync::{Arc, mpsc}, time::{Duration, Instant}};

/// How often to look for new drafts while the tab is open.
const LOOK_EVERY: Duration = Duration::from_secs(1);
/// Width of each picture when comparing.
const WIDTH: u32 = 1400;
/// How long the outline of what an agent just changed stays, in seconds.
const FLASH: f32 = 2.5;
/// An agent that asked for something this recently is at work.
const BUSY: Duration = Duration::from_secs(120);
/// How long a button says that it copied something, in seconds.
const COPIED: f64 = 1.5;
/// How long the mouse must stay in one spot to have meant it, in seconds.
const REST: f64 = 0.4;

type Pictures = Result<[ColorImage; 2], String>;

#[derive(Default)]
pub struct Agents {
    pub paused: bool,
    drafts: Vec<(Draft, usize)>,
    looked: Option<Instant>,
    comparing: Option<Compare>,
    /// Whether the person lets agents connect.
    pub allowed: bool,
    /// Only this port will do. Otherwise the usual one, or one near it.
    pub port: Option<u16>,
    server: Option<Server>,
    problem: String,
    changed: Option<(map_core::Rect, Instant)>,
}

struct Compare {
    draft: Draft,
    steps: Vec<String>,
    /// The map and the draft, once drawn.
    pictures: Option<Result<[TextureHandle; 2], String>>,
    receive: mpsc::Receiver<Pictures>,
}

enum Act {
    Undo(usize),
    Show(map_core::Rect),
    Compare(Draft),
}

/// The part of the map a step changed.
fn where_is(map: &Map, commands: &[Command]) -> Option<map_core::Rect> {
    let touched = together::Touched::by(commands);
    let points = touched.objects.iter().filter_map(|id| map.scene().objects.get(id)).flat_map(|o| o.points());
    let corners = touched.areas.iter().flat_map(|r| [r.min, r.max]);
    let r = map_core::Rect::around(&points.chain(corners).collect::<Vec<_>>(), 100.0)?;
    Some(map_core::Rect { min: r.min.map(|v| v.max(0.0)), max: [0, 1].map(|i| r.max[i].min(map.size()[i])) })
}

fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    Frame::new().fill(theme::RAISED).corner_radius(8.0).inner_margin(10.0).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui)
    }).inner
}

impl Agents {
    pub fn new(folder: &std::path::Path) -> Agents {
        Agents { paused: together::is_paused(folder), ..Agents::default() }
    }

    /// Starts or stops the server that agents connect to.
    pub fn connect(&mut self, ctx: &Context, on: bool) {
        (self.allowed, self.server, self.problem) = (on, None, String::new());
        if on {
            match Server::start(ctx, self.port) {
                Ok(s) => self.server = Some(s),
                Err(e) => self.problem = e,
            }
        }
    }

    /// Agents stay connected when another map is opened.
    pub fn keep_connection(&mut self, old: &mut Agents) {
        (self.allowed, self.port, self.server, self.problem) = (old.allowed, old.port, old.server.take(), std::mem::take(&mut old.problem));
    }

    /// The agent that is at work now.
    pub fn busy_one(&self) -> Option<String> {
        self.server.as_ref()?.agents().into_iter().find(|a| a.1 < BUSY).map(|a| a.0)
    }

    /// Outlines what an agent just did for a moment.
    pub fn just_changed(&mut self, map: &Map, commands: &[Command]) {
        self.changed = where_is(map, commands).map(|r| (r, Instant::now()));
    }
}

/// Keeps a place inside the part of the map that is worth seeing around it.
fn with_room(r: map_core::Rect, map: [f32; 2]) -> [[f32; 2]; 2] {
    let (mut min, mut max) = (r.min, r.max);
    for i in 0..2 {
        let more = (1000.0 - (max[i] - min[i])).max(0.0) / 2.0;
        (min[i], max[i]) = ((min[i] - more).max(0.0), (max[i] + more).min(map[i]));
    }
    [min, max]
}

impl Editor {
    /// Remembers what the person points at with the mouse, so that they can say "here" to an agent.
    /// Merely crossing the map on the way to another window doesn't count.
    pub fn note_pointer(&mut self, ctx: &Context, p: Pos2, at: [f32; 2]) {
        let (now, pressed) = ctx.input(|i| (i.time, i.pointer.any_pressed()));
        if p.distance(self.resting.0) > 4.0 {
            self.resting = (p, now);
        }
        let size = self.doc.map.size();
        if (pressed || now - self.resting.1 >= REST) && (0..2).all(|i| (0.0..=size[i]).contains(&at[i])) {
            self.pointed = Some(at);
        }
    }

    /// Lets connected agents know what is on screen, and moves the view if one asked for it.
    pub fn tell_agents(&mut self) {
        let Some(server) = &self.agents.server else { return };
        let layer = match self.layer {
            Chosen::Upper(id) => self.doc.map.scene().layers.iter().find(|l| l.id == id).map_or_else(String::new, |l| l.name.clone()),
            Chosen::Ground(l) => layers::ground_name(&self.doc.map.look(), l),
            Chosen::Base => "Base color".into(),
        };
        let folder = std::path::absolute(self.doc.folder()).unwrap_or_else(|_| self.doc.folder().into());
        let chosen = self.objects.chosen.iter().copied().collect();
        // Settings being dragged and strokes being drawn aren't in the file yet.
        let saved = self.doc.saved() && self.drawing.is_none() && !self.objects.dragging();
        server.tell(Now { folder, view: self.view, tool: format!("{:?}", self.tool), layer, selected: chosen, pointer: self.pointed }, saved);
        if self.drawing.is_none() && !self.objects.dragging() && self.shape.is_empty() && let Some(r) = server.go_to() {
            let room = with_room(r, self.doc.map.size());
            let seen = (0..2).all(|i| r.min[i] >= self.view.min[i] && r.max[i] <= self.view.max[i]);
            // On a view of the whole map, a town is in sight but too small to make out.
            let tiny = room[1][0] - room[0][0] < 0.25 * (self.view.max[0] - self.view.min[0]);
            if !seen || tiny {
                self.zoom_to(&room);
            }
        }
    }

    /// Draws what agents just changed and what they pointed out.
    pub fn agent_marks(&mut self, ctx: &Context, painter: &Painter, on_screen: impl Fn([f32; 2]) -> Pos2) {
        let outline = |r: &map_core::Rect, shown: f32| {
            let shape = Rect::from_min_max(on_screen(r.min), on_screen(r.max));
            // A single point, or something tiny on screen, still gets a ring one can see.
            let shape = shape.expand2((vec2(28.0, 28.0) - shape.size()).max(Vec2::ZERO) / 2.0);
            let round = 10.0_f32.min(shape.width().min(shape.height()) / 2.0);
            painter.rect_stroke(shape, round, Stroke::new(4.0, Color32::from_black_alpha(110).gamma_multiply(shown)), StrokeKind::Middle);
            painter.rect_stroke(shape, round, Stroke::new(2.0, theme::PICK.gamma_multiply(shown)), StrokeKind::Middle);
            shape
        };
        if let Some((r, when)) = &self.agents.changed {
            let left = FLASH - when.elapsed().as_secs_f32();
            if left > 0.0 {
                outline(r, left.min(1.0));
                ctx.request_repaint();
            } else {
                self.agents.changed = None;
            }
        }
        let marks = self.agents.server.as_ref().map(Server::marks).unwrap_or_default();
        let (mut close, mut go) = (None, None);
        for m in &marks {
            let shape = outline(&m.mark.area, 1.0);
            let in_view = self.map_area.contains(shape.center());
            // Kept inside the map view, so a place out of sight is still noticed at the edge.
            let at = Area::new(Id::unique(("pointed out", m.id))).order(Order::Middle).pivot(Align2::CENTER_BOTTOM).fixed_pos(shape.center_top() - vec2(0.0, 8.0)).constrain_to(self.map_area.shrink(8.0));
            at.show(ctx, |ui| {
                Frame::new().fill(theme::RAISED).stroke(Stroke::new(1.0, theme::PICK)).corner_radius(8.0).inner_margin(Margin::symmetric(10, 6)).show(ui, |ui| {
                    ui.set_max_width(300.0);
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.set_max_width(220.0);
                            ui.label(RichText::new(&m.mark.by).small().color(theme::MUTED));
                            if !m.mark.note.is_empty() {
                                ui.label(RichText::new(&m.mark.note).color(theme::TEXT));
                            }
                        });
                        if !in_view && theme::icon_button(ui, icon::CROSSHAIR, "Go there", true).clicked() {
                            go = Some(m.mark.area);
                        }
                        if theme::icon_button(ui, icon::X, "Close", true).clicked() {
                            close = Some(m.id);
                        }
                    });
                });
            });
        }
        if let (Some(id), Some(s)) = (close, &self.agents.server) {
            s.close_mark(id);
        }
        if let Some(r) = go {
            self.zoom_to(&with_room(r, self.doc.map.size()));
        }
    }

    /// How an agent connects, and which ones are connected.
    fn connection_card(&mut self, ui: &mut Ui) {
        let mut allowed = self.agents.allowed;
        let agents = self.agents.server.as_ref().map(Server::agents).unwrap_or_default();
        card(ui, |ui| {
            ui.checkbox(&mut allowed, "Let agents connect").on_hover_text("Runs an MCP server while the editor is open. Only programs on this computer can reach it.");
            for (name, last) in &agents {
                let (color, when) = if *last < BUSY { (theme::TEXT, "active now".to_owned()) } else { (theme::MUTED, format!("{} min ago", last.as_secs() / 60)) };
                ui.label(RichText::new(format!("{}  {name}, {when}", icon::PLUGS_CONNECTED)).small().color(color));
            }
            if !self.agents.problem.is_empty() {
                ui.label(RichText::new(format!("Agents can't connect: {}", self.agents.problem)).small().color(theme::DANGER));
            }
            let Some(address) = self.agents.server.as_ref().map(Server::address) else { return };
            CollapsingHeader::new(RichText::new("How to connect").small()).default_open(agents.is_empty()).show(ui, |ui| {
                let copy = |ui: &mut Ui, what: &str, hint: &str, text: String| {
                    let (id, now) = (ui.scope_id().with(what), ui.input(|i| i.time));
                    let copied = ui.data(|d| d.get_temp::<f64>(id)).is_some_and(|t| now - t < COPIED);
                    let face = if copied { format!("{}  Copied", icon::CHECK) } else { format!("{}  {what}", icon::COPY) };
                    if ui.add(Button::new(face).min_size(vec2(172.0, 0.0))).on_hover_text(hint).clicked() {
                        ui.ctx().copy_text(text);
                        ui.data_mut(|d| d.insert_temp(id, now));
                        ui.ctx().request_repaint_after(Duration::from_secs_f64(COPIED));
                    }
                };
                ui.label(RichText::new(&address).small().monospace().color(theme::TEXT));
                copy(ui, "Copy address", "For apps that ask for the address of an MCP server", address.clone());
                copy(ui, "Copy for Claude Code", "A command to run once in a terminal. Then start Claude Code", format!("claude mcp add --transport http --scope user mapmaker {address}"));
                copy(ui, "Copy for other apps", "Settings to add to the app's MCP settings", format!("{{ \"mcpServers\": {{ \"mapmaker\": {{ \"type\": \"http\", \"url\": \"{address}\" }} }} }}"));
            });
        });
        if allowed != self.agents.allowed {
            self.agents.connect(ui.ctx(), allowed);
        }
    }

    fn look_for_drafts(&mut self) {
        let folder = self.doc.folder().to_owned();
        self.agents.paused = together::is_paused(&folder);
        self.agents.drafts = together::drafts(&folder).into_iter().map(|d| {
            let steps = MapFile::open(&d.folder).map_or(0, |m| m.0.step_count().saturating_sub(d.base));
            (d, steps)
        }).collect();
        self.agents.looked = Some(Instant::now());
    }

    pub fn agents_panel(&mut self, ui: &mut Ui) {
        if self.agents.looked.is_none_or(|t| t.elapsed() >= LOOK_EVERY) {
            self.look_for_drafts();
        }
        let mut act = None;
        ui.horizontal(|ui| {
            let (symbol, text) = if self.agents.paused { (icon::PLAY, "Resume") } else { (icon::PAUSE, "Pause") };
            let hint = if self.agents.paused { "Let agents change this map again" } else { "Stop agents changing this map. They can still work in drafts." };
            if ui.button(format!("{symbol}  {text}")).on_hover_text(hint).clicked() {
                let on = !self.agents.paused;
                match together::set_paused(self.doc.folder(), on) {
                    Ok(()) => self.agents.paused = on,
                    Err(e) => self.message = format!("Could not pause: {e}"),
                }
            }
            let state = if self.agents.paused { "Only drafts can change" } else { "Changes appear here live" };
            ui.label(RichText::new(state).small().color(theme::MUTED));
        });
        ui.add_space(4.0);
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            self.connection_card(ui);
            ui.add_space(6.0);
            if !self.agents.drafts.is_empty() {
                theme::title(ui, "Drafts");
                for (d, steps) in &self.agents.drafts {
                    card(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.label(RichText::new(map_core::title(&d.name)).color(theme::TEXT));
                                let count = if *steps == 1 { "1 step".into() } else { format!("{steps} steps") };
                                let note = [d.by.clone(), count, ago(d.time)].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ");
                                ui.label(RichText::new(note).small().color(theme::MUTED));
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui.button("Compare").clicked() {
                                    act = Some(Act::Compare(d.clone()));
                                }
                            });
                        });
                    });
                }
                ui.add_space(6.0);
            }
            theme::title(ui, "Activity");
            let map = &self.doc.map;
            let steps: Vec<_> = map.history().enumerate().rev().filter(|(_, (info, _))| !info.by.is_empty()).take(100).map(|(i, (info, title))| (i, info.clone(), title)).collect();
            if steps.is_empty() {
                ui.label(RichText::new("Nothing yet. What agents change is listed here.").small().color(theme::MUTED));
            }
            for (i, info, title) in steps {
                let recent = StepInfo::now("", "").time.saturating_sub(info.time) < 30;
                card(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if theme::icon_button(ui, icon::ARROW_COUNTER_CLOCKWISE, "Undo only this step", true).clicked() {
                                act = Some(Act::Undo(i));
                            }
                            let area = where_is(map, map.step(i).1);
                            if theme::icon_button(ui, icon::CROSSHAIR, "Show where", area.is_some()).clicked() {
                                act = area.map(Act::Show);
                            }
                            ui.with_layout(Layout::top_down(Align::Min), |ui| {
                                ui.add(Label::new(RichText::new(title).color(theme::TEXT)).truncate());
                                let color = if recent { theme::TEXT } else { theme::MUTED };
                                ui.label(RichText::new(format!("{}, {}", info.by, ago(info.time))).small().color(color));
                            });
                        });
                    });
                });
            }
        });
        match act {
            Some(Act::Undo(i)) => self.undo_only(i),
            Some(Act::Show(r)) => self.zoom_to(&[r.min, r.max]),
            Some(Act::Compare(d)) => self.start_comparing(ui.ctx(), d),
            None => {}
        }
    }

    /// Takes one step out of the middle of the history.
    pub fn undo_only(&mut self, step: usize) {
        self.commit_all();
        let old = self.doc.map.commands().to_vec();
        match self.doc.undo_step(step) {
            Ok(()) => {
                self.show_changes(&old);
                self.message = "Took that step out. Redo puts it back.".into();
            }
            Err(e) => self.message = format!("Not undone: {e}"),
        }
    }

    /// Draws the map and a draft in the background.
    fn start_comparing(&mut self, ctx: &Context, draft: Draft) {
        let (now, folder, gpu) = (self.doc.map.clone(), self.doc.folder().to_owned(), self.gpu.clone());
        let changed = match MapFile::open(&draft.folder) {
            Ok((m, _)) => m,
            Err(e) => {
                self.message = format!("Could not open the draft: {e}");
                return;
            }
        };
        let steps = (draft.base.min(changed.step_count())..changed.step_count()).map(|i| changed.step(i)).map(|(info, c)| map_core::step_title(info, c)).collect();
        // The draft may use pictures this map doesn't.
        self.gpu.load_map(&Library::for_map(&folder), &changed);
        self.gpu.load_map(&self.catalog.library, &now);
        let (send, receive) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let s = export::Settings { width: WIDTH, ..Default::default() };
            let draw = |m: &Map| export::picture(&gpu, m, &s).map(|rgb| ColorImage::from_rgb([WIDTH as usize, s.height() as usize], &rgb));
            let _ = send.send(draw(&now).and_then(|a| Ok([a, draw(&changed)?])));
            ctx.request_repaint();
        });
        self.agents.comparing = Some(Compare { draft, steps, pictures: None, receive });
    }

    pub fn compare_window(&mut self, ctx: &Context) {
        let [w, h] = self.doc.map.size();
        let Some(c) = &mut self.agents.comparing else { return };
        if c.pictures.is_none() && let Ok(p) = c.receive.try_recv() {
            c.pictures = Some(p.map(|[a, b]| [("map", a), ("draft", b)].map(|(n, i)| ctx.load_texture(n, i, TextureOptions::LINEAR))));
        }
        let (mut accept, mut discard, mut close) = (false, false, false);
        let screen = ctx.content_rect().size();
        let modal = Modal::new(Id::unique("compare")).show(ctx, |ui| {
            let width = ((screen.x - 140.0) / 2.0).min((screen.y - 260.0) * w / h).max(200.0);
            theme::title(ui, &map_core::title(&c.draft.name));
            let size = vec2(width, width * h / w);
            ui.horizontal(|ui| {
                for (i, name) in ["Your map", "Draft"].into_iter().enumerate() {
                    ui.vertical(|ui| {
                        match &c.pictures {
                            Some(Ok(p)) => _ = ui.image((p[i].id(), size)),
                            Some(Err(e)) => _ = ui.allocate_ui(size, |ui| ui.label(e)),
                            None => _ = ui.allocate_ui(size, |ui| ui.centered_and_justified(|ui| ui.spinner())),
                        }
                        ui.label(RichText::new(name).small().color(theme::MUTED));
                    });
                }
            });
            let shown = c.steps.iter().take(4).cloned().collect::<Vec<_>>().join(", ");
            let more = c.steps.len().saturating_sub(4);
            let text = if c.steps.is_empty() { "No changes yet".into() } else if more > 0 { format!("{shown} and {more} more") } else { shown };
            ui.label(text);
            ui.add_space(6.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                accept = ui.add_enabled_ui(!c.steps.is_empty(), |ui| theme::primary_button(ui, "Add to map")).inner.clicked();
                close = ui.button("Close").clicked();
                discard = ui.button("Discard draft").on_hover_text("Its files are kept in drafts/.put-away").clicked();
            });
        });
        close |= modal.should_close();
        let draft = c.draft.clone();
        if accept {
            self.accept(&draft);
        } else if discard && let Err(e) = together::put_away(&draft) {
            self.message = format!("Could not discard the draft: {e}");
        }
        if accept || discard || close {
            self.agents.comparing = None;
            self.agents.looked = None;
        }
    }

    fn accept(&mut self, draft: &Draft) {
        self.commit_all();
        let old = self.doc.map.commands().to_vec();
        match together::with_draft(&self.doc.map, draft) {
            Ok(map) => {
                self.doc.set(map);
                self.gpu_follow(&old);
                self.message = match together::put_away(draft) {
                    Ok(()) => "Added the draft to the map. Each of its steps can be undone.".into(),
                    Err(e) => format!("Added the draft, but could not put it away: {e}"),
                };
            }
            Err(e) => self.message = format!("Not added: {e}"),
        }
    }

    /// Shows a map that may use pictures that were only just added.
    pub fn gpu_follow(&mut self, old: &[Command]) {
        self.catalog.library = Arc::new(self.catalog.library.refreshed());
        self.message = self.gpu.load_map(&self.catalog.library, &self.doc.map).join("; ");
        self.show_changes(old);
    }
}

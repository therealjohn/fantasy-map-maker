//! The Agents tab: what agents did and are doing, pausing them, and looking at their drafts.

use crate::{Editor, history::ago, theme};
use eframe::egui::*;
use egui_phosphor::regular as icon;
use map_core::{Command, Map, StepInfo, file::MapFile, together::{self, Draft}};
use map_render::{export, library::Library};
use std::{sync::{Arc, mpsc}, time::{Duration, Instant}};

/// How often to look for new drafts while the tab is open.
const LOOK_EVERY: Duration = Duration::from_secs(1);
/// Width of each picture when comparing.
const WIDTH: u32 = 1400;

type Pictures = Result<[ColorImage; 2], String>;

#[derive(Default)]
pub struct Agents {
    pub paused: bool,
    drafts: Vec<(Draft, usize)>,
    looked: Option<Instant>,
    comparing: Option<Compare>,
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
}

impl Editor {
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
                ui.label(RichText::new("Nothing yet. Agents use the mapmaker command line or its MCP server; the README shows how to connect one.").small().color(theme::MUTED));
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

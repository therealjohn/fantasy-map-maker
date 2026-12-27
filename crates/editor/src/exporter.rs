//! The export window. Exporting runs in the background, so the map can be edited meanwhile.

use crate::{Editor, theme::{self, Units, segmented, setting}, toast::Next};
use eframe::egui::*;
use map_core::{Map, objects::Kind};
use map_render::{Gpu, Show, export::{self, Format, Progress, Settings}, gamedata};
use std::{path::{Path, PathBuf}, sync::{Arc, atomic::Ordering::Relaxed, mpsc}, time::{Duration, Instant}};

#[derive(Clone, Copy, PartialEq, Debug)]
enum Part {
    Map,
    View,
    Drawn,
}

const SIZES: [(u32, &str); 6] = [(1024, "1K"), (2048, "2K"), (4096, "4K"), (6144, "6K"), (8192, "8K"), (16384, "16K")];

enum Done {
    Estimate(Settings, Result<u64, String>),
    Browsed(PathBuf),
    Exported(Result<PathBuf, String>),
}

pub struct Exporter {
    pub open: bool,
    /// Exports a folder for a game instead of a picture.
    for_game: bool,
    game: gamedata::Options,
    settings: Settings,
    part: Part,
    /// The area drawn on the map, and whether the next drag draws it.
    drawn: Option<map_core::Rect>,
    pub drawing: Option<Option<[f32; 2]>>,
    as_shown: bool,
    notes: bool,
    per_layer: bool,
    file: String,
    folder: PathBuf,
    /// The settings last measured, and the result. Measuring waits for changes to stop.
    estimate: Option<(Settings, Result<u64, String>)>,
    wanted: Option<(Settings, Instant)>,
    measuring: bool,
    running: Option<Arc<Progress>>,
    pub last: Option<PathBuf>,
    send: mpsc::Sender<Done>,
    receive: mpsc::Receiver<Done>,
}

impl Exporter {
    pub fn new(map_folder: &Path) -> Exporter {
        let (send, receive) = mpsc::channel();
        Exporter {
            open: false,
            for_game: false,
            game: gamedata::Options::default(),
            settings: Settings { tile: 1024, ..Settings::default() },
            part: Part::Map,
            drawn: None,
            drawing: None,
            as_shown: false,
            notes: false,
            per_layer: false,
            file: map_folder.file_name().unwrap_or_default().to_string_lossy().into_owned(),
            folder: map_folder.join("exports"),
            estimate: None,
            wanted: None,
            measuring: false,
            running: None,
            last: None,
            send,
            receive,
        }
    }

    /// Where the image goes. Never an existing file: a number is added instead.
    fn path(&self, map: &Map) -> PathBuf {
        let name = |n: u32| {
            let number = if n > 1 { format!("-{n}") } else { String::new() };
            self.folder.join(format!("{}{number}.{}", self.file.trim(), self.settings.format.extension()))
        };
        let free = |p: &PathBuf| {
            let files = if self.per_layer { export::per_layer(map, &self.settings, p).into_iter().map(|f| f.1).collect() } else { vec![p.clone()] };
            files.iter().all(|f| !f.exists())
        };
        (1..).map(name).find(free).expect("numbers don't run out")
    }

    fn background(&self, ctx: &Context, job: impl FnOnce() -> Done + Send + 'static) {
        let (send, ctx) = (self.send.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = send.send(job());
            ctx.request_repaint();
        });
    }

    /// The same folder every time, so that a game can keep reading from it.
    fn game_folder(&self) -> PathBuf {
        self.folder.join(format!("{}-game", self.file.trim()))
    }

    /// Returns true to start.
    fn game_options(&mut self, ui: &mut Ui) -> bool {
        ui.label("A folder for a game to read: map.json with everything on the map, a mask of the land, one for each ground texture, and the pictures used.");
        ui.add_space(4.0);
        ui.label(RichText::new("Width of the masks").color(theme::MUTED));
        segmented(ui, &mut self.game.width, &[(1024, "1K"), (2048, "2K"), (4096, "4K"), (8192, "8K")], 22.0);
        ui.checkbox(&mut self.game.images, "Copy the pictures of stamps and textures");
        ui.checkbox(&mut self.game.notes, "Include notes");
        ui.label(RichText::new("Hidden layers and objects are left out.").small());
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.add(TextEdit::singleline(&mut self.file).desired_width(200.0));
            ui.label("-game");
            if ui.button("Browse...").clicked() {
                let _ = std::fs::create_dir_all(&self.folder);
                let (folder, name) = (std::path::absolute(&self.folder).unwrap_or_default(), self.file.clone());
                self.background(ui.ctx(), move || Done::Browsed(rfd::FileDialog::new().set_title("Folder for game data").set_directory(&folder).pick_folder().unwrap_or(folder).join(name)));
            }
        });
        let folder = self.game_folder();
        ui.label(RichText::new(format!("In {}", self.folder.display())).small());
        let problem = if map_core::file::folder_name(&self.file).is_none() { Some("Give it a name.".to_owned()) } else { gamedata::check_folder(&folder).err() };
        let mut start = false;
        ui.horizontal(|ui| {
            let text = problem.clone().unwrap_or_else(|| if folder.exists() { "Replaces the game data there now".into() } else { String::new() });
            ui.label(RichText::new(text).color(if problem.is_some() { theme::DANGER } else { theme::MUTED }));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if let Some(p) = self.progress() {
                    if ui.button("Cancel").clicked() {
                        self.cancel();
                    }
                    ui.add(ProgressBar::new(p).desired_width(120.0));
                } else {
                    start = ui.add_enabled_ui(problem.is_none(), |ui| theme::primary_button(ui, "Export")).inner.clicked();
                }
            });
        });
        start
    }

    /// Out of 1, while an export is running.
    pub fn progress(&self) -> Option<f32> {
        self.running.as_ref().map(|p| p.done.load(Relaxed) as f32 / 1000.0)
    }

    pub fn cancel(&self) {
        if let Some(p) = &self.running {
            p.cancel.store(true, Relaxed);
        }
    }
}

/// Stamps whose own image has clearly fewer pixels than the export will draw them with.
fn soft_stamps(gpu: &Gpu, map: &Map, s: &Settings) -> Vec<String> {
    let mut largest = std::collections::BTreeMap::new();
    for o in map.scene().objects.values() {
        if let Kind::Stamp(st) = &o.kind {
            let size: &mut f32 = largest.entry(st.image.as_str()).or_default();
            *size = size.max(st.size);
        }
    }
    largest.into_iter().filter(|(name, size)| gpu.images.height(name).is_some_and(|h| h * 1.3 < size * s.ppu())).map(|(n, _)| map_core::title(n)).collect()
}

/// Opens Explorer with a file selected.
/// Opens it in the program that usually opens such files.
pub fn open_file(path: &Path) {
    let _ = std::process::Command::new("explorer").arg(std::path::absolute(path).unwrap_or(path.into())).spawn();
}

pub fn reveal(path: &Path) {
    let path = std::path::absolute(path).unwrap_or(path.into());
    let _ = std::process::Command::new("explorer").arg(format!("/select,{}", path.display())).spawn();
}

impl Editor {
    /// Collects finished background work. Call every frame.
    pub fn export_update(&mut self) {
        while let Ok(done) = self.exporter.receive.try_recv() {
            match done {
                Done::Estimate(s, result) => {
                    self.exporter.measuring = false;
                    self.exporter.estimate = Some((s, result));
                }
                Done::Browsed(p) => {
                    if let (Some(folder), Some(name)) = (p.parent(), p.file_stem()) {
                        self.exporter.folder = folder.into();
                        self.exporter.file = name.to_string_lossy().into_owned();
                    }
                }
                Done::Exported(result) => {
                    self.exporter.running = None;
                    match result {
                        Ok(p) => {
                            let text = format!("Exported {}", p.file_name().unwrap_or_default().to_string_lossy());
                            self.say(text, vec![("Open", Next::OpenFile(p.clone())), ("Show in folder", Next::ShowFile(p.clone()))]);
                            self.exporter.last = Some(p);
                        }
                        Err(e) => self.message = format!("Not exported: {e}"),
                    }
                }
            }
        }
    }

    pub fn export_window(&mut self, ctx: &Context) {
        if !self.exporter.open || self.exporter.drawing.is_some() {
            return;
        }
        let mut open = true;
        let (view, whole, show) = (self.view, self.doc.map.area(), self.show);
        let mut start = false;
        Window::new("Export").open(&mut open).collapsible(false).resizable(false).anchor(Align2::RIGHT_TOP, vec2(-280.0, 100.0)).show(ctx, |ui| {
            ui.set_width(380.0);
            let x = &mut self.exporter;
            segmented(ui, &mut x.for_game, &[(false, "Picture"), (true, "Game data")], 24.0);
            ui.add_space(4.0);
            if x.for_game {
                start = x.game_options(ui);
                return;
            }
            let s = &mut x.settings;
            ui.label(RichText::new("Part of the map").color(theme::MUTED));
            ui.horizontal(|ui| {
                segmented(ui, &mut x.part, &[(Part::Map, "Whole map"), (Part::View, "What I see"), (Part::Drawn, "An area")], 22.0);
                if x.part == Part::Drawn && (ui.button("Draw").on_hover_text("Drag across the map to choose the area").clicked() || x.drawn.is_none()) {
                    x.drawing = Some(None);
                }
            });
            s.region = match x.part {
                Part::Map => whole,
                Part::View => view,
                Part::Drawn => x.drawn.unwrap_or(whole),
            };
            ui.add_space(2.0);
            ui.label(RichText::new("Width").color(theme::MUTED));
            ui.horizontal(|ui| {
                let mut width = s.width;
                segmented(ui, &mut width, &SIZES, 22.0);
                s.width = width;
            });
            ui.horizontal(|ui| {
                ui.add(DragValue::new(&mut s.width).range(16..=65_536).speed(8.0));
                ui.label(format!("by {} pixels", s.height()));
            });
            ui.add_space(2.0);
            ui.label(RichText::new("Format").color(theme::MUTED));
            segmented(ui, &mut s.format, &[(Format::Png, "PNG"), (Format::Jpeg, "JPEG"), (Format::Webp, "WebP")], 22.0);
            if s.format != Format::Png {
                let mut q = s.quality as f32 / 100.0;
                setting(ui, "Quality", &mut q, 0.01..=1.0, Units::Percent);
                s.quality = (q * 100.0).round() as u8;
            }
            if s.format != Format::Jpeg {
                ui.checkbox(&mut s.transparent, "Transparent where layers are hidden");
                ui.checkbox(&mut x.per_layer, "One image per layer");
            } else {
                (s.transparent, x.per_layer) = (false, false);
            }
            ui.checkbox(&mut x.as_shown, "Leave out what I have hidden with Show");
            ui.checkbox(&mut x.notes, "Include notes");
            s.show = if x.as_shown { show } else { Show::ALL };
            s.show.notes &= x.notes;

            ui.add_space(4.0);
            let [a, b] = [s.region.min, s.region.max];
            // The editor's own picture is a good preview: it is drawn the same way.
            let wide = 380.0f32.min(220.0 * (b[0] - a[0]) / (b[1] - a[1]));
            let size = vec2(wide, wide * (b[1] - a[1]) / (b[0] - a[0]));
            let picture = self.screen.thumbnail(&self.state, &self.gpu, self.doc.map.scene(), s.show, size * ui.pixels_per_point(), s.region, &self.canvas);
            ui.vertical_centered(|ui| ui.add(Image::new((picture, size))));
            let soft = soft_stamps(&self.gpu, &self.doc.map, s);
            if !soft.is_empty() {
                let more = if soft.len() > 3 { format!(" and {} more", soft.len() - 3) } else { String::new() };
                let text = format!("These stamps are smaller than they will be drawn, so they will look soft: {}{more}", soft.iter().take(3).cloned().collect::<Vec<_>>().join(", "));
                ui.label(RichText::new(text).small().color(theme::DANGER));
            }

            let extension = s.format.extension();
            ui.horizontal(|ui| {
                ui.add(TextEdit::singleline(&mut x.file).desired_width(200.0));
                ui.label(format!(".{extension}"));
                if ui.button("Browse...").clicked() {
                    let _ = std::fs::create_dir_all(&x.folder);
                    let (folder, name) = (std::path::absolute(&x.folder).unwrap_or_default(), x.file.clone());
                    x.background(ui.ctx(), move || match rfd::FileDialog::new().set_title("Export to").set_directory(&folder).set_file_name(&name).save_file() {
                        Some(p) => Done::Browsed(p),
                        None => Done::Browsed(folder.join(name)),
                    });
                }
            });
            ui.label(RichText::new(format!("In {}", x.folder.display())).small());
            let problem = x.settings.check().err().or_else(|| (map_core::file::folder_name(&x.file).is_none()).then(|| "Give the file a name.".into()));
            let size = match (&problem, &x.estimate) {
                (Some(p), _) => p.clone(),
                (_, Some((s, Ok(bytes)))) if *s == x.settings => format!("About {}", megabytes(*bytes)),
                _ => "Working out the file size...".into(),
            };
            ui.horizontal(|ui| {
                ui.label(RichText::new(size).color(if problem.is_some() { theme::DANGER } else { theme::MUTED }));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if let Some(p) = x.progress() {
                        if ui.button("Cancel").clicked() {
                            x.cancel();
                        }
                        ui.add(ProgressBar::new(p).desired_width(120.0));
                    } else {
                        start = ui.add_enabled_ui(problem.is_none(), |ui| theme::primary_button(ui, "Export")).inner.clicked();
                    }
                });
            });
        });
        self.exporter.open = open;
        if start && self.exporter.for_game {
            self.start_game_export(ctx);
        } else if start {
            self.start_export(ctx);
        }
        if !self.exporter.for_game {
            self.measure(ctx);
        }
    }

    fn start_export(&mut self, ctx: &Context) {
        let x = &mut self.exporter;
        let (path, s, per_layer) = (x.path(&self.doc.map), x.settings.clone(), x.per_layer);
        let progress = Arc::new(Progress::default());
        x.running = Some(progress.clone());
        let (gpu, map) = (self.gpu.clone(), self.doc.map.clone());
        let repaint = ctx.clone();
        self.message.clear();
        x.background(ctx, move || {
            let run = |map: &Map| -> Result<PathBuf, String> {
                std::fs::create_dir_all(path.parent().unwrap_or(Path::new("."))).map_err(|e| e.to_string())?;
                let files = if per_layer { export::per_layer(map, &s, &path) } else { vec![(s, path.clone())] };
                for (s, p) in &files {
                    export::export(&gpu, map, s, p, &progress)?;
                }
                files.first().map(|f| f.1.clone()).ok_or_else(|| "every layer is hidden".into())
            };
            let result = run(&map);
            repaint.request_repaint();
            Done::Exported(result)
        });
    }

    fn start_game_export(&mut self, ctx: &Context) {
        let x = &mut self.exporter;
        let progress = Arc::new(Progress::default());
        x.running = Some(progress.clone());
        let (folder, options) = (x.game_folder(), x.game);
        let (gpu, map, library) = (self.gpu.clone(), self.doc.map.clone(), self.catalog.library.clone());
        self.message.clear();
        x.background(ctx, move || {
            Done::Exported(gamedata::save(&gpu, &map, &library, &options, &folder, &progress).map(|_| folder.join("map.json")))
        });
    }

    /// Works out the file size once the settings have been still for a moment.
    fn measure(&mut self, ctx: &Context) {
        let x = &mut self.exporter;
        if x.settings.check().is_err() || x.estimate.as_ref().is_some_and(|(s, _)| *s == x.settings) || x.running.is_some() {
            return;
        }
        if x.wanted.as_ref().is_none_or(|(s, _)| *s != x.settings) {
            x.wanted = Some((x.settings.clone(), Instant::now()));
        }
        let wait = Duration::from_millis(400);
        if x.measuring || x.wanted.as_ref().is_some_and(|(_, t)| t.elapsed() < wait) {
            return ctx.request_repaint_after(wait);
        }
        x.measuring = true;
        let (gpu, map, s) = (self.gpu.clone(), self.doc.map.clone(), x.settings.clone());
        x.background(ctx, move || {
            let size = export::estimate_bytes(&gpu, &map, &s);
            Done::Estimate(s, size)
        });
    }

    /// Drags out the area to export.
    pub fn draw_export_area(&mut self, ctx: &Context, r: &Response, to_map: impl Fn(Pos2) -> [f32; 2]) -> Option<map_core::Rect> {
        let start = self.exporter.drawing?;
        let (down, released, at) = ctx.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_released(), i.pointer.latest_pos()));
        let at = to_map(at?);
        let size = self.doc.map.size();
        let at = [0, 1].map(|i| at[i].clamp(0.0, size[i]));
        if down && r.contains_pointer() {
            self.exporter.drawing = Some(Some(at));
        }
        let from = start?;
        let area = map_core::Rect::around(&[from, at], 0.0)?;
        if released {
            self.exporter.drawing = None;
            if area.max[0] - area.min[0] > 20.0 && area.max[1] - area.min[1] > 20.0 {
                self.exporter.drawn = Some(area);
            } else {
                self.exporter.part = Part::Map;
            }
        }
        Some(area)
    }
}

fn megabytes(bytes: u64) -> String {
    let mb = bytes as f64 / 1_048_576.0;
    if mb >= 10.0 { format!("{mb:.0} MB") } else if mb >= 0.1 { format!("{mb:.1} MB") } else { format!("{} KB", bytes / 1024) }
}

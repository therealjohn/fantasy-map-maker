//! The texture catalog panel. Listing, reading and copying files all happen on
//! background threads, so a big library never holds up drawing.

use crate::theme;
use eframe::egui::*;
use egui_phosphor::regular as icon;
use map_core::{Coast, Layer, Map};
use map_render::{Gpu, library::{Entry, Kind, Library, Source, Thumbnail}};
use std::{collections::{BTreeSet, HashMap}, path::PathBuf, sync::{Arc, Condvar, Mutex, mpsc}};

const WORKERS: usize = 3;
/// Previews kept ready. Others are fetched again when they scroll into view.
const KEEP: usize = 600;
/// Previews sent to the graphics card per frame.
const PER_FRAME: usize = 6;

/// What to do once an image is ready to draw with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Then {
    Brush,
    Ground(Layer),
    /// Place it, with the others in its set.
    Stamp,
    /// Add it to the stamps being placed, or take it out.
    AlsoStamp,
    /// Use it for the chosen stamps, keeping their place and size.
    Swap,
    /// Repeat it along a line.
    LineStamp,
    /// Put it behind the chosen labels, or behind a label style.
    Plate,
    /// Fill a line or shape with it.
    ObjectFill,
    /// Use it, with the others in its set, for generated mountains, hills or trees.
    Nature(NatureKind),
    /// Files changed on disk: draw the map again.
    Redraw,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NatureKind {
    Mountains,
    Hills,
    Trees,
}

impl Then {
    pub fn kind(self) -> Kind {
        match self {
            Then::Stamp | Then::AlsoStamp | Then::Swap | Then::LineStamp | Then::Plate | Then::Nature(_) => Kind::Stamp,
            _ => Kind::Ground,
        }
    }

    /// Every picture this needs when one is clicked.
    fn needs(self, library: &Library, name: &str) -> Vec<String> {
        let set = if matches!(self, Then::Stamp | Then::Nature(_)) { library.variants(name) } else { vec![name] };
        set.into_iter().map(str::to_owned).collect()
    }

    fn asks_for(self) -> &'static str {
        match self {
            Then::Ground(Layer::Land) => "Pick a texture for the land",
            Then::Ground(Layer::Water) => "Pick a texture for the water",
            Then::Nature(NatureKind::Mountains) => "Pick a stamp for the mountains",
            Then::Nature(NatureKind::Hills) => "Pick a stamp for the hills",
            Then::Nature(NatureKind::Trees) => "Pick a stamp for the trees",
            Then::Swap => "Pick a stamp to swap in",
            Then::LineStamp => "Pick a stamp to repeat",
            Then::Plate => "Pick a stamp to put behind the words",
            _ => "Pick a texture to fill with",
        }
    }
}

/// Something the editor has to do.
pub enum Event {
    Ready(String, Then),
    Message(String),
}

#[allow(clippy::large_enum_variant)] // only a few exist at once
enum Done {
    Preview(String, Source, Result<Thumbnail, String>),
    Library(Library, String),
    Loaded(String, Then, Vec<String>),
    Picked(Vec<PathBuf>),
    Message(String),
}

struct Preview {
    source: Source,
    /// None while it is being made.
    ready: Option<Result<(TextureHandle, bool), String>>,
    seen: u64,
}

type Job = (Arc<Library>, Entry);

#[derive(Default)]
struct Queue {
    /// Previews to make, and whether the workers should stop.
    jobs: Mutex<(Vec<Job>, bool)>,
    wake: Condvar,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Filter {
    All,
    Favorites,
    Used,
}

type ListKey = (String, Option<String>, Filter, u64, usize, Kind);

pub struct Catalog {
    pub library: Arc<Library>,
    /// Counts up whenever the library or favourites change.
    version: u64,
    /// What the next image clicked is for, if it isn't the tool in use.
    pub pick_for: Option<Then>,
    /// The texture being read from disk.
    loading: Option<String>,
    previews: HashMap<String, Preview>,
    queue: Arc<Queue>,
    send: mpsc::Sender<Done>,
    receive: mpsc::Receiver<Done>,
    search: String,
    pack: Option<String>,
    filter: Filter,
    list: (Option<ListKey>, Vec<Entry>),
    /// Folders waiting for the person to choose between linking and copying.
    folders: Vec<PathBuf>,
    focused: bool,
    frame: u64,
    /// Puts the cursor in the search box on the next frame.
    pub focus_search: bool,
    /// The last textures used, newest first.
    pub recent: Vec<String>,
    /// Pictures the map uses that the library doesn't have, for this version and number of changes.
    missing: ((u64, usize, usize), Vec<String>),
    /// The window that finds them is open.
    pub finding: bool,
}

impl Drop for Catalog {
    fn drop(&mut self) {
        self.queue.jobs.lock().expect("not poisoned").1 = true;
        self.queue.wake.notify_all();
    }
}

impl Catalog {
    pub fn new(ctx: &Context, library: Library) -> Catalog {
        let (send, receive) = mpsc::channel();
        let queue = Arc::new(Queue::default());
        for _ in 0..WORKERS {
            let (queue, send, ctx) = (queue.clone(), send.clone(), ctx.clone());
            std::thread::spawn(move || loop {
                let mut jobs = queue.jobs.lock().expect("not poisoned");
                let (library, entry) = loop {
                    if jobs.1 {
                        return;
                    }
                    // Newest first: that is what is on screen now.
                    match jobs.0.pop() {
                        Some(j) => break j,
                        None => jobs = queue.wake.wait(jobs).expect("not poisoned"),
                    }
                };
                drop(jobs);
                let made = library.thumbnail(&entry);
                let _ = send.send(Done::Preview(entry.name, entry.source, made));
                ctx.request_repaint();
            });
        }
        Catalog {
            library: Arc::new(library), version: 0, pick_for: None, loading: None, previews: HashMap::new(),
            queue, send, receive, search: String::new(), pack: None, filter: Filter::All, list: (None, vec![]), folders: vec![], focused: true, frame: 0, focus_search: false, recent: vec![], missing: ((u64::MAX, 0, 0), vec![]), finding: false,
        }
    }

    /// Runs something in the background and brings back its result.
    fn spawn(&self, ctx: &Context, job: impl FnOnce() -> Done + Send + 'static) {
        let (send, ctx) = (self.send.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = send.send(job());
            ctx.request_repaint();
        });
    }

    /// Gets a texture ready to draw with, then reports `Event::Ready`.
    pub fn load(&mut self, ctx: &Context, gpu: &Arc<Gpu>, name: &str, then: Then) {
        self.loading = Some(name.into());
        let (gpu, library, name) = (gpu.clone(), self.library.clone(), name.to_owned());
        self.spawn(ctx, move || {
            let problems = if then.kind() == Kind::Stamp {
                gpu.load_stamps(&library, &then.needs(&library, &name).into_iter().collect())
            } else {
                gpu.load(&library, &BTreeSet::from([name.clone()]))
            };
            Done::Loaded(name, then, problems)
        });
    }

    /// Makes the next image clicked count for something else.
    pub fn ask(&mut self, then: Then) {
        self.pick_for = Some(then);
        self.focus_search = true;
    }

    fn refresh(&self, ctx: &Context, message: String) {
        let library = self.library.clone();
        self.spawn(ctx, move || Done::Library(library.refreshed(), message));
    }

    /// Copies images and folders into the library.
    fn copy_in(&self, ctx: &Context, files: Vec<PathBuf>) {
        let library = self.library.clone();
        self.spawn(ctx, move || {
            let added = library.copy_in(&files);
            let library = library.refreshed();
            let seams = added.names.iter().filter(|n| library.get(n).is_some_and(|e| e.kind == Kind::Ground && library.thumbnail(e).is_ok_and(|t| t.seam))).count();
            let mut text = format!("Added {}", count(added.names.len(), "image"));
            if seams > 0 {
                text += &format!(". {seams} may show seams when repeated");
            }
            if let Some(first) = added.problems.first() {
                text += &format!(". {} skipped: {first}", added.problems.len());
            }
            Done::Library(library, text)
        });
    }

    fn link(&self, ctx: &Context, folders: Vec<PathBuf>) {
        let library = self.library.clone();
        self.spawn(ctx, move || {
            let problems: Vec<_> = folders.iter().filter_map(|f| library.link(f).err()).collect();
            let before = library.entries.len();
            let library = library.refreshed();
            let text = format!("Linked {}", count(library.entries.len().saturating_sub(before), "new image"));
            Done::Library(library, if problems.is_empty() { text } else { problems.join("; ") })
        });
    }

    /// Accepts files dropped on the window or chosen in a dialog.
    fn accept(&mut self, ctx: &Context, paths: Vec<PathBuf>) {
        let (folders, files): (Vec<_>, Vec<_>) = paths.into_iter().partition(|p| p.is_dir());
        self.folders.extend(folders);
        if !files.is_empty() {
            self.copy_in(ctx, files);
        }
    }

    /// Call every frame. Collects finished background work and dropped files.
    pub fn update(&mut self, ctx: &Context, gpu: &Arc<Gpu>, map: &Map) -> Vec<Event> {
        self.frame += 1;
        let (dropped, focused) = ctx.input(|i| (i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect::<Vec<_>>(), i.focused));
        if !dropped.is_empty() {
            self.accept(ctx, dropped);
        }
        if focused && !self.focused {
            // The person may have edited art in another program.
            self.refresh(ctx, String::new());
        }
        self.focused = focused;

        let mut events = vec![];
        let mut previews = 0;
        while previews < PER_FRAME {
            let Ok(done) = self.receive.try_recv() else { break };
            match done {
                Done::Preview(name, source, made) => {
                    previews += 1;
                    let stamp = self.library.get(&name).is_some_and(|e| e.kind == Kind::Stamp);
                    let ready = made.map(|t| {
                        let solid = t.rgba.iter().skip(3).step_by(4).all(|a| *a > 250);
                        let rgba = if stamp { t.rgba } else { opaque(t.rgba) };
                        let image = ColorImage::from_rgba_unmultiplied([t.width as usize, t.height as usize], &rgba);
                        (ctx.load_texture(&name, image, TextureOptions::LINEAR_REPEAT), if stamp { solid } else { t.seam })
                    });
                    if let Some(p) = self.previews.get_mut(&name).filter(|p| p.source == source) {
                        p.ready = Some(ready);
                    }
                }
                Done::Library(library, message) => {
                    let mut told = library.problems.clone();
                    told.extend((!message.is_empty()).then_some(message));
                    if !told.is_empty() {
                        events.push(Event::Message(told.join("; ")));
                    }
                    self.library = Arc::new(library);
                    self.version += 1;
                    let (mut stamps, mut names) = map.scene().images();
                    names.extend(map.textures());
                    names.retain(|n| self.library.get(n).is_some() && !gpu.is_loaded(&self.library, n));
                    stamps.retain(|n| self.library.get(n).is_some() && !gpu.has_stamp(&self.library, n));
                    if !names.is_empty() || !stamps.is_empty() {
                        let (gpu, library) = (gpu.clone(), self.library.clone());
                        self.spawn(ctx, move || {
                            let mut problems = gpu.load(&library, &names);
                            problems.extend(gpu.load_stamps(&library, &stamps));
                            Done::Loaded(String::new(), Then::Redraw, problems)
                        });
                    }
                }
                Done::Loaded(name, then, problems) => {
                    let current = then == Then::Redraw || self.loading.as_ref() == Some(&name);
                    if current && then != Then::Redraw {
                        self.loading = None;
                    }
                    if !problems.is_empty() {
                        events.push(Event::Message(problems.join("; ")));
                    }
                    // If another texture was clicked meanwhile, only the last one counts.
                    if current && (problems.is_empty() || then == Then::Redraw) {
                        events.push(Event::Ready(name, then));
                    }
                }
                Done::Picked(paths) => self.accept(ctx, paths),
                Done::Message(m) => events.push(Event::Message(m)),
            }
        }
        if previews == PER_FRAME {
            ctx.request_repaint();
        }
        if self.previews.len() > KEEP {
            let recent = self.frame.saturating_sub(2);
            self.previews.retain(|_, p| p.seen >= recent);
        }
        events
    }

    /// The pictures this map uses that can't be found.
    pub fn missing(&mut self, map: &Map) -> &[String] {
        let key = (self.version, map.commands().len(), map.undone().len());
        if self.missing.0 != key {
            self.missing = (key, self.library.missing(map).into_iter().collect());
        }
        &self.missing.1
    }

    /// Asks for the file of a missing picture and copies it into the library.
    fn find_file(&self, ctx: &Context, name: String) {
        let library = self.library.clone();
        self.spawn(ctx, move || {
            let picked = rfd::FileDialog::new().set_title(format!("Find {name}")).add_filter("Images", &["png", "jpg", "jpeg", "webp", "tga", "bmp"]).pick_file();
            let Some(file) = picked else { return Done::Message(String::new()) };
            match library.copy_as(&file, &name) {
                Ok(()) => Done::Library(library.refreshed(), format!("Found {name}")),
                Err(e) => Done::Message(e),
            }
        });
    }

    /// Changes the saved part of the library here and on disk.
    pub fn save_change(&mut self, ctx: &Context, change: impl FnOnce(&mut map_render::library::Saved) + Clone + Send + 'static) {
        change.clone()(&mut Arc::make_mut(&mut self.library).saved);
        self.version += 1;
        let library = self.library.clone();
        self.spawn(ctx, move || Done::Message(library.update(change).err().unwrap_or_default()));
    }

    pub fn save_coast(&mut self, ctx: &Context, name: String, coast: Coast) {
        self.save_change(ctx, move |s| {
            s.coasts.insert(name, coast);
        });
    }

    // ---- interface ----

    /// The preview for an entry, asking for it if needed.
    fn preview(&mut self, e: &Entry) -> Option<&Result<(TextureHandle, bool), String>> {
        let fresh = self.previews.get(&e.name).is_some_and(|p| p.source == e.source);
        if !fresh {
            self.previews.insert(e.name.clone(), Preview { source: e.source.clone(), ready: None, seen: self.frame });
            self.queue.jobs.lock().expect("not poisoned").0.push((self.library.clone(), e.clone()));
            self.queue.wake.notify_one();
        }
        let p = self.previews.get_mut(&e.name).expect("just added");
        p.seen = self.frame;
        p.ready.as_ref()
    }

    /// A small picture of a texture, once it is ready.
    pub fn small_preview(&mut self, name: &str) -> Option<TextureId> {
        let library = self.library.clone();
        self.preview(library.get(name)?)?.as_ref().ok().map(|(t, _)| t.id())
    }

    /// The same for a stamp, with its size.
    pub fn stamp_preview(&mut self, name: &str) -> Option<(TextureId, Vec2)> {
        let library = self.library.clone();
        self.preview(library.get(name)?)?.as_ref().ok().map(|(t, _)| (t.id(), t.resolution_vec2()))
    }

    pub fn used(&mut self, name: &str) {
        self.recent.retain(|n| n != name);
        self.recent.insert(0, name.into());
        self.recent.truncate(7);
    }

    fn update_list(&mut self, map: &Map, kind: Kind) {
        let used = if self.filter == Filter::Used { map.commands().len() + map.undone().len() * 1_000_003 } else { 0 };
        let key = (self.search.clone(), self.pack.clone(), self.filter, self.version, used, kind);
        if self.list.0.as_ref() == Some(&key) {
            return;
        }
        let look = map.look();
        let mut names: BTreeSet<&str> = map.commands().iter().filter_map(|c| c.texture()).collect();
        names.extend([look.land_ground.texture.as_str(), look.water_ground.texture.as_str()]);
        let placed = if self.filter == Filter::Used { map.scene().images() } else { Default::default() };
        names.extend(placed.0.iter().chain(&placed.1).map(String::as_str));
        let wanted = |e: &&Entry| {
            e.kind == kind && self.pack.as_ref().is_none_or(|p| e.pack == *p || e.pack.strip_prefix(p.as_str()).is_some_and(|rest| rest.starts_with('/')))
                && match self.filter {
                    Filter::All => true,
                    Filter::Favorites => self.library.saved.favorites.contains(&e.name),
                    Filter::Used => names.contains(e.name.as_str()),
                }
        };
        let list = self.library.search(&self.search).filter(wanted).cloned().collect();
        self.list = (Some(key), list);
    }

    fn add_menu(&mut self, ui: &mut Ui) {
        let button = theme::icon_button(ui, icon::PLUS, "Add your own textures", true);
        Popup::menu(&button).show(|ui| {
            ui.set_width(190.0);
            let (images, folder) = (ui.button("Add images..."), ui.button("Add a folder..."));
            let start = |ui: &Ui, choose: fn() -> Option<Vec<PathBuf>>| self.spawn(ui.ctx(), move || Done::Picked(choose().unwrap_or_default()));
            if images.clicked() {
                start(ui, || rfd::FileDialog::new().set_title("Add textures").add_filter("Images", &["png", "jpg", "jpeg", "webp", "tga", "bmp"]).pick_files());
            }
            if folder.clicked() {
                start(ui, || rfd::FileDialog::new().set_title("Add a folder of textures").pick_folders());
            }
        });
    }

    /// Changes what an image is used as.
    fn set_kind(&mut self, ctx: &Context, name: String, kind: Kind) {
        let library = self.library.clone();
        self.previews.remove(&name);
        self.spawn(ctx, move || {
            let problem = library.update(|s| s.kinds.insert(name.clone(), kind)).err();
            let what = if kind == Kind::Stamp { "a stamp" } else { "a ground texture" };
            Done::Library(library.refreshed(), problem.unwrap_or_else(|| format!("{} is now {what}", map_core::title(&name))))
        });
    }

    /// Draws the panel. `now` is what a click is for, and `selected` the images in use for that.
    pub fn show(&mut self, ui: &mut Ui, map: &Map, gpu: &Arc<Gpu>, now: Then, selected: &[String]) -> Option<Event> {
        let kind = self.pick_for.unwrap_or(now).kind();
        let (many, one) = if kind == Kind::Stamp { ("Stamps", "stamp") } else { ("Textures", "texture") };
        ui.horizontal(|ui| {
            theme::title(ui, many);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| self.add_menu(ui));
        });
        let search = ui.add(TextEdit::singleline(&mut self.search).hint_text(format!("Search {}s", one)).desired_width(f32::INFINITY).margin(Margin::symmetric(8, 6)));
        if std::mem::take(&mut self.focus_search) {
            search.request_focus();
        }
        theme::segmented(ui, &mut self.filter, &[(Filter::All, "All"), (Filter::Favorites, "Favorites"), (Filter::Used, "In this map")], 22.0);
        let packs: Vec<String> = self.library.packs().into_iter().map(str::to_owned).collect();
        if packs.len() > 1 {
            ComboBox::from_id_salt("pack").width(ui.available_width()).selected_text(self.pack.as_deref().unwrap_or("Every folder")).show_ui(ui, |ui| {
                ui.selectable_value(&mut self.pack, None, "Every folder");
                for p in packs {
                    ui.selectable_value(&mut self.pack, Some(p.clone()), p);
                }
            });
        }
        if let Some(then) = self.pick_for {
            ui.horizontal(|ui| {
                ui.label(RichText::new(then.asks_for()).color(theme::TEXT));
                if ui.small_button("Cancel").clicked() {
                    self.pick_for = None;
                }
            });
        }
        self.update_list(map, kind);
        if self.list.1.is_empty() {
            let text = match self.filter {
                Filter::Favorites if self.search.is_empty() => format!("No favorites yet. Right-click a {one} to add it."),
                _ if self.search.trim().is_empty() => "Nothing here.".into(),
                _ => format!("No {one}s match \"{}\".", self.search.trim()),
            };
            ui.label(text);
            return None;
        }

        let selected = match self.pick_for {
            Some(Then::Ground(layer)) => vec![map.look().ground(layer).texture.clone()],
            Some(_) => vec![],
            None => selected.to_vec(),
        };
        let mut chosen = None;
        let width = ((ui.available_width() - 18.0) / 2.0).floor();
        let rows = self.list.1.len().div_ceil(2);
        ScrollArea::vertical().auto_shrink(false).show_rows(ui, theme::card_height(width), rows, |ui, range| {
            for row in range {
                ui.horizontal(|ui| {
                    ui.add_space(2.0);
                    for i in row * 2..(row * 2 + 2).min(self.list.1.len()) {
                        let e = self.list.1[i].clone();
                        let favorite = self.library.saved.favorites.contains(&e.name);
                        let loading = self.loading.as_ref() == Some(&e.name);
                        let on = selected.contains(&e.name);
                        let (image, note) = match self.preview(&e) {
                            Some(Ok((t, seam))) => (Some((t.id(), t.resolution_vec2())), seam.then(|| if kind == Kind::Stamp { "This image has no see-through parts, so it will show as a rectangle" } else { "Edges don't line up, so repeats will show" }.to_owned())),
                            Some(Err(problem)) => (None, Some(problem.clone())),
                            None => (None, None),
                        };
                        let marks = theme::Marks { selected: on, favorite, warning: note.is_some(), loading, stamp: kind == Kind::Stamp };
                        let r = theme::texture_card(ui, width, image, &map_core::title(&e.name), marks);
                        let r = r.on_hover_ui(|ui| tooltip(ui, &e, image, note.as_deref()));
                        if r.clicked() {
                            let more = now == Then::Stamp && ui.input(|i| i.modifiers.shift);
                            chosen = Some((e.name.clone(), self.pick_for.unwrap_or(if more { Then::AlsoStamp } else { now })));
                        }
                        r.context_menu(|ui| {
                            let uses: &[(&str, Then)] = if kind == Kind::Stamp {
                                &[("Place this", Then::Stamp), ("Add to the stamps being placed", Then::AlsoStamp), ("Swap into the selected stamps", Then::Swap)]
                            } else {
                                &[("Paint with this", Then::Brush), ("Use for all land", Then::Ground(Layer::Land)), ("Use for all water", Then::Ground(Layer::Water))]
                            };
                            for &(text, then) in uses {
                                if ui.button(text).clicked() {
                                    chosen = Some((e.name.clone(), then));
                                }
                            }
                            ui.separator();
                            if ui.button(if favorite { "Remove from favorites" } else { "Add to favorites" }).clicked() {
                                let name = e.name.clone();
                                self.save_change(ui.ctx(), move |s| {
                                    if !s.favorites.remove(&name) {
                                        s.favorites.insert(name);
                                    }
                                });
                            }
                            let other = if kind == Kind::Stamp { ("This is a ground texture", Kind::Ground) } else { ("This is a stamp", Kind::Stamp) };
                            if ui.button(other.0).clicked() {
                                self.set_kind(ui.ctx(), e.name.clone(), other.1);
                            }
                            ui.menu_button("Tags", |ui| self.tag_menu(ui, &e.name));
                        });
                    }
                });
            }
        });
        let (name, then) = chosen?;
        self.pick_for = None;
        let ready = if then.kind() == Kind::Stamp {
            then.needs(&self.library, &name).iter().all(|n| gpu.has_stamp(&self.library, n))
        } else {
            gpu.is_loaded(&self.library, &name)
        };
        if ready {
            self.loading = None;
            return Some(Event::Ready(name, then));
        }
        self.load(ui.ctx(), gpu, &name, then);
        None
    }

    /// Edits the tags of one image, or adds them to every image listed.
    fn tag_menu(&mut self, ui: &mut Ui, name: &str) {
        ui.set_width(210.0);
        let id = ui.scope_id().with(name);
        let now = self.library.saved.tags.get(name).map(|t| t.iter().cloned().collect::<Vec<_>>().join(", ")).unwrap_or_default();
        let mut text: String = ui.data(|d| d.get_temp(id)).unwrap_or(now);
        ui.add(TextEdit::singleline(&mut text).hint_text("snow, north").desired_width(f32::INFINITY));
        let tags: BTreeSet<String> = text.split(',').map(|t| t.trim().to_lowercase()).filter(|t| !t.is_empty()).collect();
        ui.data_mut(|d| d.insert_temp(id, text));
        if ui.button("Save").clicked() {
            let (name, tags) = (name.to_owned(), tags.clone());
            self.save_change(ui.ctx(), move |s| {
                if tags.is_empty() { s.tags.remove(&name) } else { s.tags.insert(name, tags) };
            });
            ui.close();
        }
        let listed: Vec<String> = self.list.1.iter().map(|e| e.name.clone()).collect();
        if ui.add_enabled(!tags.is_empty(), Button::new(format!("Add to all {} listed", listed.len()))).clicked() {
            self.save_change(ui.ctx(), move |s| listed.into_iter().for_each(|n| s.tags.entry(n).or_default().extend(tags.iter().cloned())));
            ui.close();
        }
    }

    /// Things drawn over the whole window: the drop hint, and the question about folders.
    pub fn overlay(&mut self, ctx: &Context) {
        if ctx.input(|i| !i.raw.hovered_files.is_empty()) {
            let p = ctx.layer_painter(LayerId::new(Order::Foreground, Id::unique("drop hint")));
            p.rect_filled(ctx.content_rect(), 0.0, Color32::from_black_alpha(170));
            p.text(ctx.content_rect().center(), Align2::CENTER_CENTER, "Drop images or folders to add them to your library", FontId::proportional(22.0), theme::TEXT);
        }
        if self.folders.is_empty() {
            return;
        }
        let names: Vec<_> = self.folders.iter().map(|f| f.display().to_string()).collect();
        let (mut link, mut copy, mut cancel) = (false, false, false);
        let modal = Modal::new(Id::unique("folders")).show(ctx, |ui| {
            ui.set_width(430.0);
            theme::title(ui, if names.len() == 1 { "Add this folder?" } else { "Add these folders?" });
            for n in names.iter().take(6) {
                ui.label(RichText::new(n).color(theme::TEXT));
            }
            ui.add_space(6.0);
            ui.label("Link it if the art may change, such as a game's own folder. Files stay where they are, and maps follow your edits.");
            ui.label("Copy it to keep a separate version inside your maps folder.");
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                link = theme::primary_button(ui, "Link").clicked();
                copy = ui.button("Copy").clicked();
                cancel = ui.button("Cancel").clicked();
            });
        });
        if link {
            let folders = std::mem::take(&mut self.folders);
            self.link(ctx, folders);
        } else if copy {
            let folders = std::mem::take(&mut self.folders);
            self.copy_in(ctx, folders);
        } else if cancel || modal.should_close() {
            self.folders.clear();
        }
    }
}

impl crate::Editor {
    /// Lists the pictures that can't be found, with a way to find each one.
    pub fn missing_window(&mut self, ctx: &Context) {
        if !self.catalog.finding {
            return;
        }
        let missing = self.catalog.missing(&self.doc.map).to_vec();
        let mut close = false;
        let modal = Modal::new(Id::unique("missing")).show(ctx, |ui| {
            ui.set_width(430.0);
            theme::title(ui, "Missing pictures");
            if missing.is_empty() {
                ui.label("Every picture this map uses was found.");
            } else {
                ui.label("These show as a checkerboard. Choose a file for each, and it is copied into your library under that name.");
            }
            ui.add_space(4.0);
            ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                for name in &missing {
                    ui.horizontal(|ui| {
                        ui.set_height(30.0);
                        ui.label(RichText::new(name).color(theme::TEXT));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.add_space(10.0);
                            if ui.button("Find file...").clicked() {
                                self.catalog.find_file(ui.ctx(), name.clone());
                            }
                        });
                    });
                }
            });
            if !self.message.is_empty() {
                ui.label(RichText::new(&self.message).color(theme::TEXT));
            }
            ui.add_space(6.0);
            close = ui.button("Close").clicked();
        });
        if close || modal.should_close() {
            self.catalog.finding = false;
        }
    }
}

fn tooltip(ui: &mut Ui, e: &Entry, image: Option<(TextureId, Vec2)>, note: Option<&str>) {
    ui.set_max_width(260.0);
    ui.label(RichText::new(&e.name).color(theme::TEXT));
    if let Some((id, size)) = image {
        // Four repeats side by side, so any seam is easy to see.
        let repeats = if e.kind == Kind::Stamp { 1.0 } else { 2.0 };
        let shown = size * (240.0 / size.x.max(size.y));
        ui.add(Image::new((id, shown)).uv(Rect::from_min_max(Pos2::ZERO, pos2(repeats, repeats))));
    }
    if let Some(note) = note {
        ui.label(RichText::new(note).small().color(theme::DANGER));
    }
    ui.label(RichText::new(format!("{}. Right-click for more.", e.pack)).small());
}

/// Ground textures cover everything, so see-through parts are shown solid, as they are on the map.
fn opaque(mut rgba: Vec<u8>) -> Vec<u8> {
    rgba.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p[3] = 255);
    rgba
}

fn count(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

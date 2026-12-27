//! Image export. Large images are drawn in tiles, so any size works on any graphics card.

use crate::{Canvas, Gpu, Pixels, Show, Use, copy_out, stage::{Frame, Stage}};
use map_core::{Map, Rect, objects::{Holds, Id}};
use std::{fs::File, io::{BufWriter, Write}, path::{Path, PathBuf}, sync::{atomic::{AtomicBool, AtomicU32, Ordering::Relaxed}, mpsc}};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Png,
    Jpeg,
    Webp,
}

impl Format {
    pub fn of(path: &Path) -> Result<Format, String> {
        match path.extension().unwrap_or_default().to_string_lossy().to_lowercase().as_str() {
            "png" => Ok(Format::Png),
            "jpg" | "jpeg" => Ok(Format::Jpeg),
            "webp" => Ok(Format::Webp),
            _ => Err("the file name must end in .png, .jpg or .webp".into()),
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Format::Png => "png",
            Format::Jpeg => "jpg",
            Format::Webp => "webp",
        }
    }

    /// The longest side the format can store.
    pub fn largest(self) -> u32 {
        match self {
            Format::Png => 65_536,
            Format::Jpeg => 65_535,
            Format::Webp => 16_383,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// The part of the map to export, in map units.
    pub region: Rect,
    /// Width of the image in pixels.
    pub width: u32,
    pub format: Format,
    /// 1 to 100. PNG ignores it, because it is always exact.
    pub quality: u8,
    /// Leaves out the base color, so hidden and faded layers become see-through. Not for JPEG.
    pub transparent: bool,
    pub show: Show,
    /// Exports just this layer of objects or grid.
    pub only: Option<Id>,
    /// Pixels drawn at once, each way. Smaller tiles leave more time for other drawing.
    pub tile: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { region: Rect { min: [0.0; 2], max: map_core::USUAL_SIZE }, width: 4096, format: Format::Png, quality: 90, transparent: false, show: Show { notes: false, ..Show::ALL }, only: None, tile: 2048 }
    }
}

impl Settings {
    /// The usual settings for all of a map.
    pub fn whole(map: &Map) -> Settings {
        Settings { region: map.area(), ..Settings::default() }
    }

    /// Pixels per map unit.
    pub fn ppu(&self) -> f32 {
        self.width as f32 / (self.region.max[0] - self.region.min[0])
    }

    pub fn height(&self) -> u32 {
        ((self.region.max[1] - self.region.min[1]) * self.ppu()).round().max(1.0) as u32
    }

    pub fn check(&self) -> Result<(), String> {
        let (w, h) = (self.width, self.height());
        let most = self.format.largest();
        if w < 16 || h < 16 {
            return Err("the image must be at least 16 pixels each way".into());
        }
        if w.max(h) > most {
            return Err(format!("{} images can be at most {most} pixels, not {}", self.format.extension(), w.max(h)));
        }
        if self.ppu() > 32.0 {
            return Err("that is too close; choose a smaller size or a larger area".into());
        }
        if self.transparent && self.format == Format::Jpeg {
            return Err("JPEG images can't be transparent; use PNG or WebP".into());
        }
        if !(64..=8192).contains(&self.tile) || !(1..=100).contains(&self.quality) {
            return Err("tiles must be 64 to 8192 pixels, and quality 1 to 100".into());
        }
        Ok(())
    }

    fn channels(&self) -> usize {
        if self.transparent { 4 } else { 3 }
    }

    /// The corner of the image, in pixels of the whole map at this scale.
    fn corner(&self) -> [u32; 2] {
        self.region.min.map(|v| (v * self.ppu()).round() as u32)
    }

    fn painter(&self, gpu: &Gpu, map: &Map, w: u32, h: u32) -> Painter {
        let mut canvas = Canvas::new(gpu, &map.look(), self.ppu(), w, h, Use::Export);
        canvas.set_transparent(self.transparent);
        canvas.set_show(gpu, self.show);
        let mut stage = Stage::default();
        stage.set(gpu, map.scene(), &self.show, self.only);
        let frame = (!stage.is_empty()).then(|| Frame::new(gpu, w, h));
        Painter { canvas, stage, frame, transparent: self.transparent }
    }
}

/// Draws one tile of the image after another.
struct Painter {
    canvas: Canvas,
    stage: Stage,
    /// Not needed for ground alone.
    frame: Option<Frame>,
    transparent: bool,
}

impl Painter {
    fn draw(&mut self, gpu: &Gpu, map: &Map, x: u32, y: u32, w: u32, h: u32) -> Pixels {
        self.canvas.move_to(gpu, x, y);
        self.canvas.draw(gpu, map);
        let Some(frame) = &mut self.frame else { return self.canvas.copy_out(gpu, w, h) };
        self.stage.draw(gpu, frame, [x as f32, y as f32], self.canvas.ppu, &[&self.canvas], None, self.transparent);
        copy_out(gpu, frame.texture(), 0, w, h)
    }
}

/// Follows an export from another thread.
#[derive(Debug, Default)]
pub struct Progress {
    /// Out of 1000.
    pub done: AtomicU32,
    pub cancel: AtomicBool,
}

fn png_encoder<W: Write>(out: W, w: u32, h: u32, channels: usize) -> Result<png::Writer<W>, String> {
    let mut e = png::Encoder::new(out, w, h);
    e.set_color(if channels == 4 { png::ColorType::Rgba } else { png::ColorType::Rgb });
    e.set_depth(png::BitDepth::Eight);
    e.set_compression(png::Compression::Fast);
    e.write_header().map_err(|e| e.to_string())
}

pub fn save_png(path: &Path, w: u32, h: u32, rgb: &[u8]) -> Result<(), String> {
    let file = File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
    png_encoder(BufWriter::new(file), w, h, 3)?.write_image_data(rgb).map_err(|e| e.to_string())
}

/// Writes a finished picture in a format that needs all of it at once.
fn encode<W: Write>(mut out: W, s: &Settings, w: u32, h: u32, data: &[u8]) -> Result<(), String> {
    match s.format {
        Format::Png => png_encoder(out, w, h, s.channels())?.write_image_data(data).map_err(|e| e.to_string()),
        Format::Jpeg => image::codecs::jpeg::JpegEncoder::new_with_quality(out, s.quality)
            .encode(data, w, h, image::ExtendedColorType::Rgb8)
            .map_err(|e| e.to_string()),
        Format::Webp => {
            let e = if s.transparent { webp::Encoder::from_rgba(data, w, h) } else { webp::Encoder::from_rgb(data, w, h) };
            let mut config = webp::WebPConfig::new().map_err(|_| "could not start the WebP encoder")?;
            // The usual method, 4, takes two minutes at the largest size. Images that big can also
            // outgrow a limit inside the format unless the encoder may simplify a little.
            let limit = if w.max(h) > 8192 { 100 } else { 0 };
            (config.quality, config.method, config.thread_level, config.partition_limit) = (s.quality as f32, 2, 1, limit);
            let bytes = e.encode_advanced(&config).map_err(|e| format!("could not make the WebP image: {e:?}"))?;
            out.write_all(&bytes).map_err(|e| e.to_string())
        }
    }
}

/// Exports an image. The file only appears once it is complete.
pub fn export(gpu: &Gpu, map: &Map, s: &Settings, path: &Path, progress: &Progress) -> Result<(), String> {
    s.check()?;
    let mut partial = path.as_os_str().to_owned();
    partial.push(".partial");
    let partial = PathBuf::from(partial);
    let file = File::create(&partial).map_err(|e| format!("{}: {e}", partial.display()))?;
    draw(gpu, map, s, file, progress)
        .and_then(|_| std::fs::rename(&partial, path).map_err(|e| format!("{}: {e}", path.display())))
        .inspect_err(|_| {
            let _ = std::fs::remove_file(&partial);
        })
}

fn draw(gpu: &Gpu, map: &Map, s: &Settings, file: File, progress: &Progress) -> Result<(), String> {
    let (w, h, tile, channels) = (s.width, s.height(), s.tile, s.channels());
    let [left, top] = s.corner();
    let mut painter = s.painter(gpu, map, tile.min(w), tile.min(h));
    let tiles = w.div_ceil(tile) * h.div_ceil(tile);
    std::thread::scope(|scope| {
        let (send, receive) = mpsc::sync_channel::<Vec<u8>>(1);
        let (give_back, reuse) = mpsc::channel::<Vec<u8>>();
        let writer = scope.spawn(move || -> Result<(), String> {
            let file = BufWriter::with_capacity(1 << 20, file);
            if s.format != Format::Png {
                let mut all = Vec::with_capacity(w as usize * h as usize * channels);
                receive.into_iter().for_each(|band| all.extend_from_slice(&band));
                // If drawing stopped early, its own error is the one that matters.
                return if all.len() == w as usize * h as usize * channels { encode(file, s, w, h, &all) } else { Ok(()) };
            }
            let mut png = png_encoder(file, w, h, channels)?;
            let mut out = png.stream_writer_with_size(1 << 20).map_err(|e| e.to_string())?;
            for band in receive {
                out.write_all(&band).map_err(|e| e.to_string())?;
                let _ = give_back.send(band);
            }
            out.finish().map_err(|e| e.to_string())
        });
        let mut problem = None;
        'bands: for (row, y) in (0..h).step_by(tile as usize).enumerate() {
            let rows = tile.min(h - y);
            let mut pixels = vec![];
            for (column, x) in (0..w).step_by(tile as usize).enumerate() {
                if progress.cancel.load(Relaxed) {
                    problem = Some("cancelled".to_owned());
                    break 'bands;
                }
                pixels.push((x, painter.draw(gpu, map, left + x, top + y, tile.min(w - x), rows)));
                progress.done.store((row as u32 * w.div_ceil(tile) + column as u32 + 1) * 950 / tiles, Relaxed);
            }
            gpu.wait();
            let mut band = reuse.try_recv().unwrap_or_default();
            band.resize(w as usize * rows as usize * channels, 0);
            for (x, p) in &pixels {
                if let Err(e) = p.write(&mut band, w as usize, *x as usize, channels) {
                    problem = Some(e);
                    break 'bands;
                }
            }
            if send.send(band).is_err() {
                break; // the writer stopped; its error is returned below
            }
        }
        drop(send);
        let written = writer.join().expect("the image writer crashed");
        progress.done.store(1000, Relaxed);
        problem.map_or(written, Err)
    })
}

/// Draws a picture in memory, as RGB. For sizes that fit on the graphics card at once.
pub fn picture(gpu: &Gpu, map: &Map, s: &Settings) -> Result<Vec<u8>, String> {
    let (w, h) = (s.width, s.height());
    let [x, y] = s.corner();
    let pixels = s.painter(gpu, map, w, h).draw(gpu, map, x, y, w, h);
    gpu.wait();
    let mut out = vec![0; w as usize * h as usize * 3];
    pixels.write(&mut out, w as usize, 0, 3)?;
    Ok(out)
}

/// Draws a picture of any size in memory, tile by tile, as RGB.
pub fn raster(gpu: &Gpu, map: &Map, s: &Settings, progress: &Progress) -> Result<Vec<u8>, String> {
    s.check()?;
    let (w, h, tile) = (s.width, s.height(), s.tile);
    let [left, top] = s.corner();
    let mut painter = s.painter(gpu, map, tile.min(w), tile.min(h));
    let mut out = vec![0; w as usize * h as usize * 3];
    for y in (0..h).step_by(tile as usize) {
        for x in (0..w).step_by(tile as usize) {
            if progress.cancel.load(Relaxed) {
                return Err("cancelled".into());
            }
            let pixels = painter.draw(gpu, map, left + x, top + y, tile.min(w - x), tile.min(h - y));
            gpu.wait();
            pixels.write(&mut out[y as usize * w as usize * 3..], w as usize, x as usize, 3)?;
        }
    }
    Ok(out)
}

/// Guesses the file size from a few samples, without exporting everything.
pub fn estimate_bytes(gpu: &Gpu, map: &Map, s: &Settings) -> Result<u64, String> {
    s.check()?;
    let (w, h) = (s.width, s.height());
    let (tw, th) = (w.min(384), h.min(384));
    let [left, top] = s.corner();
    let mut painter = s.painter(gpu, map, tw, th);
    let mut bytes = 0;
    let spots = [(0.12, 0.15), (0.5, 0.12), (0.35, 0.4), (0.65, 0.5), (0.3, 0.7), (0.88, 0.85)];
    for (x, y) in spots {
        let pixels = painter.draw(gpu, map, left + ((w - tw) as f32 * x) as u32, top + ((h - th) as f32 * y) as u32, tw, th);
        gpu.wait();
        let mut data = vec![0; tw as usize * th as usize * s.channels()];
        pixels.write(&mut data, tw as usize, 0, s.channels())?;
        let mut out = vec![];
        encode(&mut out, s, tw, th, &data)?;
        bytes += out.len() as u64;
    }
    Ok(bytes * w as u64 * h as u64 / (tw as u64 * th as u64 * spots.len() as u64))
}

/// Exports the whole map as a PNG, `width` pixels wide.
pub fn export_png(gpu: &Gpu, map: &Map, width: u32, tile: u32, path: &Path) -> Result<(), String> {
    export(gpu, map, &Settings { width, tile, ..Settings::whole(map) }, path, &Progress::default())
}

/// Settings and file names for one see-through image per layer that shows, bottom to top.
pub fn per_layer(map: &Map, s: &Settings, path: &Path) -> Vec<(Settings, PathBuf)> {
    let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let look = map.look();
    let mut out = vec![];
    for (layer, on, show) in [("water", s.show.water && look.water.visible, Show { water: true, ..Show::NOTHING }), ("land", s.show.land && look.land.visible, Show { land: true, ..Show::NOTHING })] {
        if on {
            out.push((layer.to_owned(), Settings { show, transparent: true, only: None, ..s.clone() }));
        }
    }
    let scene = map.scene();
    for l in scene.layers.iter().filter(|l| scene.layer_state(l).0 && matches!(l.holds, Holds::Objects | Holds::Grid(_))) {
        if l.holds == Holds::Objects && !scene.objects.values().any(|o| scene.layer_of(o) == l.id) {
            continue;
        }
        let mut layer: String = l.name.to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { '-' }).collect();
        if out.iter().any(|(n, _)| *n == layer) {
            layer = format!("{layer}-{}", l.id);
        }
        out.push((layer, Settings { show: Show { land: false, water: false, ..s.show }, transparent: true, only: Some(l.id), ..s.clone() }));
    }
    out.into_iter().map(|(layer, s)| {
        let file = path.with_file_name(format!("{name}-{layer}.{}", s.format.extension()));
        (s, file)
    }).collect()
}

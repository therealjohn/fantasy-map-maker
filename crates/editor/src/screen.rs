//! The picture of the map on screen: the ground, then everything above it, drawn at exactly
//! the size shown. Objects are therefore always sharp, and moving them never redraws the ground.

use eframe::{egui::*, egui_wgpu::RenderState};
use map_core::objects::Scene;
use map_render::{Canvas, Gpu, Show, stage::{Frame, Stage}, wgpu};

pub struct Screen {
    stage: Stage,
    /// Things being drawn or placed that aren't on the map yet.
    pub loose: Stage,
    frame: Option<(Frame, [TextureId; 2])>,
    /// The objects changed since they were last prepared.
    pub stale: bool,
    show: Show,
    /// The small picture in the export window.
    small: Option<(Frame, TextureId)>,
    small_stage: Stage,
}

impl Screen {
    pub fn new() -> Screen {
        Screen { stage: Stage::default(), loose: Stage::default(), frame: None, stale: true, show: Show::ALL, small: None, small_stage: Stage::default() }
    }

    pub fn free(&mut self, state: &RenderState) {
        if let Some((_, ids)) = self.frame.take() {
            ids.iter().for_each(|id| state.renderer.write().free_texture(id));
        }
        if let Some((_, id)) = self.small.take() {
            state.renderer.write().free_texture(&id);
        }
    }

    /// True if the objects have to be prepared again to show them this way.
    pub fn is_stale(&self, show: Show) -> bool {
        self.stale || self.show != show
    }

    /// Prepares the objects again if they changed.
    pub fn prepare(&mut self, gpu: &Gpu, show: Show, scene: &Scene) {
        if std::mem::take(&mut self.stale) || self.show != show {
            self.show = show;
            self.stage.set(gpu, scene, &show, None);
        }
    }

    /// Draws a view of the map, `size` pixels large, and returns its picture.
    pub fn draw(&mut self, state: &RenderState, gpu: &Gpu, size: [u32; 2], origin: [f32; 2], ppu: f32, ground: &[&Canvas]) -> TextureId {
        let size = size.map(|v| v.clamp(1, gpu.device.limits().max_texture_dimension_2d));
        if self.frame.as_ref().is_none_or(|(f, _)| [f.width, f.height] != size) {
            let frame = Frame::new(gpu, size[0], size[1]);
            let mut renderer = state.renderer.write();
            let ids = match &self.frame {
                Some((_, ids)) => {
                    for (id, view) in ids.iter().zip(frame.views()) {
                        renderer.update_egui_texture_from_wgpu_texture(&state.device, view, wgpu::FilterMode::Nearest, *id);
                    }
                    *ids
                }
                None => [0, 1].map(|i: usize| renderer.register_native_texture(&state.device, &frame.views()[i], wgpu::FilterMode::Nearest)),
            };
            self.frame = Some((frame, ids));
        }
        let (frame, ids) = self.frame.as_mut().expect("just made");
        self.stage.draw(gpu, frame, origin, ppu, ground, Some(&self.loose), false);
        ids[frame.side()]
    }

    /// A small picture of part of the map as it would be exported.
    #[allow(clippy::too_many_arguments)]
    pub fn thumbnail(&mut self, state: &RenderState, gpu: &Gpu, scene: &Scene, show: Show, size: Vec2, region: map_core::Rect, ground: &Canvas) -> TextureId {
        let [w, h] = [size.x.round().max(1.0) as u32, size.y.round().max(1.0) as u32];
        self.small_stage.set(gpu, scene, &show, None);
        let ppu = w as f32 / (region.max[0] - region.min[0]);
        let mut frame = match self.small.take() {
            Some((f, id)) if [f.width, f.height] == [w, h] => (f, Some(id)),
            Some((_, id)) => (Frame::new(gpu, w, h), Some(id)),
            None => (Frame::new(gpu, w, h), None),
        };
        self.small_stage.draw(gpu, &mut frame.0, [region.min[0] * ppu, region.min[1] * ppu], ppu, &[ground], None, false);
        let (filter, mut renderer) = (wgpu::FilterMode::Linear, state.renderer.write());
        let id = match frame.1 {
            Some(id) => {
                renderer.update_egui_texture_from_wgpu_texture(&state.device, frame.0.view(), filter, id);
                id
            }
            None => renderer.register_native_texture(&state.device, frame.0.view(), filter),
        };
        self.small = Some((frame.0, id));
        id
    }
}

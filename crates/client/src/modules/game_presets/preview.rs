use std::collections::BTreeSet;
use std::rc::Rc;

use ahash::AHashMap;
use assets::furni::Ink;
use assets::gamedata::{Gamedata, color_index};
use render::{Blend, Clip, Quad, TexRect};
use room::furni::{FurniState, Layer, StillExtras, Visualizer};
use room::geometry::RoomGeometry;

use crate::engine::assets::AssetStore;
use crate::scene::placement::GhostFurni;

const REBUILD_S: f64 = 0.4;
const PATIENCE_S: f64 = 6.0;
const MARGIN: f32 = 8.0;
const CLOSEST: f32 = 24.0;
const ZOOM_STEP: f32 = 1.25;
const LONG: f64 = 16.0;

type Bounds = [f32; 4];
type Still = Option<(TexRect, Rc<[Layer]>, f32)>;

#[derive(Default)]
pub struct Preview {
    furni: Rc<[GhostFurni]>,
    classes: Vec<String>,
    sheets: Vec<Option<TexRect>>,
    visualizer: Visualizer,
    whole: Vec<Quad>,
    bounds: Option<Bounds>,
    built_s: f64,
    progress_s: Option<f64>,
    zoom: f32,
    shift: [f32; 2],
    grab: Option<[f32; 2]>,
}

pub fn bounds(quads: &[Quad]) -> Option<Bounds> {
    quads.iter().fold(None, |all: Option<Bounds>, quad| {
        let [x, y] = quad.origin;
        let (right, bottom) = (x + quad.axis_x[0], y + quad.axis_y[1]);
        Some(all.map_or([x, y, right, bottom], |[l, t, r, b]| [l.min(x), t.min(y), r.max(right), b.max(bottom)]))
    })
}

fn placed(quad: &Quad, from: [f32; 2], scale: f32, to: [f32; 2]) -> Quad {
    let at = [0, 1].map(|side| (quad.origin[side] - from[side]) * scale + to[side]);
    Quad { origin: at, axis_x: quad.axis_x.map(|side| side * scale), axis_y: quad.axis_y.map(|side| side * scale), ..*quad }
}

pub fn fit(quads: &mut [Quad], size: [f32; 2]) {
    let Some([left, top, right, bottom]) = bounds(quads) else { return };
    let scale = (size[0] / (right - left).max(1.0)).min(size[1] / (bottom - top).max(1.0)).min(1.0);
    let middle = [(left + right) / 2.0, (top + bottom) / 2.0];
    for quad in quads {
        *quad = placed(quad, middle, scale, size.map(|side| side / 2.0));
    }
}

fn sprites((sheet, layers, size): &(TexRect, Rc<[Layer]>, f32), (x, y, depth): (f32, f32, f64), out: &mut Vec<(f64, Quad)>) {
    for layer in layers.iter().filter(|layer| !layer.external) {
        let Some(tex) = sheet.sub(layer.frame.x, layer.frame.y, layer.frame.w, layer.frame.h) else { continue };
        let quad = Quad::sprite(tex, layer.x as f32, layer.y as f32, layer.frame.flip_h);
        let quad = placed(&quad, [0.0; 2], *size, [x, y]);
        let quad =
            if layer.ink == Ink::Add { quad.blend(Blend::Add).tint(0xFFFFFF, layer.alpha) } else { quad.tint(layer.color, layer.alpha) };
        out.push((depth + layer.relative_depth, quad));
    }
}

impl Preview {
    pub fn show(&mut self, furni: Option<Rc<[GhostFurni]>>) {
        let visualizer = std::mem::take(&mut self.visualizer);
        let furni = furni.unwrap_or_default();
        let classes: Vec<_> = furni.iter().map(|furni| furni.class.clone()).collect::<BTreeSet<_>>().into_iter().collect();
        *self = Self { sheets: vec![None; classes.len()], classes, furni, visualizer, zoom: 1.0, ..Self::default() };
    }

    pub fn follow(&mut self, now: f64, assets: &mut AssetStore, gamedata: &Gamedata) {
        let known: Vec<_> =
            self.classes.iter().map(|class| assets.furni(class, gamedata).and_then(|content| content.loaded.sheet)).collect();
        let progress_s = *self.progress_s.get_or_insert(now);
        if known == self.sheets || (now - self.built_s < REBUILD_S && self.bounds.is_some()) {
            return;
        }
        self.progress_s = Some(progress_s.max(now));
        (self.sheets, self.built_s) = (known, now);
        self.build(assets, gamedata);
    }

    fn build(&mut self, assets: &mut AssetStore, gamedata: &Gamedata) {
        let is_long = self.furni.iter().any(|furni| furni.offset.x.max(furni.offset.y) >= LONG);
        let scale = if is_long { RoomGeometry::ZOOMED_OUT } else { RoomGeometry::ZOOMED_IN };
        let geometry = RoomGeometry::new(scale);
        let furni = self.furni.clone();
        let mut stills: AHashMap<(&str, i32, i32), Still> = AHashMap::new();
        let mut items = Vec::new();
        for one in furni.iter() {
            let still = stills.entry((&one.class, one.direction, one.state)).or_insert_with(|| {
                let content = assets.furni(&one.class, gamedata)?;
                let sheet = content.loaded.sheet?;
                let state = FurniState::new(one.direction, one.state, color_index(&one.class));
                let mut layers = Vec::new();
                let library = &content.loaded.library;
                let sizes = [scale, RoomGeometry::ZOOMED_IN];
                let drawn = sizes.into_iter().find(|size| {
                    layers.clear();
                    self.visualizer.layers_with(content.kind, library, *size as u16, &state, StillExtras::default(), &mut layers);
                    !layers.is_empty()
                });
                Some((sheet, layers.into(), (scale / drawn.unwrap_or(scale)) as f32))
            });
            let at = geometry.screen_point(one.offset);
            if let Some(still) = still {
                sprites(still, (at.x as f32, at.y as f32, geometry.depth(one.offset)), &mut items);
            }
        }
        items.sort_by(|one, other| other.0.total_cmp(&one.0));
        self.whole = items.into_iter().map(|(_, quad)| quad).collect();
        self.bounds = bounds(&self.whole);
    }

    pub fn waiting(&self, now: f64) -> Option<(usize, usize)> {
        let ready = self.sheets.iter().flatten().count();
        let is_patient = self.progress_s.is_none_or(|last| now - last < PATIENCE_S);
        (ready < self.sheets.len() && is_patient).then_some((ready, self.sheets.len()))
    }

    fn scale(&self, [left, top, right, bottom]: Bounds, size: [f32; 2]) -> f32 {
        let room = size.map(|side| side - 2.0 * MARGIN);
        (room[0] / (right - left).max(1.0)).min(room[1] / (bottom - top).max(1.0)).min(1.0) * self.zoom
    }

    pub fn quads(&self, size: [f32; 2]) -> Vec<Quad> {
        let Some(bounds) = self.bounds else { return Vec::new() };
        let scale = self.scale(bounds, size);
        let middle = [(bounds[0] + bounds[2]) / 2.0, (bounds[1] + bounds[3]) / 2.0];
        let to = [size[0] / 2.0 + self.shift[0], size[1] / 2.0 + self.shift[1]];
        let clip = Clip::Rect { x: 0.0, y: 0.0, w: size[0], h: size[1] };
        let shown = self.whole.iter().map(|quad| placed(quad, middle, scale, to)).filter(|quad| {
            let [x, y] = quad.origin;
            x < size[0] && y < size[1] && x + quad.axis_x[0] > 0.0 && y + quad.axis_y[1] > 0.0
        });
        shown.map(|quad| quad.clip(clip)).collect()
    }

    pub fn wheel(&mut self, steps: i32, [x, y]: [f32; 2], size: [f32; 2]) {
        let before = self.zoom;
        self.zoom = (self.zoom * ZOOM_STEP.powi(steps)).clamp(1.0, CLOSEST);
        if self.zoom == 1.0 {
            self.shift = [0.0; 2];
            return;
        }
        let by = self.zoom / before;
        let pointer = [x - size[0] / 2.0, y - size[1] / 2.0];
        self.shift = [0, 1].map(|side| pointer[side] - (pointer[side] - self.shift[side]) * by);
    }

    pub fn grab(&mut self, at: [f32; 2]) {
        self.grab = Some(at);
    }

    pub fn drag(&mut self, at: [f32; 2]) {
        if let Some(from) = self.grab.replace(at).filter(|_| self.zoom > 1.0) {
            self.shift = [0, 1].map(|side| self.shift[side] + at[side] - from[side]);
        }
    }

    pub fn is_grabbed(&self) -> bool {
        self.grab.is_some()
    }

    pub fn release(&mut self) {
        self.grab = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: [f32; 2] = [100.0, 60.0];

    fn sprite(x: f32, y: f32, w: u16, h: u16) -> Quad {
        Quad::sprite(TexRect { w, h, ..TexRect::default() }, x, y, false)
    }

    fn preview() -> Preview {
        let mut preview = Preview::default();
        preview.show(None);
        preview.whole = vec![sprite(-400.0, 0.0, 800, 100), sprite(0.0, 100.0, 40, 300)];
        preview.bounds = bounds(&preview.whole);
        preview
    }

    #[test]
    fn the_whole_preset_is_seen_at_first() {
        let shown = preview().quads(SIZE);
        let [left, top, right, bottom] = bounds(&shown).unwrap();
        assert!(shown.len() == 2 && left >= MARGIN - 0.01 && top >= MARGIN - 0.01, "{left} {top}");
        assert!(right <= SIZE[0] - MARGIN + 0.01 && bottom <= SIZE[1] - MARGIN + 0.01, "{right} {bottom}");
        let mut small = preview();
        small.whole = vec![sprite(5.0, 5.0, 10, 10)];
        small.bounds = bounds(&small.whole);
        assert_eq!(small.quads(SIZE)[0].axis_x, [10.0, 0.0], "a small one does not grow");
        assert!(Preview::default().quads(SIZE).is_empty());
    }

    #[test]
    fn the_wheel_comes_closer_to_what_is_under_the_pointer() {
        let mut preview = preview();
        let point = |preview: &Preview| {
            let [x, y] = placed(&sprite(30.0, 90.0, 1, 1), [0.0, 200.0], preview.scale(preview.bounds.unwrap(), SIZE), [0.0; 2]).origin;
            [x + SIZE[0] / 2.0 + preview.shift[0], y + SIZE[1] / 2.0 + preview.shift[1]]
        };
        let before = point(&preview);
        preview.wheel(3, before, SIZE);
        let after = point(&preview);
        assert!(preview.zoom > 1.9 && (before[0] - after[0]).abs() + (before[1] - after[1]).abs() < 0.01, "{before:?} {after:?}");
        preview.grab([0.0; 2]);
        preview.drag([7.0, -3.0]);
        assert!((point(&preview)[0] - after[0] - 7.0).abs() < 0.01);
        preview.wheel(-9, [0.0; 2], SIZE);
        assert_eq!((preview.zoom, preview.shift), (1.0, [0.0; 2]), "far away it is in the middle again");
    }

    #[test]
    fn a_picture_that_is_too_large_shrinks_into_its_box() {
        let mut quads = [sprite(10.0, 10.0, 52, 26)];
        fit(&mut quads, [26.0, 26.0]);
        assert_eq!((quads[0].origin, quads[0].axis_x, quads[0].axis_y), ([0.0, 6.5], [26.0, 0.0], [0.0, 13.0]));
    }
}

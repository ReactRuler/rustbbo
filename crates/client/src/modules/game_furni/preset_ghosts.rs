use std::rc::Rc;

use assets::gamedata::{Gamedata, color_index};
use render::TexRect;
use room::furni::{FurniState, Layer, StillExtras, Visualizer};

use crate::engine::assets::AssetStore;
use crate::scene::placement::{GhostFurni, PresetGhost, fade};

#[derive(Default)]
pub struct PresetGhosts {
    furni: Option<Rc<[GhostFurni]>>,
    scale: u16,
    looks: Vec<Option<(TexRect, Vec<Layer>)>>,
}

impl PresetGhosts {
    pub fn forget(&mut self) {
        self.furni = None;
        self.looks.clear();
    }

    pub fn follow(&mut self, ghost: &PresetGhost, scale: u16) {
        if self.scale != scale || !self.furni.as_ref().is_some_and(|furni| Rc::ptr_eq(furni, &ghost.furni)) {
            (self.furni, self.scale) = (Some(ghost.furni.clone()), scale);
            self.looks.clear();
            self.looks.resize(ghost.furni.len(), None);
        }
    }

    pub fn look(
        &mut self,
        index: usize,
        furni: &GhostFurni,
        assets: &mut AssetStore,
        gamedata: &Gamedata,
        visualizer: &mut Visualizer,
    ) -> Option<&(TexRect, Vec<Layer>)> {
        let look = self.looks.get_mut(index)?;
        let content = assets.furni(&furni.class, gamedata)?;
        let sheet = content.loaded.sheet?;
        if look.as_ref().is_none_or(|(known, _)| *known != sheet) {
            let state = FurniState::new(furni.direction, furni.state, color_index(&furni.class));
            let mut layers = Vec::new();
            visualizer.layers_with(content.kind, &content.loaded.library, self.scale, &state, StillExtras::default(), &mut layers);
            fade(&mut layers);
            *look = Some((sheet, layers));
        }
        look.as_ref()
    }
}

mod builder;
mod moving;
mod placing;
mod stacking;
#[cfg(test)]
mod tests;
mod wiring;

use std::rc::Rc;

use self::builder::Builder;
use super::format::Preset;
use super::look::Kinds;
use super::script::Hand;
use super::settings::Pace;
use super::stock::{Shelf, Source};
use super::texts::{Jobs, Texts, fill};

#[derive(Clone)]
pub struct Order {
    pub texts: &'static Texts,
    pub preset: Rc<Preset>,
    pub kinds: Rc<Kinds>,
    pub shelf: Shelf,
    pub source: Source,
    pub root: (i32, i32),
    pub drop: Option<(i32, i32)>,
    pub skips_missing: bool,
    pub may_wire: bool,
    pub sets_wired: bool,
    pub tile: Option<(i32, i32)>,
    pub pace: Pace,
    pub checks: usize,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Report {
    pub wanted: usize,
    pub placed: usize,
    pub wired: usize,
    pub unsaved: usize,
    pub misplaced: usize,
    pub skips_wired: bool,
    pub is_full: bool,
    pub is_refused: bool,
}

impl Report {
    pub fn text(&self, texts: &Jobs) -> String {
        let mut said = vec![fill(texts.built, &[("count", &self.placed), ("all", &self.wanted)])];
        if self.wired > 0 {
            said.push(fill(texts.built_wired, &[("count", &(self.wired - self.unsaved)), ("all", &self.wired)]));
        }
        if self.misplaced > 0 {
            said.push(fill(texts.built_misplaced, &[("count", &self.misplaced)]));
        }
        if self.is_full {
            said.push(texts.built_full.into());
        } else if self.is_refused {
            said.push(texts.built_refused.into());
        }
        if self.skips_wired {
            said.push(texts.cannot_wire.into());
        }
        said.join(" ")
    }
}

pub async fn build(hand: Hand, order: Order) -> Result<Report, String> {
    let mut builder = Builder::prepare(hand, order).await?;
    builder.place_all().await?;
    builder.dress_backgrounds().await;
    builder.set_up_wired().await;
    builder.move_all().await;
    Ok(builder.report())
}

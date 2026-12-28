use serde::{Deserialize, Serialize};

use super::stock::Source;
use super::texts::{Window, fill};

pub const TILE_MENU: &str = "tile_menu";
pub const PLACING_MENU: &str = "placing_menu";
pub const MOVING_MENU: &str = "moving_menu";
pub const WIRED_MENU: &str = "wired_menu";
pub const CHECKS_MENU: &str = "checks_menu";
pub const MENUS: [&str; 5] = [TILE_MENU, PLACING_MENU, MOVING_MENU, WIRED_MENU, CHECKS_MENU];

const TILES: [Option<(i32, i32)>; 7] = [None, Some((1, 1)), Some((1, 2)), Some((2, 2)), Some((4, 4)), Some((6, 6)), Some((8, 8))];
const PLACING: [Option<u32>; 9] = [None, Some(100), Some(150), Some(200), Some(250), Some(300), Some(400), Some(600), Some(1_000)];
const MOVING: [u32; 8] = [40, 60, 80, 100, 150, 200, 300, 500];
const WIRED: [u32; 7] = [200, 300, 400, 500, 700, 1_000, 2_000];
const CHECKS: [usize; 5] = [0, 1, 2, 3, 5];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pace {
    pub placing_ms: Option<u32>,
    pub moving_ms: u32,
    pub wired_ms: u32,
}

impl Default for Pace {
    fn default() -> Self {
        Self { placing_ms: None, moving_ms: 60, wired_ms: 300 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub source: Source,
    pub tile: Option<(i32, i32)>,
    pub pace: Pace,
    pub checks: usize,
    pub skips_missing: bool,
    pub sets_wired: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self { source: Source::default(), tile: None, pace: Pace::default(), checks: 2, skips_missing: true, sets_wired: true }
    }
}

fn index<T: PartialEq>(all: &[T], chosen: &T) -> usize {
    all.iter().position(|one| one == chosen).unwrap_or_default()
}

fn choose<T: Copy>(all: &[T], option: usize, chosen: &mut T) {
    *chosen = all.get(option).copied().unwrap_or(*chosen);
}

fn milliseconds(ms: u32) -> String {
    format!("{ms} ms")
}

fn marked(text: String, is_usual: bool, texts: &Window) -> String {
    if is_usual { fill(texts.usual, &[("value", &text)]) } else { text }
}

fn times(checks: usize, texts: &Window) -> String {
    match checks {
        0 => texts.never.into(),
        1 => texts.once.into(),
        2 => texts.twice.into(),
        _ => fill(texts.times, &[("count", &checks)]),
    }
}

pub fn options(menu: &str, texts: &Window) -> Vec<String> {
    let usual = Settings::default();
    let time = |ms: u32, usual: u32| marked(milliseconds(ms), ms == usual, texts);
    match menu {
        TILE_MENU => TILES.map(|size| size.map_or(texts.automatic.into(), |(width, length)| format!("{width} x {length}"))).to_vec(),
        PLACING_MENU => PLACING.map(|ms| ms.map_or(texts.automatic.into(), milliseconds)).to_vec(),
        MOVING_MENU => MOVING.map(|ms| time(ms, usual.pace.moving_ms)).to_vec(),
        WIRED_MENU => WIRED.map(|ms| time(ms, usual.pace.wired_ms)).to_vec(),
        CHECKS_MENU => CHECKS.map(|checks| marked(times(checks, texts), checks == usual.checks, texts)).to_vec(),
        _ => Vec::new(),
    }
}

impl Settings {
    pub fn option(&self, menu: &str) -> usize {
        match menu {
            TILE_MENU => index(&TILES, &self.tile),
            PLACING_MENU => index(&PLACING, &self.pace.placing_ms),
            MOVING_MENU => index(&MOVING, &self.pace.moving_ms),
            WIRED_MENU => index(&WIRED, &self.pace.wired_ms),
            CHECKS_MENU => index(&CHECKS, &self.checks),
            _ => 0,
        }
    }

    pub fn pick(&mut self, menu: &str, option: usize) {
        match menu {
            TILE_MENU => choose(&TILES, option, &mut self.tile),
            PLACING_MENU => choose(&PLACING, option, &mut self.pace.placing_ms),
            MOVING_MENU => choose(&MOVING, option, &mut self.pace.moving_ms),
            WIRED_MENU => choose(&WIRED, option, &mut self.pace.wired_ms),
            CHECKS_MENU => choose(&CHECKS, option, &mut self.checks),
            _ => {}
        }
    }

    pub fn reset(&mut self) {
        *self = Self { source: self.source, ..Self::default() };
    }
}

#[cfg(test)]
mod tests {
    use super::super::texts::Texts;
    use super::*;

    fn options(menu: &str) -> Vec<String> {
        super::options(menu, &<&Texts>::default().window)
    }

    #[test]
    fn every_option_of_every_menu_is_the_one_that_is_shown_after_picking_it() {
        for menu in MENUS {
            let count = options(menu).len();
            assert!(count > 4, "{menu}");
            for option in 0..count {
                let mut settings = Settings::default();
                settings.pick(menu, option);
                assert_eq!(settings.option(menu), option, "{menu}");
            }
            let mut settings = Settings::default();
            settings.pick(menu, count);
            assert_eq!(settings, Settings::default());
        }
    }

    #[test]
    fn the_normal_settings_are_marked_and_come_back() {
        let usual = Settings::default();
        let shown = MENUS.map(|menu| options(menu).swap_remove(usual.option(menu)));
        assert_eq!(shown, ["Automatic", "Automatic", "60 ms (normal)", "300 ms (normal)", "Twice (normal)"]);
        let mut changed = Settings { source: Source::OnlyWarehouse, checks: 5, skips_missing: false, ..usual };
        changed.reset();
        assert_eq!(changed, Settings { source: Source::OnlyWarehouse, ..usual });
        assert_eq!(serde_json::from_str::<Settings>("{}").unwrap(), usual);
    }
}

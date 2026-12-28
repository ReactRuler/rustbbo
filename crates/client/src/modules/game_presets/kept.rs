use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use platform::storage;
use serde::{Deserialize, Serialize};

use super::settings::Settings;

const FILE: &str = "presets.json";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    pub drops: BTreeMap<i32, (i32, i32)>,
    pub open: BTreeSet<String>,
    pub settings: Settings,
}

impl Kept {
    pub fn load(dir: Option<&Path>) -> Self {
        let Some(text) = storage::read(dir, FILE) else { return Self::default() };
        serde_json::from_str(&text).unwrap_or_else(|e| {
            log::warn!("what is known of the presets cannot be read: {e}");
            Self::default()
        })
    }

    pub fn save(&self, dir: Option<&Path>) {
        match serde_json::to_string(self) {
            Ok(text) => storage::save(dir, FILE, text),
            Err(e) => log::warn!("what is known of the presets is not kept: {e}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tile_of_each_room_is_known_after_opening_the_client_again() {
        let folder = std::env::temp_dir().join(format!("presets-kept-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        assert_eq!(Kept::load(Some(&folder)), Kept::default());
        let mut kept = Kept { drops: BTreeMap::from([(7, (4, 5)), (8, (0, 1))]), ..Kept::default() };
        kept.open.insert("Clocks".into());
        (kept.settings.tile, kept.settings.pace.placing_ms, kept.settings.skips_missing) = (Some((4, 4)), Some(400), false);
        kept.save(Some(&folder));
        assert_eq!(Kept::load(Some(&folder)), kept);
        std::fs::remove_dir_all(&folder).unwrap();
    }
}

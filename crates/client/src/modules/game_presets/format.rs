use std::collections::BTreeMap;

use ahash::{AHashMap, AHashSet};
use proto::messages::WiredKind;
use serde::{Deserialize, Serialize};
use serde_json::ser::{PrettyFormatter, Serializer};

const INDENT: &[u8] = b"    ";
const WIRED_KINDS: [WiredKind; 6] =
    [WiredKind::Trigger, WiredKind::Condition, WiredKind::Action, WiredKind::Addon, WiredKind::Selector, WiredKind::Variable];
const WIDEST: i32 = 256;
const HIGHEST: f64 = 10_000.0;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Preset {
    pub furni: Vec<PresetFurni>,
    #[serde(default)]
    pub wired: Wireds,
    #[serde(default)]
    pub bindings: Vec<Binding>,
    #[serde(default)]
    pub ads_backgrounds: Vec<AdsBackground>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recolorables: Vec<Recolorable>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PresetFurni {
    pub id: i32,
    #[serde(default)]
    pub name: String,
    pub class_name: String,
    pub location: Location,
    pub rotation: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Location {
    pub x: i32,
    pub y: i32,
    pub z: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Wireds {
    pub conditions: Vec<WiredBox>,
    pub effects: Vec<WiredBox>,
    pub triggers: Vec<WiredBox>,
    pub addons: Vec<WiredBox>,
    pub selectors: Vec<WiredBox>,
    pub variables: Vec<WiredBox>,
    pub variables_map: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WiredBox {
    pub wired_id: i32,
    pub options: Vec<i32>,
    pub config: String,
    pub items: Vec<i32>,
    pub second_items: Vec<i32>,
    pub furni_sources: Vec<i32>,
    pub user_sources: Vec<i32>,
    pub variable_ids: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delay: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quantifier: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filter: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inverse: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variable_id: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tile {
    pub x: i32,
    pub y: i32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Binding {
    pub furni_id: i32,
    pub wired_id: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<Tile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub altitude: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AdsBackground {
    pub furni_id: i32,
    pub image_url: String,
    pub offset_x: String,
    pub offset_y: String,
    pub offset_z: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Recolorable {
    pub furni_id: i32,
    pub red: String,
    pub green: String,
    pub blue: String,
}

impl Wireds {
    pub fn of(&self, kind: WiredKind) -> &[WiredBox] {
        match kind {
            WiredKind::Trigger => &self.triggers,
            WiredKind::Action => &self.effects,
            WiredKind::Condition => &self.conditions,
            WiredKind::Addon => &self.addons,
            WiredKind::Selector => &self.selectors,
            WiredKind::Variable => &self.variables,
        }
    }

    pub fn of_mut(&mut self, kind: WiredKind) -> &mut Vec<WiredBox> {
        match kind {
            WiredKind::Trigger => &mut self.triggers,
            WiredKind::Action => &mut self.effects,
            WiredKind::Condition => &mut self.conditions,
            WiredKind::Addon => &mut self.addons,
            WiredKind::Selector => &mut self.selectors,
            WiredKind::Variable => &mut self.variables,
        }
    }

    pub fn count(&self) -> usize {
        [&self.conditions, &self.effects, &self.triggers, &self.addons, &self.selectors, &self.variables].map(Vec::len).iter().sum()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadError {
    Unreadable(String),
    TooFar(String),
}

impl Preset {
    pub fn read(bytes: &[u8]) -> Result<Self, ReadError> {
        let mut preset: Self = serde_json::from_slice(bytes).map_err(|e| ReadError::Unreadable(e.to_string()))?;
        let is_in_reach = |furni: &PresetFurni| {
            let Location { x, y, z } = furni.location;
            (0..WIDEST).contains(&x) && (0..WIDEST).contains(&y) && z.abs() < HIGHEST
        };
        if let Some(furni) = preset.furni.iter().find(|furni| !is_in_reach(furni)) {
            return Err(ReadError::TooFar(furni.name.clone()));
        }
        preset.number_twins();
        preset.drop_strays();
        Ok(preset)
    }

    fn drop_strays(&mut self) {
        let kinds: AHashMap<i32, WiredKind> =
            self.furni.iter().filter_map(|furni| Some((furni.id, wired_kind(&furni.class_name)?))).collect();
        for kind in WIRED_KINDS {
            self.wired.of_mut(kind).retain(|wired| kinds.get(&wired.wired_id) == Some(&kind));
        }
    }

    fn number_twins(&mut self) {
        let mut free = self.furni.iter().map(|furni| furni.id).max().unwrap_or_default();
        let mut seen = AHashSet::new();
        for furni in &mut self.furni {
            if !seen.insert(furni.id) {
                free = free.saturating_add(1);
                furni.id = free;
            }
        }
    }

    pub fn write(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        let mut writer = Serializer::with_formatter(&mut bytes, PrettyFormatter::with_indent(INDENT));
        if let Err(e) = self.serialize(&mut writer) {
            log::error!("the preset is not written: {e}");
        }
        bytes
    }

    pub fn size(&self) -> (i32, i32) {
        let furthest = |of: fn(&Location) -> i32| self.furni.iter().map(|furni| of(&furni.location) + 1).max().unwrap_or(0);
        (furthest(|at| at.x), furthest(|at| at.y))
    }

    pub fn colour_of(&self, furni_id: i32) -> Option<String> {
        let colour = self.recolorables.iter().find(|colour| colour.furni_id == furni_id)?;
        Some(format!("{},{},{}", colour.red, colour.green, colour.blue))
    }
}

pub fn wired_kind(class: &str) -> Option<WiredKind> {
    const PREFIXES: [(&str, WiredKind); 6] = [
        ("wf_trg_", WiredKind::Trigger),
        ("wf_cnd_", WiredKind::Condition),
        ("wf_act_", WiredKind::Action),
        ("wf_xtra_", WiredKind::Addon),
        ("wf_slc_", WiredKind::Selector),
        ("wf_var_", WiredKind::Variable),
    ];
    PREFIXES.iter().find(|(prefix, _)| class.starts_with(prefix)).map(|(_, kind)| *kind)
}

pub fn is_file_name(name: &str) -> bool {
    const REFUSED: &str = "<>:\"/\\|?*";
    let is_plain = |c: char| !c.is_control() && !REFUSED.contains(c);
    !name.is_empty() && name.trim() == name && !name.starts_with('.') && !name.ends_with('.') && name.chars().all(is_plain)
}

#[cfg(test)]
mod tests {
    use super::*;

    const OLD: &str = r#"{
        "furni": [
            {"id": 1, "name": "chair[0]", "className": "chair", "location": {"x": 0, "y": 2, "z": 1}, "rotation": 2, "state": "1"},
            {"id": 2, "name": "wf_act_a[0]", "className": "wf_act_a", "location": {"x": 3, "y": 0, "z": 0.5}, "rotation": 0}
        ],
        "wired": {
            "conditions": [], "triggers": [],
            "effects": [{"wiredId": 2, "options": [1], "config": "", "items": [1], "delay": 4}]
        },
        "bindings": [{"furniId": 1, "wiredId": 2, "altitude": 150}],
        "adsBackgrounds": []
    }"#;

    #[test]
    fn an_old_preset_without_the_newer_lists_is_read() {
        let preset = Preset::read(OLD.as_bytes()).unwrap();
        assert_eq!(preset.size(), (4, 3));
        assert_eq!((preset.furni[0].location.z, preset.furni[1].state.as_deref()), (1.0, None));
        assert_eq!((preset.wired.effects[0].delay, preset.wired.count()), (Some(4), 1));
        assert_eq!((preset.bindings[0].altitude, preset.bindings[0].location), (Some(150), None));
    }

    #[test]
    fn a_written_preset_is_read_the_same() {
        let preset = Preset::read(OLD.as_bytes()).unwrap();
        let written = preset.write();
        assert_eq!(Preset::read(&written).unwrap(), preset);
        let text = String::from_utf8(written).unwrap();
        assert!(text.contains("\"wiredId\": 2") && text.contains("\"variables_map\"") && !text.contains("quantifier"), "{text}");
    }

    #[test]
    fn furni_that_share_a_number_are_told_apart() {
        let furni = |id, x| PresetFurni { id, location: Location { x, y: 0, z: 0.0 }, ..PresetFurni::default() };
        let shared = Preset { furni: vec![furni(1, 0), furni(5, 1), furni(1, 2)], ..Preset::default() };
        let read = Preset::read(&shared.write()).unwrap();
        assert_eq!(read.furni.iter().map(|furni| furni.id).collect::<Vec<_>>(), [1, 5, 6]);
    }

    #[test]
    fn settings_of_furni_that_are_no_such_wired_are_left_out() {
        let furni = |id, class: &str| PresetFurni { id, class_name: class.into(), ..PresetFurni::default() };
        let set = |wired_id| WiredBox { wired_id, ..WiredBox::default() };
        let mut preset = Preset { furni: vec![furni(1, "wf_act_say"), furni(2, "chair")], ..Preset::default() };
        preset.wired.effects = vec![set(1), set(2), set(3)];
        preset.wired.triggers = vec![set(1)];
        let read = Preset::read(&preset.write()).unwrap();
        assert_eq!((read.wired.count(), read.wired.effects[0].wired_id), (1, 1));
    }

    #[test]
    fn a_file_with_furni_outside_any_room_is_refused() {
        for (x, z) in [(-1, 0.0), (i32::MAX, 0.0), (0, 1e9)] {
            let furni = PresetFurni { location: Location { x, y: 0, z }, ..PresetFurni::default() };
            assert!(Preset::read(&Preset { furni: vec![furni], ..Preset::default() }.write()).is_err(), "{x} {z}");
        }
    }

    #[test]
    fn a_name_is_a_plain_file_name() {
        assert!(["my room", "4x4 [v2]", "Café"].into_iter().all(is_file_name));
        assert!(!["", " a", "a/b", "..", "a:b", "tab\t", "end."].into_iter().any(is_file_name));
    }

    #[test]
    fn the_kind_of_a_wired_is_in_its_class() {
        assert_eq!(wired_kind("wf_xtra_random"), Some(WiredKind::Addon));
        assert_eq!(wired_kind("wf_box"), None);
    }
}

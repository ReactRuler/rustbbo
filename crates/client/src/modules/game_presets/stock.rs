use std::collections::{BTreeMap, VecDeque};

use ahash::AHashMap;
use proto::messages::{InventoryItem, parse_furni_list, parse_furni_list_removed, parse_inventory_items};
use proto::wire::{Reader, WireResult};
use serde::{Deserialize, Serialize};

use super::format::Preset;
use super::look::Kinds;
use super::texts::Window;

const PATIENCE_S: f64 = 15.0;
const MOST_PARTS: usize = 1_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Source {
    #[default]
    InventoryFirst,
    WarehouseFirst,
    OnlyInventory,
    OnlyWarehouse,
}

impl Source {
    pub const ALL: [Self; 4] = [Self::InventoryFirst, Self::WarehouseFirst, Self::OnlyInventory, Self::OnlyWarehouse];

    pub fn name(self, texts: &Window) -> &'static str {
        match self {
            Self::InventoryFirst => texts.inventory_first,
            Self::WarehouseFirst => texts.club_first,
            Self::OnlyInventory => texts.only_inventory,
            Self::OnlyWarehouse => texts.only_club,
        }
    }

    pub fn needs_inventory(self) -> bool {
        self != Self::OnlyWarehouse
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Supply {
    Item(i32),
    Offer(i32),
}

pub type Shelf = AHashMap<i32, VecDeque<i32>>;

pub fn supply(source: Source, offer: Option<i32>, items: Option<&mut VecDeque<i32>>) -> Option<Supply> {
    let owned = |items: Option<&mut VecDeque<i32>>| items.and_then(VecDeque::pop_front).map(Supply::Item);
    let lent = offer.map(Supply::Offer);
    match source {
        Source::InventoryFirst => owned(items).or(lent),
        Source::WarehouseFirst => lent.or_else(|| owned(items)),
        Source::OnlyInventory => owned(items),
        Source::OnlyWarehouse => lent,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Need {
    pub class: String,
    pub name: String,
    pub wanted: usize,
    pub missing: usize,
}

pub fn needs(preset: &Preset, kinds: &Kinds, mut shelf: Shelf, source: Source) -> Vec<Need> {
    let mut needs: BTreeMap<&str, Need> = BTreeMap::new();
    for furni in &preset.furni {
        let class = furni.class_name.as_str();
        let kind = kinds.classed(class);
        let found = kind.and_then(|kind| supply(source, kind.offer, shelf.get_mut(&kind.type_id)));
        let name = || kind.map(|kind| kind.name.to_string()).filter(|name| !name.is_empty()).unwrap_or_else(|| class.to_owned());
        let need = needs.entry(class).or_insert_with(|| Need { class: class.to_owned(), name: name(), wanted: 0, missing: 0 });
        need.wanted += 1;
        need.missing += usize::from(found.is_none());
    }
    let mut needs: Vec<_> = needs.into_values().collect();
    needs.sort_by(|a, b| (b.missing > 0).cmp(&(a.missing > 0)).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    needs
}

#[derive(Default)]
pub struct Stock {
    items: BTreeMap<i32, i32>,
    parts: Vec<Option<Vec<InventoryItem>>>,
    is_loaded: bool,
    asked: Option<f64>,
    revision: u32,
}

impl Stock {
    pub fn wants_loading(&mut self, now: f64) -> bool {
        let is_wanted = !self.is_loaded && self.asked.is_none_or(|asked| now - asked > PATIENCE_S);
        if is_wanted {
            self.asked = Some(now);
        }
        is_wanted
    }

    pub fn is_loaded(&self) -> bool {
        self.is_loaded
    }

    pub fn revision(&self) -> u32 {
        self.revision
    }

    pub fn shelf(&self) -> Shelf {
        let mut shelf = Shelf::default();
        for (&id, &type_id) in &self.items {
            shelf.entry(type_id).or_default().push_back(id);
        }
        shelf
    }

    fn put(&mut self, items: Vec<InventoryItem>) {
        self.items.extend(items.iter().filter(|item| !item.wall && !item.rent_started).map(|item| (item.id, item.type_id)));
    }

    fn part(&mut self, total: i32, index: i32, items: Vec<InventoryItem>) {
        let total = usize::try_from(total).unwrap_or_default().clamp(1, MOST_PARTS);
        if self.parts.len() != total {
            self.parts = std::iter::repeat_with(|| None).take(total).collect();
        }
        if let Some(part) = self.parts.get_mut(usize::try_from(index).unwrap_or_default()) {
            *part = Some(items);
        }
        if self.parts.iter().all(Option::is_some) {
            self.items.clear();
            for part in std::mem::take(&mut self.parts).into_iter().flatten() {
                self.put(part);
            }
            (self.is_loaded, self.asked) = (true, None);
        }
    }

    pub fn take(&mut self, name: &str, r: &mut Reader) -> WireResult<()> {
        match name {
            "FurniList" => {
                let list = parse_furni_list(r)?;
                self.part(list.total, list.index, list.items);
            }
            "FurniListAddOrUpdate" => {
                let items = parse_inventory_items(r)?;
                self.put(items);
            }
            "FurniListRemove" => {
                self.items.remove(&r.int()?);
            }
            "FurniListRemoveMultiple" => {
                for id in parse_furni_list_removed(r)? {
                    self.items.remove(&id);
                }
            }
            "FurniListInvalidate" => (self.is_loaded, self.asked) = (false, None),
            _ => {}
        }
        self.revision = self.revision.wrapping_add(1);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::format::PresetFurni;
    use super::super::look::Kind;
    use super::*;

    fn kind(type_id: i32, class: &str, offer: Option<i32>) -> Kind {
        Kind { type_id, class: class.into(), name: class.to_uppercase().as_str().into(), size: (1, 1), offer }
    }

    #[test]
    fn what_is_missing_depends_on_where_the_furni_come_from() {
        let kinds = Kinds::new([kind(1, "chair", Some(90)), kind(2, "rare", None)]);
        let furni = |class: &str| PresetFurni { class_name: class.into(), ..PresetFurni::default() };
        let preset = Preset { furni: ["chair", "chair", "rare", "gone"].map(furni).to_vec(), ..Preset::default() };
        let shelf = Shelf::from_iter([(1, VecDeque::from([-5])), (2, VecDeque::from([-6]))]);
        let missing = |source| -> Vec<(String, usize)> {
            needs(&preset, &kinds, shelf.clone(), source).into_iter().map(|need| (need.name, need.missing)).collect()
        };
        let named = |list: [(&str, usize); 3]| list.map(|(name, count)| (name.to_owned(), count)).to_vec();
        assert_eq!(missing(Source::InventoryFirst), named([("gone", 1), ("CHAIR", 0), ("RARE", 0)]));
        assert_eq!(missing(Source::OnlyInventory), named([("CHAIR", 1), ("gone", 1), ("RARE", 0)]));
        assert_eq!(missing(Source::OnlyWarehouse), named([("gone", 1), ("RARE", 1), ("CHAIR", 0)]));
    }
}

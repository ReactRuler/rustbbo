use std::rc::Rc;

use ahash::AHashMap;
use assets::gamedata::Furnidata;
use proto::messages::{FloorObject, StuffValues};

use crate::host::State;
use crate::scene::placement::wire_direction;

const NO_OFFER: i32 = -1;
const PICTURE: &str = "imageUrl";
const RED: &str = "r";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kind {
    pub type_id: i32,
    pub class: Rc<str>,
    pub name: Rc<str>,
    pub size: (i32, i32),
    pub offer: Option<i32>,
}

#[derive(Debug, Default)]
pub struct Kinds {
    by_type: AHashMap<i32, Kind>,
    by_class: AHashMap<Rc<str>, i32>,
}

impl Kinds {
    pub fn new(kinds: impl IntoIterator<Item = Kind>) -> Self {
        let mut known = Self::default();
        for kind in kinds {
            known.by_class.entry(kind.class.clone()).and_modify(|id| *id = kind.type_id.min(*id)).or_insert(kind.type_id);
            known.by_type.insert(kind.type_id, kind);
        }
        known
    }

    pub fn of(furnidata: &Furnidata) -> Self {
        Self::new(furnidata.types().filter(|(_, is_wall)| !is_wall).map(|(kind, _)| Kind {
            type_id: kind.id,
            class: (&*kind.classname).into(),
            name: (&*kind.name).into(),
            size: (i32::from(kind.xdim).max(1), i32::from(kind.ydim).max(1)),
            offer: Some(kind.bc_offer_id).filter(|offer| *offer != NO_OFFER),
        }))
    }

    pub fn typed(&self, type_id: i32) -> Option<&Kind> {
        self.by_type.get(&type_id)
    }

    pub fn classed(&self, class: &str) -> Option<&Kind> {
        self.typed(*self.by_class.get(class)?)
    }

    pub fn class(&self, type_id: i32) -> &str {
        self.typed(type_id).map_or("", |kind| &kind.class)
    }
}

pub fn turned(size: (i32, i32), direction: i32) -> (i32, i32) {
    if direction.rem_euclid(4) == 2 { (size.1, size.0) } else { size }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Place {
    pub x: i32,
    pub y: i32,
    pub direction: i32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spot {
    pub type_id: i32,
    pub place: Place,
    pub z: f64,
    pub state: Option<i32>,
}

#[derive(Debug, Clone, Default)]
pub struct RoomLook {
    pub width: i32,
    pub length: i32,
    pub floor: Vec<Option<i32>>,
    pub furni: AHashMap<i32, Spot>,
    pub dress: AHashMap<i32, Vec<(String, String)>>,
    pub people: Vec<(i32, i32)>,
}

fn spot(object: &FloorObject) -> Spot {
    let number = object.data.state.trim().parse().ok().filter(|state| *state >= 0);
    Spot {
        type_id: object.type_id,
        place: Place { x: object.x, y: object.y, direction: wire_direction(object.direction) },
        z: object.z,
        state: number.filter(|_| object.usage_policy >= 1),
    }
}

impl RoomLook {
    pub fn of(state: &State) -> Self {
        let Some(room) = state.room.as_ref() else { return Self::default() };
        let (width, length) = room.size();
        let tiles = (0..length).flat_map(|y| (0..width).map(move |x| (x, y)));
        let floor = tiles.map(|(x, y)| room.room_tile_height(x, y).map(|height| height as i32)).collect();
        let mut look = Self { width, length, floor, ..Self::default() };
        for (&id, furni) in &state.furni.floor {
            let object = &furni.object;
            look.furni.insert(id, spot(object));
            if let StuffValues::Map(values) = &object.data.values
                && values.iter().any(|(key, _)| key == PICTURE || key == RED)
            {
                look.dress.insert(id, values.clone());
            }
        }
        look.people =
            state.units.map.values().map(|unit| unit.motion.position()).map(|at| (at.x.round() as i32, at.y.round() as i32)).collect();
        look
    }

    pub fn height(&self, x: i32, y: i32) -> Option<i32> {
        if !(0..self.width).contains(&x) || !(0..self.length).contains(&y) {
            return None;
        }
        self.floor.get((y * self.width + x) as usize).copied().flatten()
    }

    pub fn is_level(&self, (x, y): (i32, i32), (width, length): (i32, i32)) -> bool {
        let Some(height) = self.height(x, y) else { return false };
        (0..width).all(|dx| (0..length).all(|dy| self.height(x + dx, y + dy) == Some(height)))
    }

    pub fn lowest(&self, (x, y): (i32, i32), (width, length): (i32, i32)) -> Option<i32> {
        (x..x + width).flat_map(|x| (y..y + length).map(move |y| (x, y))).filter_map(|(x, y)| self.height(x, y)).min()
    }

    pub fn dress(&self, id: i32, key: &str) -> String {
        let values = self.dress.get(&id).map(Vec::as_slice).unwrap_or_default();
        values.iter().find(|(known, _)| known == key).map(|(_, value)| value.clone()).unwrap_or_default()
    }

    pub fn covered(&self, kinds: &Kinds) -> ahash::AHashSet<(i32, i32)> {
        let mut covered: ahash::AHashSet<_> = self.people.iter().copied().collect();
        for spot in self.furni.values() {
            let size = kinds.typed(spot.type_id).map_or((1, 1), |kind| turned(kind.size, spot.place.direction));
            let Place { x, y, .. } = spot.place;
            covered.extend((x..x + size.0).flat_map(|x| (y..y + size.1).map(move |y| (x, y))));
        }
        covered
    }
}

#[cfg(test)]
mod tests {
    use proto::wire::Reader;

    use super::super::script::written;
    use super::*;

    fn heard(direction: i32, policy: i32, state: &str) -> Spot {
        let body = written(|w| {
            w.int(7).int(30).int(4).int(5).int(direction).str("1.25").str("1.0").int(0);
            w.int(0).str(state).int(-1).int(policy).int(1).str("Demo");
        });
        spot(&FloorObject::parse_added(&mut Reader::new(&body)).unwrap())
    }

    #[test]
    fn a_furni_of_the_hotel_keeps_its_place_and_direction() {
        for direction in 0..8 {
            let place = Place { x: 4, y: 5, direction };
            assert_eq!(heard(direction, 1, "2"), Spot { type_id: 30, place, z: 1.25, state: Some(2) });
        }
    }

    #[test]
    fn only_furni_that_can_be_used_have_a_state() {
        assert_eq!(
            [(0, "1"), (1, "1"), (2, ""), (2, "-1")].map(|(policy, state)| heard(0, policy, state).state),
            [None, Some(1), None, None]
        );
    }
}

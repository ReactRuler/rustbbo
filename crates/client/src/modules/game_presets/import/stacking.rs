use std::rc::Rc;

use super::super::look::{Kinds, Place, RoomLook, turned};

const CLASSES: [&str; 6] =
    ["tile_stackmagic2", "tile_stackmagic4x4", "tile_stackmagic6x6", "tile_stackmagic8x8", "tile_stackmagic", "tile_stackmagic1"];
const WIRED: [&str; 3] = ["wf_cnd_", "wf_trg_", "wf_act_"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StackTile {
    pub id: i32,
    pub size: (i32, i32),
    pub home: Place,
    pub at: Option<Place>,
    pub height: Option<i32>,
}

pub fn tiles(look: &RoomLook, kinds: &Kinds, wanted: Option<(i32, i32)>) -> Vec<StackTile> {
    let is_wanted = |(width, length): (i32, i32)| wanted.is_none_or(|wanted| wanted == (width.min(length), width.max(length)));
    let first = |class: &&str| {
        let kind = kinds.classed(class).filter(|kind| is_wanted(kind.size))?;
        let (&id, spot) = look.furni.iter().filter(|(_, spot)| spot.type_id == kind.type_id).min_by_key(|(id, _)| **id)?;
        Some(StackTile { id, size: kind.size, home: spot.place, at: None, height: None })
    };
    CLASSES.iter().filter_map(first).collect()
}

fn covers(at: Place, tile: (i32, i32), (x, y): (i32, i32), (width, length): (i32, i32)) -> bool {
    let tile = turned(tile, at.direction);
    at.x <= x && at.y <= y && x + width <= at.x + tile.0 && y + length <= at.y + tile.1
}

fn nearest(look: &RoomLook, tile: (i32, i32), (x, y): (i32, i32), wanted: (i32, i32)) -> Option<Place> {
    let directions: &[i32] = if tile.0 == tile.1 { &[0] } else { &[0, 2] };
    let places = directions.iter().flat_map(|&direction| {
        let size = turned(tile, direction);
        let shifts = (0..=size.0 - wanted.0).flat_map(move |dx| (0..=size.1 - wanted.1).map(move |dy| (dx, dy)));
        shifts
            .filter(move |(dx, dy)| look.is_level((x - dx, y - dy), size))
            .map(move |(dx, dy)| (dx * dx + dy * dy, Place { x: x - dx, y: y - dy, direction }))
    });
    places.min_by_key(|(distance, _)| *distance).map(|(_, place)| place)
}

pub fn under(look: &RoomLook, tiles: &[StackTile], target: (i32, i32), size: (i32, i32)) -> Option<(usize, Place)> {
    let mut largest: Vec<usize> = (0..tiles.len()).collect();
    largest.sort_by_key(|&index| std::cmp::Reverse(tiles[index].size.0 * tiles[index].size.1));
    [size, (1, 1)].into_iter().find_map(|wanted| {
        largest.iter().find_map(|&index| {
            let tile = &tiles[index];
            let stays = tile.at.filter(|at| covers(*at, tile.size, target, wanted));
            Some((index, stays.or_else(|| nearest(look, tile.size, target, wanted))?))
        })
    })
}

pub struct Yard {
    pub pile: (i32, i32),
    pub triggers: (i32, i32),
    pub aside: (i32, i32),
}

pub fn pile_at(look: &RoomLook, tile: (i32, i32), (x, y): (i32, i32)) -> Option<(i32, i32)> {
    let shifts = (0..tile.0).flat_map(|dx| (0..tile.1).map(move |dy| (dx, dy)));
    let level = shifts.filter(|(dx, dy)| look.is_level((x - dx, y - dy), tile));
    level.min_by_key(|(dx, dy)| dx * dx + dy * dy).map(|(dx, dy)| (x - dx, y - dy))
}

type Area = ((i32, i32), (i32, i32));

pub fn yard(look: &Rc<RoomLook>, kinds: &Kinds, tile: (i32, i32), (root, size): Area, chosen: Option<(i32, i32)>) -> Option<Yard> {
    let covered = look.covered(kinds);
    let wired: Vec<_> = look
        .furni
        .values()
        .filter(|spot| WIRED.iter().any(|prefix| kinds.class(spot.type_id).starts_with(prefix)))
        .map(|spot| (spot.place.x, spot.place.y))
        .collect();
    let corners = || (0..look.width).flat_map(|x| (0..look.length).map(move |y| (x, y)));
    let is_inside = |(x, y): (i32, i32)| (root.0..root.0 + size.0).contains(&x) && (root.1..root.1 + size.1).contains(&y);
    let each = |(x, y): (i32, i32), (width, length): (i32, i32)| (x..x + width).flat_map(move |x| (y..y + length).map(move |y| (x, y)));
    let is_free = |at, size| look.is_level(at, size) && each(at, size).all(|tile| !covered.contains(&tile));
    let is_quiet = |at| look.is_level(at, tile) && each(at, (2, 1)).all(|at| !wired.contains(&at));
    let outside = |at, size| each(at, size).all(|tile| !is_inside(tile));
    let pile = chosen
        .or_else(|| corners().find(|&at| is_free(at, tile) && outside(at, tile)))
        .or_else(|| corners().find(|&at| is_free(at, tile)))
        .or_else(|| corners().find(|&at| is_quiet(at)))?;
    let triggers = if tile.0 > 1 { (pile.0 + 1, pile.1) } else { pile };
    let is_apart = |at: &(i32, i32)| each(*at, (2, 2)).all(|at| each(pile, tile).all(|pile| pile != at));
    let aside = corners().filter(is_apart).find(|&at| is_free(at, (2, 2)) && outside(at, (2, 2))).unwrap_or(pile);
    Some(Yard { pile, triggers, aside })
}

#[cfg(test)]
mod tests {
    use super::super::super::look::{Kind, Spot};
    use super::*;

    fn flat(width: i32, length: i32) -> RoomLook {
        RoomLook { width, length, floor: vec![Some(0); (width * length) as usize], ..RoomLook::default() }
    }

    fn tile(id: i32, size: (i32, i32)) -> StackTile {
        StackTile { id, size, home: Place { x: 0, y: 0, direction: 0 }, at: None, height: None }
    }

    #[test]
    fn a_tile_that_is_already_under_the_furni_stays() {
        let look = flat(8, 8);
        let mut tiles = vec![tile(1, (2, 2))];
        assert_eq!(under(&look, &tiles, (3, 3), (1, 1)), Some((0, Place { x: 3, y: 3, direction: 0 })));
        tiles[0].at = Some(Place { x: 2, y: 2, direction: 0 });
        assert_eq!(under(&look, &tiles, (3, 3), (1, 1)), Some((0, Place { x: 2, y: 2, direction: 0 })));
        assert_eq!(under(&look, &tiles, (3, 3), (2, 2)), Some((0, Place { x: 3, y: 3, direction: 0 })));
    }

    #[test]
    fn a_tile_is_only_put_where_the_floor_is_level() {
        let mut look = flat(4, 4);
        look.floor[2 * 4 + 3] = Some(1);
        let tiles = [tile(1, (2, 2)), tile(2, (1, 2)), tile(3, (1, 1))];
        assert_eq!(under(&look, &tiles, (3, 2), (1, 1)), Some((2, Place { x: 3, y: 2, direction: 0 })));
        assert_eq!(under(&look, &tiles, (2, 2), (1, 1)), Some((0, Place { x: 1, y: 2, direction: 0 })));
        assert_eq!(under(&look, &tiles[1..], (0, 3), (2, 1)), Some((0, Place { x: 0, y: 3, direction: 2 })));
    }

    #[test]
    fn the_pile_is_made_on_free_floor_outside_the_preset() {
        let kinds = Kinds::new([Kind { type_id: 1, class: "table".into(), name: "Table".into(), size: (2, 2), offer: None }]);
        let mut look = flat(6, 6);
        look.furni.insert(9, Spot { type_id: 1, place: Place { x: 0, y: 0, direction: 0 }, z: 0.0, state: None });
        let look = Rc::new(look);
        let free = yard(&look, &kinds, (2, 2), ((2, 2), (4, 4)), None).unwrap();
        assert_eq!((free.pile, free.triggers), ((0, 2), (1, 2)));
        assert_eq!(free.aside, (0, 4));
        let chosen = yard(&look, &kinds, (2, 2), ((2, 2), (4, 4)), Some((4, 4))).unwrap();
        assert_eq!((chosen.pile, chosen.triggers), ((4, 4), (5, 4)), "the player decides, also inside the preset");
    }

    #[test]
    fn the_stacking_tile_goes_under_the_chosen_tile_even_at_an_edge() {
        let mut look = flat(4, 4);
        assert_eq!(pile_at(&look, (2, 2), (1, 1)), Some((1, 1)));
        assert_eq!(pile_at(&look, (2, 2), (3, 3)), Some((2, 2)));
        assert_eq!((pile_at(&look, (2, 2), (4, 0)), pile_at(&look, (6, 6), (1, 1))), (None, None));
        look.floor = (0..16).map(|index| Some(index % 2)).collect();
        assert_eq!((pile_at(&look, (2, 2), (1, 1)), pile_at(&look, (1, 1), (1, 1))), (None, Some((1, 1))));
    }
}

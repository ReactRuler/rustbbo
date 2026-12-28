use std::rc::Rc;

use ahash::AHashMap;

use super::super::format::PresetFurni;
use super::super::look::{Kind, Place, RoomLook, Spot, turned};
use super::super::script::{Hand, Message, written};
use super::super::texts::fill;
use super::stacking::{self, StackTile, Yard};
use super::{Order, Report};

const HEIGHT_SHARE: f64 = 2.0 / 3.0;
const FIXED: [&str; 48] = [
    "bb_patch1",
    "bw_nt_water_2",
    "bw_water_1",
    "bw_water_2",
    "easter11_grasspatch",
    "easter_c20_rapids",
    "es_skating_ice",
    "es_tile",
    "fball_gate",
    "hblooza14_track",
    "hblooza14_track_crl",
    "hblooza14_track_crr",
    "hc_rllr",
    "hole",
    "hole1x1",
    "hole1x1test",
    "hole2",
    "hole3",
    "hole4",
    "hween10_pond",
    "hween12_track",
    "hween12_track_crl",
    "hween_c15_sdwater",
    "jungle_c16_watertile",
    "jungle_c16_watertrap",
    "pet_breeding_bear",
    "pet_breeding_cat",
    "pet_breeding_dog",
    "pet_breeding_pig",
    "pet_breeding_terrier",
    "queue_tile1*0",
    "queue_tile1*1",
    "queue_tile1*2",
    "queue_tile1*3",
    "queue_tile1*4",
    "queue_tile1*5",
    "queue_tile1*6",
    "queue_tile1*7",
    "queue_tile1*8",
    "queue_tile1*9",
    "room_info15_roller",
    "sf_roller",
    "snowb_slope",
    "sunsetcafe_c20_shallow",
    "thai_c21_crystalwater",
    "val11_floor",
    "val13_water",
    "val15_water",
];

pub fn is_stackable(class: &str) -> bool {
    !FIXED.contains(&class)
}

pub struct Builder {
    pub(super) hand: Hand,
    pub(super) order: Order,
    pub(super) look: Rc<RoomLook>,
    pub(super) tiles: Vec<StackTile>,
    pub(super) yard: Yard,
    pub(super) base: i32,
    pub(super) real: AHashMap<i32, i32>,
    pub(super) states: AHashMap<i32, i32>,
    pub(super) counts: Report,
    pub(super) refused: usize,
}

fn move_message(id: i32, place: Place) -> Message {
    (
        "MoveObject",
        written(|w| {
            w.int(id).int(place.x).int(place.y).int(place.direction);
        }),
    )
}

impl Builder {
    pub async fn prepare(hand: Hand, order: Order) -> Result<Self, String> {
        let (texts, log) = (&order.texts.jobs, &order.texts.log);
        let look = hand.look().await;
        let tiles = stacking::tiles(&look, &order.kinds, order.tile);
        let Some(main) = tiles.first() else {
            return Err(match order.tile {
                Some((width, length)) => fill(texts.no_such_tile, &[("width", &width), ("length", &length)]),
                None => texts.no_tile.into(),
            });
        };
        let size = order.preset.size();
        let Some(base) = look.lowest(order.root, size) else { return Err(texts.no_floor.into()) };
        let is_outside = |furni: &&PresetFurni| look.height(order.root.0 + furni.location.x, order.root.1 + furni.location.y).is_none();
        let outside = order.preset.furni.iter().filter(is_outside).count();
        if outside > 0 && !order.skips_missing {
            return Err(fill(texts.does_not_fit, &[("count", &outside)]));
        }
        let pile = match order.drop {
            Some(drop) => Some(stacking::pile_at(&look, main.size, drop).ok_or(texts.bad_drop)?),
            None => None,
        };
        let Some(yard) = stacking::yard(&look, &order.kinds, main.size, (order.root, size), pile) else {
            return Err(texts.no_level_floor.into());
        };
        hand.note(fill(log.room, &[("width", &look.width), ("length", &look.length), ("count", &look.furni.len())]));
        hand.note(fill(
            log.area,
            &[("width", &size.0), ("length", &size.1), ("x", &order.root.0), ("y", &order.root.1), ("height", &base)],
        ));
        if outside > 0 {
            hand.warn(fill(log.outside, &[("count", &outside)]));
        }
        for tile in &tiles {
            let (width, length) = tile.size;
            hand.note(fill(
                log.tile,
                &[("width", &width), ("length", &length), ("id", &tile.id), ("x", &tile.home.x), ("y", &tile.home.y)],
            ));
        }
        let drop = if order.drop.is_some() { log.drop_chosen } else { log.drop_found };
        hand.note(fill(drop, &[("x", &yard.pile.0), ("y", &yard.pile.1)]));
        let time = |ms: u32| format!("{ms} ms");
        let placing = order.pace.placing_ms.map_or(order.texts.window.automatic.into(), time);
        hand.note(fill(
            log.settings,
            &[
                ("source", &order.source.name(&order.texts.window)),
                ("placing", &placing),
                ("moving", &time(order.pace.moving_ms)),
                ("wired", &time(order.pace.wired_ms)),
                ("checks", &order.checks),
            ],
        ));
        hand.leave_with(tiles.iter().map(|tile| move_message(tile.id, tile.home)).collect());
        let counts = Report { wanted: order.preset.furni.len(), ..Report::default() };
        Ok(Self { hand, order, look, tiles, yard, base, real: AHashMap::new(), states: AHashMap::new(), counts, refused: 0 })
    }

    pub fn report(&self) -> Report {
        Report { placed: self.real.len(), ..self.counts }
    }

    pub(super) fn kind(&self, class: &str) -> Option<&Kind> {
        self.order.kinds.classed(class)
    }

    pub(super) fn title(&self, class: &str, id: i32) -> String {
        format!("{} ({id})", self.kind(class).map_or(class, |kind| &kind.name))
    }

    pub(super) fn target(&self, furni: &PresetFurni) -> Place {
        let (x, y) = self.order.root;
        Place { x: x + furni.location.x, y: y + furni.location.y, direction: furni.rotation }
    }

    pub(super) fn altitude(&self, z: f64) -> i32 {
        (z * 100.0).round() as i32 + self.base * 100
    }

    pub(super) async fn refresh(&mut self) {
        self.look = self.hand.look().await;
    }

    pub(super) fn spot(&self, id: i32) -> Option<Spot> {
        self.look.furni.get(&id).copied()
    }

    pub(super) async fn put(&self, id: i32, place: Place) {
        let (name, _) = move_message(id, place);
        self.hand.send(name, |w| {
            w.int(id).int(place.x).int(place.y).int(place.direction);
        });
        self.hand.sleep(self.order.pace.moving_ms.into()).await;
    }

    pub(super) async fn put_tile(&mut self, index: usize, place: Place) {
        if self.tiles[index].at == Some(place) {
            return;
        }
        self.put(self.tiles[index].id, place).await;
        (self.tiles[index].at, self.tiles[index].height) = (Some(place), None);
    }

    pub(super) async fn put_stacked(&mut self, id: i32, place: Place, altitude: Option<i32>) {
        let size = self.spot(id).and_then(|spot| Some(turned(self.order.kinds.typed(spot.type_id)?.size, place.direction)));
        let found = stacking::under(&self.look, &self.tiles, (place.x, place.y), size.unwrap_or((1, 1)));
        if let Some((index, at)) = found {
            self.put_tile(index, at).await;
            if let Some(altitude) = altitude.filter(|height| self.tiles[index].height != Some(*height)) {
                self.hand.post(&proto::messages::SetCustomStackingHeight {
                    furni_id: self.tiles[index].id,
                    centimeters: altitude,
                    multi_walk: None,
                });
                self.tiles[index].height = Some(altitude);
                self.hand.sleep(f64::from(self.order.pace.moving_ms) * HEIGHT_SHARE).await;
            }
        }
        self.put(id, place).await;
    }

    pub(super) fn forget_orders(&mut self) {
        for tile in &mut self.tiles {
            (tile.at, tile.height) = (None, None);
        }
        self.states.clear();
    }

    pub(super) async fn return_tiles(&mut self) {
        for index in 0..self.tiles.len() {
            self.put(self.tiles[index].id, self.tiles[index].home).await;
        }
        self.hand.leave_with(Vec::new());
    }
}

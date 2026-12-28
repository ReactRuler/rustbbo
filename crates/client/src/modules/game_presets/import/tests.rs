use std::collections::VecDeque;
use std::rc::Rc;
use std::task::Poll;

use ahash::AHashSet;
use proto::messages::{
    InputSources, NotificationDialog, Outgoing, SetCustomStackingHeight, SetObjectData, Specifics, WiredContext, WiredDefinition,
    WiredKind, WiredVariable, WiredVariablesDiffs, parse_builder_place_room_item, parse_wired_update,
};
use proto::wire::{Reader, Writer};

use super::super::export::{Capture, Captured, capture};
use super::super::format::Preset;
use super::super::look::{Kind, Kinds, Place, RoomLook, Spot};
use super::super::script::{Added, Job, written};
use super::super::settings::Pace;
use super::super::stock::{Shelf, Source};
use super::super::texts::Texts;
use super::{Order, Report, build};
use crate::scene::area_selection::Area;

const FRAME_MS: f64 = 16.0;
pub const TILE: i32 = 1;
const CHAIR: i32 = 2;
const ROLLER: i32 = 3;
const TRIGGER: i32 = 4;
const SNAPSHOT: i32 = 5;
const VARIABLE: i32 = 6;
const BACKGROUND: i32 = 7;
const CONDITION: i32 = 8;
const PAINTED: i32 = 9;

fn kinds() -> Rc<Kinds> {
    let kind = |type_id, class: &str, size, offer| Kind { type_id, class: class.into(), name: class.into(), size, offer };
    Rc::new(Kinds::new([
        kind(TILE, "tile_stackmagic2", (2, 2), None),
        kind(CHAIR, "chair", (1, 1), Some(102)),
        kind(ROLLER, "hc_rllr", (1, 1), Some(103)),
        kind(TRIGGER, "wf_trg_enter_room", (1, 1), Some(104)),
        kind(SNAPSHOT, "wf_act_match_to_sshot", (1, 1), Some(105)),
        kind(VARIABLE, "wf_var_room", (1, 1), Some(106)),
        kind(BACKGROUND, "ads_background", (1, 1), None),
        kind(CONDITION, "wf_cnd_has_var", (1, 1), Some(108)),
        kind(PAINTED, "recolorable_block", (1, 1), Some(109)),
    ]))
}

pub struct Hotel {
    kinds: Rc<Kinds>,
    stateful: AHashSet<i32>,
    look: RoomLook,
    boxes: Vec<WiredDefinition>,
    stock: Vec<(i32, i32)>,
    lent: Vec<(i32, String)>,
    next_id: i32,
    height: f64,
    names: Vec<(String, String)>,
    saves: Vec<(f64, WiredKind)>,
    poses: Vec<(i32, Spot)>,
    refuses_offers: bool,
    is_silent: bool,
    loses_moves_of: Option<i32>,
    dropped: AHashSet<(i32, i32)>,
    room_for: usize,
    refusal: &'static str,
    notes: Vec<String>,
}

fn place(x: i32, y: i32, direction: i32) -> Place {
    Place { x, y, direction }
}

fn definition(id: i32, kind: WiredKind) -> WiredDefinition {
    let specifics = match kind {
        WiredKind::Trigger => Specifics::Trigger,
        WiredKind::Action => Specifics::Action { delay_in_pulses: 0 },
        WiredKind::Condition => {
            Specifics::Condition { quantifier_code: 0, quantifier_type: proto::messages::QuantifierType::None, invert: false }
        }
        WiredKind::Addon => Specifics::Addon,
        WiredKind::Selector => Specifics::Selector { filter: false, invert: false },
        WiredKind::Variable => Specifics::Variable,
    };
    WiredDefinition {
        furni_limit: 20,
        stuff_ids: Vec::new(),
        stuff_ids2: Vec::new(),
        stuff_type_id: 0,
        id,
        string_param: String::new(),
        int_params: Vec::new(),
        variable_ids: Vec::new(),
        furni_sources: Vec::new(),
        user_sources: Vec::new(),
        code: 0,
        specifics,
        advanced_mode: false,
        input_sources: InputSources::default(),
        allow_wall_furni: false,
        context: WiredContext::default(),
        default_int_params: Vec::new(),
    }
}

impl Hotel {
    fn new(width: i32, length: i32, floor: i32) -> Self {
        Self::with(kinds(), [CHAIR].into(), (width, length), floor)
    }

    pub fn with(kinds: Rc<Kinds>, stateful: AHashSet<i32>, (width, length): (i32, i32), floor: i32) -> Self {
        let mut look = RoomLook { width, length, floor: vec![Some(floor); (width * length) as usize], ..RoomLook::default() };
        look.furni.insert(1, Spot { type_id: TILE, place: place(width - 2, length - 2, 0), z: f64::from(floor), state: None });
        Self {
            kinds,
            stateful,
            look,
            boxes: Vec::new(),
            stock: Vec::new(),
            lent: Vec::new(),
            next_id: 500,
            height: 0.0,
            names: Vec::new(),
            saves: Vec::new(),
            poses: Vec::new(),
            refuses_offers: false,
            is_silent: false,
            loses_moves_of: None,
            dropped: AHashSet::new(),
            room_for: usize::MAX,
            refusal: "${room.error.max_furniture}",
            notes: Vec::new(),
        }
    }

    fn add(&mut self, id: i32, type_id: i32, at: Place, z: f64, state: Option<i32>) {
        self.look.furni.insert(id, Spot { type_id, place: at, z, state });
        if let Some(kind) = super::super::format::wired_kind(self.kinds.class(type_id)) {
            self.boxes.push(definition(id, kind));
        }
        if type_id == BACKGROUND {
            let values = ["imageUrl", "offsetX", "offsetY", "offsetZ"].map(|key| (key.to_owned(), String::new()));
            self.look.dress.insert(id, values.to_vec());
        }
    }

    fn wired(&mut self, id: i32) -> &mut WiredDefinition {
        self.boxes.iter_mut().find(|wired| wired.id == id).unwrap()
    }

    fn top(&self, id: i32, at: Place) -> f64 {
        let tile = self.look.furni[&1].place;
        let is_on_tile = (tile.x..tile.x + 2).contains(&at.x) && (tile.y..tile.y + 2).contains(&at.y);
        if is_on_tile && id != 1 { self.height } else { f64::from(self.look.height(at.x, at.y).unwrap()) }
    }

    fn put(&mut self, type_id: i32, at: Place) -> Added {
        self.dropped.insert((at.x, at.y));
        self.next_id += 1;
        let (id, z) = (self.next_id, self.top(self.next_id, at));
        self.add(id, type_id, at, z, self.stateful.contains(&type_id).then_some(0));
        Added { id, type_id, at: (at.x, at.y) }
    }

    fn answer<T>(&mut self, now: f64, job: &Job<T>, name: &str, r: &mut Reader) {
        let mut added = None;
        match name {
            "PlaceObject" | "BuildersClubPlaceRoomItem" if self.room_for == 0 => {
                let parameters = vec![("message".into(), self.refusal.into())];
                let dialog = NotificationDialog { kind: "furni_placement_error".into(), parameters };
                assert!(!job.hear("NotificationDialog", &written(|w| dialog.write(w))));
            }
            "PlaceObject" => {
                let words = r.string().unwrap();
                let words: Vec<i32> = words.split(' ').map(|word| word.parse().unwrap()).collect();
                let index = self.stock.iter().position(|(item, _)| *item == words[0]).unwrap();
                let (_, type_id) = self.stock.remove(index);
                added = Some(self.put(type_id, place(words[1], words[2], words[3])));
            }
            "BuildersClubPlaceRoomItem" if self.refuses_offers => {}
            "BuildersClubPlaceRoomItem" => {
                let placement = parse_builder_place_room_item(r).unwrap().placement;
                let proto::messages::BuilderSpot::Floor { x, y, direction } = placement.spot else { panic!("a wall") };
                let one = self.put(placement.offer_id - 100, place(x, y, direction));
                self.lent.push((one.type_id, placement.extra));
                added = Some(one);
            }
            "MoveObject" => {
                let (id, at) = (r.int().unwrap(), place(r.int().unwrap(), r.int().unwrap(), r.int().unwrap()));
                let is_floor = self.look.height(at.x, at.y).is_some();
                if is_floor && self.loses_moves_of.take_if(|lost| *lost == id).is_none() {
                    let z = self.top(id, at);
                    let spot = self.look.furni.get_mut(&id).unwrap();
                    (spot.place, spot.z) = (at, z);
                }
            }
            SetCustomStackingHeight::NAME => {
                assert_eq!(r.int().unwrap(), 1);
                self.height = f64::from(r.int().unwrap()) / 100.0;
            }
            SetObjectData::NAME => {
                let data = SetObjectData::parse(r).unwrap();
                self.look.dress.insert(data.furni_id, data.values);
            }
            "WiredSetObjectVariableValue" => {
                let (_, id, variable, value) = (r.int().unwrap(), r.int().unwrap(), r.string().unwrap(), r.int().unwrap());
                assert_eq!(variable, "-110");
                self.look.furni.get_mut(&id).unwrap().state = Some(value);
            }
            "UseFurniture" => {
                let state = &mut self.look.furni.get_mut(&r.int().unwrap()).unwrap().state;
                *state = state.map(|state| (state + 1) % 3);
            }
            "Open" => {
                let wired = self.wired(r.int().unwrap()).clone();
                assert!(!job.hear(wired.kind().event(), &written(|w| wired.write(w))));
            }
            "WiredGetAllVariablesDiffs" => {
                let variable =
                    |(name, id): &(String, String)| (WiredVariable { id: id.clone(), name: name.clone(), ..WiredVariable::default() }, 1);
                let diffs = WiredVariablesDiffs {
                    all_variables_hash: 9,
                    is_last_chunk: true,
                    removed: Vec::new(),
                    added_or_updated: self.names.iter().map(variable).collect(),
                };
                assert!(job.hear("WiredAllVariablesDiffs", &written(|w| diffs.write(w))));
            }
            _ => self.save(now, job, name, r),
        }
        if let Some(one) = added {
            self.room_for -= 1;
            job.hear("ObjectAdd", &written(|w| object(w, one)));
        }
    }

    fn save<T>(&mut self, now: f64, job: &Job<T>, name: &str, r: &mut Reader) {
        const KINDS: [WiredKind; 6] =
            [WiredKind::Trigger, WiredKind::Action, WiredKind::Condition, WiredKind::Addon, WiredKind::Selector, WiredKind::Variable];
        let kind = KINDS.into_iter().find(|kind| kind.update_composer() == name).unwrap_or_else(|| panic!("{name}"));
        let update = parse_wired_update(r, kind).unwrap();
        self.saves.push((now, kind));
        if self.is_silent {
            return;
        }
        self.poses.extend(update.stuff_ids.iter().map(|id| (*id, self.look.furni[id])));
        if kind == WiredKind::Variable {
            self.names.push((update.string_param.clone(), format!("9{}", update.id)));
        }
        let wired = self.wired(update.id);
        (wired.int_params, wired.string_param, wired.stuff_ids) = (update.int_params, update.string_param, update.stuff_ids);
        wired.variable_ids = update.variable_ids;
        job.hear("WiredSaveSuccess", &[]);
    }

    fn run<T>(&mut self, mut job: Job<T>) -> T {
        let mut waiting: VecDeque<(f64, &'static str, Vec<u8>)> = VecDeque::new();
        for frame in 0..10_000_000 {
            let now = f64::from(frame) * FRAME_MS;
            while let Some((_, name, body)) = waiting.pop_front_if(|(due, ..)| *due <= now) {
                self.answer(now, &job, name, &mut Reader::new(&body));
            }
            let done = job.step(now, || self.look.clone());
            self.notes.extend(job.take_notes());
            for (name, body) in job.take_outgoing() {
                assert!(job.admits(name, &body));
                waiting.push_back((now + 90.0, name, body));
            }
            if let Poll::Ready(done) = done {
                return done;
            }
        }
        panic!("the script never ends");
    }

    pub fn capture(&mut self, area: Area) -> Preset {
        let order = Capture { texts: &<&Texts>::default().jobs, area, kinds: self.kinds.clone(), may_read_wired: true };
        let captured: Result<Captured, String> = self.run(Job::new(|hand| capture(hand, order)));
        captured.unwrap().preset
    }

    pub fn build(&mut self, preset: &Preset, root: (i32, i32), change: impl FnOnce(&mut Order)) -> Result<Report, String> {
        let mut shelf = Shelf::default();
        for (item, type_id) in &self.stock {
            shelf.entry(*type_id).or_default().push_back(*item);
        }
        let mut order = Order {
            texts: <&Texts>::default(),
            preset: Rc::new(preset.clone()),
            kinds: self.kinds.clone(),
            shelf,
            source: Source::InventoryFirst,
            root,
            drop: None,
            skips_missing: false,
            may_wire: true,
            sets_wired: true,
            tile: None,
            pace: Pace::default(),
            checks: 2,
        };
        change(&mut order);
        self.run(Job::new(|hand| build(hand, order)))
    }
}

fn object(w: &mut Writer, one: Added) {
    w.int(one.id).int(one.type_id).int(one.at.0).int(one.at.1).int(0).str("0.0").str("1.0").int(0);
    w.int(0).str("0").int(-1).int(1).int(1).str("Demo");
}

const AREA: Area = Area { x: 1, y: 1, width: 4, length: 3 };

fn furnished() -> Hotel {
    let mut hotel = Hotel::new(12, 12, 1);
    hotel.add(10, CHAIR, place(1, 1, 2), 1.0, Some(2));
    hotel.add(11, CHAIR, place(1, 1, 4), 2.15, Some(1));
    hotel.add(12, ROLLER, place(2, 1, 6), 1.0, None);
    hotel.add(13, TRIGGER, place(4, 3, 0), 1.0, None);
    hotel.add(14, SNAPSHOT, place(4, 3, 0), 1.65, None);
    hotel.add(15, VARIABLE, place(4, 2, 0), 1.0, None);
    hotel.add(16, BACKGROUND, place(3, 1, 0), 4.5, None);
    hotel.add(17, CONDITION, place(4, 3, 0), 2.3, None);
    hotel.add(18, PAINTED, place(2, 3, 0), 1.0, None);
    hotel.add(30, CHAIR, place(8, 8, 0), 1.0, Some(0));
    hotel.look.dress.insert(
        16,
        [("imageUrl", "https://example.org/a.png"), ("offsetX", "3"), ("offsetY", "-4"), ("offsetZ", "5")]
            .map(|(key, value)| (key.into(), value.into()))
            .to_vec(),
    );
    hotel.look.dress.insert(18, [("r", "1"), ("g", "20"), ("b", "255")].map(|(key, value)| (key.into(), value.into())).to_vec());
    hotel.names.push(("points".into(), "915".into()));
    let variable = hotel.wired(15);
    (variable.string_param, variable.int_params) = ("points".into(), vec![1, 0]);
    let snapshot = hotel.wired(14);
    (snapshot.stuff_ids, snapshot.int_params) = (vec![11, 30], vec![1, 1, 1, 1]);
    snapshot.string_param = "11,0,6,2,2,350;30,0,0,8,8,100".into();
    let condition = hotel.wired(17);
    condition.variable_ids = vec!["915".into(), "-110".into()];
    hotel
}

pub fn sorted(mut preset: Preset) -> Vec<(String, String, i32, Option<String>)> {
    preset.furni.retain(|furni| furni.class_name != "tile_stackmagic2");
    let mut furni: Vec<_> = preset
        .furni
        .into_iter()
        .map(|furni| {
            (furni.class_name, format!("{},{},{:.2}", furni.location.x, furni.location.y, furni.location.z), furni.rotation, furni.state)
        })
        .collect();
    furni.sort();
    furni
}

#[test]
fn an_area_becomes_a_preset() {
    let preset = furnished().capture(AREA);
    assert_eq!((preset.furni.len(), preset.wired.count(), preset.size()), (9, 4, (4, 3)));
    let snapshot = &preset.wired.effects[0];
    assert_eq!((snapshot.items.len(), snapshot.config.as_str(), snapshot.delay), (1, "", Some(0)));
    assert_eq!(preset.bindings.len(), 1, "the chair outside the area is not bound");
    let binding = &preset.bindings[0];
    assert_eq!((binding.location.map(|tile| (tile.x, tile.y)), binding.altitude), (Some((1, 1)), Some(250)));
    assert_eq!(preset.wired.variables_map.get("points").map(String::as_str), Some("915"));
    assert_eq!(preset.wired.variables[0].variable_id.as_deref(), Some("915"));
    assert_eq!((preset.ads_backgrounds[0].offset_y.as_str(), preset.recolorables[0].green.as_str()), ("-4", "20"));
    assert_eq!(Preset::read(&preset.write()).unwrap(), preset);
}

#[test]
fn a_preset_is_built_the_same_in_another_room() {
    let preset = furnished().capture(AREA);
    let mut hotel = Hotel::new(14, 14, 3);
    let home = hotel.look.furni[&1].place;
    hotel.stock = vec![(-70, BACKGROUND), (-71, CHAIR)];
    let report = hotel.build(&preset, (5, 6), |_| {}).unwrap();
    assert_eq!(report, Report { wanted: 9, placed: 9, wired: 4, ..Report::default() }, "{}", report.text(&<&Texts>::default().jobs));
    assert!(hotel.stock.is_empty() && hotel.lent.contains(&(PAINTED, "1,20,255".into())));
    assert_eq!(hotel.look.furni[&1].place, home);

    let pose = hotel.poses[0].1;
    assert_eq!((pose.place, pose.state), (place(6, 7, 6), Some(0)));
    assert!((pose.z - 5.5).abs() < 0.01, "{}", pose.z);
    let condition = hotel.boxes.iter().find(|wired| wired.kind() == WiredKind::Condition).unwrap();
    let variable = hotel.boxes.iter().find(|wired| wired.kind() == WiredKind::Variable).unwrap();
    assert_eq!(condition.variable_ids, [format!("9{}", variable.id), "-110".into()]);
    assert_eq!(
        hotel.saves.iter().map(|(_, kind)| *kind).collect::<Vec<_>>(),
        [WiredKind::Variable, WiredKind::Condition, WiredKind::Action, WiredKind::Trigger]
    );

    let again = hotel.capture(Area { x: 5, y: 6, width: 4, length: 3 });
    assert_eq!(sorted(again.clone()), sorted(preset.clone()));
    assert_eq!(again.ads_backgrounds[0].image_url, preset.ads_backgrounds[0].image_url);
}

#[test]
fn a_furni_that_did_not_move_is_moved_again() {
    let preset = furnished().capture(AREA);
    let mut hotel = Hotel::new(14, 14, 0);
    hotel.stock = vec![(-70, BACKGROUND)];
    hotel.loses_moves_of = Some(503);
    let report = hotel.build(&preset, (5, 6), |_| {}).unwrap();
    assert_eq!((hotel.loses_moves_of, report.misplaced, report.placed), (None, 0, 9));
}

#[test]
fn without_the_rights_of_the_wired_the_states_are_turned_by_hand() {
    let preset = furnished().capture(AREA);
    let mut hotel = Hotel::new(14, 14, 0);
    hotel.stock = vec![(-70, BACKGROUND)];
    let report = hotel.build(&preset, (5, 6), |order| order.may_wire = false).unwrap();
    assert!(report.skips_wired && hotel.saves.is_empty() && report.misplaced == 0);
    let mut states: Vec<_> = hotel.look.furni.values().filter(|spot| spot.type_id == CHAIR).map(|spot| spot.state).collect();
    states.sort();
    assert_eq!(states, [Some(1), Some(2)]);
}

#[test]
fn a_hotel_that_does_not_answer_is_not_asked_about_every_wired() {
    let preset = furnished().capture(AREA);
    let mut hotel = Hotel::new(14, 14, 0);
    (hotel.is_silent, hotel.stock) = (true, vec![(-70, BACKGROUND)]);
    let report = hotel.build(&preset, (5, 6), |_| {}).unwrap();
    assert_eq!((report.placed, report.wired, report.unsaved, report.misplaced), (9, 4, 4, 0));
    assert_eq!(hotel.saves.len(), 9, "three times each of the first three");
    assert!(hotel.look.furni.values().filter(|spot| spot.type_id == CHAIR).all(|spot| spot.z < 3.0));
}

#[test]
fn what_is_missing_stops_the_preset_or_is_skipped() {
    let preset = furnished().capture(AREA);
    let error = Hotel::new(14, 14, 0).build(&preset, (5, 6), |_| {}).unwrap_err();
    assert!(error.contains("ads_background"), "{error}");
    let report = Hotel::new(14, 14, 0).build(&preset, (5, 6), |order| order.skips_missing = true).unwrap();
    assert_eq!((report.placed, report.wanted), (8, 9));
    let mut full = Hotel::new(14, 14, 0);
    (full.refuses_offers, full.stock) = (true, vec![(-70, BACKGROUND)]);
    assert!(full.build(&preset, (5, 6), |_| {}).unwrap_err().contains("did not place 8 furni"));
}

#[test]
fn a_preset_needs_a_stacking_tile_and_floor_under_it() {
    let preset = furnished().capture(AREA);
    let error = |hotel: &mut Hotel, root| hotel.build(&preset, root, |_| {}).unwrap_err();
    assert!(error(&mut Hotel::new(14, 14, 0), (12, 12)).contains("outside the floor"));
    assert!(error(&mut Hotel::new(14, 14, 0), (40, 40)).contains("no floor"));
    let mut bare = Hotel::new(14, 14, 0);
    bare.look.furni.clear();
    assert!(error(&mut bare, (1, 1)).contains("stacking tile"));
}

#[test]
fn the_furni_drop_where_the_player_chose_and_end_in_the_same_places() {
    let preset = furnished().capture(AREA);
    let built = |drop| {
        let mut hotel = Hotel::new(12, 12, 0);
        hotel.stock.push((900, BACKGROUND));
        let report = hotel.build(&preset, (2, 2), |order| order.drop = drop);
        let dropped = hotel.dropped.clone();
        (report.map(|report| (report, sorted(hotel.capture(Area { x: 2, y: 2, ..AREA })))), dropped)
    };
    let (free, dropped) = built(None);
    assert!(dropped.contains(&(0, 0)) && !dropped.contains(&(8, 7)));
    let (chosen, chosen_dropped) = built(Some((8, 7)));
    assert_eq!(free.unwrap(), chosen.unwrap());
    assert!(chosen_dropped.contains(&(8, 7)) && !chosen_dropped.contains(&(0, 0)));
    let (nowhere, dropped) = built(Some((40, 40)));
    assert!(nowhere.unwrap_err().contains("Choose another tile") && dropped.is_empty());
}

#[test]
fn the_settings_of_the_player_are_followed() {
    let preset = furnished().capture(AREA);
    let built = |change: fn(&mut Order)| {
        let mut hotel = Hotel::new(12, 12, 0);
        hotel.stock.push((900, BACKGROUND));
        let report = hotel.build(&preset, (2, 2), change);
        (report, hotel)
    };
    let (usual, quick) = built(|_| {});
    let (slow, slow_hotel) = built(|order| order.pace = Pace { placing_ms: Some(1_000), moving_ms: 300, wired_ms: 2_000 });
    assert_eq!(usual, slow);
    let end = |hotel: &Hotel| hotel.saves.last().unwrap().0;
    assert!(end(&slow_hotel) > end(&quick) + 5_000.0);
    let (same, _) = built(|order| order.tile = Some((2, 2)));
    assert_eq!(usual, same);
    assert!(built(|order| order.tile = Some((4, 4))).0.unwrap_err().contains("4 x 4"));
    let (without, hotel) = built(|order| order.sets_wired = false);
    let without = without.unwrap();
    assert!(hotel.saves.is_empty() && !without.skips_wired && without.placed == 9 && without.wired == 0);
}

#[test]
fn a_full_room_ends_the_placing_and_the_rest_is_still_built() {
    let preset = furnished().capture(AREA);
    let built = |skips_missing| {
        let mut hotel = Hotel::new(12, 12, 0);
        hotel.stock.push((900, BACKGROUND));
        hotel.room_for = 4;
        let report = hotel.build(&preset, (2, 2), |order| order.skips_missing = skips_missing);
        (report, hotel.notes)
    };
    let (stopped, _) = built(false);
    assert!(stopped.unwrap_err().contains("the room is full. 4 of 9 furni"));
    let (report, notes) = built(true);
    let report = report.unwrap();
    assert!(
        report.is_full
            && report.placed == 4
            && report.misplaced == 0
            && report.text(&<&Texts>::default().jobs).contains("The room is full")
    );
    let has = |text: &str| notes.iter().any(|note| note.contains(text));
    assert!(has("The hotel refuses it: furni_placement_error message=${room.error.max_furniture}") && has("== Moving"));
    assert!(notes.iter().filter(|note| note.starts_with("Dropping")).count() < 8, "it does not go on asking");
}

#[test]
fn a_hotel_that_refuses_every_furni_is_not_asked_for_all_of_them() {
    let mut old = Hotel::new(12, 12, 0);
    for id in 100..200 {
        old.add(id, CHAIR, place(1 + id % 3, 1 + id % 2, 0), f64::from(id - 100) / 10.0, Some(0));
    }
    let preset = old.capture(AREA);
    assert_eq!(preset.furni.len(), 100);
    let mut hotel = Hotel::new(12, 12, 0);
    (hotel.room_for, hotel.refusal) = (30, "${something.else}");
    let report = hotel.build(&preset, (2, 2), |order| order.skips_missing = true).unwrap();
    assert!(report.is_refused && !report.is_full && report.placed == 30 && report.text(&<&Texts>::default().jobs).contains("in a row"));
    assert!(hotel.notes.iter().filter(|note| note.starts_with("Dropping")).count() < 60);
}

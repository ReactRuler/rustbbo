use std::collections::BTreeMap;
use std::rc::Rc;

use ahash::{AHashMap, AHashSet};
use proto::messages::{Specifics, WiredDefinition};

use super::format::{AdsBackground, Binding, Location, Preset, PresetFurni, Recolorable, Tile, WiredBox, Wireds, wired_kind};
use super::look::{Kinds, RoomLook, Spot};
use super::script::{Hand, Named};
use super::texts::{Jobs, fill};
use crate::scene::area_selection::Area;

const BETWEEN_WIRED_MS: f64 = 100.0;
const LAST_WIRED_MS: f64 = 1_500.0;
const VARIABLES_MS: f64 = 5_000.0;
const ROUNDS: usize = 5;
const CUSTOM_VARIABLE: i32 = 0;
const BACKGROUND: &str = "ads_background";
const RECOLORABLE: &str = "recolorable";
const NOTHING: &str = "N";
const REMEMBERS_FURNI: [&str; 4] = ["wf_act_match_to_sshot", "wf_cnd_match_snapshot", "wf_cnd_not_match_snap", "wf_trg_stuff_state"];

pub struct Capture {
    pub texts: &'static Jobs,
    pub area: Area,
    pub kinds: Rc<Kinds>,
    pub may_read_wired: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Captured {
    pub preset: Preset,
    pub skips_wired: bool,
}

fn is_inside(area: Area, spot: &Spot) -> bool {
    (area.x..area.x + area.width).contains(&spot.place.x) && (area.y..area.y + area.length).contains(&spot.place.y)
}

fn inside(look: &RoomLook, area: Area) -> Vec<(i32, Spot)> {
    let mut inside: Vec<_> = look.furni.iter().filter(|(_, spot)| is_inside(area, spot)).map(|(&id, &spot)| (id, spot)).collect();
    inside.sort_by(|(id, a), (other, b)| (a.place.x, a.place.y).cmp(&(b.place.x, b.place.y)).then(a.z.total_cmp(&b.z)).then(id.cmp(other)));
    inside
}

pub async fn capture(hand: Hand, order: Capture) -> Result<Captured, String> {
    let texts = order.texts;
    let look = hand.look().await;
    let furni = inside(&look, order.area);
    if furni.is_empty() {
        return Err(texts.no_furni.into());
    }
    let wired: Vec<i32> =
        furni.iter().filter(|(_, spot)| wired_kind(order.kinds.class(spot.type_id)).is_some()).map(|(id, _)| *id).collect();
    let skips_wired = !wired.is_empty() && !order.may_read_wired;
    let mut definitions = AHashMap::new();
    let mut variables = Vec::new();
    if !wired.is_empty() && !skips_wired {
        definitions = read_wired(&hand, &wired, texts).await?;
        hand.say(texts.reading_variables);
        let found = hand.ask_variables(VARIABLES_MS).await;
        variables = found.ok_or(texts.variables_unsent)?;
    }
    let preset = gather(&look, order.area, &order.kinds, &definitions, &variables);
    Ok(Captured { preset, skips_wired })
}

async fn read_wired(hand: &Hand, wired: &[i32], texts: &Jobs) -> Result<AHashMap<i32, WiredDefinition>, String> {
    let mut asked = 0;
    for _ in 0..ROUNDS {
        let missing: Vec<i32> = hand.heard(|heard| wired.iter().filter(|id| !heard.definitions.contains_key(id)).copied().collect());
        if missing.is_empty() {
            break;
        }
        for id in missing {
            asked += 1;
            hand.say(fill(texts.reading_wired, &[("count", &asked.min(wired.len())), ("all", &wired.len())]));
            hand.send("Open", |w| {
                w.int(id);
            });
            hand.sleep(BETWEEN_WIRED_MS).await;
        }
        hand.hear(LAST_WIRED_MS, |heard| wired.iter().all(|id| heard.definitions.contains_key(id)).then_some(())).await;
    }
    let definitions = hand.heard(|heard| std::mem::take(&mut heard.definitions));
    let missing = wired.iter().filter(|id| !definitions.contains_key(id)).count();
    if missing > 0 {
        return Err(fill(texts.wired_hidden, &[("count", &missing), ("all", &wired.len())]));
    }
    Ok(definitions)
}

fn remembered(wired_id: i32, config: &str) -> Vec<(i32, Binding)> {
    let one = |text: &str| {
        let parts: Vec<&str> = text.split(',').collect();
        let number = |index: usize| parts.get(index).filter(|part| **part != NOTHING)?.trim().parse::<i32>().ok();
        let furni_id = number(0)?;
        let location = number(3).zip(number(4)).map(|(x, y)| Tile { x, y });
        let state = parts.get(1).filter(|state| **state != NOTHING).map(|state| (*state).to_owned());
        Some((furni_id, Binding { furni_id, wired_id, location, rotation: number(2), altitude: number(5), state }))
    };
    config.split(';').filter_map(one).collect()
}

fn boxed(definition: &WiredDefinition, id: i32, numbers: &AHashMap<i32, i32>) -> WiredBox {
    let numbered = |ids: &[i32]| ids.iter().filter_map(|id| numbers.get(id).copied()).collect();
    let mut wired = WiredBox {
        wired_id: id,
        options: definition.int_params.clone(),
        config: definition.string_param.clone(),
        items: numbered(&definition.stuff_ids),
        second_items: numbered(&definition.stuff_ids2),
        furni_sources: definition.furni_sources.clone(),
        user_sources: definition.user_sources.clone(),
        variable_ids: definition.variable_ids.clone(),
        ..WiredBox::default()
    };
    match definition.specifics {
        Specifics::Action { delay_in_pulses } => wired.delay = Some(delay_in_pulses),
        Specifics::Condition { quantifier_code, .. } => wired.quantifier = Some(quantifier_code),
        Specifics::Selector { filter, invert } => (wired.filter, wired.inverse) = (Some(filter), Some(invert)),
        Specifics::Trigger | Specifics::Addon | Specifics::Variable => {}
    }
    wired
}

pub fn gather(look: &RoomLook, area: Area, kinds: &Kinds, definitions: &AHashMap<i32, WiredDefinition>, variables: &[Named]) -> Preset {
    let furni = inside(look, area);
    let base = look.lowest((area.x, area.y), (area.width, area.length)).unwrap_or_default();
    let numbers: AHashMap<i32, i32> = furni.iter().zip(1..).map(|((id, _), number)| (*id, number)).collect();
    let map: BTreeMap<String, String> = variables
        .iter()
        .filter(|variable| variable.kind == CUSTOM_VARIABLE)
        .map(|variable| (variable.name.clone(), variable.id.clone()))
        .collect();
    let mut preset = Preset { wired: Wireds { variables_map: map, ..Wireds::default() }, ..Preset::default() };
    let mut counts: AHashMap<&str, usize> = AHashMap::new();
    let mut unknown = AHashSet::new();
    for (id, spot) in &furni {
        let Some(kind) = kinds.typed(spot.type_id) else {
            unknown.insert(spot.type_id);
            continue;
        };
        let (number, class) = (numbers[id], &*kind.class);
        let wired = wired_kind(class);
        let count = counts.entry(class).or_default();
        preset.furni.push(PresetFurni {
            id: number,
            name: format!("{class}[{count}]"),
            class_name: class.to_owned(),
            location: Location { x: spot.place.x - area.x, y: spot.place.y - area.y, z: spot.z - f64::from(base) },
            rotation: spot.place.direction,
            state: spot.state.filter(|_| wired.is_none()).map(|state| state.to_string()),
        });
        *count += 1;
        let value = |key: &str| look.dress(*id, key);
        if class == BACKGROUND {
            preset.ads_backgrounds.push(AdsBackground {
                furni_id: number,
                image_url: value("imageUrl"),
                offset_x: value("offsetX"),
                offset_y: value("offsetY"),
                offset_z: value("offsetZ"),
            });
        }
        if class.contains(RECOLORABLE) && look.dress.contains_key(id) {
            preset.recolorables.push(Recolorable { furni_id: number, red: value("r"), green: value("g"), blue: value("b") });
        }
        let (Some(wired), Some(definition)) = (wired, definitions.get(id)) else { continue };
        let mut made = boxed(definition, number, &numbers);
        if wired == proto::messages::WiredKind::Variable {
            made.variable_id = preset.wired.variables_map.get(&made.config).cloned();
        }
        if REMEMBERS_FURNI.contains(&class) && !made.config.is_empty() {
            for (furni_id, binding) in remembered(number, &std::mem::take(&mut made.config)) {
                let Some(&furni_id) = numbers.get(&furni_id) else { continue };
                preset.bindings.push(Binding {
                    furni_id,
                    location: binding.location.map(|tile| Tile { x: tile.x - area.x, y: tile.y - area.y }),
                    altitude: binding.altitude.map(|height| height - base * 100),
                    ..binding
                });
            }
        }
        preset.wired.of_mut(wired).push(made);
    }
    if !unknown.is_empty() {
        log::warn!("furni of {} unknown kinds are not in the preset", unknown.len());
    }
    preset
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_wired_remembers_of_its_furni_is_read() {
        let found = remembered(4, "70,1,2,5,6,150;71,N,N,N,N,N;72,0,4,1,2");
        let of = |index: usize| found[index].1.clone();
        assert_eq!(
            of(0),
            Binding {
                furni_id: 70,
                wired_id: 4,
                location: Some(Tile { x: 5, y: 6 }),
                rotation: Some(2),
                altitude: Some(150),
                state: Some("1".into())
            }
        );
        assert_eq!(of(1), Binding { furni_id: 71, wired_id: 4, ..Binding::default() });
        assert_eq!((of(2).altitude, of(2).rotation, found.len()), (None, Some(4), 3));
    }
}

use std::collections::VecDeque;

use ahash::AHashMap;
use proto::messages::{BuilderPlacement, BuilderSpot, BuildersClubPlaceRoomItem, SetObjectData};

use super::super::format::PresetFurni;
use super::super::look::Place;
use super::super::stock::{Supply, supply};
use super::super::texts::fill;
use super::builder::{Builder, is_stackable};

const AFTER_LENT_MS: f64 = 230.0;
const AFTER_OWNED_MS: f64 = 150.0;
const AFTER_DATA_MS: f64 = 100.0;
const LAST_ONES_MS: f64 = 4_000.0;
const FULL_MS: f64 = 1_500.0;
const MOST_REFUSED: usize = 20;
const ANY_PAGE: i32 = -1;
const RECOLORABLE: &str = "recolorable";
const TRIGGER: &str = "wf_trg_";

type Expected = AHashMap<(i32, i32, i32), VecDeque<i32>>;

impl Builder {
    fn meet(&mut self, expected: &mut Expected) {
        let log = &self.order.texts.log;
        for added in self.hand.heard(|heard| std::mem::take(&mut heard.added)) {
            let waiting = expected.get_mut(&(added.at.0, added.at.1, added.type_id));
            if let Some(preset_id) = waiting.and_then(VecDeque::pop_front) {
                self.real.insert(preset_id, added.id);
                self.refused = 0;
                self.hand
                    .note(format!("  {}", fill(log.arrived, &[("name", &self.title(self.order.kinds.class(added.type_id), added.id))])));
            }
        }
        for refusal in self.hand.heard(|heard| std::mem::take(&mut heard.refusals)) {
            self.hand.warn(fill(log.refusal, &[("why", &refusal)]));
            self.refused += 1;
        }
        for notice in self.hand.heard(|heard| std::mem::take(&mut heard.notices)) {
            self.hand.note(fill(log.notice, &[("what", &notice)]));
        }
        self.counts.is_full = self.hand.heard(|heard| heard.is_full);
    }

    fn takes_no_more(&self) -> bool {
        self.counts.is_full || self.counts.is_refused
    }

    async fn drop_one(&mut self, furni: &PresetFurni, place: Place, expected: &mut Expected) -> Result<(), String> {
        let texts = self.order.texts;
        let kind = self.kind(&furni.class_name).map(|kind| (kind.type_id, kind.offer, kind.name.clone()));
        let found = kind.as_ref().and_then(|&(type_id, offer, _)| supply(self.order.source, offer, self.order.shelf.get_mut(&type_id)));
        let (Some((type_id, ..)), Some(found)) = (&kind, found) else {
            let name = kind.as_ref().map_or(furni.class_name.as_str(), |(.., name)| name);
            self.hand.warn(fill(texts.log.none_left, &[("name", &name)]));
            return if self.order.skips_missing { Ok(()) } else { Err(fill(texts.jobs.none_left, &[("name", &name)])) };
        };
        let drops = if matches!(found, Supply::Item(_)) { texts.log.drops_owned } else { texts.log.drops_lent };
        let name = kind.as_ref().map_or("", |(.., name)| name);
        self.hand.note(fill(drops, &[("x", &place.x), ("y", &place.y), ("name", &name)]));
        let pause = self.order.pace.placing_ms.map(f64::from);
        expected.entry((place.x, place.y, *type_id)).or_default().push_back(furni.id);
        match found {
            Supply::Item(item) => {
                self.hand.send("PlaceObject", |w| {
                    w.str(&format!("{item} {} {} {}", place.x, place.y, place.direction));
                });
                self.hand.sleep(pause.unwrap_or(AFTER_OWNED_MS)).await;
            }
            Supply::Offer(offer_id) => {
                let extra = self.order.preset.colour_of(furni.id).filter(|_| furni.class_name.contains(RECOLORABLE));
                let spot = BuilderSpot::Floor { x: place.x, y: place.y, direction: place.direction };
                let placement = BuilderPlacement { page_id: ANY_PAGE, offer_id, extra: extra.unwrap_or_default(), spot };
                self.hand.post(&BuildersClubPlaceRoomItem { placement, confirmed: true });
                self.hand.sleep(pause.unwrap_or(AFTER_LENT_MS)).await;
            }
        }
        self.meet(expected);
        Ok(())
    }

    pub(super) async fn place_all(&mut self) -> Result<(), String> {
        let (texts, log) = (&self.order.texts.jobs, &self.order.texts.log);
        let preset = self.order.preset.clone();
        let mut expected = Expected::default();
        let (loose, fixed): (Vec<_>, Vec<_>) = preset.furni.iter().partition(|furni| is_stackable(&furni.class_name));
        let count = preset.furni.len();
        self.hand.note(format!("== {}", fill(log.placing, &[("count", &count), ("fixed", &fixed.len())])));
        for (index, furni) in fixed.iter().enumerate() {
            if self.takes_no_more() {
                break;
            }
            self.hand.say(fill(texts.placing, &[("count", &(index + 1)), ("all", &count)]));
            self.drop_one(furni, self.target(furni), &mut expected).await?;
        }
        let (x, y) = self.yard.pile;
        self.put_tile(0, Place { x, y, direction: 0 }).await;
        self.refused = 0;
        for (index, furni) in loose.iter().enumerate() {
            if self.takes_no_more() {
                break;
            }
            self.hand.say(fill(texts.placing, &[("count", &(fixed.len() + index + 1)), ("all", &count)]));
            let (x, y) = if furni.class_name.starts_with(TRIGGER) { self.yard.triggers } else { self.yard.pile };
            self.drop_one(furni, Place { x, y, direction: 0 }, &mut expected).await?;
            self.counts.is_refused = self.refused >= MOST_REFUSED;
        }
        let end = self.hand.now() + if self.takes_no_more() { FULL_MS } else { LAST_ONES_MS };
        while expected.values().any(|waiting| !waiting.is_empty()) && self.hand.now() < end {
            self.hand.hear(end - self.hand.now(), |heard| (!heard.added.is_empty()).then_some(())).await;
            self.meet(&mut expected);
        }
        self.hand.note(fill(log.placed, &[("count", &self.real.len()), ("all", &count)]));
        if self.takes_no_more() {
            let is_full = self.counts.is_full;
            self.hand.warn(if is_full { log.full } else { log.keeps_refusing });
            if !self.order.skips_missing {
                let stopped = if is_full { texts.stopped_full } else { texts.stopped_refused };
                return Err(fill(stopped, &[("count", &self.real.len()), ("all", &count)]));
            }
        }
        let lost: usize = expected.values().map(VecDeque::len).sum();
        if lost > 0 {
            self.hand.warn(fill(log.lost, &[("count", &lost)]));
        }
        if lost > 0 && !self.order.skips_missing {
            return Err(fill(texts.not_placed, &[("count", &lost)]));
        }
        self.refresh().await;
        Ok(())
    }

    pub(super) async fn dress_backgrounds(&self) {
        for ads in &self.order.preset.ads_backgrounds {
            let Some(&furni_id) = self.real.get(&ads.furni_id) else { continue };
            self.hand.say(self.order.texts.jobs.backgrounds);
            self.hand.note(fill(self.order.texts.log.background, &[("id", &furni_id)]));
            let values = [("imageUrl", &ads.image_url), ("offsetX", &ads.offset_x), ("offsetY", &ads.offset_y), ("offsetZ", &ads.offset_z)];
            let values = values.map(|(key, value)| (key.to_owned(), value.clone())).to_vec();
            self.hand.post(&SetObjectData { furni_id, values });
            self.hand.sleep(AFTER_DATA_MS.max(self.order.pace.moving_ms.into())).await;
        }
    }
}

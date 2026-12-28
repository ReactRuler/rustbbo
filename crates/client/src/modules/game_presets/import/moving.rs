use proto::messages::VARIABLE_ACTION_SET_VALUE;

use super::super::format::PresetFurni;
use super::super::look::{Place, Spot};
use super::super::texts::fill;
use super::builder::{Builder, is_stackable};

const AFTER_STATE_MS: f64 = 60.0;
const SETTLING_MS: f64 = 700.0;
const TURN_MS: f64 = 1_000.0;
const MOST_TURNS: usize = 20;
const TARGET_FURNI: i32 = 0;
const STATE_VARIABLE: &str = "-110";
const HEIGHT_SLACK: f64 = 0.02;
const TRIGGER: &str = "wf_trg_";

fn wanted_state(state: Option<&str>) -> Option<i32> {
    state?.trim().parse().ok()
}

impl Builder {
    pub(super) async fn set_state(&mut self, id: i32, state: Option<&str>) {
        let Some(state) = wanted_state(state) else { return };
        let known = self.states.get(&id).copied().or_else(|| self.spot(id)?.state);
        if known == Some(state) {
            return;
        }
        if self.order.may_wire {
            self.hand.send("WiredSetObjectVariableValue", |w| {
                w.int(TARGET_FURNI).int(id).str(STATE_VARIABLE).int(state).int(VARIABLE_ACTION_SET_VALUE);
            });
            self.states.insert(id, state);
            self.hand.sleep(self.order.pace.moving_ms.into()).await;
        } else if known.is_some() {
            self.turn_by_hand(id, state).await;
        }
    }

    async fn turn_by_hand(&mut self, id: i32, state: i32) {
        let (x, y) = self.yard.aside;
        self.put(id, Place { x, y, direction: 0 }).await;
        for _ in 0..MOST_TURNS {
            self.refresh().await;
            let before = self.spot(id).and_then(|spot| spot.state);
            if before.is_none() || before == Some(state) {
                break;
            }
            self.hand.send("UseFurniture", |w| {
                w.int(id).int(0);
            });
            self.hand.sleep(self.order.pace.moving_ms.into()).await;
            let end = self.hand.now() + TURN_MS;
            while self.hand.now() < end && self.spot(id).and_then(|spot| spot.state) == before {
                self.hand.sleep(AFTER_STATE_MS).await;
                self.refresh().await;
            }
            if self.spot(id).and_then(|spot| spot.state) == before {
                break;
            }
        }
    }

    fn is_told(&self, place: Place, height: f64, state: Option<&str>) -> String {
        fill(
            self.order.texts.log.place,
            &[
                ("x", &place.x),
                ("y", &place.y),
                ("height", &format!("{height:.2}")),
                ("direction", &place.direction),
                ("state", &state.unwrap_or("-")),
            ],
        )
    }

    fn is_said(&self, furni: &PresetFurni) -> String {
        let place = self.target(furni);
        self.is_told(place, f64::from(self.altitude(furni.location.z)) / 100.0, furni.state.as_deref())
    }

    async fn settle(&mut self, id: i32, furni: &PresetFurni) {
        self.hand.note(fill(self.order.texts.log.moves, &[("place", &self.is_said(furni)), ("name", &self.title(&furni.class_name, id))]));
        self.set_state(id, furni.state.as_deref()).await;
        self.put_stacked(id, self.target(furni), Some(self.altitude(furni.location.z))).await;
    }

    fn warn_of(&self, id: i32, furni: &PresetFurni) {
        let Some(Spot { place, z, state, .. }) = self.spot(id) else { return };
        let state = state.map(|state| state.to_string());
        self.hand.warn(fill(
            self.order.texts.log.misplaced,
            &[
                ("place", &self.is_told(place, z, state.as_deref())),
                ("wanted", &self.is_said(furni)),
                ("name", &self.title(&furni.class_name, id)),
            ],
        ));
    }

    fn is_at_home(&self, furni: &PresetFurni, spot: Spot) -> bool {
        spot.place == self.target(furni)
    }

    fn is_wrong(&self, furni: &PresetFurni, spot: Spot) -> bool {
        let height = f64::from(self.altitude(furni.location.z)) / 100.0;
        let has_other_state =
            self.order.may_wire && wanted_state(furni.state.as_deref()).is_some_and(|state| spot.state.is_some_and(|shown| shown != state));
        !self.is_at_home(furni, spot) || (spot.z - height).abs() > HEIGHT_SLACK || has_other_state
    }

    pub(super) async fn move_all(&mut self) {
        let (texts, log) = (&self.order.texts.jobs, &self.order.texts.log);
        let preset = self.order.preset.clone();
        let (triggers, others): (Vec<_>, Vec<_>) =
            preset.furni.iter().filter(|furni| is_stackable(&furni.class_name)).partition(|furni| furni.class_name.starts_with(TRIGGER));
        let real = &self.real;
        let known: Vec<(i32, &PresetFurni)> =
            others.into_iter().chain(triggers).filter_map(|furni| Some((*real.get(&furni.id)?, furni))).collect();
        self.refresh().await;
        self.hand.note(format!("== {}", fill(log.moving, &[("count", &known.len())])));
        for (index, (id, furni)) in known.iter().enumerate() {
            self.hand.say(fill(texts.moving, &[("count", &(index + 1)), ("all", &known.len())]));
            self.settle(*id, furni).await;
        }
        for check in 1..=self.order.checks {
            self.hand.sleep(SETTLING_MS).await;
            self.refresh().await;
            let wrong: Vec<_> =
                known.iter().filter(|(id, furni)| self.spot(*id).is_some_and(|spot| self.is_wrong(furni, spot))).copied().collect();
            self.hand.note(format!("== {}", fill(log.check, &[("number", &check), ("count", &wrong.len())])));
            for (id, furni) in &wrong {
                self.warn_of(*id, furni);
            }
            if wrong.is_empty() {
                break;
            }
            self.forget_orders();
            for (index, (id, furni)) in wrong.iter().enumerate() {
                self.hand.say(fill(texts.checking, &[("count", &(index + 1)), ("all", &wrong.len())]));
                self.settle(*id, furni).await;
            }
        }
        self.return_tiles().await;
        self.hand.sleep(SETTLING_MS).await;
        self.refresh().await;
        let is_elsewhere = |(id, furni): &&(i32, &PresetFurni)| self.spot(*id).is_some_and(|spot| !self.is_at_home(furni, spot));
        let elsewhere: Vec<_> = known.iter().filter(is_elsewhere).collect();
        for (id, furni) in &elsewhere {
            self.warn_of(*id, furni);
        }
        self.counts.misplaced = elsewhere.len();
    }
}

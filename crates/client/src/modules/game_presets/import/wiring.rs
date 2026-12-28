use ahash::AHashMap;
use proto::messages::{UpdateExtra, WiredKind, WiredUpdate};

use super::super::format::{Binding, WiredBox};
use super::super::look::Place;
use super::super::script::{Named, Saved};
use super::super::texts::fill;
use super::builder::{Builder, is_stackable};

const PATIENCE_MS: f64 = 5_000.0;
const ATTEMPTS: usize = 3;
const MOST_SILENT: usize = 3;
const NO_VARIABLE: &str = "0";
const FIXED_SIGNS: [char; 2] = ['-', '~'];
const ORDER: [WiredKind; 7] = [
    WiredKind::Variable,
    WiredKind::Condition,
    WiredKind::Action,
    WiredKind::Trigger,
    WiredKind::Addon,
    WiredKind::Selector,
    WiredKind::Addon,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Answer {
    Saved,
    Refused,
    Silence,
}

#[derive(Default)]
struct Variables {
    real: AHashMap<String, String>,
}

fn is_fixed(id: &str) -> bool {
    id == NO_VARIABLE || id.starts_with(FIXED_SIGNS)
}

impl Variables {
    fn learn(&mut self, known: &std::collections::BTreeMap<String, String>, found: &[Named]) {
        for (name, id) in known {
            if let Some(variable) = found.iter().rev().find(|variable| variable.name == *name) {
                self.real.insert(id.clone(), variable.id.clone());
            }
        }
    }

    fn lacks(&self, id: &str) -> bool {
        !is_fixed(id) && !self.real.contains_key(id)
    }

    fn real(&self, id: &str) -> String {
        if is_fixed(id) { id.to_owned() } else { self.real.get(id).cloned().unwrap_or_else(|| id.to_owned()) }
    }
}

fn is_reference(kind: WiredKind, wired: &WiredBox) -> bool {
    kind == WiredKind::Variable && wired.variable_ids.len() == 1
}

fn extra(kind: WiredKind, wired: &WiredBox) -> UpdateExtra {
    match kind {
        WiredKind::Action => UpdateExtra::Delay(wired.delay.unwrap_or_default()),
        WiredKind::Condition => UpdateExtra::Quantifier(wired.quantifier.unwrap_or_default()),
        WiredKind::Selector => {
            UpdateExtra::Selector { filter: wired.filter.unwrap_or_default(), invert: wired.inverse.unwrap_or_default() }
        }
        WiredKind::Trigger | WiredKind::Addon | WiredKind::Variable => UpdateExtra::None,
    }
}

impl Builder {
    fn update(&self, kind: WiredKind, wired: &WiredBox, id: i32, variables: &Variables) -> WiredUpdate {
        let furni = |ids: &[i32]| ids.iter().filter_map(|id| self.real.get(id).copied()).collect();
        let variable_ids = if is_reference(kind, wired) {
            wired.variable_ids.clone()
        } else {
            wired.variable_ids.iter().map(|id| variables.real(id)).collect()
        };
        WiredUpdate {
            id,
            int_params: wired.options.clone(),
            variable_ids,
            string_param: wired.config.clone(),
            stuff_ids: furni(&wired.items),
            stuff_ids2: furni(&wired.second_items),
            extra: extra(kind, wired),
            furni_sources: wired.furni_sources.clone(),
            user_sources: wired.user_sources.clone(),
        }
    }

    async fn learn_variables(&self, variables: &mut Variables) {
        let (known, log) = (&self.order.preset.wired.variables_map, &self.order.texts.log);
        if let Some(found) = self.hand.ask_variables(PATIENCE_MS).await {
            variables.learn(known, &found);
            self.hand.note(fill(log.variables, &[("count", &variables.real.len()), ("all", &known.len())]));
        } else {
            self.hand.warn(log.no_variables);
        }
    }

    async fn pose(&mut self, bindings: &[Binding]) -> Vec<(i32, Place, bool)> {
        let mut back = Vec::new();
        self.refresh().await;
        for binding in bindings {
            let Some(&id) = self.real.get(&binding.furni_id) else { continue };
            self.set_state(id, binding.state.as_deref()).await;
            let is_moved = binding.location.is_some() || binding.rotation.is_some() || binding.altitude.is_some();
            let Some(spot) = self.spot(id).filter(|_| is_moved) else { continue };
            let is_stacked = is_stackable(self.order.kinds.class(spot.type_id)) || binding.altitude.is_some();
            let (x, y) =
                binding.location.map_or((spot.place.x, spot.place.y), |tile| (tile.x + self.order.root.0, tile.y + self.order.root.1));
            let pose = Place { x, y, direction: binding.rotation.unwrap_or(spot.place.direction) };
            if is_stacked {
                self.put_stacked(id, pose, binding.altitude.map(|height| height + self.base * 100)).await;
            } else {
                self.put(id, pose).await;
            }
            back.push((id, spot.place, is_stacked));
        }
        back
    }

    async fn save(&mut self, kind: WiredKind, update: &WiredUpdate, last: &mut AHashMap<WiredKind, f64>) -> Answer {
        for attempt in 1..=ATTEMPTS {
            let pause = f64::from(self.order.pace.wired_ms);
            if let Some(waited) = last.get(&kind).map(|saved| self.hand.now() - saved).filter(|waited| *waited < pause) {
                self.hand.sleep(pause - waited).await;
            }
            self.hand.heard(|heard| heard.saved = None);
            self.hand.send(kind.update_composer(), |w| update.write(w));
            last.insert(kind, self.hand.now());
            match self.hand.hear(PATIENCE_MS, |heard| heard.saved.take()).await {
                Some(Saved::Well) => return Answer::Saved,
                Some(Saved::Refused(reason)) => {
                    self.hand.warn(fill(self.order.texts.log.settings_refused, &[("why", &reason)]));
                    return Answer::Refused;
                }
                None => self.hand.warn(fill(self.order.texts.log.no_answer, &[("count", &attempt), ("all", &ATTEMPTS)])),
            }
        }
        Answer::Silence
    }

    pub(super) async fn set_up_wired(&mut self) {
        let (texts, log) = (&self.order.texts.jobs, &self.order.texts.log);
        let preset = self.order.preset.clone();
        if preset.wired.count() == 0 || !self.order.sets_wired {
            self.hand.note(format!("== {}", log.no_wired));
            return;
        }
        if !self.order.may_wire {
            self.counts.skips_wired = true;
            self.hand.warn(texts.cannot_wire);
            return;
        }
        let boxes = |kind: WiredKind| preset.wired.of(kind).iter().filter(|wired| self.real.contains_key(&wired.wired_id)).cloned();
        let steps: Vec<(WiredKind, WiredBox)> = ORDER.iter().flat_map(|&kind| boxes(kind).map(move |wired| (kind, wired))).collect();
        let addons = boxes(WiredKind::Addon).count();
        self.counts.wired = steps.len() - addons;
        self.hand.note(format!("== {}", fill(log.setting_up, &[("count", &self.counts.wired)])));
        let mut variables = Variables::default();
        let mut last = AHashMap::new();
        let mut unsaved = std::collections::BTreeSet::new();
        let mut silent = 0;
        for (index, (kind, wired)) in steps.iter().enumerate() {
            self.hand.say(fill(texts.setting_up, &[("count", &(index + 1)), ("all", &steps.len())]));
            let bindings: Vec<_> = preset.bindings.iter().filter(|binding| binding.wired_id == wired.wired_id).cloned().collect();
            let class = self.spot(self.real[&wired.wired_id]).map_or("wired", |spot| self.order.kinds.class(spot.type_id));
            let title = self.title(class, self.real[&wired.wired_id]);
            self.hand
                .note(fill(log.wired, &[("index", &(index + 1)), ("all", &steps.len()), ("count", &wired.items.len()), ("name", &title)]));
            if !bindings.is_empty() {
                self.hand.note(format!("  {}", fill(log.posed, &[("count", &bindings.len())])));
            }
            let back = if bindings.is_empty() { Vec::new() } else { self.pose(&bindings).await };
            if !is_reference(*kind, wired) && wired.variable_ids.iter().any(|id| variables.lacks(id)) {
                self.learn_variables(&mut variables).await;
            }
            let update = self.update(*kind, wired, self.real[&wired.wired_id], &variables);
            let answer = self.save(*kind, &update, &mut last).await;
            if answer == Answer::Saved {
                self.hand.note(format!("  {}", log.saved));
                unsaved.remove(&wired.wired_id);
            } else {
                unsaved.insert(wired.wired_id);
            }
            silent = if answer == Answer::Silence { silent + 1 } else { 0 };
            for (id, place, is_stacked) in back {
                if is_stacked {
                    self.put_stacked(id, place, None).await;
                } else {
                    self.put(id, place).await;
                }
            }
            if silent == MOST_SILENT {
                self.hand.warn(log.silent);
                unsaved.extend(steps.iter().skip(index).map(|(_, wired)| wired.wired_id));
                break;
            }
            let is_last_variable = *kind == WiredKind::Variable && steps.get(index + 1).is_none_or(|(next, _)| *next != *kind);
            if is_last_variable {
                self.learn_variables(&mut variables).await;
            }
        }
        self.counts.unsaved = unsaved.len();
    }
}

use std::time::Duration;

use super::Additions;

const SECOND: f64 = 1.0;
const PRESETS_MODULE: &str = "game_presets";

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Effort {
    since: f64,
    now: Duration,
    pub last_second: Duration,
    pub longest: Duration,
}

impl Effort {
    pub fn add(&mut self, now: f64, took: Duration) {
        if now - self.since >= SECOND {
            (self.since, self.last_second, self.now) = (now, self.now, Duration::ZERO);
        }
        self.now += took;
        self.longest = self.longest.max(took);
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BuiltIn {
    pub name: &'static str,
    pub is_on: bool,
    pub effort: Effort,
}

impl Additions {
    pub fn count_frame(&mut self, now: f64, costs: impl Iterator<Item = (&'static str, f32)>) {
        for (_, millis) in costs.filter(|(module, _)| *module == PRESETS_MODULE) {
            let took = Duration::from_secs_f32(millis.max(0.0) / 1000.0);
            self.presets_effort.add(now, took + std::mem::take(&mut self.presets_elsewhere));
        }
    }

    pub fn built_in(&self) -> [BuiltIn; 1] {
        [BuiltIn { name: "Presets", is_on: !self.is_without_presets, effort: self.presets_effort }]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_comes_with_the_client_is_counted_by_frames() {
        let mut additions = Additions { presets_elsewhere: Duration::from_millis(3), ..Additions::default() };
        for (now, millis) in [(1.0, 2.0), (1.5, 6.0), (2.0, 1.0)] {
            additions.count_frame(now, [("game_presets", millis), ("game_room", 50.0)].into_iter());
        }
        let [presets] = additions.built_in();
        assert_eq!((presets.effort.last_second, presets.effort.longest), (Duration::from_millis(11), Duration::from_millis(6)));
        assert!(presets.is_on);
    }
}

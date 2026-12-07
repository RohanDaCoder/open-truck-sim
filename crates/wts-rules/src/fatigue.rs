//! Fatigue and sleep. The limits are `economy_data.sii`'s `maximum_driving_time` (game minutes the
//! driver may drive) and `sleeping_time` (game minutes the mandatory sleep lasts). When driving
//! counts, the warning steps and how much sleep recovers are placeholders (Q8 to Q10).

use crate::defs::RulesDefs;
use crate::events::RulesEvent;
use crate::input::RulesInput;
use crate::placeholder;

#[derive(Clone, Debug, PartialEq)]
pub struct Fatigue {
    /// Game minutes driven since the last sleep.
    pub driven_min: f32,
    pub max_min: f32,
    /// Game minutes of sleep left; 0 when awake.
    pub sleep_left_min: f32,
    slept_min: f32,
    warned: u32,
    break_fined: bool,
}

impl Fatigue {
    pub fn new(d: &RulesDefs) -> Self {
        Fatigue { driven_min: 0.0, max_min: d.economy.maximum_driving_time, sleep_left_min: 0.0, slept_min: 0.0, warned: 0, break_fined: false }
    }

    pub fn minutes_until_break(&self) -> f32 {
        (self.max_min - self.driven_min).max(0.0)
    }

    pub fn sleeping(&self) -> bool {
        self.sleep_left_min > 0.0
    }

    /// Begin the mandatory sleep (at a rest area, stopped).
    pub fn start_sleep(&mut self, d: &RulesDefs, events: &mut Vec<RulesEvent>) {
        if self.sleeping() {
            return;
        }
        self.sleep_left_min = d.economy.sleeping_time;
        self.slept_min = 0.0;
        events.push(RulesEvent::SleepStarted);
    }

    /// Game minutes the time skip of a sleep covers.
    pub fn skip_minutes(&self, d: &RulesDefs) -> f32 {
        if self.sleeping() { self.sleep_left_min } else { d.economy.sleeping_time }
    }

    pub fn step(&mut self, _d: &RulesDefs, i: &RulesInput, events: &mut Vec<RulesEvent>) {
        let game_min = i.dt * i.time_scale / 60.0;
        if self.sleeping() {
            let slept = game_min.min(self.sleep_left_min);
            self.sleep_left_min -= slept;
            self.slept_min += slept;
            if self.sleep_left_min <= 0.0 {
                self.sleep_left_min = 0.0;
                self.driven_min *= 1.0 - placeholder::PLACEHOLDER_SLEEP_RECOVERY;
                self.warned = 0;
                self.break_fined = false;
                events.push(RulesEvent::SleepEnded { game_minutes_slept: self.slept_min });
            }
            return;
        }
        if i.engine_running && i.speed_mps.abs() > placeholder::PLACEHOLDER_DRIVING_SPEED_MPS {
            self.driven_min += game_min;
        }
        let left = self.minutes_until_break();
        let steps = placeholder::PLACEHOLDER_FATIGUE_WARN_MINUTES;
        while (self.warned as usize) < steps.len() && left <= steps[self.warned as usize] {
            events.push(RulesEvent::FatigueWarning { minutes_left: left });
            self.warned += 1;
        }
        if self.max_min > 0.0 && left <= 0.0 && !self.break_fined {
            self.break_fined = true;
            events.push(RulesEvent::FatigueWarning { minutes_left: 0.0 });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::defs::fixture::defs;

    fn drive(minutes_per_s: f32) -> RulesInput {
        RulesInput { dt: 1.0, time_scale: minutes_per_s * 60.0, engine_running: true, speed_mps: 20.0, ..Default::default() }
    }

    #[test]
    fn the_limit_and_sleep_length_come_from_the_file() {
        let d = defs();
        let f = Fatigue::new(&d);
        assert_eq!(f.minutes_until_break(), 840.0);
        assert_eq!(f.skip_minutes(&d), 600.0);
    }

    #[test]
    fn driving_counts_game_minutes_and_warns_at_zero() {
        let d = defs();
        let mut f = Fatigue::new(&d);
        let mut ev = Vec::new();
        for _ in 0..13 {
            f.step(&d, &drive(60.0), &mut ev);
        }
        assert_eq!(f.minutes_until_break(), 60.0);
        assert!(ev.is_empty());
        f.step(&d, &drive(60.0), &mut ev);
        assert_eq!(ev, vec![RulesEvent::FatigueWarning { minutes_left: 0.0 }]);
        f.step(&d, &drive(60.0), &mut ev);
        assert_eq!(ev.len(), 1, "one warning only");
    }

    #[test]
    fn standing_or_engine_off_does_not_tire() {
        let d = defs();
        let mut f = Fatigue::new(&d);
        f.step(&d, &RulesInput { dt: 1.0, time_scale: 3600.0, engine_running: true, ..Default::default() }, &mut Vec::new());
        f.step(&d, &RulesInput { dt: 1.0, time_scale: 3600.0, speed_mps: 20.0, ..Default::default() }, &mut Vec::new());
        assert_eq!(f.driven_min, 0.0);
    }

    #[test]
    fn sleep_runs_its_length_then_resets() {
        let d = defs();
        let mut f = Fatigue::new(&d);
        f.driven_min = 800.0;
        let mut ev = Vec::new();
        f.start_sleep(&d, &mut ev);
        assert!(f.sleeping());
        for _ in 0..9 {
            f.step(&d, &RulesInput { dt: 1.0, time_scale: 3600.0, ..Default::default() }, &mut ev);
        }
        assert!(f.sleeping());
        f.step(&d, &RulesInput { dt: 1.0, time_scale: 3600.0, ..Default::default() }, &mut ev);
        assert!(!f.sleeping());
        assert_eq!(f.driven_min, 0.0);
        assert_eq!(ev, vec![RulesEvent::SleepStarted, RulesEvent::SleepEnded { game_minutes_slept: 600.0 }]);
    }
}

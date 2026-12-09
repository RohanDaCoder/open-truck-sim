//! Fatigue, sleep and the break timer, after the behavior spec `rules.md` section 4 (lane C2).
//! Counters are whole game minutes; the limits are `maximum_driving_time` and `sleeping_time`.
//!
//! Not specified: sleep offered without a map trigger, what raises the "resting" test and when `slept`
//! grows (the time-skip offer reads it).

use crate::defs::RulesDefs;
use crate::events::RulesEvent;
use crate::input::RulesInput;

/// What the passing minutes were spent on (spec 4.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activity {
    Sleeping,
    /// Ferry or train.
    Ferry,
    /// Waiting with no driving.
    Waiting,
    /// Normal time, driving.
    Normal,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Fatigue {
    pub fatigue: u32,
    pub slept: u32,
    /// Minutes since the last long rest: the break timer.
    pub drive: u32,
    pub rest: u32,
    max: u32,
    sleep: u32,
    /// Part of a game minute not yet passed.
    carry: f32,
    /// The skipped-break check, taken once per game minute.
    pub break_due: bool,
    warn_s: f32,
    doze_s: f32,
    seed: u64,
}

impl Fatigue {
    pub fn new(d: &RulesDefs) -> Self {
        Fatigue {
            fatigue: 0,
            slept: 0,
            drive: 0,
            rest: 0,
            max: d.economy.maximum_driving_time as u32,
            sleep: d.economy.sleeping_time as u32,
            carry: 0.0,
            break_due: false,
            warn_s: 0.0,
            doze_s: 0.0,
            seed: 0x2545_F491_4F6C_DD1D,
        }
    }

    pub fn minutes_until_break(&self) -> u32 {
        self.max.saturating_sub(self.drive)
    }

    /// What the time-skip screen offers, minutes (spec 4.3).
    pub fn skip_offer_minutes(&self) -> u32 {
        1440u32.saturating_sub(self.slept) / 60 * 60
    }

    /// Passes `m` game minutes (spec 4.1). `resting` is a parked truck or a passed resting test.
    pub fn pass(&mut self, m: u32, activity: Activity, resting: bool) {
        let (max, sleep) = (self.max, self.sleep);
        let recover = |f: u32| {
            let f = f.min(max);
            let off = (u64::from(m) * u64::from(max) / u64::from(sleep.max(1))) as u32;
            if off >= f || m >= f || m >= sleep {
                0
            } else {
                f - off
            }
        };
        match activity {
            Activity::Sleeping => {
                self.fatigue = recover(self.fatigue);
                self.rest += m;
                if self.rest >= sleep {
                    self.drive = 0;
                }
            }
            Activity::Ferry => {
                self.fatigue = recover(self.fatigue);
                if self.rest + m < sleep {
                    self.drive += m;
                } else {
                    self.drive = 0;
                }
                self.rest = 0;
            }
            Activity::Waiting => {
                self.fatigue = self.fatigue.saturating_sub(m);
                self.drive = self.drive.saturating_sub(m);
                if resting {
                    self.rest += m;
                    if self.rest > sleep {
                        self.drive = 0;
                    }
                }
            }
            Activity::Normal => {
                self.fatigue = self.fatigue.saturating_add(m);
                if self.fatigue > 120 {
                    self.slept = 0;
                }
                if resting {
                    self.rest += m;
                    if self.rest > sleep {
                        self.drive = 0;
                    }
                } else {
                    self.drive += m;
                    self.rest = 0;
                }
            }
        }
    }

    /// The sleep option: the whole sleeping time at once. The caller moves the game clock by the
    /// minutes returned.
    pub fn sleep(&mut self, events: &mut Vec<RulesEvent>) -> u32 {
        self.pass(self.sleep, Activity::Sleeping, true);
        self.break_due = false;
        self.warn_s = 0.0;
        self.doze_s = 0.0;
        events.push(RulesEvent::SleepEnded {
            game_minutes_slept: self.sleep,
        });
        self.sleep
    }

    /// Uniform 60 to 90 s.
    fn countdown(&mut self) -> f32 {
        let mut x = self.seed;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.seed = x;
        60.0 + 30.0 * ((x >> 40) as f32 / (1u64 << 24) as f32)
    }

    pub fn step(&mut self, i: &RulesInput, events: &mut Vec<RulesEvent>) {
        let parked = !i.engine_running && i.speed_mps.abs() < 0.1;
        let resting = parked || i.resting;
        self.carry += i.dt * i.time_scale / 60.0;
        let m = self.carry as u32;
        if m > 0 {
            self.carry -= m as f32;
            self.pass(m, Activity::Normal, resting);
            self.break_due =
                i.break_checked_here && !resting && self.max > 0 && self.drive >= self.max;
        }
        // Warnings and dozing (spec 4.2), on real seconds.
        let r = if self.max > 0 {
            self.fatigue as f32 / self.max as f32
        } else {
            0.0
        };
        if r < 0.85 {
            self.warn_s = 0.0;
            self.doze_s = 0.0;
            return;
        }
        self.warn_s -= i.dt;
        if self.warn_s <= 0.0 {
            self.warn_s = self.countdown();
            events.push(RulesEvent::Message(if r <= 1.0 {
                "@@you_are_getting_tired@@"
            } else {
                "@@you_are_tired@@"
            }));
        }
        if r >= 1.2 {
            if self.doze_s <= 0.0 {
                self.doze_s = self.countdown();
            } else {
                self.doze_s -= i.dt;
                if self.doze_s <= 0.0 {
                    events.push(RulesEvent::Message("@@dozing@@"));
                }
            }
        }
    }
}

/// The parking and sleep prompt (spec 4.3): a map trigger with the action `hud_activate`. Parameter 3
/// switches it on for the vehicle classes the trigger lists (`truck bus` or `car`), 0 switches it off.
/// Returns what the prompt becomes, or None when the trigger says nothing about it.
pub fn parking_trigger(parameter: u32, classes: &str, vehicle_class: &str) -> Option<bool> {
    match parameter {
        0 => Some(false),
        3 if classes.split_whitespace().any(|c| c == vehicle_class) => Some(true),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::defs::fixture::defs;

    /// One game minute a frame.
    fn drive() -> RulesInput {
        RulesInput {
            dt: 1.0,
            time_scale: 60.0,
            engine_running: true,
            speed_mps: 20.0,
            ..Default::default()
        }
    }

    #[test]
    fn first_warning_at_714_minutes_then_tired_after_840() {
        let mut f = Fatigue::new(&defs());
        let mut ev = Vec::new();
        for _ in 0..713 {
            f.step(&drive(), &mut ev);
        }
        assert!(ev.is_empty());
        f.step(&drive(), &mut ev);
        assert_eq!(ev, vec![RulesEvent::Message("@@you_are_getting_tired@@")]);
        for _ in 714..1000 {
            f.step(&drive(), &mut ev);
        }
        assert!(ev.contains(&RulesEvent::Message("@@you_are_tired@@")));
        assert!(!ev.contains(&RulesEvent::Message("@@dozing@@")));
        for _ in 0..200 {
            f.step(&drive(), &mut ev);
        }
        assert!(ev.contains(&RulesEvent::Message("@@dozing@@")));
    }

    #[test]
    fn sleep_recovers_1_4_per_minute_and_a_full_sleep_clears_both() {
        let mut f = Fatigue::new(&defs());
        f.fatigue = 800;
        f.drive = 800;
        f.pass(100, Activity::Sleeping, true);
        assert_eq!((f.fatigue, f.drive), (660, 800));
        let mut ev = Vec::new();
        assert_eq!(f.sleep(&mut ev), 600);
        assert_eq!((f.fatigue, f.drive), (0, 0));
        assert_eq!(f.skip_offer_minutes(), 1440);
    }

    #[test]
    fn ferry_and_waiting_follow_their_rules() {
        let mut f = Fatigue::new(&defs());
        f.drive = 300;
        f.pass(60, Activity::Ferry, false);
        assert_eq!(f.drive, 360);
        f.pass(600, Activity::Ferry, false);
        assert_eq!(f.drive, 0);
        f.drive = 100;
        f.fatigue = 100;
        f.pass(30, Activity::Waiting, false);
        assert_eq!((f.fatigue, f.drive, f.rest), (70, 70, 0));
    }

    #[test]
    fn a_long_park_resets_the_break_timer() {
        let mut f = Fatigue::new(&defs());
        f.drive = 500;
        let parked = RulesInput {
            dt: 1.0,
            time_scale: 60.0,
            ..Default::default()
        };
        for _ in 0..600 {
            f.step(&parked, &mut Vec::new());
        }
        assert_eq!(f.drive, 500);
        f.step(&parked, &mut Vec::new());
        assert_eq!(f.drive, 0);
    }

    #[test]
    fn the_break_check_needs_the_country_flag() {
        let mut f = Fatigue::new(&defs());
        f.drive = 840;
        f.step(&drive(), &mut Vec::new());
        assert!(!f.break_due);
        f.step(
            &RulesInput {
                break_checked_here: true,
                ..drive()
            },
            &mut Vec::new(),
        );
        assert!(f.break_due);
    }

    #[test]
    fn the_parking_prompt_follows_the_trigger_and_the_vehicle_class() {
        assert_eq!(parking_trigger(3, "truck bus", "truck"), Some(true));
        assert_eq!(parking_trigger(3, "car", "truck"), None);
        assert_eq!(parking_trigger(0, "truck bus", "truck"), Some(false));
    }
}

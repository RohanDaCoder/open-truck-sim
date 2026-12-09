//! Offences and fines, after the behavior spec `rules.md` section 2 (lane C2). Amounts, delays,
//! probabilities and messages come from `police_data.sii`.
//!
//! Raised here (2.4): police speeding, wrong way, crash with a car, no lights, red light, skipped
//! break. Camera, weighing, inspection, border and shoulder offences come in as reports from map
//! triggers. Not raised: illegal trailer (the legality test is not specified) and damaged vehicle
//! (not found in stock).

use crate::defs::RulesDefs;
use crate::events::{MoneyReason, RulesEvent};
use crate::input::{CarContact, RulesInput};

/// Offence ids: the index into every `police_data.sii` array.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OffenceKind {
    CarCrash = 0,
    AvoidMandatoryBreak = 1,
    WrongWay = 2,
    SpeedingCamera = 3,
    NoLights = 4,
    RedLight = 5,
    Speeding = 6,
    SkippedWeighing = 7,
    IllegalTrailer = 8,
    SkippedInspection = 9,
    IllegalBorder = 10,
    HardShoulder = 11,
    DamagedVehicle = 12,
    IllegalTrailerAtScale = 13,
}

pub const COUNT: usize = 14;

pub const KINDS: [OffenceKind; COUNT] = {
    use OffenceKind::*;
    [
        CarCrash,
        AvoidMandatoryBreak,
        WrongWay,
        SpeedingCamera,
        NoLights,
        RedLight,
        Speeding,
        SkippedWeighing,
        IllegalTrailer,
        SkippedInspection,
        IllegalBorder,
        HardShoulder,
        DamagedVehicle,
        IllegalTrailerAtScale,
    ]
};

impl OffenceKind {
    pub fn index(self) -> usize {
        self as usize
    }
    fn is_speeding(self) -> bool {
        matches!(self, OffenceKind::SpeedingCamera | OffenceKind::Speeding)
    }
    /// Events that happen once (spec 2.2): attempted when they start, not every frame they last.
    fn is_one_shot(self) -> bool {
        use OffenceKind::*;
        matches!(
            self,
            CarCrash
                | SpeedingCamera
                | RedLight
                | SkippedWeighing
                | SkippedInspection
                | IllegalBorder
                | HardShoulder
                | IllegalTrailerAtScale
        )
    }
}

/// The fine (spec 2.1).
pub fn fine_amount(
    d: &RulesDefs,
    kind: OffenceKind,
    level: u32,
    police_near: bool,
    overspeed_mps: f32,
) -> i64 {
    let p = &d.police;
    let Some(&base) = p.fine_amounts.get(kind.index()) else {
        return 0;
    };
    let k = (p.fine_factor_base + p.fine_factor_step * level as f32).min(p.fine_factor_limit);
    let police = if police_near {
        p.police_nearby_fine_rate
    } else {
        1.0
    };
    let mut a = f64::from(base) * f64::from(k) * f64::from(police);
    if kind.is_speeding() && p.fine_overspeed_step > 0.0 && overspeed_mps >= p.fine_overspeed_step {
        a *= f64::from(p.fine_overspeed_step_multiplier)
            .powf(f64::from(overspeed_mps / p.fine_overspeed_step))
            .min(f64::from(p.fine_overspeed_multiplier_limit));
    }
    let r = f64::from(p.fine_amount_rounding.max(1.0));
    // The slack keeps binary representation error of the file's decimals (0.2) from adding a step.
    ((a / r - 1e-4).ceil() * r) as i64
}

/// Police speeding threshold (spec 2.4): 10 % or 5 mph over, whichever is more.
pub fn speeding_threshold(limit_mps: f32) -> f32 {
    (1.1 * limit_mps).max(limit_mps + 2.2352)
}

/// How long a crashed-into vehicle stays on the list.
const CRASH_MEMORY_S: f32 = 9.0;

/// Offence state: a timer per offence, report holds, the police cooldown, the crash list and the draw.
#[derive(Clone, Debug)]
pub struct Offences {
    timer_s: [f32; COUNT],
    hold_s: [f32; COUNT],
    police_cooldown_s: f32,
    seed: u64,
    crashed: Vec<(u64, f32)>,
    /// Offences fined: kind and amount.
    pub issued: Vec<(OffenceKind, i64)>,
    /// Last frame's condition, for the one-shot kinds.
    prev: [bool; COUNT],
    /// Set by the caller each frame from the fatigue state: the break check holds.
    pub break_overdue: bool,
}

impl Default for Offences {
    fn default() -> Self {
        Offences {
            timer_s: [0.0; COUNT],
            hold_s: [0.0; COUNT],
            police_cooldown_s: 0.0,
            seed: 0x9E37_79B9_7F4A_7C15,
            crashed: Vec::new(),
            issued: Vec::new(),
            prev: [false; COUNT],
            break_overdue: false,
        }
    }
}

impl Offences {
    /// Uniform in [0, 1) (spec 2.3); the generator is ours.
    fn draw(&mut self) -> f32 {
        let mut x = self.seed;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.seed = x;
        (x >> 40) as f32 / (1u64 << 24) as f32
    }

    /// Whether this contact with a traffic vehicle raises the crash offence (spec 2.4).
    fn crash(&mut self, c: CarContact, truck_speed: f32) -> bool {
        if let Some(e) = self.crashed.iter_mut().find(|e| e.0 == c.vehicle) {
            e.1 = CRASH_MEMORY_S;
            return false;
        }
        self.crashed.push((c.vehicle, CRASH_MEMORY_S));
        truck_speed >= 1.0 && (c.other_speed_mps <= 1.0 || c.truck_toward_mps >= c.other_toward_mps)
    }

    pub fn step(&mut self, d: &RulesDefs, i: &RulesInput, events: &mut Vec<RulesEvent>) {
        if i.autopilot {
            return;
        }
        let speed = i.speed_mps.abs();
        let limit = i.speed_limit_mps;
        let over = if limit > 0.0 { speed - limit } else { 0.0 };
        self.crashed.retain_mut(|e| {
            e.1 -= i.dt;
            e.1 > 0.0
        });
        let mut now = [false; COUNT];
        if let Some(c) = i.car_contact {
            now[OffenceKind::CarCrash.index()] = self.crash(c, speed);
        }
        now[OffenceKind::AvoidMandatoryBreak.index()] = self.break_overdue;
        now[OffenceKind::WrongWay.index()] = i.wrong_way && speed >= 5.555_556;
        now[OffenceKind::NoLights.index()] =
            i.lights_required && speed >= 4.166_667 && !i.low_beams_on;
        now[OffenceKind::RedLight.index()] = i.crossed_red;
        now[OffenceKind::Speeding.index()] = limit > 0.0 && speed >= speeding_threshold(limit);
        for (n, hold) in self.hold_s.iter_mut().enumerate() {
            if *hold > 0.0 {
                *hold -= i.dt;
                now[n] |= *hold > 0.0;
            }
        }
        if let Some(r) = i.reported {
            let n = usize::from(r.offence);
            if n < COUNT {
                self.hold_s[n] = r.hold_s;
                now[n] = true;
            }
        }
        self.police_cooldown_s = (self.police_cooldown_s - i.dt).max(0.0);
        for k in KINDS {
            let n = k.index();
            let was = std::mem::replace(&mut self.prev[n], now[n]);
            // A fresh report is its own event even when the last frame held one of the same id.
            let holds = now[n]
                && (!(k.is_one_shot() && was)
                    || i.reported
                        .is_some_and(|r| usize::from(r.offence) == n && r.hold_s <= 0.0));
            if !holds {
                if self.timer_s[n] > 0.0 {
                    self.timer_s[n] =
                        (self.timer_s[n] - i.dt * d.police.timer_decrease_rate).max(0.0);
                }
                continue;
            }
            self.timer_s[n] += i.dt;
            let delay = d.police.offence_check_delay.get(n).copied().unwrap_or(0.0);
            let police_delay = d
                .police
                .offence_police_check_delay
                .get(n)
                .copied()
                .unwrap_or(0.0);
            let due = self.timer_s[n] >= delay
                || (i.police_near
                    && self.police_cooldown_s <= 0.0
                    && self.timer_s[n] >= police_delay);
            if !due {
                continue;
            }
            self.timer_s[n] = 0.0;
            // The fine attempt (spec 2.3).
            let u = self.draw();
            let p = d.police.offence_probability.get(n).copied().unwrap_or(0.0);
            let police_p = d
                .police
                .offence_police_probability
                .get(n)
                .copied()
                .unwrap_or(0.0);
            if !(u < p || (i.police_near && u < police_p)) {
                continue;
            }
            // The issue step refuses every fine when `g_police` is 0, and wrong way and red light during a
            // special transport job (enforcement.md 9.6).
            if i.fines_off
                || (i.special_transport
                    && matches!(k, OffenceKind::WrongWay | OffenceKind::RedLight))
            {
                continue;
            }
            let amount = fine_amount(d, k, i.player_level, i.police_near, over);
            let message = d.police.offence_message.get(n).cloned().unwrap_or_default();
            self.police_cooldown_s = d.police.police_nearby_offence_timer;
            self.issued.push((k, amount));
            events.push(RulesEvent::Offence {
                kind: k,
                message,
                amount,
            });
            events.push(RulesEvent::Money {
                reason: MoneyReason::Fine(k),
                amount,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::defs::fixture::defs;
    use crate::input::Report;

    /// The fixture with the stock numbers the spec quotes, so its worked and measured examples hold.
    fn spec_defs() -> RulesDefs {
        let mut d = defs();
        d.police.fine_overspeed_step = 2.777778;
        d.police.fine_overspeed_step_multiplier = 1.877;
        d.police.fine_overspeed_multiplier_limit = 12.5;
        d.police.fine_amounts = vec![
            900.0, 500.0, 250.0, 200.0, 250.0, 700.0, 200.0, 700.0, 1500.0, 3000.0,
        ];
        d.police.offence_probability = vec![0.7, 0.3, 0.4, 1.0, 0.3, 0.7, 0.0, 1.0, 0.0, 1.0];
        d
    }

    fn sure(d: &mut RulesDefs) {
        d.police.offence_probability = vec![1.0; COUNT];
    }

    fn run(o: &mut Offences, d: &RulesDefs, i: RulesInput, frames: u32) {
        let mut ev = Vec::new();
        for _ in 0..frames {
            o.step(d, &i, &mut ev);
        }
    }

    #[test]
    fn amounts_match_the_specs_examples() {
        let d = spec_defs();
        assert_eq!(
            fine_amount(&d, OffenceKind::WrongWay, 0, false, 0.0),
            60,
            "50 rounds up to the next 20"
        );
        assert_eq!(
            fine_amount(&d, OffenceKind::SpeedingCamera, 0, false, 15.0 / 3.6),
            120
        );
        assert_eq!(fine_amount(&d, OffenceKind::RedLight, 3, false, 0.0), 320);
        assert_eq!(fine_amount(&d, OffenceKind::RedLight, 10, false, 0.0), 700);
        assert_eq!(
            fine_amount(&d, OffenceKind::RedLight, 0, false, 0.0),
            140,
            "an exact multiple stays"
        );
        assert_eq!(
            fine_amount(&d, OffenceKind::RedLight, 0, true, 0.0),
            280,
            "police near doubles"
        );
    }

    /// Measured in stock at level 6, standing, no police, by console report.
    #[test]
    fn reported_offences_match_the_stock_measurement() {
        let d = spec_defs();
        let mut o = Offences::default();
        let mut ev = Vec::new();
        for id in [3u8, 7, 9, 6] {
            o.step(
                &d,
                &RulesInput {
                    dt: 0.016,
                    player_level: 6,
                    reported: Some(Report {
                        offence: id,
                        hold_s: 0.0,
                    }),
                    ..Default::default()
                },
                &mut ev,
            );
        }
        assert_eq!(
            o.issued,
            vec![
                (OffenceKind::SpeedingCamera, 140),
                (OffenceKind::SkippedWeighing, 480),
                (OffenceKind::SkippedInspection, 2040)
            ]
        );
    }

    #[test]
    fn no_overspeed_multiplier_under_one_step_and_a_cap_above() {
        let d = spec_defs();
        assert_eq!(fine_amount(&d, OffenceKind::Speeding, 0, false, 2.7), 40);
        assert_eq!(
            fine_amount(&d, OffenceKind::Speeding, 0, false, 60.0),
            500,
            "40 * 12.5"
        );
        assert_eq!(fine_amount(&d, OffenceKind::RedLight, 0, false, 60.0), 140);
    }

    #[test]
    fn a_one_shot_attempts_once_per_crossing() {
        let mut d = defs();
        sure(&mut d);
        let mut o = Offences::default();
        let red = RulesInput {
            dt: 0.016,
            crossed_red: true,
            ..Default::default()
        };
        run(&mut o, &d, red, 5);
        assert_eq!(o.issued.len(), 1);
        run(
            &mut o,
            &d,
            RulesInput {
                dt: 0.016,
                ..Default::default()
            },
            1,
        );
        run(&mut o, &d, red, 1);
        assert_eq!(o.issued.len(), 2);
        run(
            &mut o,
            &d,
            RulesInput {
                dt: 0.016,
                ..Default::default()
            },
            1,
        );
        run(
            &mut o,
            &d,
            RulesInput {
                autopilot: true,
                ..red
            },
            1,
        );
        assert_eq!(o.issued.len(), 2);
    }

    #[test]
    fn the_timer_fills_to_the_delay_and_drains_ten_times_slower() {
        let mut d = defs();
        sure(&mut d);
        let night = RulesInput {
            dt: 1.0,
            lights_required: true,
            speed_mps: 10.0,
            ..Default::default()
        };
        let day = RulesInput {
            lights_required: false,
            ..night
        };
        let mut o = Offences::default();
        run(&mut o, &d, night, 69);
        assert!(o.issued.is_empty());
        run(&mut o, &d, day, 1); // 69 s - 0.1 s
        run(&mut o, &d, night, 1);
        assert!(o.issued.is_empty(), "68.9 + 1 is still under 70");
        run(&mut o, &d, night, 1);
        assert_eq!(o.issued.len(), 1);
    }

    #[test]
    fn speed_thresholds_of_the_detections() {
        assert!(
            (speeding_threshold(10.0) - 12.2352).abs() < 1e-4,
            "5 mph over at low limits"
        );
        assert!(
            (speeding_threshold(30.0) - 33.0).abs() < 1e-4,
            "10 % over at high limits"
        );
        let mut d = defs();
        sure(&mut d);
        let slow = RulesInput {
            dt: 100.0,
            lights_required: true,
            wrong_way: true,
            speed_mps: 4.0,
            ..Default::default()
        };
        let mut o = Offences::default();
        run(&mut o, &d, slow, 3);
        assert!(o.issued.is_empty(), "under 15 km/h and 20 km/h");
    }

    #[test]
    fn police_use_the_shorter_delay_and_then_cool_down() {
        let d = defs();
        let cop = RulesInput {
            dt: 1.0,
            speed_mps: 30.0,
            speed_limit_mps: 25.0,
            police_near: true,
            ..Default::default()
        };
        let mut o = Offences::default();
        let mut ev = Vec::new();
        let mut first = None;
        for t in 1..=200 {
            let before = o.issued.len();
            o.step(&d, &cop, &mut ev);
            if o.issued.len() > before {
                if let Some(f) = first {
                    assert!(t - f >= 25, "second fine {} s after the first", t - f);
                    break;
                }
                first = Some(t);
                assert!(t % 3 == 0);
            }
        }
        assert!(first.is_some());
    }

    #[test]
    fn the_fines_setting_and_special_transport_refuse_fines() {
        let mut d = spec_defs();
        sure(&mut d);
        let red = RulesInput {
            dt: 0.016,
            crossed_red: true,
            ..Default::default()
        };
        let (mut a, mut b, mut c) = (
            Offences::default(),
            Offences::default(),
            Offences::default(),
        );
        run(
            &mut a,
            &d,
            RulesInput {
                fines_off: true,
                ..red
            },
            5,
        );
        run(
            &mut b,
            &d,
            RulesInput {
                special_transport: true,
                ..red
            },
            5,
        );
        run(&mut c, &d, red, 5);
        assert!(a.issued.is_empty() && b.issued.is_empty() && !c.issued.is_empty());
    }

    #[test]
    fn speeding_without_police_is_never_fined() {
        let d = defs();
        let mut o = Offences::default();
        run(
            &mut o,
            &d,
            RulesInput {
                dt: 1.0,
                speed_mps: 40.0,
                speed_limit_mps: 25.0,
                ..Default::default()
            },
            1000,
        );
        assert!(o.issued.is_empty());
    }

    #[test]
    fn crash_faults_the_faster_side_and_remembers_the_vehicle() {
        let mut o = Offences::default();
        let c = |vehicle, other: f32, mine: f32, theirs: f32| CarContact {
            vehicle,
            other_speed_mps: other,
            truck_toward_mps: mine,
            other_toward_mps: theirs,
        };
        assert!(o.crash(c(1, 0.0, 3.0, 0.0), 3.0), "a standing car");
        assert!(!o.crash(c(1, 0.0, 3.0, 0.0), 3.0), "same car again");
        assert!(!o.crash(c(2, 20.0, 1.0, 10.0), 3.0), "it drove into us");
        assert!(o.crash(c(3, 5.0, 8.0, 2.0), 8.0), "we drove into it");
        assert!(!o.crash(c(4, 0.0, 0.5, 0.0), 0.5), "truck under 1 m/s");
    }
}

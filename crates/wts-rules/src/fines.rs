//! Offences and fines, after the behavior spec `rules.md` section 2 (lane C2). Amounts, delays,
//! probabilities and messages come from `police_data.sii`.
//!
//! What raises each condition is not specified yet (spec 2.4): speeding is "faster than the limit,
//! no tolerance" and a red light is the simulation's crossing flag; both are placeholders. Offence
//! ids 7 to 13 (weighing, trailer, inspection, border, shoulder, damaged vehicle) are not raised.

use crate::defs::RulesDefs;
use crate::events::{MoneyReason, RulesEvent};
use crate::input::RulesInput;
use crate::placeholder;

/// Index of the offence in the `police_data.sii` arrays.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OffenceKind {
    CarCrash = 0,
    AvoidMandatoryBreak = 1,
    WrongWay = 2,
    SpeedingCamera = 3,
    NoLights = 4,
    RedLight = 5,
    Speeding = 6,
}

pub const KINDS: [OffenceKind; 7] = [OffenceKind::CarCrash, OffenceKind::AvoidMandatoryBreak, OffenceKind::WrongWay, OffenceKind::SpeedingCamera, OffenceKind::NoLights, OffenceKind::RedLight, OffenceKind::Speeding];

impl OffenceKind {
    pub fn index(self) -> usize {
        self as usize
    }
    fn is_speeding(self) -> bool {
        matches!(self, OffenceKind::SpeedingCamera | OffenceKind::Speeding)
    }
    /// Events that happen once (spec 2.2): raised on the frame they happen, not while they last.
    fn is_one_shot(self) -> bool {
        matches!(self, OffenceKind::CarCrash | OffenceKind::SpeedingCamera | OffenceKind::RedLight)
    }
}

/// The fine (spec 2.1).
pub fn fine_amount(d: &RulesDefs, kind: OffenceKind, level: u32, police_near: bool, overspeed_mps: f32) -> i64 {
    let p = &d.police;
    let Some(&base) = p.fine_amounts.get(kind.index()) else { return 0 };
    let k = (p.fine_factor_base + p.fine_factor_step * level as f32).min(p.fine_factor_limit);
    let police = if police_near { p.police_nearby_fine_rate } else { 1.0 };
    let mut a = f64::from(base) * f64::from(k) * f64::from(police);
    if kind.is_speeding() && p.fine_overspeed_step > 0.0 && overspeed_mps >= p.fine_overspeed_step {
        a *= f64::from(p.fine_overspeed_step_multiplier).powf(f64::from(overspeed_mps / p.fine_overspeed_step)).min(f64::from(p.fine_overspeed_multiplier_limit));
    }
    let r = f64::from(p.fine_amount_rounding.max(1.0));
    // The slack keeps binary representation error of the file's decimals (0.2) from adding a step.
    ((a / r - 1e-6).ceil() * r) as i64
}

/// Offence state: a timer per offence, the police cooldown and the random draw.
#[derive(Clone, Debug)]
pub struct Offences {
    timer_s: [f32; 7],
    police_cooldown_s: f32,
    seed: u64,
    /// Offences fined: kind and amount.
    pub issued: Vec<(OffenceKind, i64)>,
    /// Last frame's condition, for the one-shot kinds.
    prev: [bool; 7],
    /// Set by the caller each frame from the fatigue state: the driver is past the limit.
    pub break_overdue: bool,
}

impl Default for Offences {
    fn default() -> Self {
        Offences { timer_s: [0.0; 7], police_cooldown_s: 0.0, seed: 0x9E37_79B9_7F4A_7C15, issued: Vec::new(), prev: [false; 7], break_overdue: false }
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

    pub fn step(&mut self, d: &RulesDefs, i: &RulesInput, events: &mut Vec<RulesEvent>) {
        let over = if i.speed_limit_mps > 0.0 { i.speed_mps.abs() - i.speed_limit_mps } else { 0.0 };
        let now = [
            i.impact_speed_mps > placeholder::PLACEHOLDER_HIT_THRESHOLD_MPS && i.impact_speed_mps > 0.0,
            self.break_overdue,
            i.wrong_way,
            i.camera_passed && over > 0.0,
            i.night && !i.lights_on && i.speed_mps.abs() > placeholder::PLACEHOLDER_DRIVING_SPEED_MPS,
            i.crossed_red,
            over > 0.0,
        ];
        self.police_cooldown_s = (self.police_cooldown_s - i.dt).max(0.0);
        for k in KINDS {
            let n = k.index();
            let was = std::mem::replace(&mut self.prev[n], now[n]);
            let holds = now[n] && !(k.is_one_shot() && was);
            if !holds {
                if self.timer_s[n] > 0.0 {
                    self.timer_s[n] = (self.timer_s[n] - i.dt * d.police.timer_decrease_rate).max(0.0);
                }
                continue;
            }
            self.timer_s[n] += i.dt;
            let delay = d.police.offence_check_delay.get(n).copied().unwrap_or(0.0);
            let police_delay = d.police.offence_police_check_delay.get(n).copied().unwrap_or(0.0);
            let due = self.timer_s[n] >= delay || (i.police_near && self.police_cooldown_s <= 0.0 && self.timer_s[n] >= police_delay);
            if !due {
                continue;
            }
            self.timer_s[n] = 0.0;
            // The fine attempt (spec 2.3).
            let u = self.draw();
            let p = d.police.offence_probability.get(n).copied().unwrap_or(0.0);
            let police_p = d.police.offence_police_probability.get(n).copied().unwrap_or(0.0);
            if !(u < p || (i.police_near && u < police_p)) {
                continue;
            }
            let amount = fine_amount(d, k, i.player_level, i.police_near, over);
            let message = d.police.offence_message.get(n).cloned().unwrap_or_default();
            self.police_cooldown_s = d.police.police_nearby_offence_timer;
            self.issued.push((k, amount));
            events.push(RulesEvent::Offence { kind: k, message, amount });
            events.push(RulesEvent::Money { reason: MoneyReason::Fine(k), amount });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::defs::fixture::defs;

    /// The fixture with the stock overspeed numbers of the spec, so its worked examples hold.
    fn spec_defs() -> RulesDefs {
        let mut d = defs();
        d.police.fine_overspeed_step = 2.777778;
        d.police.fine_overspeed_step_multiplier = 1.877;
        d.police.fine_overspeed_multiplier_limit = 12.5;
        d
    }

    #[test]
    fn amounts_match_the_specs_examples() {
        let d = spec_defs();
        assert_eq!(fine_amount(&d, OffenceKind::WrongWay, 0, false, 0.0), 60, "50 rounds up to the next 20");
        assert_eq!(fine_amount(&d, OffenceKind::SpeedingCamera, 0, false, 15.0 / 3.6), 120);
        // Level 3: factor 0.44; level 10 and up pay the full amount.
        assert_eq!(fine_amount(&d, OffenceKind::RedLight, 3, false, 0.0), 320);
        assert_eq!(fine_amount(&d, OffenceKind::RedLight, 10, false, 0.0), 700);
        assert_eq!(fine_amount(&d, OffenceKind::RedLight, 100, false, 0.0), 700);
        assert_eq!(fine_amount(&d, OffenceKind::RedLight, 0, false, 0.0), 140, "an exact multiple stays");
    }

    #[test]
    fn police_near_doubles_the_amount() {
        let d = spec_defs();
        assert_eq!(fine_amount(&d, OffenceKind::RedLight, 0, true, 0.0), 280);
    }

    #[test]
    fn no_overspeed_multiplier_under_one_step_and_a_cap_above() {
        let d = spec_defs();
        assert_eq!(fine_amount(&d, OffenceKind::Speeding, 0, false, 2.7), 40);
        assert_eq!(fine_amount(&d, OffenceKind::Speeding, 0, false, 60.0), 500, "40 * 12.5");
        assert_eq!(fine_amount(&d, OffenceKind::RedLight, 0, false, 60.0), 140);
    }

    #[test]
    fn an_unlisted_kind_costs_nothing() {
        let mut d = defs();
        d.police.fine_amounts.truncate(2);
        assert_eq!(fine_amount(&d, OffenceKind::RedLight, 0, false, 0.0), 0);
    }

    fn run(o: &mut Offences, d: &RulesDefs, i: RulesInput, frames: u32) {
        let mut ev = Vec::new();
        for _ in 0..frames {
            o.step(d, &i, &mut ev);
        }
    }

    fn sure(d: &mut RulesDefs) {
        d.police.offence_probability = vec![1.0; 7];
    }

    #[test]
    fn a_one_shot_attempts_once_per_crossing() {
        let mut d = defs();
        sure(&mut d);
        let mut o = Offences::default();
        let red = RulesInput { dt: 0.016, crossed_red: true, ..Default::default() };
        run(&mut o, &d, red, 5);
        assert_eq!(o.issued.len(), 1);
        run(&mut o, &d, RulesInput { dt: 0.016, ..Default::default() }, 1);
        run(&mut o, &d, red, 1);
        assert_eq!(o.issued.len(), 2);
    }

    #[test]
    fn the_timer_fills_to_the_delay_and_drains_ten_times_faster() {
        let mut d = defs();
        sure(&mut d);
        let night = RulesInput { dt: 1.0, night: true, speed_mps: 10.0, ..Default::default() };
        let day = RulesInput { dt: 1.0, speed_mps: 10.0, ..Default::default() };
        let mut o = Offences::default();
        run(&mut o, &d, night, 69);
        assert!(o.issued.is_empty());
        run(&mut o, &d, day, 1); // 69 s - 10 s
        run(&mut o, &d, night, 10);
        assert!(o.issued.is_empty(), "59 + 10 is still under 70");
        run(&mut o, &d, night, 1);
        assert_eq!(o.issued.len(), 1);
    }

    #[test]
    fn police_use_the_shorter_delay_and_then_cool_down() {
        let d = defs();
        let cop = RulesInput { dt: 1.0, speed_mps: 30.0, speed_limit_mps: 25.0, police_near: true, ..Default::default() };
        let mut o = Offences::default();
        // Police delay 3 s, probability 0.9: some attempt within a few tries, then 25 s of quiet.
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
    fn speeding_without_police_is_never_fined() {
        let d = defs();
        let mut o = Offences::default();
        run(&mut o, &d, RulesInput { dt: 1.0, speed_mps: 40.0, speed_limit_mps: 25.0, ..Default::default() }, 1000);
        assert!(o.issued.is_empty());
    }

    #[test]
    fn camera_fines_only_over_the_limit() {
        let d = spec_defs();
        let mut o = Offences::default();
        let mut ev = Vec::new();
        o.step(&d, &RulesInput { dt: 0.016, camera_passed: true, speed_mps: 20.0, speed_limit_mps: 25.0, ..Default::default() }, &mut ev);
        assert!(o.issued.is_empty());
        o.step(&d, &RulesInput { dt: 0.016, ..Default::default() }, &mut ev);
        o.step(&d, &RulesInput { dt: 0.016, camera_passed: true, speed_mps: 25.0 + 15.0 / 3.6, speed_limit_mps: 25.0, ..Default::default() }, &mut ev);
        assert_eq!(o.issued, vec![(OffenceKind::SpeedingCamera, 120)]);
    }
}

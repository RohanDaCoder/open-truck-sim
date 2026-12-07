//! Damage: hits, the split to parts and wear per km. The coefficients and ratios are
//! `damage_data.sii`; the hit scalar's weight modifier is a placeholder (Q4).

use crate::defs::RulesDefs;
use crate::events::RulesEvent;
use crate::input::{ImpactZone, RulesInput};
use crate::placeholder;

pub const TRUCK_PARTS: [&str; 5] = ["cabin", "chassis", "engine", "transmission", "wheels"];
pub const TRAILER_PARTS: [&str; 3] = ["body", "chassis", "wheels"];

/// Damage fractions, 0 (new) to 1 (destroyed). `*_unfixable` is the part a repair does not remove.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DamageState {
    pub truck: [f32; 5],
    pub truck_unfixable: [f32; 5],
    pub trailer: [f32; 3],
    pub trailer_unfixable: [f32; 3],
    pub cargo: f32,
}

impl DamageState {
    /// The damage the truck's worst part shows (what the dash bar draws is the HUD lane's call).
    pub fn truck_total(&self) -> f32 {
        (0..5).map(|n| self.truck[n] + self.truck_unfixable[n]).fold(0.0, f32::max).min(1.0)
    }
    pub fn trailer_total(&self) -> f32 {
        (0..3).map(|n| self.trailer[n] + self.trailer_unfixable[n]).fold(0.0, f32::max).min(1.0)
    }

    /// The scalar one hit adds before the split: `coef * speed^2` (the file's comment), times the
    /// zone factor for a side or roof hit, times the weight modifier (placeholder).
    pub fn hit_scalar(d: &RulesDefs, coef: f32, speed_mps: f32, zone: ImpactZone) -> f32 {
        let zone_factor = match zone {
            ImpactZone::Side => d.damage.side_damage_factor,
            ImpactZone::Roof => d.damage.roof_damage_factor,
            _ => 1.0,
        };
        coef * speed_mps * speed_mps * zone_factor * placeholder::PLACEHOLDER_HIT_WEIGHT_MODIFIER
    }

    pub fn step(&mut self, d: &RulesDefs, i: &RulesInput, events: &mut Vec<RulesEvent>) {
        let m = &d.damage;
        // Wear per km of drive.
        let km = i.speed_mps.abs() * i.dt / 1000.0;
        if km > 0.0 {
            for n in 0..5 {
                self.truck[n] += m.truck_wear[n] * km;
                self.truck_unfixable[n] += m.truck_wear_unfixable[n] * km;
            }
            if i.trailer_attached {
                for n in 0..3 {
                    self.trailer[n] += m.trailer_wear[n] * km;
                    self.trailer_unfixable[n] += m.trailer_wear_unfixable[n] * km;
                }
            }
        }
        // A trailer dragged while not coupled properly.
        if i.trailer_dragged {
            let dd = m.dragged_trailer_damage_coef * i.speed_mps.abs() * i.dt;
            for n in 0..3 {
                self.trailer[n] += dd * m.trailer_ratio[n];
            }
        }
        if i.impact_speed_mps > placeholder::PLACEHOLDER_HIT_THRESHOLD_MPS && i.impact_speed_mps > 0.0 {
            let truck_hit = Self::hit_scalar(d, m.truck_damage_coef, i.impact_speed_mps, i.impact_zone);
            for n in 0..5 {
                self.truck[n] += truck_hit * m.truck_ratio[n];
                self.truck_unfixable[n] += truck_hit * m.truck_unfixable_ratio[n];
            }
            let mut trailer_added = 0.0;
            let mut cargo_added = 0.0;
            if i.trailer_attached {
                // The truck passes `truck_to_trailer_dmg` of its hit to the trailer, and the trailer's own scalar adds.
                let shared = truck_hit * m.truck_to_trailer_dmg;
                for n in 0..3 {
                    self.trailer[n] += shared * m.trailer_ratio[n];
                    self.trailer_unfixable[n] += shared * m.trailer_unfixable_ratio[n];
                }
                trailer_added = shared;
                cargo_added = shared * m.cargo_damage_ratio;
                self.cargo += cargo_added;
            }
            events.push(RulesEvent::Hit { truck: truck_hit, trailer: trailer_added, cargo: cargo_added });
        }
        self.cargo = self.cargo.min(1.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::defs::fixture::defs;

    #[test]
    fn a_hit_splits_by_the_part_ratios() {
        let d = defs();
        let mut s = DamageState::default();
        let mut ev = Vec::new();
        s.step(&d, &RulesInput { dt: 0.01, impact_speed_mps: 10.0, ..Default::default() }, &mut ev);
        let scalar = 0.001 * 100.0; // coef * v^2
        assert!((s.truck[0] - scalar * 0.8).abs() < 1e-6);
        assert!((s.truck[2] - scalar * 0.5).abs() < 1e-6);
        assert!((s.truck_unfixable[1] - scalar * 0.05).abs() < 1e-6);
        assert_eq!(s.trailer, [0.0; 3]);
        assert!(matches!(ev[0], RulesEvent::Hit { .. }));
    }

    #[test]
    fn side_and_roof_hits_scale_by_their_factor() {
        let d = defs();
        let f = |z| DamageState::hit_scalar(&d, 0.001, 10.0, z);
        assert!((f(ImpactZone::Side) / f(ImpactZone::Front) - 6.0).abs() < 1e-4);
        assert!((f(ImpactZone::Roof) / f(ImpactZone::Front) - 11.0).abs() < 1e-4);
    }

    #[test]
    fn a_coupled_trailer_takes_a_share_and_the_cargo_follows() {
        let d = defs();
        let mut s = DamageState::default();
        let mut ev = Vec::new();
        s.step(&d, &RulesInput { dt: 0.01, impact_speed_mps: 10.0, trailer_attached: true, ..Default::default() }, &mut ev);
        let shared = 0.1 * 0.2;
        assert!((s.trailer[1] - shared).abs() < 1e-6);
        assert!((s.cargo - shared).abs() < 1e-6);
    }

    #[test]
    fn wear_is_per_km() {
        let d = defs();
        let mut s = DamageState::default();
        let mut ev = Vec::new();
        // 20 m/s for 50 s = 1 km.
        for _ in 0..50 {
            s.step(&d, &RulesInput { dt: 1.0, speed_mps: 20.0, ..Default::default() }, &mut ev);
        }
        assert!((s.truck[2] - 2e-6).abs() < 1e-9);
        assert!((s.truck_unfixable[4] - 2e-5).abs() < 1e-8);
        assert_eq!(s.truck[0], 0.0);
        assert!(ev.is_empty());
    }

    #[test]
    fn standing_still_wears_nothing() {
        let d = defs();
        let mut s = DamageState::default();
        s.step(&d, &RulesInput { dt: 1.0, ..Default::default() }, &mut Vec::new());
        assert_eq!(s, DamageState::default());
    }
}

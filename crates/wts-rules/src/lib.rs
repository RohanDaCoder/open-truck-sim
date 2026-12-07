//! Truck rules that run while you drive (lane C1): fuel, damage, offences and fines, fatigue and sleep.
//!
//! Shape: the simulation fills a [`RulesInput`] once a frame; [`Rules::step`] returns the
//! [`RulesEvent`]s of that frame. Money goes out as [`RulesEvent::Money`] for the economy lane (B1)
//! to book; the HUD lane reads [`Rules::view`]. Nothing here draws, saves or books.
//!
//! Numbers come from the player's install at run time ([`defs::RulesDefs`]: `def/police_data.sii`,
//! `def/damage_data.sii`, `def/economy_data.sii`, `def/service_data.sii`, `def/game_data.sii`).
//! Fuel follows the spec `rules.md`; a stock rule that no spec has described yet is a named placeholder in [`placeholder`]; each one
//! has a line in `run/lanes/re-questions.md`. A placeholder never carries a fitted number.

pub mod damage;
pub mod defs;
pub mod events;
pub mod fatigue;
pub mod fines;
pub mod fuel;
pub mod input;
pub mod placeholder;
pub mod stations;

pub use events::{MoneyReason, RulesEvent};
pub use input::RulesInput;

use damage::DamageState;
pub use defs::RulesDefs;
use fatigue::Fatigue;
use fines::Offences;
use fuel::{Fuel, FuelDefs};

/// All rule state of one truck (and its trailer and cargo).
pub struct Rules {
    pub defs: RulesDefs,
    pub fuel: Fuel,
    pub damage: DamageState,
    pub offences: Offences,
    pub fatigue: Fatigue,
    /// Metres driven, for wear per km.
    odometer_m: f64,
}

/// What the HUD lane draws, copied out so it holds no borrow.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RulesView {
    pub fuel_liters: f32,
    pub tank_liters: f32,
    pub fatigue_minutes_driven: f32,
    pub minutes_until_break: f32,
    pub truck_damage: f32,
    pub trailer_damage: f32,
    pub cargo_damage: f32,
}

impl Rules {
    pub fn new(defs: RulesDefs, fuel: FuelDefs, fuel_fraction: f32) -> Self {
        let fatigue = Fatigue::new(&defs);
        Rules { fuel: Fuel::new(fuel, fuel_fraction), damage: DamageState::default(), offences: Offences::default(), fatigue, odometer_m: 0.0, defs }
    }

    /// One frame. `events` is appended to (the caller clears it), so no allocation once it has grown.
    pub fn step(&mut self, i: &RulesInput, events: &mut Vec<RulesEvent>) {
        if i.dt <= 0.0 {
            return;
        }
        self.odometer_m += f64::from(i.speed_mps.abs() * i.dt);
        self.fuel.step(i, events);
        self.damage.step(&self.defs, i, events);
        self.fatigue.step(&self.defs, i, events);
        self.offences.break_overdue = self.fatigue.max_min > 0.0 && self.fatigue.minutes_until_break() <= 0.0 && !self.fatigue.sleeping();
        self.offences.step(&self.defs, i, events);
    }

    pub fn odometer_km(&self) -> f64 {
        self.odometer_m / 1000.0
    }

    pub fn view(&self) -> RulesView {
        RulesView {
            fuel_liters: self.fuel.liters(),
            tank_liters: self.fuel.defs.tank_liters,
            fatigue_minutes_driven: self.fatigue.driven_min,
            minutes_until_break: self.fatigue.minutes_until_break(),
            truck_damage: self.damage.truck_total(),
            trailer_damage: self.damage.trailer_total(),
            cargo_damage: self.damage.cargo,
        }
    }
}

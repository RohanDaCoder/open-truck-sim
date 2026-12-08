//! Rules hook (crates/wts-rules): fuel, damage, offences and fatigue running beside the drive.
//! `ots play --rules` turns it on; with the flag off nothing here runs. The truck's numbers go in
//! through [`wts_rules::RulesInput`], the events come out and are printed (the economy lane books
//! the money events, the HUD lane draws the view).
//!
//! Not wired yet: city areas (the time scale assumes the open road), speed limits, wrong way, red
//! lights, map offence triggers, police, contacts, the country, rest areas and gas station zones.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

use wts_drive::{Truck, TruckSpec, TruckState};
use wts_formats::vfs::Vfs;
use wts_rules::{Rules, RulesDefs, RulesEvent, RulesInput, fuel};

pub const HELP: &str = "  --rules             rules hook: fuel, damage, fines and fatigue (crates/wts-rules); prints their events\n";

/// The engine torque of the last physics tick (f32 bits), from the simulation thread.
static TORQUE: AtomicU32 = AtomicU32::new(0);
static ON: AtomicBool = AtomicBool::new(false);

/// On the simulation thread, after a tick.
pub fn sim_tick(truck: &Truck) {
    if ON.load(Relaxed) {
        TORQUE.store(truck.gross_engine_torque().to_bits(), Relaxed);
    }
}

pub struct Hook {
    rules: Rules,
    events: Vec<RulesEvent>,
    start_liters: f32,
    told: usize,
}

impl Hook {
    pub fn new(vfs: &Vfs, spec: &TruckSpec) -> Hook {
        ON.store(true, Relaxed);
        let defs = RulesDefs::load(vfs);
        for n in &defs.notes {
            println!("rules: {n}");
        }
        let mut tank = fuel::FuelDefs::load(vfs, &spec.truck, &spec.engine.name, &spec.chassis);
        if tank.tank_liters <= 0.0 {
            tank.tank_liters = spec.tank_liters;
        }
        println!("rules: {tank:?}");
        let rules = Rules::new(defs, tank, 1.0);
        let start_liters = rules.fuel.liters();
        Hook {
            rules,
            events: Vec::with_capacity(8),
            start_liters,
            told: 0,
        }
    }

    /// Once a frame while the truck is simulated.
    pub fn frame(&mut self, s: &TruckState, dt: f32, lights: bool, night: bool, engine_on: bool) {
        let input = RulesInput {
            dt,
            time_scale: fuel::time_scale(s.speed, false, true),
            speed_mps: s.speed,
            rpm: s.rpm,
            gross_torque_nm: f32::from_bits(TORQUE.load(Relaxed)),
            engine_running: engine_on,
            low_beams_on: lights,
            lights_required: night,
            ..Default::default()
        };
        self.events.clear();
        self.rules.step(&input, &mut self.events);
        for e in &self.events {
            println!("rules: {e:?}");
            self.told += 1;
        }
    }

    pub fn report(&self) {
        let (v, f) = (self.rules.view(), &self.rules.fuel);
        println!(
            "rules: {:.3} km driven ({:.2} game km), fuel {:.2}/{:.0} l, used {:.3} l, average {} l/100 game km, truck damage {:.5}, minutes until break {}, {} events",
            self.rules.odometer_km(),
            f.trip_m / 1000.0,
            v.fuel_liters,
            v.tank_liters,
            self.start_liters - v.fuel_liters,
            f.average_l_per_100km()
                .map_or("-".into(), |a| format!("{a:.1}")),
            v.truck_damage,
            v.minutes_until_break,
            self.told
        );
    }
}

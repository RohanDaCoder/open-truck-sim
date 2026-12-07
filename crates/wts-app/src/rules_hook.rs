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
        Hook { rules, events: Vec::with_capacity(8), start_liters, told: 0 }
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
            f.average_l_per_100km().map_or("-".into(), |a| format!("{a:.1}")),
            v.truck_damage,
            v.minutes_until_break,
            self.told
        );
    }
}

/// The stock fuel run of the behavior spec `rules.md` 1.9, repeated in our drive on level ground:
/// same truck, trailer, load and pedal script (idle to 5.4 s as its table has it, 45 s full, then half),
/// no steering. It prints both sides; it asserts nothing while our drive and stock's differ.
/// Needs the install: `cargo test --release -p wts-app stock_fuel_run -- --ignored --nocapture`.
#[cfg(test)]
mod stock_fuel {
    use std::sync::Arc;

    use wts_drive::collision::{CollisionView, SectorCollision};
    use wts_drive::{TICK_HZ, TrailerChoice, TrailerSpec, Truck, TruckChoice, TruckSpec, Tuning};
    use wts_formats::vfs::Vfs;
    use wts_rules::fuel::{Fuel, FuelDefs, time_scale};
    use wts_rules::RulesInput;

    #[test]
    #[ignore = "reads the player's install"]
    fn stock_fuel_run() -> anyhow::Result<()> {
        let game = std::env::var("WTS_GAME").unwrap_or_else(|_| "F:/Steam/steamapps/common/American Truck Simulator".into());
        let vfs = Vfs::open(std::path::Path::new(&game))?;
        let spec = TruckSpec::load(&vfs, &TruckChoice { truck: "westernstar.57x", chassis: Some("6x4_long"), engine: Some("dd16_600"), transmission: Some("dt12_oa") })?;
        let trailer = TrailerSpec::load(&vfs, &TrailerChoice {
            chassis: "def/vehicle/trailer/scs_flatbed/flatbed53_4ax.sii",
            definition: "def/vehicle/trailer_defs/scs.flatbed.single_53_4.flatbed.sii",
            tire: None,
            body: "def/vehicle/trailer/scs_flatbed/accessory/body_53_oversize.sii",
        })?;
        let mut defs = FuelDefs::load(&vfs, &spec.truck, &spec.engine.name, &spec.chassis);
        defs.tank_liters = 908.5;
        println!("{defs:?}");
        let v = [[0.0, 0.0, 0.0], [4000.0, 0.0, 0.0], [4000.0, 0.0, 4000.0], [0.0, 0.0, 4000.0]];
        let ground = SectorCollision::from_triangles(wts_stream::SectorId::new(0, 0), [0.0; 3], &v, &[[0, 2, 1], [0, 3, 2]]);
        let view = CollisionView::of(&[Arc::new(ground)]);
        let mut truck = Truck::new(spec.clone(), Tuning::default(), [500.0, 0.02, 2000.0], [1.0, 0.0]);
        truck.attach_trailer(trailer, 19958.0);
        let mut state = wts_drive::TruckState::default();
        for _ in 0..5 * TICK_HZ {
            state = truck.tick(Default::default(), &view);
        }
        let mut fuel = Fuel::new(defs, 1.0);
        let dt = 1.0 / TICK_HZ as f32;
        let (full, start) = (908.5, state.position[0]);
        let mut marks = Vec::new();
        for step in 0..80 * TICK_HZ {
            let t = step as f32 * dt;
            let throttle = if t < 5.4 { 0.0 } else if t < 50.4 { 1.0 } else { 0.5 };
            let c = wts_input::Controls { throttle, gear_up: state.gear == 0 && step % 30 == 0, ..Default::default() };
            state = truck.tick(c, &view);
            let input = RulesInput { dt, time_scale: time_scale(state.speed, false, true), speed_mps: state.speed, rpm: state.rpm, gross_torque_nm: truck.gross_engine_torque(), engine_running: truck.engine_running(), ..Default::default() };
            fuel.step(&input, &mut Vec::new());
            if step % (5 * TICK_HZ) == 0 {
                println!("t {t:5.1}  gear {:2}  rpm {:5.0}  torque {:5.0}  {:5.1} mph  {:6.1} m  {:.3} l", state.gear, state.rpm, input.gross_torque_nm, state.speed * 2.23694, state.position[0] - start, full - fuel.liters());
            }
            for at in [5.4f32, 5.7, 37.4] {
                if step as u32 == (at * TICK_HZ as f32).round() as u32 {
                    marks.push((full - fuel.liters(), fuel.trip_m / 1000.0, state.position[0] - start));
                }
            }
        }
        let (a, b) = (marks[1], marks[2]);
        let liters = b.0 - a.0;
        println!("idle 0 to 5.4 s: {:.4} l (stock 0.010)", marks[0].0);
        println!("5.7 to 37.4 s: {liters:.3} l (stock 4.075, {:+.1} %), {:.3} game km (stock 3.876), {:.1} model m (stock 204)", (liters / 4.075 - 1.0) * 100.0, b.1 - a.1, b.2 - a.2);
        Ok(())
    }
}

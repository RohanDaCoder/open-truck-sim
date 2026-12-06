//! Prints what the game's clear-weather definition holds, for checking how
//! `wts_render::daylight` reads it.
//!
//! climate --game DIR [--climate default] raw KEY[,KEY...]   every profile, every variant of the keys
//! climate --game DIR [--climate default] day [STEP_MIN]     the light we derive, through the day

use std::path::PathBuf;

use wts_formats::vfs::Vfs;
use wts_render::daylight::{Climate, Daylight, sun_angles};

fn main() -> anyhow::Result<()> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut take = |name: &str| args.iter().position(|a| a == name).map(|i| { args.remove(i); args.remove(i) });
    let game = PathBuf::from(take("--game").or_else(|| std::env::var("WTS_GAME").ok()).unwrap_or_else(|| "F:/Steam/steamapps/common/American Truck Simulator".into()));
    let climate = take("--climate").unwrap_or_else(|| "default".into());
    let vfs = Vfs::open(&game)?;
    let c = Climate::load(&vfs, &climate);
    println!("{} profiles in def/climate/{climate}/nice.sii", c.profiles.len());
    match args.first().map(String::as_str) {
        Some("raw") => {
            for key in args.get(1).map_or("diffuse", String::as_str).split(',') {
                println!("== {key}");
                for p in &c.profiles {
                    let rows = p.values.get(key).cloned().unwrap_or_default();
                    let text: Vec<String> = rows.iter().map(|r| r.iter().map(|v| format!("{v:.4e}")).collect::<Vec<_>>().join(",")).collect();
                    println!("{:>6.1} {:>2} | {}", p.elevation, p.direction, text.join(" | "));
                }
            }
        }
        _ => {
            let step: f32 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(60.0);
            let mut t = 0.0;
            while t < 24.0 {
                let (az, el) = sun_angles(t);
                let d = Daylight::at(&c, t, wts_render::daylight::lamps_on_elevation(&vfs));
                println!(
                    "{:02}:{:02} sun az {:6.1} el {:6.1} | diffuse {} ambient {} | fog {} dens {:.5} start {:.1} | exposure {:.4e} night {:.2}",
                    t as u32, ((t.fract()) * 60.0).round() as u32, az, el, e3(d.sun_color), e3(d.ambient), e3(d.fog), d.fog_curve[1], d.fog_curve[0], d.exposure, d.night
                );
                t += step / 60.0;
            }
        }
    }
    Ok(())
}

fn e3(c: [f32; 3]) -> String {
    format!("({:.3e}, {:.3e}, {:.3e})", c[0], c[1], c[2])
}

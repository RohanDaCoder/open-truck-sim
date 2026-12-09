//! `--weather clear|rain` for `ots play` and `ots parity` (docs/weather.md).
//!
//! Reads `def/climate/default/bad.sii`, `def/game_data.sii`, and
//! `material/environment/rain.tobj` from the player's install at start-up.
//! Does nothing in clear weather; allocates nothing per frame.

use std::sync::Arc;

use anyhow::{Result, bail};
use wts_cook::blob::path_hash;
use wts_formats::vfs::Vfs;
use wts_render::Renderer;
use wts_render::daylight::lamps_on_elevation;
use wts_render::gpu_types::NO_TEXTURE;
use wts_render::weather::{BadWeather, WeatherState};

use crate::take;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WeatherMode {
    #[default]
    Clear,
    Rain,
}

pub struct Weather {
    mode: WeatherMode,
    bad: Option<BadWeather>,
    rain_tex: u32,
    time_s: f32,
    last_hours: Option<f32>,
    intensity: f32,
}

impl Weather {
    pub const HELP: &'static str =
        "--weather MODE   weather: clear (default) or rain (def/climate/default/bad.sii)\n";

    pub fn mode_name(&self) -> &'static str {
        match self.mode {
            WeatherMode::Clear => "clear",
            WeatherMode::Rain => "rain",
        }
    }

    /// Takes `--weather` out of `args` and loads `bad.sii` / `game_data.sii` when `rain`.
    pub fn take(vfs: &Vfs, args: &mut Vec<String>) -> Result<Self> {
        Self::take_with_default(vfs, args, None)
    }

    /// Like [`Weather::take`], falling back to `default_mode` when `--weather` is omitted.
    pub fn take_with_default(
        vfs: &Vfs,
        args: &mut Vec<String>,
        default_mode: Option<&str>,
    ) -> Result<Self> {
        let cli = take(args, "--weather");
        let chosen = cli.as_deref().or(default_mode);
        let mode = match chosen {
            None | Some("clear") => WeatherMode::Clear,
            Some("rain") => WeatherMode::Rain,
            Some(other) => bail!("unknown --weather {other}: want clear or rain"),
        };
        if mode == WeatherMode::Clear {
            return Ok(Self {
                mode,
                bad: None,
                rain_tex: NO_TEXTURE,
                time_s: 0.0,
                last_hours: None,
                intensity: 0.0,
            });
        }
        let bad = BadWeather::load(vfs, "default", lamps_on_elevation(vfs));
        if bad.is_empty() {
            eprintln!(
                "ots: def/climate/default/bad.sii not found or empty: --weather rain uses clear light"
            );
        } else {
            let (_, sample) = bad.at(13.0, 0.0, NO_TEXTURE);
            println!(
                "weather: rain (bad.sii variant {}, intensity {:.2}, wetness {:.2}, shadow_strength {:.2}, spec {:.2}, env {:.2})",
                bad.variant,
                sample.rain_intensity,
                sample.wetness,
                sample.shadow_strength,
                bad.rain.specular_strength,
                bad.rain.cube_strength
            );
        }
        Ok(Self {
            mode,
            bad: Some(bad),
            rain_tex: NO_TEXTURE,
            time_s: 0.0,
            last_hours: None,
            intensity: 0.0,
        })
    }

    pub fn is_rain(&self) -> bool {
        self.mode == WeatherMode::Rain
    }

    pub fn rain_intensity(&self) -> f32 {
        self.intensity
    }

    /// Uploads `material/environment/rain.tobj` once after the renderer is created.
    pub fn init_gpu(&mut self, vfs: &Vfs, r: &mut Renderer) {
        if self.mode != WeatherMode::Rain {
            return;
        }
        match vfs.texture("material/environment/rain.tobj", 1024) {
            Ok(t) => {
                let cooked = Arc::new(wts_cook::texture::as_it_is(&t));
                match r.flare_texture(path_hash("/play/weather/rain.tobj"), &cooked) {
                    Ok(slot) => self.rain_tex = slot,
                    Err(e) => eprintln!("weather: rain texture upload failed ({e:#})"),
                }
            }
            Err(e) => eprintln!("weather: material/environment/rain.tobj not loaded ({e:#})"),
        }
    }

    /// Updates renderer lighting and weather state once per frame.
    pub fn frame(&mut self, r: &mut Renderer, hours: Option<f32>, dt: f32) {
        let Some(bad) = &self.bad else { return };
        self.time_s = (self.time_s + dt.clamp(0.0, 0.25)) % 3600.0;
        let h = hours.unwrap_or(13.0);
        if bad.is_empty() {
            self.intensity = 0.75;
            r.set_weather(WeatherState {
                wetness: 0.9,
                rain_intensity: 0.75,
                specular_strength: bad.rain.specular_strength * 0.9,
                env_strength: bad.rain.cube_strength * 0.9,
                shadow_strength: 0.25,
                time_s: self.time_s,
                rain_tex: self.rain_tex,
                rain_alpha: 1.0,
            });
            return;
        }
        let (day, state) = bad.at(h, self.time_s, self.rain_tex);
        self.intensity = state.rain_intensity;
        // Also when the clear light was set this frame (daynight.rs does that every frame while a sky picture loads).
        let overwritten = crate::daynight::take_clear_light_set();
        if overwritten
            || self
                .last_hours
                .is_none_or(|prev| (prev - h).abs() > 1.0 / 3600.0)
        {
            self.last_hours = Some(h);
            r.set_daylight(Some(day));
        }
        r.set_weather(state);
    }
}

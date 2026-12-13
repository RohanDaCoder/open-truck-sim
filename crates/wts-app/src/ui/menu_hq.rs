//! The map of HEADQUARTER SELECTION (`ui/hq_selection.sii`, portal 100000 with `ui/hq_selection_map.sii`).
//!
//! Spec `new-game.md` 4.2 and 10.8: a pin for every city of the map; only a city with a garage unit is
//! clickable (large ringed pin), the others get a small dot. With no city chosen the screen picks one
//! clickable pin at random from those inside the visible area and focuses it. The tooltip shows the city
//! name over the state name. Zoom is off; the right mouse button moves the map ("Right button: Move map").
//!
//! Not built yet: the roads and state borders under the pins, and the stock pin art (open question 32 in
//! `run/lanes/re-questions.md`). Every city file of `/def/city` stands for a garage city.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use wts_formats::vfs::Vfs;
use wts_render::overlay::Overlay;

use super::screen::Fit;
use super::{Assets, Font};

/// The map widget in design units: left, right, top, bottom (y up).
const AREA: [f32; 4] = [17.0, 1423.0, 847.0, 77.0];
/// How far inside the widget a city must lie to be preselected (new-game.md pass 5: 30 units a side).
const MARGIN: f32 = 30.0;
/// World metres per design unit: the western states (California to Colorado) fill the widget.
const SCALE: f64 = 95.0;
/// A click or hover reaches a pin this far away, design units.
const REACH: f32 = 13.0;

struct Pin {
    token: String,
    name: String,
    /// The state's token (`california`).
    state: String,
    x: f32,
    z: f32,
}

/// What the loader thread found: every city of the map with its place, and the def data.
type Found = Option<Vec<(String, [f64; 3])>>;

pub struct HqMap {
    found: Arc<Mutex<Found>>,
    names: Arc<Mutex<Vec<(String, String, String)>>>,
    pins: Vec<Pin>,
    clickable: HashSet<String>,
    center: [f64; 2],
    /// The chosen city's token.
    pub chosen: Option<String>,
    hover: Option<usize>,
    font: Option<usize>,
    seed: u64,
    loaded: bool,
}

impl HqMap {
    pub fn new(
        vfs: &Arc<Vfs>,
        game: PathBuf,
        assets: &mut Assets,
        o: &mut Overlay,
        r: &mut wts_render::Renderer,
        clickable: &[String],
    ) -> HqMap {
        let found: Arc<Mutex<Found>> = Arc::new(Mutex::new(None));
        let names = Arc::new(Mutex::new(Vec::new()));
        {
            let (vfs, found, names) = (vfs.clone(), found.clone(), names.clone());
            let _ = std::thread::Builder::new()
                .name("ui-hq-map".into())
                .spawn(move || {
                    let defs = wts_formats::defs::definitions(&vfs, "/def", "city");
                    *names.lock().unwrap() = defs
                        .iter()
                        .map(|(t, u)| {
                            (
                                t.clone(),
                                u.get("city_name").unwrap_or("").to_string(),
                                u.get("country").unwrap_or("").to_string(),
                            )
                        })
                        .collect();
                    let Ok(nav) = wts_nav::cache::path_for(&game, Some("usa")) else {
                        return;
                    };
                    let list = crate::fly::play::start::cached_cities(&nav, "usa").or_else(|| {
                        crate::fly::play::start::read_places(
                            &vfs,
                            &wts_jobs::Jobs::new(4),
                            "usa",
                            &nav,
                        )
                        .ok()
                        .map(|(cities, _)| cities)
                    });
                    *found.lock().unwrap() = Some(
                        list.unwrap_or_default()
                            .into_iter()
                            .map(|c| (c.name, c.position))
                            .collect(),
                    );
                });
        }
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(1, |d| d.as_nanos() as u64)
            | 1;
        HqMap {
            found,
            names,
            pins: Vec::new(),
            clickable: clickable
                .iter()
                .filter(|c| super::garage_cities::GARAGE_CITIES.contains(&c.as_str()))
                .cloned()
                .collect(),
            center: [0.0, 0.0],
            chosen: None,
            hover: None,
            font: assets.load_font(vfs, o, r, "/font/normal.font"),
            seed,
            loaded: false,
        }
    }

    /// Forgets the choice, so the next tick preselects a city again.
    pub fn reset(&mut self) {
        self.chosen = None;
    }

    fn rand(&mut self) -> u64 {
        // xorshift64
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 7;
        self.seed ^= self.seed << 17;
        self.seed
    }

    fn to_design(&self, x: f32, z: f32) -> [f32; 2] {
        let (cx, cy) = ((AREA[0] + AREA[1]) * 0.5, (AREA[2] + AREA[3]) * 0.5);
        [
            cx + ((f64::from(x) - self.center[0]) / SCALE) as f32,
            cy - ((f64::from(z) - self.center[1]) / SCALE) as f32,
        ]
    }

    fn inside(p: [f32; 2], margin: f32) -> bool {
        p[0] > AREA[0] + margin
            && p[0] < AREA[1] - margin
            && p[1] < AREA[2] - margin
            && p[1] > AREA[3] + margin
    }

    /// Takes the loader's result, moves the map by `drag` (design units) and finds the pin under `at`.
    /// Returns the token of a city that just got preselected.
    pub fn tick(&mut self, at: [f32; 2], drag: [f32; 2]) -> Option<String> {
        if !self.loaded
            && let Ok(mut f) = self.found.try_lock()
            && let Some(list) = f.take()
        {
            let names = self.names.lock().unwrap().clone();
            self.pins = list
                .into_iter()
                .map(|(token, p)| {
                    let (name, state) = names
                        .iter()
                        .find(|n| n.0 == token)
                        .map(|n| (n.1.clone(), n.2.clone()))
                        .unwrap_or_default();
                    let name = if name.is_empty() {
                        token.replace('_', " ")
                    } else {
                        name
                    };
                    Pin {
                        token,
                        name,
                        state,
                        x: p[0] as f32,
                        z: p[2] as f32,
                    }
                })
                .collect();
            self.loaded = true;
            // The start view is centered on the clickable cities of California, Nevada and Utah's side of the map.
            let mid: Vec<&Pin> = self
                .pins
                .iter()
                .filter(|p| {
                    self.clickable.contains(&p.token)
                        && matches!(
                            p.state.as_str(),
                            "california" | "nevada" | "utah" | "arizona"
                        )
                })
                .collect();
            if !mid.is_empty() {
                let n = mid.len() as f64;
                self.center = [
                    mid.iter().map(|p| f64::from(p.x)).sum::<f64>() / n,
                    mid.iter().map(|p| f64::from(p.z)).sum::<f64>() / n,
                ];
            }
        }
        self.center[0] -= f64::from(drag[0]) * SCALE;
        self.center[1] += f64::from(drag[1]) * SCALE;
        self.hover = None;
        let mut best = REACH;
        for (i, p) in self.pins.iter().enumerate() {
            if !self.clickable.contains(&p.token) {
                continue;
            }
            let d = self.to_design(p.x, p.z);
            let dist = ((d[0] - at[0]).powi(2) + (d[1] - at[1]).powi(2)).sqrt();
            if dist < best && Self::inside(d, 0.0) {
                (best, self.hover) = (dist, Some(i));
            }
        }
        if self.chosen.is_none() && self.loaded {
            let inside: Vec<usize> = (0..self.pins.len())
                .filter(|&i| {
                    self.clickable.contains(&self.pins[i].token)
                        && Self::inside(self.to_design(self.pins[i].x, self.pins[i].z), MARGIN)
                })
                .collect();
            if !inside.is_empty() {
                // new-game.md pass 5: floor(count * r / 2^32) with a 32-bit draw r.
                let pick = inside[((inside.len() as u64 * (self.rand() >> 32)) >> 32) as usize];
                self.chosen = Some(self.pins[pick].token.clone());
                return self.chosen.clone();
            }
        }
        None
    }

    /// A click on a design point: the token of the city it chose.
    pub fn click(&mut self, at: [f32; 2]) -> Option<String> {
        if !Self::inside(at, 0.0) {
            return None;
        }
        let i = self.hover?;
        let token = self.pins[i].token.clone();
        self.chosen = Some(token.clone());
        Some(token)
    }

    /// Chooses a city by token (arrow keys, scripts) and moves the view to it when it is out of sight.
    pub fn choose(&mut self, token: &str) {
        self.chosen = Some(token.to_string());
        if let Some(p) = self.pins.iter().find(|p| p.token == token)
            && !Self::inside(self.to_design(p.x, p.z), MARGIN)
        {
            self.center = [f64::from(p.x), f64::from(p.z)];
        }
    }

    /// Draws the map, its pins and the tooltip. `state_name` turns a state token into its shown name.
    pub fn draw(
        &self,
        o: &mut Overlay,
        assets: &Assets,
        fit: Fit,
        hint: &str,
        state_name: &dyn Fn(&str) -> String,
    ) {
        let area = fit.rect(AREA);
        o.rect(area[0], area[1], area[2], area[3], [38, 40, 44, 255]);
        let chosen = self
            .chosen
            .as_ref()
            .and_then(|c| self.pins.iter().position(|p| &p.token == c));
        for (i, p) in self.pins.iter().enumerate() {
            let d = self.to_design(p.x, p.z);
            if !Self::inside(d, 0.0) {
                continue;
            }
            let on = self.clickable.contains(&p.token);
            let s = if on { 14.0 } else { 6.0 };
            let r = fit.rect([
                d[0] - s * 0.5,
                d[0] + s * 0.5,
                d[1] + s * 0.5,
                d[1] - s * 0.5,
            ]);
            if !on {
                o.rect(r[0], r[1], r[2], r[3], [67, 67, 67, 128]);
            } else {
                // `city_pin_0`: grey ring, dark centre; the chosen pin has an orange centre (spec P4.1).
                // A hovered pin looks the same as an idle one.
                o.rect(r[0], r[1], r[2], r[3], [148, 148, 148, 255]);
                let t = (3.0 * fit.u).max(1.0);
                let centre = if Some(i) == chosen {
                    [244, 111, 0, 255]
                } else {
                    [67, 67, 67, 255]
                };
                o.rect(r[0] + t, r[1] + t, r[2] - 2.0 * t, r[3] - 2.0 * t, centre);
            }
        }
        let Some(font) = self.font.map(|f| assets.font(f)).filter(|_| true) else {
            return;
        };
        let px = font.scale * fit.u * 1.05;
        if let Some(p) = self.hover.and_then(|i| self.pins.get(i)) {
            let d = self.to_design(p.x, p.z);
            tooltip(o, font, fit, px, d, &p.name, &state_name(&p.state));
        }
        font.draw(
            o,
            fit.rect([30.0, 300.0, 120.0, 90.0])[0],
            fit.rect([30.0, 300.0, 120.0, 90.0])[1],
            px,
            [200, 200, 200, 255],
            hint,
        );
    }
}

fn tooltip(
    o: &mut Overlay,
    font: &Font,
    fit: Fit,
    px: f32,
    at: [f32; 2],
    line1: &str,
    line2: &str,
) {
    let line = font.vert_span * px;
    let w = font.width(px, line1).max(font.width(px, line2)) + 16.0 * fit.u;
    let h = line * 2.0 + 10.0 * fit.u;
    let [x, y, _, _] = fit.rect([at[0], at[0], at[1], at[1]]);
    let (bx, by) = (x - w * 0.5, y - 14.0 * fit.u - h);
    o.rect(bx, by, w, h, [24, 24, 26, 240]);
    let t = fit.u.max(1.0);
    o.rect(bx, by, w, t, [255, 168, 0, 255]);
    o.rect(bx, by + h - t, w, t, [255, 168, 0, 255]);
    o.rect(bx, by, t, h, [255, 168, 0, 255]);
    o.rect(bx + w - t, by, t, h, [255, 168, 0, 255]);
    font.draw(
        o,
        bx + 8.0 * fit.u,
        by + 5.0 * fit.u,
        px,
        [236, 236, 236, 255],
        line1,
    );
    font.draw(
        o,
        bx + 8.0 * fit.u,
        by + 5.0 * fit.u + line,
        px,
        [170, 170, 170, 255],
        line2,
    );
}

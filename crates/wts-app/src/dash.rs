//! The dash computer screen of the truck in `ots play` (docs/truck-model.md, "Dash screens
//! and license plates").
//!
//! The interior's `computers.sui` names the screen's layout script (`dashboard_path`,
//! `/ui/dashboard/<truck>.sii`: a 400 by 230 window of `ui::text_common` and `ui::text`
//! widgets, y up from the bottom) and the picture's size in texels (`dashboard_drawable_size`,
//! 256 by 128). The truck model's screen material binds a placeholder picture
//! (`/vehicle/truck/share/dashboard.tobj`, the word "DASHBOARD"); the game draws its UI over
//! it. Here the layout is painted with `cpu_ui.rs`, at twice the layout size and reduced, and
//! swapped into the texture the screen material uses (`Renderer::replace_texture`) when a
//! shown value changes, at most four times a second.
//!
//! Widgets and their text come from the game's files: each `text_common` has a `value` and a
//! `look_template` (`/ui/template/dashboard_text.<truck>.sii`, `%0` and `%1` are the value's
//! two halves split at `|`). What the files do not say is which widget shows which quantity;
//! that is read from the widget's name (`clock`, `gear`, `odometer`, `tripmeter` ...), and
//! a widget with no live source shows the sample value written in the script.
//!
//! Shown: the shared display (outside temperature, odometer, gear, trip meter, engine hours,
//! compass) and one page (`OTS_DASH_PAGE=1..7`, default 7, the clock). Live from the
//! simulation: gear, compass heading, the clock (day/night clock), the trip meter and the
//! odometer (distance driven since the start). Not simulated, so a fixed number: outside
//! temperature, engine hours, fuel and the economy pages' figures. Cruise control and the
//! service warning are not drawn.

use std::collections::HashMap;
use std::sync::Mutex;

use wts_cook::CookedTexture;
use wts_cook::blob::path_hash;
use wts_drive::TruckState;
use wts_formats::vfs::Vfs;
use wts_render::Renderer;

use super::cpu_ui::{self, Canvas, Ui};

/// Layout size of the screen window, design units.
const DESIGN: [f32; 2] = [400.0, 230.0];
/// Painting scale: canvas pixels per design unit (reduced to the texture afterwards).
const SUPER: f32 = 2.0;
/// Seconds between two uploads at most.
const EVERY: f64 = 0.25;
const SIZE: (usize, usize) = (256, 128);
const LEVELS: usize = 4;

/// What the truck model found: layout script, picture size.
static FOUND: Mutex<Option<(String, (usize, usize))>> = Mutex::new(None);

/// The texture key the screen material uses.
pub fn key() -> u64 {
    path_hash("/play/truck/dash-screen")
}

pub fn enabled() -> bool {
    std::env::var("OTS_DASH").map_or(true, |v| v.trim() != "0")
}

/// The truck model's note of its interior's `dashboard_path` and `dashboard_drawable_size`.
pub fn note(path: &str, size: Option<&str>) {
    let size = size.and_then(|s| {
        let mut n = s.trim().trim_matches(|c| c == '(' || c == ')').split(',').filter_map(|v| v.trim().parse::<usize>().ok());
        Some((n.next()?, n.next()?))
    });
    *FOUND.lock().unwrap() = Some((path.trim().trim_matches('"').to_string(), size.unwrap_or(SIZE)));
}

/// What the screen shows before its first picture is ready: the dark glass.
pub fn placeholder() -> CookedTexture {
    let size = FOUND.lock().unwrap().as_ref().map_or(SIZE, |f| f.1);
    cpu_ui::texture(size.0, size.1, [8u8, 8, 8, 255].repeat(size.0 * size.1), LEVELS)
}

struct Widget {
    name: String,
    parent: String,
    markup: String,
    value: Option<String>,
    template: Option<String>,
    rect: [f32; 4],
    layer: i32,
}

pub struct Dash {
    ui: Ui,
    widgets: Vec<Widget>,
    templates: HashMap<String, String>,
    size: (usize, usize),
    page: usize,
    /// Distance driven since the first call, metres, and the time of the last call.
    driven: f64,
    last_time: f64,
    last_key: String,
    sent_at: f64,
    pending: Option<std::sync::Arc<CookedTexture>>,
    dump: Option<String>,
}

/// Quantities from the simulation.
pub struct Values {
    pub hours: Option<f32>,
}

impl Dash {
    /// `None` when the truck named no screen or its script did not load.
    pub fn new(vfs: &Vfs) -> Option<Dash> {
        let (path, size) = FOUND.lock().unwrap().clone()?;
        let script = crate::ui::Script::load(vfs, &path).ok()?;
        let stem = path.rsplit('/').next().unwrap_or("").trim_end_matches(".sii");
        let mut templates = HashMap::new();
        for file in [format!("/ui/template/dashboard_text.{stem}.sii"), "/ui/template/dashboard_text.sii".to_string()] {
            for u in wts_formats::defs::units(vfs, &file) {
                if let Some(t) = u.get("text") {
                    let name = u.name.strip_prefix(':').and_then(|r| r.split_once(" : ")).map_or(u.name.clone(), |(_, n)| n.trim().to_string());
                    templates.insert(name, t.trim().trim_matches('"').to_string());
                }
            }
        }
        let page = std::env::var("OTS_DASH_PAGE").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(7usize).clamp(1, 7);
        let widgets = script
            .elements
            .iter()
            .filter(|e| e.kind == "ui::text_common" || e.kind == "ui::text")
            .map(|e| {
                let get = |k: &str| e.unit.get(k).map(|v| v.trim().trim_matches('"').to_string());
                Widget {
                    name: e.name.rsplit('.').next().unwrap_or("").to_string(),
                    parent: e.parent.rsplit('.').next().unwrap_or("").to_string(),
                    markup: get("text").unwrap_or_default(),
                    value: get("value"),
                    template: get("look_template"),
                    rect: [e.coords[0], e.coords[3], e.coords[1], e.coords[2]],
                    layer: e.unit.get("layer").and_then(|v| v.trim().parse().ok()).unwrap_or(0),
                }
            })
            .collect();
        Some(Dash { ui: Ui::default(), widgets, templates, size, page, driven: 0.0, last_time: f64::NAN, last_key: String::new(), sent_at: f64::NEG_INFINITY, pending: None, dump: std::env::var("OTS_DASH_DUMP").ok() })
    }

    /// Called every frame from the play loop; paints and uploads only when a shown value changed.
    pub fn frame(&mut self, vfs: &Vfs, r: &mut Renderer, st: &TruckState, v: &Values, now: f64) {
        if self.last_time.is_finite() {
            self.driven += f64::from(st.speed.abs()) * (now - self.last_time).clamp(0.0, 0.5);
        }
        self.last_time = now;
        if let Some(t) = &self.pending {
            crate::part!("dash upload");
            if r.replace_texture(key(), t) {
                self.pending = None;
                self.sent_at = now;
            }
            return;
        }
        if now - self.sent_at < EVERY {
            return;
        }
        let values = self.values(st, v);
        let k = values.join("|");
        if k == self.last_key {
            return;
        }
        self.last_key = k;
        crate::part!("dash paint");
        let mut rgba = self.paint(vfs, &values);
        if let Some(dir) = &self.dump {
            dump_png(dir, "dash.png", self.size, &rgba);
        }
        flip_rows(&mut rgba, self.size.0);
        self.pending = Some(std::sync::Arc::new(cpu_ui::texture(self.size.0, self.size.1, rgba, LEVELS)));
    }

    /// The text of each live widget, in a fixed order: outside temperature, odometer, gear, trip
    /// meter, engine hours, compass, clock.
    fn values(&self, st: &TruckState, v: &Values) -> Vec<String> {
        let miles = self.driven / 1609.344;
        let q = glam::Quat::from_array(st.orientation);
        let fwd = q * glam::Vec3::NEG_Z;
        let heading = fwd.x.atan2(-fwd.z).to_degrees().rem_euclid(360.0);
        let compass = ["N", "NE", "E", "SE", "S", "SW", "W", "NW"][((heading + 22.5) / 45.0) as usize % 8];
        let gear = match st.gear {
            0 => "N".to_string(),
            g if g < 0 => "R".to_string(),
            g => format!("A{g}"),
        };
        // Without a running clock the world stands at 1 pm, as the route advisor shows it.
        let clock = Some(v.hours.unwrap_or(13.0)).map_or(String::new(), |h| {
            let m = (h.rem_euclid(24.0) * 60.0).round() as u32 % 1440;
            let (hh, mm) = (m / 60, m % 60);
            format!("{}:{:02}", if hh % 12 == 0 { 12 } else { hh % 12 }, mm)
        });
        vec![
            "70|F".to_string(),
            format!("{}", miles as u64),
            gear,
            format!("{}|mi", miles as u64),
            "0|hrs".to_string(),
            compass.to_string(),
            clock,
        ]
    }

    fn paint(&mut self, vfs: &Vfs, live: &[String]) -> Vec<u8> {
        let mut canvas = Canvas::new((DESIGN[0] * SUPER) as usize, (DESIGN[1] * SUPER) as usize);
        canvas.clear([0, 0, 0, 255]);
        let page = format!("display{}", self.page);
        let mut order: Vec<usize> = (0..self.widgets.len())
            .filter(|&i| {
                let w = &self.widgets[i];
                let shown = w.parent == "sharedisplay" || w.parent == page || !(w.parent.starts_with("display") || w.parent == "warning");
                shown && w.name != "cc_i" && w.parent != "warning"
            })
            .collect();
        order.sort_by_key(|&i| self.widgets[i].layer);
        for i in order {
            let w = &self.widgets[i];
            let live_text = match w.name.as_str() {
                "outtemp" => live.first(),
                "odometer" => live.get(1),
                "gear" => live.get(2),
                "tripmeter" => live.get(3),
                "runhours" => live.get(4),
                "compass" => live.get(5),
                "clock" => live.get(6),
                _ => None,
            };
            let src = match (&w.template, live_text.or(w.value.as_ref())) {
                (Some(t), Some(value)) => {
                    let mut parts = value.split('|');
                    let (a, b) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
                    self.templates.get(t).map_or(String::new(), |tpl| tpl.replace("%0", a).replace("%1", b))
                }
                _ => w.markup.clone(),
            };
            let r = w.rect;
            let rect = [r[0] * SUPER, (DESIGN[1] - r[3]) * SUPER, (r[2] - r[0]) * SUPER, (r[3] - r[1]) * SUPER];
            self.ui.markup(vfs, &mut canvas, &src, rect, SUPER);
        }
        canvas.reduce(self.size.0, self.size.1)
    }
}

pub(crate) fn dump_png(dir: &str, name: &str, size: (usize, usize), rgba: &[u8]) {
    let _ = std::fs::create_dir_all(dir);
    if let Ok(f) = std::fs::File::create(std::path::Path::new(dir).join(name)) {
        let mut enc = png::Encoder::new(std::io::BufWriter::new(f), size.0 as u32, size.1 as u32);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        if let Ok(mut w) = enc.write_header() {
            let _ = w.write_image_data(rgba);
        }
    }
}

/// Reverses the rows. The screen mesh's texture coordinates run bottom up, the way the game's
/// own render target for the screen is laid out, so the picture goes to the texture upside down.
fn flip_rows(rgba: &mut [u8], w: usize) {
    let row = w * 4;
    let rows = rgba.len() / row;
    for y in 0..rows / 2 {
        let (a, b) = rgba.split_at_mut((rows - 1 - y) * row);
        a[y * row..(y + 1) * row].swap_with_slice(&mut b[..row]);
    }
}

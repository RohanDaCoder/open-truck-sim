//! The route advisor of `ots play`, drawn from the game's own layout scripts:
//! the GPS panel at the bottom right (`/ui/adviser_gps.sii`) and the
//! tachometer with its lamp bar at the bottom left
//! (`/ui/adviser_tachometer.sii`), plus the world map on M.
//!
//! The scripts give every rectangle, text style, icon and needle. What they
//! do not give is which simulation value goes into which unit and when a
//! unit is shown: that is in the game's code. The table in [`Adviser::draw`]
//! binds unit ids to our truck by hand; `docs/ui.md` lists the ids.
//!
//! Units with nothing behind them yet are left out instead of showing made-up
//! values: fatigue and rest time, time to destination, cruise control, turn
//! signals, beams, and every lamp but the parking brake. Fuel shows a full
//! bar (no fuel simulation yet).

use std::collections::HashMap;
use std::fmt::Write;
use std::path::Path;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use wts_drive::TruckState;
use wts_formats::vfs::Vfs;
use wts_nav::Graph;
use wts_render::Renderer;
use wts_render::overlay::{Overlay, TextBuf};

use super::adviser_parity::{self, AdvisorClock, DialTickSpec, MEASURED_PANEL_ALPHA};
use super::map::{MINI_STEPS, MapData, MapStyle, WorldMap};
use super::{Assets, DESIGN_HEIGHT, DESIGN_WIDTH, Img, Markup, Script, script_number};

/// What the window's keys and mouse asked for since the last frame.
#[derive(Clone, Copy, Default)]
pub struct UiInput {
    pub map_toggle: bool,
    pub zoom_cycle: bool,
    /// Wheel steps, positive zooms in.
    pub wheel: f32,
    /// Mouse movement with the left button down, pixels.
    pub drag: [f32; 2],
    pub cursor: [f32; 2],
}

#[derive(Clone, Copy, PartialEq)]
enum Widget {
    Gps,
    Tachometer,
    Lamps,
}

enum Kind {
    /// A rounded panel in the color of the unit's value.
    Panel([u8; 4]),
    /// Markup with the unit's own `|`-separated value as arguments.
    Text(Markup, Vec<String>),
    Map,
    /// An indicator of the tachometer's bottom row: the button template's normal and lit looks.
    Lamp(Markup, Markup),
    Needle { img: Img, angles: [f32; 2], values: [f32; 2], reference: [f32; 2] },
}

struct Item {
    widget: Widget,
    id: i32,
    layer: i32,
    coords: [f32; 4],
    /// Freight hook: where the unit sits while a job's route is up (the script's own place; `coords` is the place without the destination row).
    routed: [f32; 4],
    kind: Kind,
}

pub struct Adviser {
    assets: Assets,
    items: Vec<Item>,
    map: MapData,
    world: WorldMap,
    arrow: Option<Img>,
    tick: Option<Img>,
    tick_spec: DialTickSpec,
    dial_color: [u8; 4],
    font_normal: Option<usize>,
    font_small: Option<usize>,
    /// Where the dial's numbers sit: offset of the template number from the needle's pivot, design units.
    dial_label: [f32; 2],
    metric: bool,
    /// The dial ends at this engine speed.
    rpm_scale: f32,
    zoom_step: usize,
    /// The world clock's hour (`daynight.rs`); none while the light stands at the fixed frame's hour.
    hours: Option<f32>,
    clock: AdvisorClock,
    /// The truck's lights are on (the low beam lamp).
    lights: bool,
    /// `OTS_HUD=all`: the parking brake lamp is drawn whatever the brake does (pictures).
    pub lamp_test: bool,
    /// The speed limit shown, and seconds since the lane under the truck was looked up.
    limit: u32,
    limit_age: f64,
}

/// The hour of the fixed light `ots play` shows without `--time` (`daynight.rs` starts its clock there).
const FIXED_HOUR: f32 = 13.0;

/// How opaque `FF1E1E1E` panels are, 0 to 255: measured on stock screenshots.
const PANEL_ALPHA: u8 = MEASURED_PANEL_ALPHA;

/// Units that have no source in our simulation yet, or that the game shows
/// only in states we do not have.
const HIDDEN: [i32; 10] = [1770, 1108, 1104, 1103, 1107, 1106, 2311, 2312, 2313, 2110];

impl Adviser {
    pub fn new(vfs: &Arc<Vfs>, game: &Path, o: &mut Overlay, r: &mut Renderer, graph: &Graph, rpm_limit: f32, metric: bool) -> Result<Adviser> {
        let mut assets = Assets::new(vfs)?;
        let mut items = Vec::new();
        let mut dial_label = [-54.5, 22.0];
        let mut tick_spec = DialTickSpec::default();
        // The indicator looks: `n_pml` is the lamp off, `p_pml` the lamp lit.
        let buttons: HashMap<String, (String, String)> = wts_formats::defs::units(vfs, "/ui/template/button.sii")
            .into_iter()
            .filter_map(|u| Some((super::header(&u).1, (u.get("n_pml")?.to_string(), u.get("p_pml")?.to_string()))))
            .filter(|(name, _)| name.starts_with("btn.adv_"))
            .collect();
        let roots: [(&str, Widget, &[&str]); 2] = [("/ui/adviser_gps.sii", Widget::Gps, &["_nameless._.adviser.widget"]), ("/ui/adviser_tachometer.sii", Widget::Tachometer, &["_nameless._.tachometer.widget", "_nameless._.indicator.widget"])];
        for (path, widget, groups) in roots {
            let script = Script::load(vfs, path)?;
            let electric = script.by_id(2200).map(|e| e.name.clone());
            // The script is laid out with the time-to-destination row (1200) under the map. Without a
            // route stock hides the row and the map reaches the panel's bottom, with the margin it has
            // at the sides; the zoom key (group 1400) sits in the map's corner and moves down with it.
            let grow = match (script.by_id(1001), script.by_id(1700)) {
                (Some(panel), Some(map)) if widget == Widget::Gps => (map.coords[3] - panel.coords[3] - (map.coords[0] - panel.coords[0])).max(0.0),
                _ => 0.0,
            };
            let zoom_group = script.by_id(1400).map(|e| e.name.clone());
            let pivot = script.by_id(2101).map(|e| [(e.coords[0] + e.coords[1]) * 0.5, (e.coords[2] + e.coords[3]) * 0.5]);
            if let (Some(p), Some(label)) = (pivot, script.by_id(2180)) {
                dial_label = [(label.coords[0] + label.coords[1]) * 0.5 - p[0], p[1] - (label.coords[2] + label.coords[3]) * 0.5];
            }
            if widget == Widget::Tachometer {
                tick_spec = DialTickSpec::from_script(&script);
            }
            for e in &script.elements {
                let Some(group) = groups.iter().position(|g| script.under(e, g)) else { continue };
                if HIDDEN.contains(&e.id) || electric.as_deref().is_some_and(|g| script.under(e, g)) || e.id == 2180 {
                    continue;
                }
                let widget = if widget == Widget::Tachometer && group == 1 { Widget::Lamps } else { widget };
                let layer = e.unit.get("layer").and_then(|v| v.trim().parse().ok()).unwrap_or(0);
                let value: Vec<String> = e.unit.get("value").unwrap_or("").split('|').map(str::to_string).collect();
                let kind = match e.kind.as_str() {
                    "ui::text_common" => {
                        let template = e.unit.get("look_template").unwrap_or("");
                        if e.id == 1200 {
                            // Freight hook: the destination row. Its value is the row's own markup (the icon, then a sample time); the text after the last tag is ours.
                            let own = value[0].rfind('>').map_or(String::new(), |i| value[0][..=i].to_string());
                            let Some(text) = assets.template(template).map(|t| t.replace("%0", &format!("{own}%0"))) else { continue };
                            Kind::Text(assets.compile(vfs, o, r, &text), Vec::new())
                        } else if template == "txt.window.bcg_rect4" {
                            // Opaque script panels take `PANEL_ALPHA`; translucent boxes (e.g. `9A595959` speed box) keep their alpha.
                            let rgba = assets.color(&value[0]).unwrap_or([30, 30, 30, 255]);
                            Kind::Panel(adviser_parity::panel_color(rgba, PANEL_ALPHA))
                        } else if let Some(text) = assets.template(template).map(str::to_string) {
                            Kind::Text(assets.compile(vfs, o, r, &text), value)
                        } else {
                            continue;
                        }
                    }
                    "ui::text" => match e.unit.get("text") {
                        // The pump icon beside the fuel bar: the script holds its low-fuel look (red); with fuel in the tank stock shows it in the text color.
                        Some(text) if e.id == 2406 => Kind::Text(assets.compile(vfs, o, r, &text.replace("@@clr_red@@", "@@clr_txt@@")), Vec::new()),
                        Some(text) if !text.is_empty() => Kind::Text(assets.compile(vfs, o, r, &text.to_string()), Vec::new()),
                        _ => continue,
                    },
                    "ui::button_common" => match buttons.get(e.unit.get("look_template").unwrap_or("")) {
                        Some((off, on)) => Kind::Lamp(assets.compile(vfs, o, r, off), assets.compile(vfs, o, r, on)),
                        None => continue,
                    },
                    "ui_map" => Kind::Map,
                    "ui_gauge" => {
                        let n = |k: &str| e.unit.get(k).and_then(script_number).unwrap_or(0.0);
                        let Some(img) = e.unit.get("material").and_then(|m| assets.mat(vfs, o, r, m)) else { continue };
                        Kind::Needle { img, angles: [n("min"), n("max")], values: [n("value_min"), n("value_max")], reference: [n("xref_pos"), n("yref_pos")] }
                    }
                    _ => continue,
                };
                let mut coords = e.coords;
                let routed = e.coords;
                if matches!(kind, Kind::Map) {
                    coords[3] -= grow;
                } else if zoom_group.as_deref().is_some_and(|g| script.under(e, g)) {
                    coords[2] -= grow;
                    coords[3] -= grow;
                }
                items.push(Item { widget, id: e.id, layer, coords, routed, kind });
            }
        }
        anyhow::ensure!(items.iter().any(|i| matches!(i.kind, Kind::Map)), "the route advisor script has no map unit");
        items.sort_by_key(|i| (i.widget as u8, i.layer));
        let style = MapStyle::load(vfs);
        let (segments, sectors) = super::map::build_segments(graph, &style);
        o.set_lines(r, &segments).context("the map's roads")?;
        let cities = Arc::new(Mutex::new(Vec::new()));
        super::map::load_cities(vfs.clone(), game.to_path_buf(), cities.clone());
        println!("ots play: route advisor from the game's UI files; map of {} road segments in {} sectors ({:.1} MiB on the GPU)", segments.len(), sectors.len(), std::mem::size_of_val(&segments[..]) as f64 / 1048576.0);
        let map = MapData { sectors, total: segments.len() as u32, style, cities };
        let arrow = assets.mat(vfs, o, r, "/material/ui/map/player.mat");
        let tick = assets.mat(vfs, o, r, &tick_spec.material);
        let dial_color = assets.color("@@clr_txt@@").unwrap_or([236, 236, 236, 255]);
        let font_normal = assets.load_font(vfs, o, r, "/font/normal.font");
        let font_small = assets.load_font(vfs, o, r, "/font/small.font");
        // Round engine limit up to the next 500 rpm dial step (`2000 -> 2000`, `2100..2500 -> 2500`).
        let rpm_scale = adviser_parity::rpm_dial_scale(rpm_limit);
        Ok(Adviser { assets, items, map, world: WorldMap::new(), arrow, tick, tick_spec, dial_color, font_normal, font_small, dial_label, metric, rpm_scale, zoom_step: 0, hours: None, clock: AdvisorClock::new(FIXED_HOUR), lights: false, lamp_test: false, limit: 0, limit_age: f64::INFINITY })
    }

    /// What the world shows this frame: the clock's hour (none while it is off) and whether the truck's lights are on.
    pub fn set_world(&mut self, hours: Option<f32>, lights: bool) {
        self.hours = hours;
        self.lights = lights;
    }

    /// Moves the open world map: `east` and `south` metres from where it is, at `scale` metres per design unit (for pictures).
    pub fn place_map(&mut self, east: f64, south: f64, scale: f64) {
        self.world.place(east, south, scale);
    }

    /// Whether the world map is up.
    pub fn map_open(&self) -> bool {
        self.world.open
    }

    /// Opens the world map (for pictures).
    pub fn open_map(&mut self, pos: [f64; 3]) {
        if !self.world.open {
            self.world.toggle(pos);
        }
    }

    /// Builds this frame's quads. `window` is the window's size in pixels.
    pub fn draw(&mut self, o: &mut Overlay, window: (f32, f32), s: &TruckState, graph: &Graph, dt: f64, input: UiInput) {
        let (w, h) = window;
        let u = h / DESIGN_HEIGHT;
        // The GPS panel keeps to the right edge, the tachometer to the left.
        let right = w - DESIGN_WIDTH * u;
        let [qx, qy, qz, qw] = s.orientation;
        let forward = [-2.0 * (qx * qz + qw * qy), -(1.0 - 2.0 * (qx * qx + qy * qy))];
        if input.zoom_cycle {
            self.zoom_step = (self.zoom_step + 1) % MINI_STEPS;
        }
        if input.map_toggle {
            self.world.toggle(s.position);
        }
        let (day, hours) = self.clock.update(self.hours, dt, self.metric);
        self.limit_age += dt;
        if self.limit_age > 0.25 {
            self.limit_age = 0.0;
            // Junction curves carry no limit: the last road's stays up, as in the game.
            if let Some(hit) = graph.nearest(s.position, 1.0).filter(|hit| hit.distance < 12.0) {
                let e = &graph.edges[hit.edge as usize];
                let kph = f32::from(if e.truck_kph > 0 { e.truck_kph } else { e.speed_kph });
                if kph > 0.0 {
                    self.limit = if self.metric { kph.round() as u32 } else { ((kph / 1.609_344 / 5.0).round() * 5.0) as u32 };
                }
            }
        }

        // The texts this frame, formatted on the stack.
        let (mut speed, mut limit, mut clock, mut gear): (TextBuf<8>, TextBuf<8>, TextBuf<24>, TextBuf<8>) = (TextBuf::new(), TextBuf::new(), TextBuf::new(), TextBuf::new());
        let (factor, unit) = if self.metric { (3.6, "km/h") } else { (2.236_936, "mph") };
        let _ = write!(speed, "{:.0}", (f64::from(s.speed) * factor).abs());
        let _ = write!(limit, "{}", self.limit);
        adviser_parity::format_clock(&mut clock, day, hours, self.metric);
        match s.gear {
            g if g < 0 => drop(gear.write_str("R")),
            0 => drop(gear.write_str("N")),
            g => drop(write!(gear, "D{g}")),
        }
        let parking = s.flags & 2 != 0 || self.lamp_test;

        // Freight hook (ui/route.rs): with a job's route up, the destination row shows and the map makes room for it.
        let mut route_row: TextBuf<64> = TextBuf::new();
        let has_route = super::route::row(&mut route_row);
        if let Some((open, center, scale)) = super::route::take_map() {
            self.world.show(open, center, scale);
        }
        let assets = &self.assets;
        let mut lamp_x = 0.0f32;
        for item in &self.items {
            let shift = if item.widget == Widget::Gps { right } else { 0.0 };
            let [l, r, t, b] = if has_route { item.routed } else { item.coords };
            let mut rect = [l * u + shift, h - t * u, (r - l) * u, (t - b) * u];
            if item.widget == Widget::Lamps {
                // The lamp bar holds only the lamps that are on, packed from the left.
                let hazard = crate::truck_lights::last().hazard; // lights hook (truck_lights.rs): the hazard lamp
                if !parking && !hazard {
                    continue;
                }
                match item.id {
                    1001 => rect[2] = (7.0 + 24.0 + 7.0 + if parking && hazard { 27.0 } else { 0.0 }) * u,
                    1030 | 1080 if (item.id == 1030 && parking) || (item.id == 1080 && hazard) => {
                        rect[0] = (172.0 + 7.0) * u + lamp_x;
                        lamp_x += rect[2] + 3.0 * u;
                    }
                    _ => continue,
                }
            }
            match &item.kind {
                Kind::Panel(color) => panel(o, rect, 4.0 * u, *color),
                Kind::Map => {
                    self.map.mini(o, rect, s.position, forward, self.zoom_step, u, self.arrow.as_ref());
                }
                Kind::Text(markup, own) => {
                    let white = "@@clr_white@@";
                    let mut args: [&str; 4] = [""; 4];
                    for (i, v) in own.iter().take(4).enumerate() {
                        args[i] = v.as_str();
                    }
                    match item.id {
                        1301 | 2301 => args = [speed.as_str(), unit, white, ""],
                        1302 if self.limit == 0 => continue,
                        1302 => args[0] = limit.as_str(),
                        1101 => args[0] = clock.as_str(),
                        1401 => args[0] = "F5",
                        1200 if !has_route => continue,
                        1200 => args[0] = route_row.as_str(),
                        2302 => args[0] = gear.as_str(),
                        2403 => args = ["1.0", white, "", ""],
                        _ => {}
                    }
                    assets.draw(o, markup, &args, rect, u, if item.id == 2001 { f32::from(PANEL_ALPHA) / 255.0 } else { 1.0 });
                }
                Kind::Lamp(off, on) => {
                    // The low beam from the light switch; turn signals and the high beam from `truck_lights.rs`.
                    let lit = crate::truck_lights::lamp(item.id).unwrap_or(item.id == 2402 && self.lights); // lights hook (truck_lights.rs)
                    assets.draw(o, if lit { on } else { off }, &[""; 4], rect, u, 1.0);
                }
                Kind::Needle { img, angles, values, reference } => {
                    let pivot = [rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5];
                    let angle = |rpm: f32| (angles[0] + (angles[1] - angles[0]) * (rpm / self.rpm_scale).clamp(0.0, 1.0)).to_radians();
                    let _ = values;
                    // The dial: a mark and a number every 500 rpm from 0, using `id: 2110` geometry from `adviser_tachometer.sii`.
                    let radius = (self.dial_label[0] * self.dial_label[0] + self.dial_label[1] * self.dial_label[1]).sqrt() * u;
                    let tick_angles = self.tick_spec.angles_deg;
                    let tick_angle = |rpm: f32| (tick_angles[0] + (tick_angles[1] - tick_angles[0]) * (rpm / self.rpm_scale).clamp(0.0, 1.0)).to_radians();
                    let mut mark = 0.0;
                    while mark <= self.rpm_scale + 1.0 {
                        let a = tick_angle(mark);
                        if let Some(tick) = &self.tick {
                            needle(o, tick, pivot, self.tick_spec.reference, a, u);
                        }
                        if let Some(font) = self.font_small.map(|f| assets.font(f)) {
                            let mut text: TextBuf<4> = TextBuf::new();
                            let _ = write!(text, "{:.0}", mark / 100.0);
                            let px = font.scale * u;
                            let at = adviser_parity::dial_label_origin(pivot, a, radius, font.width(px, text.as_str()), font.ascent * px);
                            font.draw(o, at[0], at[1], px, self.dial_color, text.as_str());
                        }
                        mark += 500.0;
                    }
                    needle(o, img, pivot, *reference, angle(s.rpm), u);
                }
            }
        }

        if self.world.open {
            self.world.input(&self.map.style, window, u, input.drag, input.wheel, input.cursor);
            self.world.draw(o, &self.map, window, u, s.position, forward, self.font_normal.map(|f| assets.font(f)), self.arrow.as_ref());
        }
    }
}

/// A needle or dial mark: the image hangs below the pivot with its near edge
/// `-reference[1]` units out and its left edge `reference[0]` units left of
/// the axis, then turns clockwise by `angle` (0 points down). Which edge the
/// reference means is not written anywhere; the near edge matches a stock picture.
fn needle(o: &mut Overlay, img: &Img, pivot: [f32; 2], reference: [f32; 2], angle: f32, u: f32) {
    let (c, s) = (angle.cos(), angle.sin());
    let corner = |x: f32, y: f32| [pivot[0] + (x * c - y * s) * u, pivot[1] + (x * s + y * c) * u];
    let (w, h) = (img.natural[0], img.natural[1]);
    let (x0, y0) = (-reference[0], -reference[1]);
    let (x1, y1) = (x0 + w, y0 + h);
    for (atlas, tint) in img.layers.iter().flatten() {
        o.image_corners(*atlas, [corner(x0, y0), corner(x1, y0), corner(x0, y1), corner(x1, y1)], [0.0, 0.0, 1.0, 1.0], *tint);
    }
}

/// A rectangle with rounded corners of `radius` pixels, from solid strips.
pub fn panel(o: &mut Overlay, [x, y, w, h]: [f32; 4], radius: f32, color: [u8; 4]) {
    let (x, y, w, h) = (x.round(), y.round(), w.round(), h.round());
    let rows = radius.round().clamp(0.0, 12.0).min(h * 0.5) as i32;
    let rad = rows as f32;
    for i in 0..rows {
        // How far the corner's arc is from the side on this row of pixels.
        let dy = rad - (i as f32 + 0.5);
        let inset = (rad - (rad * rad - dy * dy).max(0.0).sqrt()).round();
        o.rect(x + inset, y + i as f32, w - 2.0 * inset, 1.0, color);
        o.rect(x + inset, y + h - 1.0 - i as f32, w - 2.0 * inset, 1.0, color);
    }
    o.rect(x, y + rad, w, h - 2.0 * rad, color);
}

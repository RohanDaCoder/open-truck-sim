//! The driving dashboard of `ots play`, drawn with `wts_render::overlay`.
//!
//! Bottom right: speed (mph; km/h when the game is ETS2), range and gear
//! (R, N, D with the gear number; grey while a shift is in progress), an rpm
//! bar with the engine's limit from the truck data, the parking brake lamp
//! and a fuel placeholder. Top centre: the notice line. Top left: the
//! frame-time readout (F3). Bottom left: the key help (F1).
//!
//! Everything scales with the window's height (the unit is 1/900 of it) and
//! sits on dark panels, so it reads the same over road, truck or bright sky.
//!
//! `wts-drive` does not report a cruise control or a retarder state in
//! `TruckState` (12-05), so the dashboard shows neither.
//!
//! Other code posts a notice with [`notice`] or [`notice_fmt`] from any
//! thread: a fixed queue of [`NOTICE_CAPACITY`] lines of at most
//! [`NOTICE_BYTES`] bytes, no allocation. A full queue drops its oldest line.
//!
//! Environment: `OTS_HUD=0` turns the overlay off (for cost comparisons),
//! `OTS_HUD=all` starts with the help, the frame-time readout and a test
//! notice on (for pictures).

use std::fmt::Write;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use anyhow::Result;
use winit::keyboard::KeyCode;
use wts_drive::{TruckSpec, TruckState};
use wts_render::Renderer;
use wts_render::overlay::{Overlay, TextBuf, system_font};

/// Notices that can wait at once.
pub const NOTICE_CAPACITY: usize = 8;
/// Longest notice, bytes; the rest is cut off.
pub const NOTICE_BYTES: usize = 96;

static SHOW_HELP: AtomicBool = AtomicBool::new(true);
static SHOW_TIMES: AtomicBool = AtomicBool::new(false);

struct Notices {
    lines: [TextBuf<NOTICE_BYTES>; NOTICE_CAPACITY],
    first: usize,
    len: usize,
}

static NOTICES: Mutex<Option<Notices>> = Mutex::new(None);

/// Shows a line at the top of the window for a few seconds, for example
/// "teleported to Reno" or "wheel connected". Any thread; does not allocate.
pub fn notice(text: &str) {
    notice_fmt(format_args!("{text}"));
}

/// [`notice`] with formatting: `hud::notice_fmt(format_args!("teleported to {city}"))`.
pub fn notice_fmt(args: std::fmt::Arguments<'_>) {
    let Ok(mut guard) = NOTICES.lock() else { return };
    let q = guard.get_or_insert_with(|| Notices { lines: std::array::from_fn(|_| TextBuf::new()), first: 0, len: 0 });
    if q.len == NOTICE_CAPACITY {
        q.first = (q.first + 1) % NOTICE_CAPACITY;
        q.len -= 1;
    }
    let line = &mut q.lines[(q.first + q.len) % NOTICE_CAPACITY];
    line.clear();
    let _ = line.write_fmt(args);
    q.len += 1;
}

/// Takes the oldest waiting notice into `out`; false when none waits.
fn next_notice(out: &mut TextBuf<NOTICE_BYTES>) -> (bool, usize) {
    let Ok(mut guard) = NOTICES.lock() else { return (false, 0) };
    let Some(q) = guard.as_mut() else { return (false, 0) };
    if q.len == 0 {
        return (false, 0);
    }
    out.clear();
    let _ = out.write_str(q.lines[q.first].as_str());
    q.first = (q.first + 1) % NOTICE_CAPACITY;
    q.len -= 1;
    (true, q.len)
}

/// A key the window got: F1 toggles the help line, F3 the frame-time readout.
pub fn key(code: KeyCode) {
    match code {
        KeyCode::F1 => drop(SHOW_HELP.fetch_xor(true, Ordering::Relaxed)),
        KeyCode::F3 => drop(SHOW_TIMES.fetch_xor(true, Ordering::Relaxed)),
        _ => {}
    }
}

const HELP_1: &str = "W/S throttle, brake    A/D steer    E/Q range up, down    C camera    P parking brake    R reset";
const HELP_2: &str = "F1 this help    F3 frame time    F12 picture    Esc quit";

const TEXT: [u8; 4] = [240, 242, 245, 255];
const DIM: [u8; 4] = [176, 182, 192, 255];
const PANEL: [u8; 4] = [8, 10, 14, 235];
const RED: [u8; 4] = [225, 50, 40, 255];
/// Faces of the overlay's font atlas.
const SMALL: usize = 0;
const MEDIUM: usize = 1;
const BIG: usize = 2;

struct Inner {
    overlay: Overlay,
    /// Window height the text sizes were made for.
    height: u32,
    metric: bool,
    /// `OTS_HUD=all`: a test notice is always up.
    test: bool,
    rpm_limit: f32,
    rpm_scale: f32,
    /// The notice on screen and the seconds it still has.
    notice: TextBuf<NOTICE_BYTES>,
    notice_left: f64,
    /// Frame times since the readout last changed, and what it shows.
    acc_ms: f64,
    acc_n: u32,
    acc_worst: f64,
    acc_gpu: f64,
    shown: [f64; 4],
    since: f64,
    /// Totals for the end-of-run line.
    frames: u64,
    build_us: u64,
    gpu_ms_sum: f64,
    quads_max: u32,
}

/// The dashboard. Without a font or with `OTS_HUD=0` it is there but draws nothing.
pub struct Hud {
    inner: Option<Inner>,
}

fn text_sizes(height: u32) -> [f32; 3] {
    let u = height as f32 / 900.0;
    [17.0 * u, 24.0 * u, 52.0 * u]
}

impl Hud {
    /// `window` is the window's size in pixels; `game` the game folder (ETS2 gets km/h).
    pub fn new(r: &mut Renderer, window: (u32, u32), spec: &TruckSpec, game: &Path) -> Hud {
        let mode = std::env::var("OTS_HUD").unwrap_or_default();
        if mode == "0" {
            return Hud { inner: None };
        }
        if mode == "all" {
            SHOW_TIMES.store(true, Ordering::Relaxed);
            notice("teleported to Reno (test notice)");
        }
        let height = window.1.max(1);
        let overlay = match system_font().and_then(|font| Overlay::new(r, &font, &text_sizes(height))) {
            Ok(o) => o,
            Err(e) => {
                eprintln!("ots play: no dashboard: {e:#}");
                return Hud { inner: None };
            }
        };
        let metric = game.join("bin/win_x64/eurotrucks2.exe").is_file() || game.to_string_lossy().to_lowercase().contains("euro truck");
        let rpm_limit = spec.engine.rpm_limit.max(500.0);
        // The bar ends at the next 500 rpm mark past the limit.
        let rpm_scale = ((rpm_limit / 500.0).floor() + 1.0) * 500.0;
        Hud {
            inner: Some(Inner {
                overlay,
                height,
                metric,
                test: mode == "all",
                rpm_limit,
                rpm_scale,
                notice: TextBuf::new(),
                notice_left: 0.0,
                acc_ms: 0.0,
                acc_n: 0,
                acc_worst: 0.0,
                acc_gpu: 0.0,
                shown: [0.0; 4],
                since: f64::INFINITY,
                frames: 0,
                build_us: 0,
                gpu_ms_sum: 0.0,
                quads_max: 0,
            }),
        }
    }

    /// The overlay to hand to `Presenter::present_with`.
    pub fn overlay(&mut self) -> Option<&mut Overlay> {
        self.inner.as_mut().map(|i| &mut i.overlay)
    }

    /// Builds this frame's dashboard. `window` is the swapchain size, `dt`
    /// the last frame's time in seconds, `gpu_ms` the scene's GPU time.
    pub fn frame(&mut self, r: &mut Renderer, window: (u32, u32), s: &TruckState, dt: f64, gpu_ms: f64) -> Result<()> {
        let Some(h) = self.inner.as_mut() else { return Ok(()) };
        if window.0 == 0 || window.1 == 0 {
            return Ok(());
        }
        if window.1 != h.height {
            h.overlay.set_text_sizes(r, &text_sizes(window.1))?;
            h.height = window.1;
        }
        wts_trace::span!("hud build");
        let started = Instant::now();
        h.build(window, s, dt, gpu_ms);
        h.frames += 1;
        h.build_us += started.elapsed().as_micros() as u64;
        h.gpu_ms_sum += h.overlay.gpu_ms();
        h.quads_max = h.quads_max.max(h.overlay.quad_count());
        Ok(())
    }

    /// Before a picture is read back: draws the dashboard onto the frame.
    pub fn shot(&mut self, r: &mut Renderer) -> Result<()> {
        match self.inner.as_mut() {
            Some(h) => h.overlay.draw_on_frame(r),
            None => Ok(()),
        }
    }

    /// Prints the dashboard's cost over the run and frees it.
    pub fn finish(self, r: &mut Renderer) {
        let Some(h) = self.inner else {
            println!("dashboard: off");
            return;
        };
        let n = h.frames.max(1) as f64;
        println!(
            "dashboard: GPU mean {:.4} ms, CPU build mean {:.1} us, at most {} quads in a frame, {} dropped, 1 draw call",
            h.gpu_ms_sum / n,
            h.build_us as f64 / n,
            h.quads_max,
            h.overlay.dropped
        );
        h.overlay.destroy(r);
    }
}

impl Inner {
    fn build(&mut self, window: (u32, u32), s: &TruckState, dt: f64, gpu_ms: f64) {
        let (w, h) = (window.0 as f32, window.1 as f32);
        let u = h / 900.0;
        let px = |v: f32| (v * u).round();
        let o = &mut self.overlay;
        o.begin(w, h);
        let (small, medium, big) = (o.line_height(SMALL), o.line_height(MEDIUM), o.line_height(BIG));
        let (pad, m) = (px(24.0), px(14.0));
        let mut buf: TextBuf<128> = TextBuf::new();

        // ---- the dashboard, bottom right
        let bar_h = px(14.0);
        let panel_w = px(380.0);
        let panel_h = m + big + px(4.0) + bar_h + px(5.0) + small + px(8.0) + small + m;
        let (x0, y0) = (w - pad - panel_w, h - pad - panel_h);
        let (left, right) = (x0 + m, x0 + panel_w - m);
        o.rect(x0, y0, panel_w, panel_h, PANEL);
        let mut y = y0 + m;
        // Range and gear.
        let shifting = s.flags & 1 != 0;
        match s.gear {
            g if g < 0 => drop(buf.write_str("R")),
            0 => drop(buf.write_str("N")),
            g => drop(write!(buf, "D{g}")),
        }
        o.text(BIG, left, y, if shifting { DIM } else { TEXT }, buf.as_str());
        // Speed, right-aligned, with its unit.
        let (factor, unit) = if self.metric { (3.6, "km/h") } else { (2.236_936, "mph") };
        let unit_w = o.text_width(SMALL, unit);
        o.text(SMALL, right - unit_w, y + big - small - px(7.0), DIM, unit);
        buf.clear();
        let _ = write!(buf, "{:.0}", (f64::from(s.speed) * factor).abs());
        let speed_w = o.text_width(BIG, buf.as_str());
        o.text(BIG, right - unit_w - px(8.0) - speed_w, y, TEXT, buf.as_str());
        y += big + px(4.0);
        // The rpm bar: the part past the engine's limit is red.
        let bar_w = right - left;
        let at = |rpm: f32| (bar_w * (rpm / self.rpm_scale).clamp(0.0, 1.0)).round();
        let limit_x = at(self.rpm_limit);
        o.rect(left, y, bar_w, bar_h, [58, 62, 70, 255]);
        o.rect(left + limit_x, y, bar_w - limit_x, bar_h, [120, 28, 24, 255]);
        let fill = at(s.rpm);
        o.rect(left, y, fill.min(limit_x), bar_h, TEXT);
        if fill > limit_x {
            o.rect(left + limit_x, y, fill - limit_x, bar_h, RED);
        }
        let mut mark = 500.0;
        while mark < self.rpm_scale {
            o.rect(left + at(mark) - px(1.0), y, px(2.0).max(1.0), bar_h, [8, 10, 14, 255]);
            mark += 500.0;
        }
        y += bar_h + px(5.0);
        buf.clear();
        // The number sits right-aligned in a four-digit field, so "rpm" stays still.
        let _ = write!(buf, "{:.0}", s.rpm.clamp(0.0, 9999.0));
        let field = left + 4.0 * o.digit_width(SMALL);
        o.text_right(SMALL, field, y, TEXT, buf.as_str());
        o.text(SMALL, field, y, TEXT, " rpm");
        buf.clear();
        let _ = write!(buf, "limit {:.0}", self.rpm_limit);
        let limit_w = o.text_width(SMALL, buf.as_str());
        o.text(SMALL, right - limit_w, y, DIM, buf.as_str());
        y += small + px(8.0);
        // Lamps: parking brake, then the fuel placeholder.
        let parking = s.flags & 2 != 0;
        let label = "P BRAKE";
        let lamp_w = o.text_width(SMALL, label) + px(12.0);
        if parking {
            o.rect(left, y - px(1.0), lamp_w, small + px(2.0), RED);
        }
        o.text(SMALL, left + px(6.0), y, if parking { [255, 255, 255, 255] } else { [128, 134, 144, 255] }, label);
        let fuel = "FUEL  n/a";
        let fuel_w = o.text_width(SMALL, fuel);
        o.text(SMALL, right - fuel_w, y, DIM, fuel);

        // ---- the notice line, top centre: the next one is taken here, drawn below
        self.notice_left -= dt;
        if self.notice_left <= 0.0 {
            if self.test {
                notice("teleported to Reno (test notice)");
            }
            let (got, waiting) = next_notice(&mut self.notice);
            // A line gives way sooner when more are waiting.
            self.notice_left = if !got {
                0.0
            } else if waiting > 0 {
                1.5
            } else {
                3.5
            };
        }
        // Right and bottom edge of the frame-time readout, for the notice to keep clear of.
        let mut readout = (0.0f32, 0.0f32);

        // ---- the frame-time readout, top left: refreshed four times a second
        self.acc_ms += dt * 1e3;
        self.acc_worst = self.acc_worst.max(dt * 1e3);
        self.acc_gpu += gpu_ms;
        self.acc_n += 1;
        self.since += dt;
        if self.since >= 0.25 {
            let n = f64::from(self.acc_n.max(1));
            self.shown = [self.acc_ms / n, self.acc_worst, self.acc_gpu / n, o.gpu_ms()];
            (self.acc_ms, self.acc_worst, self.acc_gpu, self.acc_n, self.since) = (0.0, 0.0, 0.0, 0, 0.0);
        }
        if SHOW_TIMES.load(Ordering::Relaxed) {
            let [mean, worst, gpu, own] = self.shown;
            // Each number is right-aligned in its own field, so nothing moves as digits change.
            let cell = 5.0 * o.digit_width(SMALL);
            let parts: [(&str, f64, usize); 5] = [("frame", mean, 1), (" ms    fps", 1000.0 / mean.max(1e-3), 0), ("    worst", worst, 1), (" ms    GPU", gpu, 1), (" ms    overlay", own, 2)];
            let labels: f32 = parts.iter().map(|p| o.text_width(SMALL, p.0)).sum::<f32>() + o.text_width(SMALL, " ms");
            let ty = pad + px(6.0);
            o.rect(pad, pad, labels + 5.0 * cell + 2.0 * m, small + px(12.0), PANEL);
            let mut x = pad + m;
            for (label, value, decimals) in parts {
                x = o.text(SMALL, x, ty, DIM, label) + cell;
                buf.clear();
                let _ = write!(buf, "{:.*}", decimals, value.clamp(0.0, 9999.0));
                o.text_right(SMALL, x, ty, TEXT, buf.as_str());
            }
            o.text(SMALL, x, ty, DIM, " ms");
            readout = (pad + labels + 5.0 * cell + 2.0 * m, pad + small + px(12.0));
        }
        if self.notice_left > 0.0 {
            let fade = (self.notice_left / 0.4).clamp(0.0, 1.0) as f32;
            let alpha = |c: [u8; 4]| [c[0], c[1], c[2], (f32::from(c[3]) * fade) as u8];
            let tw = o.text_width(MEDIUM, self.notice.as_str());
            let (bw, bh) = (tw + 2.0 * m, medium + px(12.0));
            let bx = ((w - bw) * 0.5).round();
            // Under the frame-time readout when the two would touch.
            let by = if bx < readout.0 + px(8.0) { readout.1 + px(8.0) } else { pad };
            o.rect(bx, by, bw, bh, alpha(PANEL));
            o.text(MEDIUM, bx + m, by + px(6.0), alpha(TEXT), self.notice.as_str());
        }

        // ---- the key help, bottom left: one line when it fits beside the dashboard
        if SHOW_HELP.load(Ordering::Relaxed) {
            let room = x0 - pad - pad - 2.0 * m;
            let gap = "      ";
            let one = o.text_width(SMALL, HELP_1) + o.text_width(SMALL, gap) + o.text_width(SMALL, HELP_2);
            if one <= room {
                let by = h - pad - small - px(12.0);
                o.rect(pad, by, one + 2.0 * m, small + px(12.0), PANEL);
                let end = o.text(SMALL, pad + m, by + px(6.0), TEXT, HELP_1);
                let end = o.text(SMALL, end, by + px(6.0), TEXT, gap);
                o.text(SMALL, end, by + px(6.0), DIM, HELP_2);
            } else {
                let tw = o.text_width(SMALL, HELP_1).max(o.text_width(SMALL, HELP_2));
                let bh = 2.0 * small + px(16.0);
                let by = h - pad - bh;
                o.rect(pad, by, tw + 2.0 * m, bh, PANEL);
                o.text(SMALL, pad + m, by + px(6.0), TEXT, HELP_1);
                o.text(SMALL, pad + m, by + px(10.0) + small, DIM, HELP_2);
            }
        }
    }
}

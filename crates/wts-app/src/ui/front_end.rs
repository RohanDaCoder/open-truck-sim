//! `ots menu`: the stock game's front end before the world, drawn from the player's own install.
//!
//! One window, one overlay, no world. A page (main menu, career selection, new career, ...) is a
//! stock layout script ([`super::screen`]) plus the bindings in `menu_*.rs`. Leaving through
//! "Start Career" hands over to `ots play` (`main.rs`), with the choices in [`Outcome`].
//!
//! ```text
//! ots menu [--size WxH] [--hidden]                          interactive
//! ots menu --shot FILE.png [--size WxH] [--do click:ID,...]  one picture, no window (the overlay on a cleared frame)
//! ```

use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::platform::pump_events::{EventLoopExtPumpEvents, PumpStatus};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{Window, WindowId};
use wts_formats::vfs::Vfs;
use wts_render::overlay::{Overlay, system_font};
use wts_render::present::Presenter;
use wts_render::{Camera, Options, Renderer};

use super::menu_main::{self, MainAction, MainMenu};
use super::menu_profile::{self, Wizard};
use super::screen::{Fit, Locale, Templates};
use super::Assets;
use crate::{Common, take};

/// How the front end ended.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// Into the world (`ots play`).
    Drive,
    Quit,
}

/// What the mouse and keyboard did since the last frame.
#[derive(Default)]
struct Input {
    cursor: [f32; 2],
    down: bool,
    clicked: bool,
    keys: Vec<KeyCode>,
    text: String,
    quit: bool,
    resized: bool,
}

pub struct FrontEnd {
    assets: Assets,
    main: MainMenu,
    /// The new-career steps while they are up.
    wizard: Wizard,
    in_wizard: bool,
    /// What the finished wizard chose.
    pub career: Option<menu_profile::NewCareer>,
    fresh: bool,
    selected: Option<i32>,
    pressed: Option<i32>,
    /// A notice for a button whose screen is not built (shown on stderr and in the log line).
    pub outcome: Option<Outcome>,
    pub log: Vec<String>,
}

impl FrontEnd {
    pub fn new(vfs: &Vfs, o: &mut Overlay, r: &mut Renderer, fresh: bool) -> Result<FrontEnd> {
        let mut assets = Assets::new(vfs)?;
        let locale = Locale::load(vfs);
        let templates = Templates::load(vfs);
        let main = MainMenu::new(vfs, &mut assets, &locale, &templates, o, r, fresh)?;
        let wizard = Wizard::new(vfs, &mut assets, o, r)?;
        Ok(FrontEnd { assets, main, wizard, in_wizard: false, career: None, fresh, selected: None, pressed: None, outcome: None, log: Vec::new() })
    }

    fn take(&mut self, id: i32) {
        if self.in_wizard {
            match self.wizard.act(id) {
                menu_profile::Event::Cancel => self.in_wizard = false,
                menu_profile::Event::Done => self.finish(),
                menu_profile::Event::None => {}
            }
            self.selected = None;
            return;
        }
        match MainMenu::act(id) {
            // A profile that has not driven yet goes through the new-career steps first.
            Some(MainAction::Drive) if self.fresh => self.in_wizard = true,
            Some(MainAction::Drive) => self.outcome = Some(Outcome::Drive),
            Some(MainAction::Quit) => self.outcome = Some(Outcome::Quit),
            Some(MainAction::Careers) => self.in_wizard = true,
            Some(MainAction::Load) => self.log.push("load game: not built yet".into()),
            Some(MainAction::Options) => self.log.push("options: not built yet".into()),
            Some(MainAction::Unbuilt(name)) => self.log.push(format!("{name}: not built yet")),
            None => {}
        }
        self.selected = None;
    }

    fn current(&self) -> &super::screen::Screen {
        if self.in_wizard { self.wizard.screen() } else { &self.main.screen }
    }

    fn finish(&mut self) {
        let career = self.wizard.choices.clone();
        self.log.push(career.save());
        self.career = Some(career);
        self.in_wizard = false;
        self.fresh = false;
        self.outcome = Some(Outcome::Drive);
    }

    /// Mouse and keys for one frame, then the frame's quads.
    fn frame(&mut self, o: &mut Overlay, window: (f32, f32), input: &mut Input) {
        let fit = Fit::new(window);
        let at = fit.design(input.cursor);
        let screen = if self.in_wizard { self.wizard.screen() } else { &self.main.screen };
        let hover = screen.hit(at);
        if hover.is_some() {
            self.selected = hover;
        }
        let order = screen.focus_order();
        if self.in_wizard && !input.text.is_empty() {
            let t = std::mem::take(&mut input.text);
            self.wizard.type_text(&t);
        }
        input.text.clear();
        for k in std::mem::take(&mut input.keys) {
            let at = self.selected.and_then(|s| order.iter().position(|&i| i == s));
            match k {
                KeyCode::ArrowDown | KeyCode::Tab => self.selected = order.get(at.map_or(0, |i| (i + 1) % order.len())).copied(),
                KeyCode::ArrowUp => self.selected = order.get(at.map_or(0, |i| (i + order.len() - 1) % order.len())).copied(),
                KeyCode::ArrowLeft if self.in_wizard => self.wizard.arrow(-1),
                KeyCode::ArrowRight if self.in_wizard => self.wizard.arrow(1),
                KeyCode::Backspace if self.in_wizard => self.wizard.backspace(),
                KeyCode::Escape if self.in_wizard => self.take(9001),
                KeyCode::Enter | KeyCode::NumpadEnter if self.in_wizard => {
                    match self.wizard.enter() {
                        menu_profile::Event::Cancel => self.in_wizard = false,
                        menu_profile::Event::Done => self.finish(),
                        menu_profile::Event::None => {}
                    }
                    self.selected = None;
                }
                KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Space => {
                    if let Some(s) = self.selected {
                        self.take(s);
                    }
                }
                _ => {}
            }
        }
        self.pressed = if input.down { hover } else { None };
        if std::mem::take(&mut input.clicked)
            && let Some(id) = hover
        {
            self.take(id);
        }
        o.begin(window.0, window.1);
        o.rect(0.0, 0.0, window.0, window.1, [0, 0, 0, 255]);
        let screen = if self.in_wizard { self.wizard.screen() } else { &self.main.screen };
        screen.draw(o, &self.assets, fit, self.selected, self.pressed);
        if !self.in_wizard {
            // Our own small mark, in our own text: this is Open Truck Sim, not the stock game.
            o.text(0, fit.ox + 14.0 * fit.u, fit.oy + 872.0 * fit.u, [150, 150, 150, 255], "Open Truck Sim");
        }
    }
}

struct App {
    window: Option<Window>,
    size: (u32, u32),
    visible: bool,
    input: Input,
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_none() {
            let attributes = crate::logo::with_icon(Window::default_attributes().with_title("Open Truck Sim")).with_inner_size(PhysicalSize::new(self.size.0, self.size.1)).with_visible(self.visible);
            match event_loop.create_window(attributes) {
                Ok(w) => self.window = Some(w),
                Err(e) => {
                    eprintln!("ots menu: no window: {e}");
                    self.input.quit = true;
                }
            }
        }
    }

    fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => self.input.quit = true,
            WindowEvent::Resized(_) => self.input.resized = true,
            WindowEvent::CursorMoved { position, .. } => self.input.cursor = [position.x as f32, position.y as f32],
            WindowEvent::MouseInput { state, button: MouseButton::Left, .. } => {
                self.input.down = state == ElementState::Pressed;
                if state == ElementState::Released {
                    self.input.clicked = true;
                }
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                if let PhysicalKey::Code(k) = event.physical_key {
                    self.input.keys.push(k);
                }
                if let Some(t) = &event.text {
                    self.input.text.push_str(t.as_str());
                }
            }
            _ => {}
        }
    }
}

fn parse_size(s: &str) -> (u32, u32) {
    s.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?))).unwrap_or((1920, 1080))
}

fn clear_frame(r: &mut Renderer) -> Result<()> {
    // No world: the frame is the sky-less clear colour, which the overlay's first rectangle covers.
    r.render(&Camera { position: [0.0, 0.0, 0.0], yaw: 0.0, pitch: 0.0, fov_y: 60.0, near: 0.1 })?;
    Ok(())
}

/// `ots menu`.
pub fn run(c: &Common, mut args: Vec<String>) -> Result<Outcome> {
    if let Some(i) = args.iter().position(|a| a == "--inventory") {
        let out = args.get(i + 1).cloned();
        inventory(c, out)?;
        return Ok(Outcome::Quit);
    }
    let shot = take(&mut args, "--shot");
    let size = take(&mut args, "--size").map_or((1920, 1080), |s| parse_size(&s));
    let hidden = args.iter().any(|a| a == "--hidden");
    let script = take(&mut args, "--do");
    let vfs = Arc::new(Vfs::open(&c.game).with_context(|| c.game.display().to_string())?);
    let mut r = Renderer::new(Options { width: size.0, height: size.1, supersample: 1, mesh_shaders: None, lod_pixels: 1.0 })?;
    let mut o = Overlay::new(&mut r, &system_font()?, &[16.0])?;
    let mut fe = FrontEnd::new(&vfs, &mut o, &mut r, !args.iter().any(|a| a == "--continue"))?;
    let window = (size.0 as f32, size.1 as f32);
    if let (Some(path), Some(row)) = (&shot, take(&mut args, "--pause")) {
        // The in-game pause menu over black, row `row` highlighted (ui/menu_pause.rs): a picture without the world.
        let pause = super::menu_pause::Pause::new(&vfs, &mut o, &mut r)?;
        clear_frame(&mut r)?;
        o.begin(size.0 as f32, size.1 as f32);
        o.rect(0.0, 0.0, size.0 as f32, size.1 as f32, [40, 60, 90, 255]);
        pause.draw(&mut o, (size.0, size.1), row.parse().unwrap_or(0));
        o.draw_on_frame(&mut r)?;
        let rgba = r.read_rgba()?;
        crate::shot::write_png(std::path::Path::new(path), size.0, size.1, &rgba)?;
        println!("ots menu: wrote {path}");
        return Ok(Outcome::Quit);
    }
    if let Some(path) = shot {
        // A picture: the scripted clicks (`click:ID`, `hover:ID`), then one frame with the overlay on it.
        let mut input = Input::default();
        let fit = Fit::new(window);
        for step in script.unwrap_or_default().split(',').filter(|s| !s.is_empty()) {
            let (verb, id) = step.split_once(':').unwrap_or((step, "0"));
            match verb {
                "type" => {
                    input.text = id.to_string();
                    fe.frame(&mut o, window, &mut input);
                    continue;
                }
                "key" => {
                    input.keys.push(match id {
                        "Enter" => KeyCode::Enter,
                        "Left" => KeyCode::ArrowLeft,
                        "Right" => KeyCode::ArrowRight,
                        _ => KeyCode::Escape,
                    });
                    fe.frame(&mut o, window, &mut input);
                    continue;
                }
                _ => {}
            }
            let id: i32 = id.parse().context("--do ID")?;
            if let Some(e) = fe.current().items.iter().find(|i| i.id == id) {
                let rect = fit.rect(e.coords);
                input.cursor = [rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5];
            }
            fe.frame(&mut o, window, &mut input);
            if verb == "click" {
                input.clicked = true;
                fe.frame(&mut o, window, &mut input);
            }
        }
        fe.frame(&mut o, window, &mut input);
        clear_frame(&mut r)?;
        o.draw_on_frame(&mut r)?;
        let rgba = r.read_rgba()?;
        crate::shot::write_png(std::path::Path::new(&path), size.0, size.1, &rgba)?;
        for l in &fe.log {
            println!("ots menu: {l}");
        }
        println!("ots menu: wrote {path}");
        return Ok(fe.outcome.unwrap_or(Outcome::Quit));
    }
    let mut event_loop = EventLoop::new().context("event loop")?;
    let mut app = App { window: None, size, visible: !hidden, input: Input::default() };
    for _ in 0..200 {
        if app.window.is_some() || app.input.quit {
            break;
        }
        let _ = event_loop.pump_app_events(Some(Duration::from_millis(5)), &mut app);
    }
    let window_ref = app.window.as_ref().context("the window did not open")?;
    let handle = window_ref.window_handle().map_err(|e| anyhow::anyhow!("window handle: {e}"))?;
    let RawWindowHandle::Win32(h) = handle.as_raw() else { anyhow::bail!("not a Win32 window") };
    let (hwnd, hinstance) = (h.hwnd.get(), h.hinstance.map_or(0, |i| i.get()));
    let mut presenter = Presenter::new(&r, hwnd, hinstance, size.0, size.1, true)?;
    let started = Instant::now();
    let outcome = loop {
        if matches!(event_loop.pump_app_events(Some(Duration::ZERO), &mut app), PumpStatus::Exit(_)) || app.input.quit {
            break Outcome::Quit;
        }
        let extent = presenter.extent();
        let window = (extent.0.max(1) as f32, extent.1.max(1) as f32);
        fe.frame(&mut o, window, &mut app.input);
        for l in fe.log.drain(..) {
            println!("ots menu: {l}");
        }
        if let Some(out) = fe.outcome.take() {
            break out;
        }
        clear_frame(&mut r)?;
        if app.input.resized || !presenter.present_with(&r, Some(&mut o))? {
            app.input.resized = false;
            let s = app.window.as_ref().map_or(PhysicalSize::new(size.0, size.1), Window::inner_size);
            presenter.resize(&r, s.width, s.height)?;
        }
        let _ = started;
    };
    presenter.destroy(&r);
    o.destroy(&mut r);
    let _ = menu_main::QUIT;
    Ok(outcome)
}

/// `ots menu --inventory [FILE]`: every layout script of the game's `/ui` (and `/ui/options`, `/ui/online`, ...)
/// as markdown: its buttons with id, label, look and place, and its text count. Which screen a button opens is
/// stock's code, not the script: the flow notes are written by hand next to this list.
pub fn inventory(c: &Common, out: Option<String>) -> Result<()> {
    use std::fmt::Write as _;
    let vfs = Vfs::open(&c.game).with_context(|| c.game.display().to_string())?;
    let locale = Locale::load(&vfs);
    let mut text = String::from("# Stock UI screens (layout scripts of the player's install)\n\nButton: id = label (look template) [left right top bottom].\n");
    let mut dirs = vec!["/ui".to_string()];
    let mut i = 0;
    while i < dirs.len() {
        let dir = dirs[i].clone();
        i += 1;
        let (files, subs) = vfs.list(&dir);
        for s in subs {
            let s = s.trim_end_matches('/');
            if !matches!(s, "template" | "editor" | "desc" | "dashboard" | "license_plate") {
                dirs.push(format!("{dir}/{s}"));
            }
        }
        let mut files: Vec<String> = files.into_iter().filter(|f| f.ends_with(".sii") && !f.starts_with("tpl_")).collect();
        files.sort();
        for f in files {
            let path = format!("{dir}/{f}");
            let Ok(script) = super::Script::load(&vfs, &path) else { continue };
            let buttons: Vec<_> = script.elements.iter().filter(|e| e.kind == "ui::button_common").collect();
            let texts = script.elements.iter().filter(|e| e.kind.starts_with("ui::text")).count();
            let _ = writeln!(text, "\n## {path}\n{} buttons, {texts} texts", buttons.len());
            for b in buttons {
                let label = locale.expand(b.unit.get("value").unwrap_or("")).replace('\n', " ");
                let label: String = label.chars().take(60).collect();
                let _ = writeln!(text, "- {} = {label} ({}) [{} {} {} {}]", b.id, b.unit.get("look_template").unwrap_or(""), b.coords[0], b.coords[1], b.coords[2], b.coords[3]);
            }
        }
    }
    match out {
        Some(p) => {
            std::fs::write(&p, &text)?;
            println!("ots menu: wrote {p} ({} lines)", text.lines().count());
        }
        None => print!("{text}"),
    }
    Ok(())
}

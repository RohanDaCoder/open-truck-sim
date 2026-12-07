//! Egui menus hook (`--ui`): the debug window, main menu, settings and job market of `wts-ui`,
//! drawn over the game through the dashboard's overlay.
//!
//! Keys: the backtick toggles the debug window, Insert the main menu, Escape goes back one screen.
//! `--ui-show debug|menu|settings|market` opens a screen at start (for pictures). While a full
//! screen is open its keys are the menu's; the game keeps running behind it.
//!
//! The hooks in `play.rs` are one line each: parse, window events, frame, requests.

use winit::event::{ElementState, WindowEvent};
use winit::keyboard::{KeyCode, PhysicalKey};
use wts_input::{Bindings, InputMapper};
use wts_ui::{DebugInfo, Request, Screen, Settings, Ui};

use super::job_menu::Menu;

pub struct Hook {
    ui: Ui,
    market_sent: bool,
}

/// `--ui [--ui-show SCREEN]`: none without `--ui`.
pub fn take(args: &mut Vec<String>, bindings: &Bindings) -> Option<Hook> {
    let on = crate::fly::flag(args, "--ui");
    let show = crate::take(args, "--ui-show");
    if !on && show.is_none() {
        return None;
    }
    let mut ui = Ui::new(Settings::from_bindings(bindings));
    match show.as_deref() {
        Some("debug") => ui.toggle_debug(),
        Some("menu") | Some("main") => ui.show(Screen::Main),
        Some("settings") => ui.show(Screen::Settings),
        Some(t @ ("graphics" | "sound" | "controls" | "units")) => ui.show_settings_tab(t),
        Some("market") => ui.show(Screen::Market),
        Some(other) => eprintln!("ots play: --ui-show {other}: debug, menu, settings, graphics, sound, controls, units or market"),
        None => {}
    }
    Some(Hook { ui, market_sent: false })
}

impl Hook {
    /// A window event. True: a menu used it, the game does not see it.
    pub fn event(&mut self, event: &WindowEvent) -> bool {
        if let WindowEvent::KeyboardInput { event: k, .. } = event
            && k.state == ElementState::Pressed
            && !k.repeat
            && !self.ui.wants_keyboard_text()
        {
            match k.physical_key {
                PhysicalKey::Code(KeyCode::Backquote) => {
                    self.ui.toggle_debug();
                    return true;
                }
                PhysicalKey::Code(KeyCode::Insert) => {
                    self.ui.toggle_menu();
                    return true;
                }
                _ => {}
            }
        }
        self.ui.window_event(event)
    }

    /// Once a frame, after the dashboard and the other overlay screens.
    pub fn frame(&mut self, overlay: &mut wts_render::overlay::Overlay, r: &mut wts_render::Renderer, window: (u32, u32), dt: f32, gpu_ms: f32, menu: Option<&Menu>) -> anyhow::Result<()> {
        if self.ui.screen() == Screen::Market
            && !self.market_sent
            && let Some(rows) = menu.and_then(Menu::market_rows)
        {
            self.ui.set_market(rows);
            self.market_sent = true;
        }
        let info = DebugInfo { frame_ms: dt * 1e3, gpu_ms, overlay_quads: overlay.quad_count(), overlay_dropped: overlay.dropped };
        self.ui.frame(overlay, r, window, dt, &info)
    }

    /// What the menus asked for. Returns true to quit.
    pub fn requests(&mut self, mapper: &mut InputMapper) -> bool {
        let mut quit = false;
        for r in self.ui.take_requests() {
            match r {
                Request::Quit => quit = true,
                Request::Rebind(action, key) => mapper.rebind_key(action, &key),
                Request::SettingsChanged => {}
                // Stubs: the saves and economy lanes fill these.
                Request::Continue | Request::Load(_) | Request::NewProfile(_) => eprintln!("ots play: menu: {r:?} (profile stubs; the saves lane fills them)"),
                Request::TakeJob(i) => eprintln!("ots play: menu: take job row {i} (the market is a shell; the job menu (J) starts jobs)"),
            }
        }
        quit
    }
}

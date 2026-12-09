//! Options: four tabs (Graphics, Audio, Gameplay, Keys & Buttons) over the stock option screens' windows
//! (`/ui/options/display.sii`, `audio.sii`, `gameplay.sii`, `keyboard.sii`). The scripts hold the window and
//! Apply; their sliders and list boxes are stock's own widgets, which `screen.rs` does not draw, so every value is
//! a button that steps through its choices. Tab names, Master volume, Apply and Mute use the game's strings; the
//! other row names are ours (re-questions.md). Keys & Buttons lists the bindings, read only.

use wts_formats::vfs::Vfs;
use wts_render::Renderer;
use wts_render::overlay::Overlay;

use super::Assets;
use super::screen::{Locale, Screen, Templates};
use super::settings_store::{SIZES, Settings};

const APPLY: i32 = 1000;
const BACK: i32 = 9001;
const TAB0: i32 = 9910;
const ROW0: i32 = 9920;
const LABEL0: i32 = 9940;
/// (script, locale key of the tab name, fallback)
const TABS: [(&str, &str, &str); 4] = [
    ("display", "graphics", "Graphics"),
    ("audio", "audio", "Audio"),
    ("gameplay", "gameplay", "Gameplay"),
    ("keyboard", "keyboard_ico", "Keys & Buttons"),
];
const TAB_LEFT: f32 = 300.0;
const TAB_STEP: f32 = 210.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    None,
    /// Leave the options; true when Apply was pressed (the settings changed and were saved).
    Close(bool),
}

pub struct Options {
    screens: Vec<Screen>,
    pub tab: usize,
    pub settings: Settings,
    /// The bindings shown on the last tab.
    bindings: Vec<(String, String)>,
}

impl Options {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        vfs: &Vfs,
        assets: &mut Assets,
        locale: &Locale,
        templates: &Templates,
        o: &mut Overlay,
        r: &mut Renderer,
        settings: Settings,
    ) -> anyhow::Result<Options> {
        let mut screens = Vec::new();
        for (script, _, _) in TABS {
            let mut s = Screen::load(
                vfs,
                &format!("/ui/options/{script}.sii"),
                assets,
                locale,
                templates,
                o,
                r,
            )?;
            // The script's own widgets are not drawn; keep its window and Apply.
            s.hide_below(780.0, &[APPLY]);
            for (n, (_, key, fallback)) in TABS.iter().enumerate() {
                let x = TAB_LEFT + n as f32 * TAB_STEP;
                s.add_button(
                    vfs,
                    assets,
                    locale,
                    templates,
                    o,
                    r,
                    TAB0 + n as i32,
                    "btn.tab",
                    locale.get(key).unwrap_or(fallback),
                    [x, x + TAB_STEP - 8.0, 840.0, 798.0],
                    60,
                );
            }
            for n in 0..6 {
                let top = 740.0 - n as f32 * 64.0;
                s.add_text(
                    vfs,
                    assets,
                    locale,
                    o,
                    r,
                    LABEL0 + n,
                    "txt.normal.right",
                    &[""],
                    [300.0, 760.0, top, top - 40.0],
                    50,
                );
                s.add_button(
                    vfs,
                    assets,
                    locale,
                    templates,
                    o,
                    r,
                    ROW0 + n,
                    "btn.normal",
                    "",
                    [780.0, 1100.0, top, top - 40.0],
                    50,
                );
            }
            s.add_button(
                vfs,
                assets,
                locale,
                templates,
                o,
                r,
                BACK,
                "btn.normal",
                "@@back@@",
                [40.0, 240.0, 67.0, 37.0],
                60,
            );
            screens.push(s);
        }
        let bindings = crate::controls::BINDINGS
            .lines()
            .filter_map(|l| {
                l.split_once(" = ")
                    .map(|(a, b)| (a.trim().to_string(), b.trim().to_string()))
            })
            .filter(|(a, _)| !a.is_empty())
            .collect();
        let mut o = Options {
            screens,
            tab: 0,
            settings,
            bindings,
        };
        o.sync(locale);
        Ok(o)
    }

    pub fn screen(&self) -> &Screen {
        &self.screens[self.tab]
    }

    /// (label, value) of the rows of the current tab; empty strings hide a row.
    fn rows(&self, locale: &Locale) -> Vec<(String, String)> {
        let s = &self.settings;
        let on = |b: bool| if b { "On" } else { "Off" }.to_string();
        match self.tab {
            0 => vec![
                ("View distance".into(), format!("{} of 4", s.view)),
                ("Window size".into(), format!("{} x {}", s.size.0, s.size.1)),
                ("Vsync".into(), on(s.vsync)),
            ],
            1 => vec![
                (
                    locale
                        .get("master_volume")
                        .unwrap_or("Master volume")
                        .to_string(),
                    format!("{}% (not applied yet)", s.volume),
                ),
                (
                    locale.get("mute_player").unwrap_or("Mute").to_string(),
                    on(s.mute),
                ),
            ],
            2 => vec![(
                "Units".into(),
                if s.metric {
                    "Metric (not applied yet)"
                } else {
                    "Imperial"
                }
                .to_string(),
            )],
            _ => self.bindings.iter().take(6).cloned().collect(),
        }
    }

    pub fn sync(&mut self, locale: &Locale) {
        let rows = self.rows(locale);
        let editable = self.tab != 3;
        for (n, screen) in self.screens.iter_mut().enumerate() {
            let current = n == self.tab;
            for k in 0..6usize {
                let row = if current { rows.get(k) } else { None };
                if let Some(i) = screen.item_mut(ROW0 + k as i32) {
                    i.visible = row.is_some();
                    i.enabled = editable;
                }
                if let Some(i) = screen.item_mut(LABEL0 + k as i32) {
                    i.visible = row.is_some();
                }
                screen.set_label(ROW0 + k as i32, row.map_or("", |r| r.1.as_str()));
                screen.set_label(LABEL0 + k as i32, row.map_or("", |r| r.0.as_str()));
            }
        }
    }

    /// Steps the value of row `k` of the current tab.
    fn step(&mut self, k: usize) {
        let s = &mut self.settings;
        match (self.tab, k) {
            (0, 0) => s.view = (s.view + 1) % 5,
            (0, 1) => {
                s.size = SIZES
                    [(SIZES.iter().position(|&z| z == s.size).map_or(0, |i| i + 1)) % SIZES.len()]
            }
            (0, 2) => s.vsync = !s.vsync,
            (1, 0) => s.volume = (s.volume + 10) % 110,
            (1, 1) => s.mute = !s.mute,
            (2, 0) => s.metric = !s.metric,
            _ => {}
        }
    }

    pub fn act(&mut self, id: i32, locale: &Locale) -> Event {
        match id {
            BACK => return Event::Close(false),
            APPLY => return Event::Close(true),
            t if (TAB0..TAB0 + TABS.len() as i32).contains(&t) => self.tab = (t - TAB0) as usize,
            r if (ROW0..ROW0 + 6).contains(&r) => self.step((r - ROW0) as usize),
            _ => return Event::None,
        }
        self.sync(locale);
        Event::None
    }
}

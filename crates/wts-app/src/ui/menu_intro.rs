//! The intro boxes of a new career: `/ui/cutscene_msg.sii`, one box at the bottom of the screen with the
//! text of `intro_1` .. `intro_3` and a fourth with the first job's brief (`intro_4`), button "Continue (Enter)".
//!
//! Spec `new-game.md` 10.9: the cutscene starts after the second loading screen when the game is in truck
//! mode, the HQ is set, the profile has a brand and `player.flags` bit 2 is clear; it plays even with
//! `g_cutscenes` 0 (only its camera part is skipped). Each button or Enter ends the current box, Escape ends
//! the whole cutscene. When it ends the caller sets `player.flags` bit 2. The world and the camera are the
//! caller's: this is the box.

use wts_render::Renderer;
use wts_render::overlay::Overlay;

use super::Assets;
use super::screen::{Locale, Screen, Templates};

const CONTINUE: i32 = 210;
const CLOSE: i32 = 500;
const MESSAGE: i32 = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    None,
    /// The last box was taken, or Escape ended the cutscene.
    Done,
}

pub struct Intro {
    screen: Screen,
    locale: Locale,
    texts: Vec<String>,
    at: usize,
}

impl Intro {
    pub fn new(
        vfs: &wts_formats::vfs::Vfs,
        assets: &mut Assets,
        o: &mut Overlay,
        r: &mut Renderer,
    ) -> anyhow::Result<Intro> {
        let (locale, templates) = (Locale::load(vfs), Templates::load(vfs));
        let screen = Screen::load(
            vfs,
            "/ui/cutscene_msg.sii",
            assets,
            &locale,
            &templates,
            o,
            r,
        )?;
        Ok(Intro {
            screen,
            locale,
            texts: Vec::new(),
            at: 0,
        })
    }

    /// Starts the boxes. `cargo`, `company` and `city` fill the first job's brief (`$JOB_CARGO$`,
    /// `$JOB_TARGET_COMPANY$`, `$JOB_TARGET_CITY$`).
    pub fn begin(&mut self, cargo: &str, company: &str, city: &str) {
        self.texts = ["intro_1", "intro_2", "intro_3", "intro_4"]
            .iter()
            .map(|k| {
                self.locale
                    .get(k)
                    .unwrap_or("")
                    .replace("$JOB_CARGO$", cargo)
                    .replace("$JOB_TARGET_COMPANY$", company)
                    .replace("$JOB_TARGET_CITY$", city)
            })
            .collect();
        self.at = 0;
        self.show();
    }

    fn show(&mut self) {
        let text = self.texts.get(self.at).cloned().unwrap_or_default();
        self.screen.set_label(MESSAGE, &text);
        let label = self
            .locale
            .get("intro_continue")
            .unwrap_or("Continue ($KEY$)")
            .replace("$KEY$", "Enter");
        self.screen.set_label(CONTINUE, &label);
    }

    pub fn screen(&self) -> &Screen {
        &self.screen
    }

    /// The button (or Enter): the next box, or the end.
    pub fn act(&mut self, id: i32) -> Event {
        if id != CONTINUE && id != CLOSE {
            return Event::None;
        }
        self.next()
    }

    pub fn enter(&mut self) -> Event {
        self.next()
    }

    /// Escape ends the whole cutscene.
    pub fn escape(&mut self) -> Event {
        Event::Done
    }

    fn next(&mut self) -> Event {
        self.at += 1;
        if self.at >= self.texts.len() {
            return Event::Done;
        }
        self.show();
        Event::None
    }
}

//! Career selection (`/ui/profile_select.sii`): the profiles found in the profiles folder, one card at a time,
//! paged with the arrows. Select Career makes it the current profile; Create opens the new-career steps.
//! Edit and delete are drawn and do nothing yet (the saves lane has no call for them: re-questions.md).

use wts_formats::vfs::Vfs;
use wts_render::Renderer;
use wts_render::overlay::Overlay;
use wts_save::profile::Profile;

use super::Assets;
use super::screen::{Locale, Screen, Templates};

const PREV: i32 = 380;
const NEXT: i32 = 390;
const CREATE: i32 = 101;
const DELETE: i32 = 201;
const EDIT: i32 = 203;
const SELECT: i32 = 202;
const BACK: i32 = 9001;
const CARD: i32 = 9701;

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    None,
    Back,
    Create,
    /// The profile at this index of [`Careers::profiles`].
    Select(usize),
}

pub struct Careers {
    pub screen: Screen,
    pub profiles: Vec<Profile>,
    pub index: usize,
}

impl Careers {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        vfs: &Vfs,
        assets: &mut Assets,
        locale: &Locale,
        templates: &Templates,
        o: &mut Overlay,
        r: &mut Renderer,
        profiles: Vec<Profile>,
    ) -> anyhow::Result<Careers> {
        let mut screen = Screen::load(
            vfs,
            "/ui/profile_select.sii",
            assets,
            locale,
            templates,
            o,
            r,
        )?;
        screen.add_text(
            vfs,
            assets,
            locale,
            o,
            r,
            CARD,
            "txt.profile.slot",
            &["", "/material/ui/driver/empty", "", "", "", "FF808080"],
            [605.0, 835.0, 649.0, 349.0],
            40,
        );
        screen.add_button(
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
        let mut c = Careers {
            screen,
            profiles,
            index: 0,
        };
        c.sync();
        Ok(c)
    }

    /// Re-reads the card after the list or the index changed.
    pub fn sync(&mut self) {
        let has = !self.profiles.is_empty();
        for id in [PREV, NEXT, SELECT, EDIT, DELETE] {
            if let Some(i) = self.screen.item_mut(id) {
                i.enabled = has && (id != PREV && id != NEXT || self.profiles.len() > 1);
            }
        }
        let (name, level, company, km) = match self.profiles.get(self.index) {
            Some(p) => (
                p.name.clone(),
                format!("XP {}", p.experience),
                p.company_name.clone(),
                format!("{} km", p.distance_km),
            ),
            None => (String::new(), String::new(), String::new(), String::new()),
        };
        self.screen.set_args(
            CARD,
            &[
                &name,
                "/material/ui/driver/empty",
                &level,
                &company,
                &km,
                "FF808080",
            ],
        );
    }

    pub fn arrow(&mut self, dir: i32) {
        let n = self.profiles.len() as i32;
        if n > 0 {
            self.index = (self.index as i32 + dir).rem_euclid(n) as usize;
            self.sync();
        }
    }

    pub fn act(&mut self, id: i32) -> Event {
        match id {
            BACK => Event::Back,
            CREATE => Event::Create,
            PREV => {
                self.arrow(-1);
                Event::None
            }
            NEXT => {
                self.arrow(1);
                Event::None
            }
            SELECT if !self.profiles.is_empty() => Event::Select(self.index),
            EDIT | DELETE => Event::None, // drawn, not wired (re-questions.md)
            _ => Event::None,
        }
    }

    pub fn enter(&mut self) -> Event {
        self.act(SELECT)
    }
}

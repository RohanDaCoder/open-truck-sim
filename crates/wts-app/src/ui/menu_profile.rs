//! The new-career flow: stock's own screens in stock's order (`profile_create.sii` name, `profile_company.sii`
//! company, `hq_selection.sii` home garage, `truck_preference.sii` truck, `message_box.sii` "Ready to start
//! your first job?"), collecting a [`NewCareer`] for the saves lane to write.
//!
//! The scripts give the places, looks and strings. What stock's code adds (avatar pictures, the HQ map, the 3D
//! truck, the list of cities that may hold an HQ, the truck choices) is not in them: those parts are placeholders
//! named in `run/lanes/re-questions.md`. The save itself is a stub: [`NewCareer::save`] only reports.

use wts_formats::vfs::Vfs;
use wts_render::Renderer;
use wts_render::overlay::Overlay;

use super::Assets;
use super::screen::{Locale, Screen, Templates};

/// What the player chose; the saves lane (`crates/wts-save`) turns it into a profile.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NewCareer {
    pub name: String,
    /// Index into the avatar list (placeholder: the avatar pictures are not drawn yet).
    pub avatar: u32,
    pub company: String,
    /// Index into the company logo list (placeholder).
    pub logo: u32,
    /// City token of the home garage (`/def/city/<token>.sui`).
    pub hq_city: String,
    /// Truck directory under `/def/vehicle/truck/`.
    pub truck: String,
}

impl NewCareer {
    /// Stub: the saves lane writes the profile here. Returns the line the front end logs.
    pub fn save(&self) -> String {
        format!("new career (save stubbed): {self:?}")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Name,
    Company,
    Hq,
    Truck,
    Ready,
}

/// What a click or key did to the wizard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    None,
    /// Back out to the main menu.
    Cancel,
    /// Every step is confirmed: the career starts.
    Done,
}

const NAME_CONTINUE: i32 = 1400;
const COMPANY_CONFIRM: i32 = 1000;
const HQ_CONFIRM: i32 = 200;
const TRUCK_LEFT: i32 = 200;
const TRUCK_CONFIRM: i32 = 210;
const TRUCK_RIGHT: i32 = 500;
const BOX_CLOSE: i32 = 20;
const YES: i32 = 9101;
const NO: i32 = 9102;
/// Ids of the texts the wizard fills (ours, or the script's own).
const NAME_TEXT: i32 = 900;
const COMPANY_TEXT: i32 = 9201;
const HQ_TEXT: i32 = 9301;
const TRUCK_TEXT: i32 = 110;
const BOX_TEXT: i32 = 9401;
const BACK: i32 = 9001;
const TEXT_LIMIT: usize = 24;

pub struct Wizard {
    pub choices: NewCareer,
    pub step: Step,
    screens: Vec<(Step, Screen)>,
    cities: Vec<String>,
    trucks: Vec<String>,
    city: usize,
    truck: usize,
    locale: Locale,
}

fn title_case(token: &str) -> String {
    token.split(['_', '.']).map(|w| w.chars().next().map(|c| c.to_uppercase().collect::<String>() + &w[c.len_utf8()..]).unwrap_or_default()).collect::<Vec<_>>().join(" ")
}

impl Wizard {
    pub fn new(vfs: &Vfs, assets: &mut Assets, o: &mut Overlay, r: &mut Renderer) -> anyhow::Result<Wizard> {
        let (locale, templates) = (Locale::load(vfs), Templates::load(vfs));
        let mut load = |p: &str, assets: &mut Assets, o: &mut Overlay, r: &mut Renderer| Screen::load(vfs, p, assets, &locale, &templates, o, r);

        let mut name = load("/ui/profile_create.sii", assets, o, r)?;
        // Stock shows the extra career settings on a second page; this page is the name and the avatar.
        name.hide_below(300.0, &[NAME_CONTINUE]);
        name.hide_ids(&[2100, 3200, 3100, 1950, 29]);

        let mut company = load("/ui/profile_company.sii", assets, o, r)?;
        company.add_text(vfs, assets, &locale, o, r, COMPANY_TEXT, "txt.signed.profile", &[""], [575.0, 975.0, 690.0, 660.0], 60);

        let mut hq = load("/ui/hq_selection.sii", assets, o, r)?;
        hq.add_text(vfs, assets, &locale, o, r, HQ_TEXT, "txt.title.emph.big.scaled.center", &[""], [338.0, 1102.0, 600.0, 540.0], 60);

        let mut truck = load("/ui/truck_preference.sii", assets, o, r)?;
        truck.add_text(vfs, assets, &locale, o, r, 9501, "txt.title.emph.big.scaled.center", &[""], [338.0, 1102.0, 600.0, 540.0], 60);

        let mut ready = load("/ui/message_box.sii", assets, o, r)?;
        ready.add_text(vfs, assets, &locale, o, r, BOX_TEXT, "txt.normal.center", &[""], [430.0, 1010.0, 560.0, 470.0], 30);
        ready.add_button(vfs, assets, &locale, &templates, o, r, YES, "btn.normal", "@@yes@@", [470.0, 700.0, 380.0, 330.0], 30);
        ready.add_button(vfs, assets, &locale, &templates, o, r, NO, "btn.normal", "@@no@@", [740.0, 970.0, 380.0, 330.0], 30);
        for s in [&mut name, &mut company, &mut hq, &mut truck] {
            s.add_button(vfs, assets, &locale, &templates, o, r, BACK, "btn.normal", "@@back@@", [40.0, 240.0, 67.0, 37.0], 60);
        }

        let (files, _) = vfs.list("/def/city");
        let mut cities: Vec<String> = files.iter().filter_map(|f| f.strip_suffix(".sui")).filter(|c| !c.starts_with("common")).map(str::to_string).collect();
        cities.sort();
        let (_, dirs) = vfs.list("/def/vehicle/truck");
        let mut trucks: Vec<String> = dirs.iter().map(|d| d.trim_end_matches('/').to_string()).collect();
        trucks.sort();

        let mut w = Wizard {
            choices: NewCareer::default(),
            step: Step::Name,
            screens: vec![(Step::Name, name), (Step::Company, company), (Step::Hq, hq), (Step::Truck, truck), (Step::Ready, ready)],
            cities,
            trucks,
            city: 0,
            truck: 0,
            locale,
        };
        w.sync();
        Ok(w)
    }

    pub fn screen(&self) -> &Screen {
        &self.screens.iter().find(|(s, _)| *s == self.step).expect("every step has a screen").1
    }

    fn screen_mut(&mut self) -> &mut Screen {
        let step = self.step;
        &mut self.screens.iter_mut().find(|(s, _)| *s == step).expect("every step has a screen").1
    }

    /// Whether this step reads typed text.
    pub fn typing(&self) -> bool {
        matches!(self.step, Step::Name | Step::Company)
    }

    pub fn type_text(&mut self, text: &str) {
        let field = match self.step {
            Step::Name => &mut self.choices.name,
            Step::Company => &mut self.choices.company,
            _ => return,
        };
        for c in text.chars().filter(|c| !c.is_control()) {
            if field.chars().count() < TEXT_LIMIT {
                field.push(c);
            }
        }
        self.sync();
    }

    pub fn backspace(&mut self) {
        match self.step {
            Step::Name => drop(self.choices.name.pop()),
            Step::Company => drop(self.choices.company.pop()),
            _ => {}
        }
        self.sync();
    }

    /// Left and right: the avatar on the name page, the city, the truck.
    pub fn arrow(&mut self, dir: i32) {
        let step = |i: usize, n: usize| if n == 0 { 0 } else { (i as i32 + dir).rem_euclid(n as i32) as usize };
        match self.step {
            Step::Name => self.choices.avatar = (self.choices.avatar as i32 + dir).max(0) as u32,
            Step::Company => self.choices.logo = (self.choices.logo as i32 + dir).max(0) as u32,
            Step::Hq => self.city = step(self.city, self.cities.len()),
            Step::Truck => self.truck = step(self.truck, self.trucks.len()),
            Step::Ready => {}
        }
        self.sync();
    }

    fn sync(&mut self) {
        let city = self.cities.get(self.city).map(|c| title_case(c)).unwrap_or_default();
        let truck = self.trucks.get(self.truck).map(|t| title_case(t)).unwrap_or_default();
        self.choices.hq_city = self.cities.get(self.city).cloned().unwrap_or_default();
        self.choices.truck = self.trucks.get(self.truck).cloned().unwrap_or_default();
        let question = self.locale.get("confirm_truck_preference").unwrap_or("").to_string();
        let (name, company) = (format!("{}_", self.choices.name), format!("{}_", self.choices.company));
        for (step, s) in &mut self.screens {
            match step {
                Step::Name => s.set_label(NAME_TEXT, &name),
                Step::Company => s.set_label(COMPANY_TEXT, &company),
                Step::Hq => s.set_label(HQ_TEXT, &city),
                Step::Truck => {
                    s.set_label(9501, &truck);
                    s.set_label(TRUCK_TEXT, &truck);
                }
                Step::Ready => {
                    s.set_label(BOX_TEXT, &question);
                    s.set_label(10, &truck);
                }
            }
        }
    }

    /// Whether the step may be confirmed: a name and a company are needed.
    fn ready(&self) -> bool {
        match self.step {
            Step::Name => !self.choices.name.trim().is_empty(),
            Step::Company => !self.choices.company.trim().is_empty(),
            _ => true,
        }
    }

    fn go(&mut self, step: Step) {
        self.step = step;
        self.sync();
    }

    /// A button was taken.
    pub fn act(&mut self, id: i32) -> Event {
        if id == BACK || id == BOX_CLOSE || id == NO {
            match self.step {
                Step::Name => return Event::Cancel,
                Step::Company => self.go(Step::Name),
                Step::Hq => self.go(Step::Company),
                Step::Truck => self.go(Step::Hq),
                Step::Ready => self.go(Step::Truck),
            }
            return Event::None;
        }
        match (self.step, id) {
            (Step::Name, NAME_CONTINUE) if self.ready() => self.go(Step::Company),
            (Step::Company, COMPANY_CONFIRM) if self.ready() => self.go(Step::Hq),
            (Step::Hq, HQ_CONFIRM) => self.go(Step::Truck),
            (Step::Truck, TRUCK_LEFT) => self.arrow(-1),
            (Step::Truck, TRUCK_RIGHT) => self.arrow(1),
            (Step::Truck, TRUCK_CONFIRM) => self.go(Step::Ready),
            (Step::Ready, YES) => return Event::Done,
            _ => {}
        }
        Event::None
    }

    /// Enter on the keyboard: the step's own confirm.
    pub fn enter(&mut self) -> Event {
        let id = match self.step {
            Step::Name => NAME_CONTINUE,
            Step::Company => COMPANY_CONFIRM,
            Step::Hq => HQ_CONFIRM,
            Step::Truck => TRUCK_CONFIRM,
            Step::Ready => YES,
        };
        self.act(id)
    }
}

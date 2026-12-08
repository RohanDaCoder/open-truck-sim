//! Buying the first truck at a dealer (save-dealer.md 1, 2, 4, 6, "For the implementer" 1-5), checked
//! against a stock purchase (profile 5257: Volvo VNL 2018 bought at Grand Junction, HQ Steamboat Springs).

use std::collections::HashMap;

use super::take::TextUnit;
use super::{GameSave, Placement, Poses};
use crate::bsii::{Block, Id, Struct, Value};
use crate::game::Error;

/// Screens a first truck unlocks (save-dealer.md 6; `job-offers.md` 5a rules 2 and 8).
const FIRST_TRUCK_UNLOCKS: [&str; 4] = ["jobs.company", "jobs.online", "screen.truckman", "screen.recruit_map"];

/// One first-truck purchase.
#[derive(Clone, Debug)]
pub struct Purchase {
    /// The truck as built from the offer file: the `vehicle` first, then its accessories in the
    /// offer's order, wear and plate already set (section 4). `purchase_time` is set here.
    pub truck: Vec<TextUnit>,
    /// Sum of the accessories' prices (section 1 step 2).
    pub price: i64,
    /// The HQ garage, `garage.<city>`.
    pub garage: String,
    /// The HQ city, `city.<city>`.
    pub city: String,
    /// The HQ garage's spawn point: the truck's stored pose.
    pub spawn: Placement,
    /// `vehicle.<brand>.<model>` for `game_progress.owned_trucks`.
    pub owned: String,
}

impl GameSave {
    /// Gives a career with no truck its first one (section 2). Returns the truck's id.
    pub fn buy_first_truck(&mut self, p: &Purchase) -> Result<Id, Error> {
        let player = self.first("player")?;
        if !self.ids(player, "trucks")?.is_empty() {
            return Err(Error::Take("the player already owns a truck (later trucks: section 3, not done)".into()));
        }
        if self.id(player, "current_job")?.is_some() {
            return Err(Error::Take("the player is on a job".into()));
        }
        let garage = crate::text::parse_id(&p.garage).ok_or_else(|| Error::Take(format!("bad garage id {}", p.garage)))?;
        let gb = self.block_of(&garage)?;
        let slots = self.ids(gb, "vehicles")?;
        let slot = self.get(gb, "vehicles").ok().and_then(|v| match v {
            Value::IdArr(a) => a.iter().position(Id::is_null),
            _ => None,
        });
        let Some(slot) = slot else {
            return Err(Error::Take(format!("{} has no free truck slot ({} slots)", p.garage, slots.len())));
        };
        let Some(root) = p.truck.first().filter(|u| u.kind == "vehicle") else {
            return Err(Error::Take("the truck's first unit is not a vehicle".into()));
        };
        let now = self.game_time()?;

        // Units: the truck, then one profit log (steps 1, 4, 5).
        let mut next = self.by_id.keys().filter_map(|i| if let Id::Nameless(n) = i { Some(*n) } else { None }).max().unwrap_or(0) + 0x10;
        let mut fresh = || {
            let id = Id::Nameless(next);
            next += 0x10;
            id
        };
        let names: HashMap<String, Id> = p.truck.iter().map(|u| (u.name.clone(), fresh())).collect();
        let truck_id = names[&root.name].clone();
        let log_id = fresh();
        let mut truck = p.truck.clone();
        truck[0].set("purchase_time", now.to_string());
        let mut log = TextUnit { kind: "profit_log".into(), name: log_id.to_string(), fields: vec![] };
        log.set("stats_data", "0");
        log.set("acc_distance_free", "0");
        log.set("acc_distance_on_job", "0");
        log.set("history_age", "nil");
        let mut new_structs: Vec<Struct> = vec![];
        let mut units = vec![];
        for u in &truck {
            units.push(self.make_unit(u, &names, names[&u.name].clone(), &mut new_structs)?);
        }
        units.push(self.make_unit(&log, &HashMap::new(), log_id.clone(), &mut new_structs)?);
        let at = self.first("driver_player").unwrap_or(self.doc.blocks.len());
        let first_unit = self.doc.blocks.iter().position(|b| matches!(b, Block::Unit(_))).unwrap_or(self.doc.blocks.len());
        for (i, u) in units.into_iter().enumerate() {
            self.doc.blocks.insert(at + i, Block::Unit(u));
        }
        for (i, s) in new_structs.into_iter().enumerate() {
            self.doc.blocks.insert(first_unit + i, Block::Struct(s));
        }
        self.reindex();

        // Step 3: pay. The dealer only offers Purchase when the price fits the balance.
        let money = self.money()?;
        if money < p.price {
            return Err(Error::Take(format!("price {} is over the balance {money}", p.price)));
        }
        self.set_money(money - p.price)?;

        // Steps 4-5: the player's lists.
        let player = self.first("player")?;
        self.push_id(player, "trucks", truck_id.clone())?;
        self.push_id(player, "truck_profit_logs", log_id)?;

        // Step 6 and section 2: the HQ garage's first free slot.
        let gb = self.block_of(&garage)?;
        let mut slots = self.ids(gb, "vehicles")?;
        slots[slot] = truck_id.clone();
        self.set(gb, "vehicles", Value::IdArr(slots))?;

        // Step 8 and section 2: own and assigned records, both in truck mode, at the HQ spawn point.
        let city = crate::text::parse_id(&p.city).ok_or_else(|| Error::Take(format!("bad city id {}", p.city)))?;
        let place = Value::Place(self.encode_place(p.spawn.pos, p.spawn.rot));
        self.set_ordinal(player, "my_vehicles_mode", "truck")?;
        if let Some(mine) = self.ids(player, "my_vehicles")?.first().cloned() {
            let b = self.block_of(&mine)?;
            self.set(b, "vehicle", Value::Id(truck_id.clone()))?;
            self.set(b, "stored_vehicle_placement", place.clone())?;
            self.set_if(b, "stored_vehicle_city", Value::Id(city))?;
        }
        let player = self.first("player")?;
        self.set_ordinal(player, "assigned_vehicles_mode", "truck")?;
        match self.poses()? {
            Some(Poses::Stored(b)) => {
                self.set(b, "vehicle", Value::Id(truck_id.clone()))?;
                self.set(b, "stored_vehicle_placement", place)?;
            }
            Some(Poses::Player(b)) => {
                self.set(b, "assigned_truck", Value::Id(truck_id.clone()))?;
                self.set(b, "truck_placement", place)?;
            }
            None => {}
        }

        // Section 6: progress and the screens a first truck unlocks.
        if let Ok(gp) = self.first("game_progress") {
            if self.has(gp, "owned_trucks") {
                let mut list = match self.get(gp, "owned_trucks")? {
                    Value::StrArr(a) => a.clone(),
                    _ => vec![],
                };
                if !list.contains(&p.owned) {
                    list.push(p.owned.clone());
                }
                self.set(gp, "owned_trucks", Value::StrArr(list))?;
            }
        }
        for s in FIRST_TRUCK_UNLOCKS {
            self.unlock_screen(s)?;
        }
        Ok(truck_id)
    }

    fn money(&self) -> Result<i64, Error> {
        let bank = self.bank()?;
        self.int(bank, "money_account")
    }

    /// Appends to an id array (a text save spells an empty one `0`).
    fn push_id(&mut self, block: usize, field: &'static str, id: Id) -> Result<(), Error> {
        let mut list = self.ids(block, field)?;
        list.push(id);
        self.set(block, field, Value::IdArr(list))
    }
}

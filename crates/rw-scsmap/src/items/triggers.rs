//! Items of the `.base` file that drive game logic.

use super::*;

wire_struct! {
    pub struct BusStop {
        pub city: Token,
        pub prefab_uid: u64,
        pub node_uid: u64,
    }

    pub struct Service {
        pub node_uid: u64,
        pub prefab_uid: u64,
        pub trailer_node_uids: Vec<u64>,
    }

    pub struct FuelPump {
        pub node_uid: u64,
        pub prefab_uid: u64,
        pub node_uids: Vec<u64>,
    }

    pub struct Garage {
        pub city: Token,
        pub buy_mode: u32,
        pub node_uid: u64,
        pub prefab_uid: u64,
        pub trailer_node_uids: Vec<u64>,
    }

    pub struct CutPlane {
        pub node_uids: Vec<u64>,
    }

    pub struct City {
        pub city: Token,
        pub width: f32,
        pub height: f32,
        pub node_uid: u64,
    }

    pub struct MapOverlay {
        pub look: Token,
        pub node_uid: u64,
    }

    pub struct Ferry {
        pub port: Token,
        pub prefab_uid: u64,
        pub node_uid: u64,
        pub unload_offset: Float3,
    }

    pub struct TrafficArea {
        pub tags: Vec<Token>,
        pub node_uids: Vec<u64>,
        pub rule: Token,
        pub range: f32,
    }

    pub struct TrajectoryRule {
        pub node_index: u32,
        pub rule: Token,
        pub params: Vec<f32>,
    }

    pub struct TrajectoryCheckpoint {
        pub route: Token,
        pub checkpoint: Token,
    }

    pub struct Trajectory {
        pub node_uids: Vec<u64>,
        pub access_rule: Token,
        pub rules: Vec<TrajectoryRule>,
        pub checkpoints: Vec<TrajectoryCheckpoint>,
        pub tags: Vec<Token>,
    }

    pub struct MapArea {
        pub node_uids: Vec<u64>,
        pub color: u32,
    }

    pub struct Cutscene {
        pub tags: Vec<Token>,
        pub node_uid: u64,
        pub actions: Vec<ActionBody>,
    }

    pub struct VisibilityArea {
        pub node_uid: u64,
        pub half_size: [f32; 2],
        pub child_uids: Vec<u64>,
    }

    pub struct ActivationPoint {
        pub trigger: ScsString,
        pub node_index: i32,
    }

    pub struct Gate {
        pub model: Token,
        pub node_uids: Vec<u64>,
        pub activation_points: [ActivationPoint; 2],
    }

    pub struct ActionParams {
        pub strings: Vec<ScsString>,
        pub target_tags: Vec<Token>,
        pub target_range: f32,
        pub flags: u32,
    }

    /// The six spawn-node lists of map versions below 900 (ETS2 1.48). Version
    /// 900 replaced them with one node list and a flag word per node.
    pub struct LegacyCompanySpawns {
        pub unload_easy: Vec<u64>,
        pub unload_medium: Vec<u64>,
        pub unload_hard: Vec<u64>,
        pub trailer: Vec<u64>,
        pub unknown: Vec<u64>,
        pub long_trailer: Vec<u64>,
    }
}

/// Marker in place of the number parameter count: no custom parameters at all.
const NO_PARAMS: u32 = u32::MAX;

/// The parameters of an action. A cutscene stores only these.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ActionBody {
    pub params: Option<(Vec<f32>, ActionParams)>,
}

impl Wire for ActionBody {
    fn read(r: &mut Reader<'_>) -> WireResult<Self> {
        let count: u32 = r.read()?;
        let params = if count == NO_PARAMS {
            None
        } else {
            let count = r.count(u64::from(count))?;
            Some((r.list(count)?, r.read()?))
        };
        Ok(Self { params })
    }
    fn write(&self, w: &mut Writer) {
        match &self.params {
            None => w.put(&NO_PARAMS),
            Some((numbers, rest)) => {
                w.put(numbers);
                w.put(rest);
            }
        }
    }
}

/// A trigger action: a name token followed by its parameters.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Action {
    pub name: Token,
    pub body: ActionBody,
}

impl Wire for Action {
    fn read(r: &mut Reader<'_>) -> WireResult<Self> {
        Ok(Self {
            name: r.read()?,
            body: r.read()?,
        })
    }
    fn write(&self, w: &mut Writer) {
        crate::wire::set_field("action");
        w.put(&self.name);
        w.put(&self.body);
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Trigger {
    pub tags: Vec<Token>,
    pub node_uids: Vec<u64>,
    pub actions: Vec<Action>,
    /// Radius; only stored when the trigger has exactly one node.
    pub range: Option<f32>,
}

impl Wire for Trigger {
    fn read(r: &mut Reader<'_>) -> WireResult<Self> {
        let tags = r.read()?;
        let node_uids: Vec<u64> = r.read()?;
        let actions = r.read()?;
        let range = if node_uids.len() == 1 {
            Some(r.read()?)
        } else {
            None
        };
        Ok(Self {
            tags,
            node_uids,
            actions,
            range,
        })
    }
    fn write(&self, w: &mut Writer) {
        crate::wire::set_field("tags");
        w.put(&self.tags);
        w.put(&self.node_uids);
        w.put(&self.actions);
        if self.node_uids.len() == 1 {
            w.put(&self.range.unwrap_or_default());
        }
    }
}

/// A company prefab slave. The per-spawn-point flags have no count of their
/// own: there is one for each entry of `spawn_node_uids`.
///
/// Version 898 (ETS2 1.48) stores the name and city in the opposite order and
/// splits the spawn nodes over six lists instead; see `legacy_spawns`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Company {
    pub city: Token,
    pub prefab_uid: u64,
    pub company: Token,
    pub node_uid: u64,
    pub spawn_node_uids: Vec<u64>,
    pub spawn_node_flags: Vec<u32>,
    /// Spawn-node lists used below version 900 only; empty from 900 on.
    pub legacy_spawns: LegacyCompanySpawns,
}

impl Company {
    /// Every spawn point with the 900+ flag word the node's list stands for.
    /// On 898 the six lists encode what the flag word encodes from 900 on.
    pub fn spawn_points(&self) -> Vec<(u64, u32)> {
        if self.spawn_node_uids.is_empty() && self.spawn_node_flags.is_empty() {
            self.legacy_spawns.spawn_points()
        } else {
            self.spawn_node_uids
                .iter()
                .copied()
                .zip(self.spawn_node_flags.iter().copied())
                .collect()
        }
    }
}

impl LegacyCompanySpawns {
    /// Every node of the six lists with the 900+ flag word it corresponds to:
    /// unload difficulty in bits 0-1, bit 2 for the trailer spawn lists, and
    /// "any length" in bits 4-7 of the long-trailer list.
    pub fn spawn_points(&self) -> Vec<(u64, u32)> {
        const LOAD: u32 = 1 << 2;
        const ANY_LENGTH: u32 = 15 << 4;
        let mut out = Vec::new();
        for (uids, flags) in [
            (&self.unload_easy, 1),
            (&self.unload_medium, 2),
            (&self.unload_hard, 3),
            (&self.trailer, LOAD),
            (&self.unknown, LOAD),
            (&self.long_trailer, LOAD | ANY_LENGTH),
        ] {
            out.extend(uids.iter().map(|&uid| (uid, flags)));
        }
        out
    }

    /// Every node in the six lists, in file order.
    pub fn node_uids(&self) -> Vec<u64> {
        [
            &self.unload_easy,
            &self.unload_medium,
            &self.unload_hard,
            &self.trailer,
            &self.unknown,
            &self.long_trailer,
        ]
        .into_iter()
        .flatten()
        .copied()
        .collect()
    }
}

impl Wire for Company {
    fn read(r: &mut Reader<'_>) -> WireResult<Self> {
        if r.version < 900 {
            let company = r.read()?;
            let city = r.read()?;
            let prefab_uid = r.read()?;
            let node_uid = r.read()?;
            let legacy_spawns = r.read()?;
            return Ok(Self {
                city,
                prefab_uid,
                company,
                node_uid,
                spawn_node_uids: Vec::new(),
                spawn_node_flags: Vec::new(),
                legacy_spawns,
            });
        }
        let city = r.read()?;
        let prefab_uid = r.read()?;
        let company = r.read()?;
        let node_uid = r.read()?;
        let spawn_node_uids: Vec<u64> = r.read()?;
        let spawn_node_flags = r.list(spawn_node_uids.len())?;
        Ok(Self {
            city,
            prefab_uid,
            company,
            node_uid,
            spawn_node_uids,
            spawn_node_flags,
            legacy_spawns: LegacyCompanySpawns::default(),
        })
    }
    fn write(&self, w: &mut Writer) {
        if w.version < 900 {
            crate::wire::set_field("company");
            w.put(&self.company);
            crate::wire::set_field("city");
            w.put(&self.city);
            w.put(&self.prefab_uid);
            w.put(&self.node_uid);
            w.put(&self.legacy_spawns);
            return;
        }
        assert_eq!(
            self.spawn_node_uids.len(),
            self.spawn_node_flags.len(),
            "company needs one flag field per spawn node"
        );
        crate::wire::set_field("city");
        w.put(&self.city);
        w.put(&self.prefab_uid);
        crate::wire::set_field("company");
        w.put(&self.company);
        w.put(&self.node_uid);
        w.put(&self.spawn_node_uids);
        w.list(&self.spawn_node_flags);
    }
}

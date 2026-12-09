//! Prefab descriptor (`.ppd`) reader, versions 0x16 to 0x19.
//!
//! ETS2 1.48 writes 0x17 (verified on the BSN pack's
//! `prefab/bd/bus_stand/bd_bus_station_01.ppd` and on stock
//! `prefab/administration/white_red.ppd`); 1.5x-1.6x write 0x19. Table
//! offsets and the node, spawn point and trigger point block sizes follow
//! the MIT-licensed ts-map; the navigation curve block was worked out from
//! stock files. Positions are in the prefab model's space, in metres. Words
//! whose meaning is not established are not exposed.

use serde::Serialize;

use crate::Error;

/// Newest descriptor version this reader lays out.
pub const SUPPORTED_VERSION: u32 = 0x19;
/// Oldest descriptor version this reader lays out.
pub const OLDEST_VERSION: u32 = 0x16;
const NODE_SIZE: usize = 0x68;
const CURVE_SIZE: usize = 0x84;
const TRIGGER_SIZE: usize = 0x30;
/// 0x17 and later: records of the `newdata1` table, not exposed (ConverterPIX
/// `ppd_0x17.h`: 47 words; the curve's last word indexes them).
const NEWDATA1_SIZE: usize = 188;

/// The parts of the record layout that differ between descriptor versions.
///
/// Everything else — the 96-byte header, the node (104), nav curve (132),
/// sign (52), map point (48), trigger point (48), intersection (16) and
/// terrain point variant (8) records — is laid out the same from 0x16 on
/// (ConverterPIX `structs/ppd_0x16.h` to `ppd_0x19.h`, LGPL-3.0, described in
/// our own words; TruckLib at tag `898-last` reads 0x16 with the same
/// tables). What changed between the versions we read:
/// - 0x17: the `newdata1` table appears (188-byte records, not exposed);
/// - 0x18: the spawn point gains a trailing flag word;
/// - 0x19: the semaphore record gains four trailing unknown words.
#[derive(Clone, Copy)]
struct Layout {
    spawn_size: usize,
    semaphore_size: usize,
    /// Whether a spawn point ends with the flag word added in 0x18.
    spawn_flags: bool,
    /// Whether the file carries the 0x17 `newdata1` table.
    newdata1: bool,
}

fn layout(version: u32) -> Result<Layout, Error> {
    let (spawn_size, semaphore_size, spawn_flags, newdata1) = match version {
        0x16 => (0x20, 0x44, false, false),
        0x17 => (0x20, 0x44, false, true),
        0x18 => (0x24, 0x44, true, true),
        0x19 => (0x24, 0x54, true, false),
        other => return Err(Error::PrefabVersion(other)),
    };
    Ok(Layout {
        spawn_size,
        semaphore_size,
        spawn_flags,
        newdata1,
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct PrefabNode {
    pub position: [f32; 3],
    /// Unit vector pointing into the prefab.
    pub direction: [f32; 3],
    /// Indices of navigation curves that start or end at this node.
    pub input_lanes: Vec<u32>,
    pub output_lanes: Vec<u32>,
    /// The ground outline that starts at this node: one list per model variant
    /// (a prefab without per-variant outlines has one list). See [`TerrainPoint`].
    pub terrain_points: Vec<Vec<TerrainPoint>>,
}

/// One point of the outline a prefab's node ground starts from.
///
/// Layout from the LGPL-3.0 ConverterPIX (`prefab.h`: the header's
/// `terrain_point_count`, `terrain_point_variant_count` and the three
/// `terrain_point_*_offset` words; `ppd_node_t` starting with
/// `terrain_point_idx`, `terrain_point_count`, `variant_idx`, `variant_count`;
/// `ppd_terrain_point_variant_t` as two words, first point and point count)
/// and from the GPL SCS Blender Tools' prefab exporter, which writes the same
/// data as `TerrainPoints` (position, normal) and `TerrainPointVariants`
/// (start, length) per node. Positions are in the prefab model's space; the
/// normal points away from the prefab.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct TerrainPoint {
    pub position: [f32; 3],
    pub normal: [f32; 3],
}

#[derive(Debug, Clone, Serialize)]
pub struct NavCurve {
    pub flags: u32,
    pub start: [f32; 3],
    pub end: [f32; 3],
    /// Quaternions, scalar part first.
    pub start_rotation: [f32; 4],
    pub end_rotation: [f32; 4],
    pub length: f32,
    pub next: Vec<u32>,
    pub previous: Vec<u32>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SpawnPoint {
    pub position: [f32; 3],
    pub rotation: [f32; 4],
    pub kind: u32,
    pub kind_name: &'static str,
    /// Extra flag word added in descriptor version 0x18; zero in a 0x16
    /// file, which stores none.
    pub flags: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct TriggerPoint {
    pub id: u32,
    pub action: String,
    pub position: [f32; 3],
}

/// A traffic signal slot of a prefab. Which model stands there comes from a
/// semaphore profile (`/def/world/semaphore_profile*.sii`): its `model` list is
/// indexed by `id`. Layout from the SCS modding wiki's prefab descriptor page.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Semaphore {
    pub position: [f32; 3],
    /// Quaternion, scalar first.
    pub rotation: [f32; 4],
    pub id: u32,
    /// The profile used when the map item names none.
    pub profile: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Descriptor {
    pub version: u32,
    pub semaphores: Vec<Semaphore>,
    pub nodes: Vec<PrefabNode>,
    pub curves: Vec<NavCurve>,
    pub spawn_points: Vec<SpawnPoint>,
    pub trigger_points: Vec<TriggerPoint>,
    pub sign_count: u32,
    pub semaphore_count: u32,
    pub map_point_count: u32,
    /// Map points whose navigation flags have 0x400 (prefab exit), model space, file order. Record of
    /// 48 bytes at the table of header 0x50: nav flags u32 at +0x04, position at +0x08 (SCS Blender Tools
    /// `consts.py` MPNF and `exp/pip/map_point.py`; ts-map `TsPrefab.cs`).
    pub exits: Vec<[f32; 3]>,
}

/// Spawn point type names, as listed by ts-map.
pub fn spawn_kind_name(kind: u32) -> &'static str {
    const NAMES: [&str; 26] = [
        "none",
        "trailer",
        "unload_easy",
        "gas",
        "service",
        "truck_stop",
        "weigh_station",
        "truck_dealer",
        "hotel",
        "custom",
        "parking",
        "task",
        "meet",
        "company",
        "garage",
        "buy",
        "recruitment",
        "camera",
        "bus_station",
        "unload_medium",
        "unload_hard",
        "unload_rigid",
        "weigh_cat",
        "company_unload",
        "trailer_spawn",
        "long_trailer",
    ];
    NAMES.get(kind as usize).copied().unwrap_or("unknown")
}

struct Bytes<'a>(&'a [u8]);

impl Bytes<'_> {
    fn u32(&self, offset: usize) -> Result<u32, Error> {
        let bytes = self
            .0
            .get(offset..offset + 4)
            .ok_or(Error::Truncated(offset))?;
        Ok(u32::from_le_bytes(bytes.try_into().expect("4 bytes")))
    }

    fn f32(&self, offset: usize) -> Result<f32, Error> {
        Ok(f32::from_bits(self.u32(offset)?))
    }

    fn floats<const N: usize>(&self, offset: usize) -> Result<[f32; N], Error> {
        let mut out = [0.0; N];
        for (i, value) in out.iter_mut().enumerate() {
            *value = self.f32(offset + i * 4)?;
        }
        Ok(out)
    }

    /// Indices from a fixed array in which `-1` marks an empty slot.
    fn indices(&self, offset: usize, slots: usize) -> Result<Vec<u32>, Error> {
        let mut out = Vec::new();
        for i in 0..slots {
            let value = self.u32(offset + i * 4)?;
            if value != u32::MAX {
                out.push(value);
            }
        }
        Ok(out)
    }

    /// Offsets of the blocks of a table, checked against the file length.
    fn table(&self, offset: usize, count: u32, size: usize) -> Result<Vec<usize>, Error> {
        let count = count as usize;
        if count == 0 {
            return Ok(Vec::new());
        }
        let end = count
            .checked_mul(size)
            .and_then(|len| len.checked_add(offset))
            .filter(|&end| end <= self.0.len())
            .ok_or(Error::Truncated(offset))?;
        Ok((offset..end).step_by(size).collect())
    }
}

/// The words of a navigation curve block that [`NavCurve`] does not carry, one
/// entry per curve in file order. Field positions follow the curve struct of
/// the LGPL-3.0 ConverterPIX (`ppd_curve_t`) and the SCS modding wiki's prefab
/// descriptor page.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CurveExtra {
    /// Curve name token.
    pub name: String,
    /// Word after the flags (ConverterPIX: `leads_to_nodes`), raw.
    pub leads_to_nodes: u32,
    /// Index into the prefab's semaphore table, -1 for none.
    pub semaphore_id: i32,
    /// Traffic rule token, empty for none.
    pub traffic_rule: String,
    /// Last word of the block (navigation node index), raw.
    pub nav_node_index: u32,
}

/// Reads [`CurveExtra`] for every navigation curve of a descriptor.
pub fn curve_extras(data: &[u8]) -> Result<Vec<CurveExtra>, Error> {
    let b = Bytes(data);
    let version = b.u32(0)?;
    layout(version)?; // the curve record is the same from 0x16 on
    let token = |at: usize| -> Result<String, Error> {
        Ok(crate::token_text(
            u64::from(b.u32(at)?) | u64::from(b.u32(at + 4)?) << 32,
        ))
    };
    b.table(b.u32(0x34)? as usize, b.u32(0x08)?, CURVE_SIZE)?
        .into_iter()
        .map(|at| {
            Ok(CurveExtra {
                name: token(at)?,
                leads_to_nodes: b.u32(at + 0x0c)?,
                semaphore_id: b.u32(at + 0x74)? as i32,
                traffic_rule: token(at + 0x78)?,
                nav_node_index: b.u32(at + 0x80)?,
            })
        })
        .collect()
}

pub fn parse(data: &[u8]) -> Result<Descriptor, Error> {
    let b = Bytes(data);
    let version = b.u32(0)?;
    let layout = layout(version)?;
    let node_count = b.u32(0x04)?;
    let curve_count = b.u32(0x08)?;
    let sign_count = b.u32(0x0c)?;
    let semaphore_count = b.u32(0x10)?;
    let spawn_count = b.u32(0x14)?;
    let map_point_count = b.u32(0x20)?;
    let trigger_count = b.u32(0x24)?;
    let node_offset = b.u32(0x30)? as usize;
    let curve_offset = b.u32(0x34)? as usize;
    let spawn_offset = b.u32(0x40)? as usize;
    let trigger_offset = b.u32(0x54)? as usize;
    let semaphore_offset = b.u32(0x3c)? as usize;
    let (point_count, variant_count) = (b.u32(0x18)? as usize, b.u32(0x1c)? as usize);
    let (point_pos_offset, point_normal_offset, point_variant_offset) = (
        b.u32(0x44)? as usize,
        b.u32(0x48)? as usize,
        b.u32(0x4c)? as usize,
    );
    if layout.newdata1 {
        // The table exists from 0x17 on; we expose none of it, but a count or
        // offset that walks off the file means the version is misread.
        let count = b.u32(0x2c)?;
        let offset = b.u32(0x5c)? as usize;
        b.table(offset, count, NEWDATA1_SIZE)?;
    };
    let semaphores = b
        .table(semaphore_offset, semaphore_count, layout.semaphore_size)?
        .into_iter()
        .map(|at| {
            let profile = u64::from(b.u32(at + 56)?) | u64::from(b.u32(at + 60)?) << 32;
            Ok(Semaphore {
                position: b.floats(at)?,
                rotation: b.floats(at + 12)?,
                id: b.u32(at + 32)?,
                profile: crate::token_text(profile),
            })
        })
        .collect::<Result<_, Error>>()?;

    let nodes = b
        .table(node_offset, node_count, NODE_SIZE)?
        .into_iter()
        .map(|at| {
            // The node's points, then its variants as (first, count) inside them.
            let (first, count) = (b.u32(at)? as usize, b.u32(at + 4)? as usize);
            let (v_first, v_count) = (b.u32(at + 8)? as usize, b.u32(at + 12)? as usize);
            let point = |i: usize| -> Result<TerrainPoint, Error> {
                if i >= point_count {
                    return Err(Error::Truncated(point_pos_offset));
                }
                Ok(TerrainPoint {
                    position: b.floats(point_pos_offset + i * 12)?,
                    normal: b.floats(point_normal_offset + i * 12)?,
                })
            };
            let mut terrain_points = Vec::new();
            if v_count == 0 || v_first + v_count > variant_count {
                terrain_points.push(
                    (first..first + count)
                        .map(point)
                        .collect::<Result<Vec<_>, Error>>()?,
                );
            } else {
                for v in v_first..v_first + v_count {
                    let (s, n) = (
                        b.u32(point_variant_offset + v * 8)? as usize,
                        b.u32(point_variant_offset + v * 8 + 4)? as usize,
                    );
                    // A range that leaves the node's points is not this layout: no outline.
                    let list = if s + n <= count {
                        (first + s..first + s + n)
                            .map(point)
                            .collect::<Result<Vec<_>, Error>>()?
                    } else {
                        Vec::new()
                    };
                    terrain_points.push(list);
                }
            }
            Ok(PrefabNode {
                position: b.floats(at + 0x10)?,
                direction: b.floats(at + 0x1c)?,
                input_lanes: b.indices(at + 0x28, 8)?,
                output_lanes: b.indices(at + 0x48, 8)?,
                terrain_points,
            })
        })
        .collect::<Result<_, Error>>()?;
    let curves = b
        .table(curve_offset, curve_count, CURVE_SIZE)?
        .into_iter()
        .map(|at| {
            Ok(NavCurve {
                flags: b.u32(at + 0x08)?,
                start: b.floats(at + 0x10)?,
                end: b.floats(at + 0x1c)?,
                start_rotation: b.floats(at + 0x28)?,
                end_rotation: b.floats(at + 0x38)?,
                length: b.f32(at + 0x48)?,
                next: b.indices(at + 0x4c, 4)?,
                previous: b.indices(at + 0x5c, 4)?,
            })
        })
        .collect::<Result<_, Error>>()?;
    let spawn_points = b
        .table(spawn_offset, spawn_count, layout.spawn_size)?
        .into_iter()
        .map(|at| {
            let kind = b.u32(at + 0x1c)?;
            Ok(SpawnPoint {
                position: b.floats(at)?,
                rotation: b.floats(at + 0x0c)?,
                kind,
                kind_name: spawn_kind_name(kind),
                flags: if layout.spawn_flags {
                    b.u32(at + 0x20)?
                } else {
                    0
                },
            })
        })
        .collect::<Result<_, Error>>()?;
    let trigger_points = b
        .table(trigger_offset, trigger_count, TRIGGER_SIZE)?
        .into_iter()
        .map(|at| {
            let action = u64::from(b.u32(at + 4)?) | u64::from(b.u32(at + 8)?) << 32;
            Ok(TriggerPoint {
                id: b.u32(at)?,
                action: crate::token_text(action),
                position: b.floats(at + 0x1c)?,
            })
        })
        .collect::<Result<_, Error>>()?;

    // Map points (prefab exit = nav flag 0x400); a table that does not fit leaves the list empty.
    let exits = b
        .table(b.u32(0x50)? as usize, map_point_count, 48)
        .map(|at| {
            at.into_iter()
                .filter(|&p| b.u32(p + 4).is_ok_and(|f| f & 0x400 != 0))
                .filter_map(|p| b.floats(p + 8).ok())
                .collect()
        })
        .unwrap_or_default();
    Ok(Descriptor {
        version,
        semaphores,
        nodes,
        curves,
        spawn_points,
        trigger_points,
        sign_count,
        semaphore_count,
        map_point_count,
        exits,
    })
}

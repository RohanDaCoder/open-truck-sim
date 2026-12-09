//! Models, buildings, curves, signs and other items of the `.aux` file.

use super::*;

wire_struct! {
    /// Vegetation setting of a bezier patch: the wiki's vegetation struct
    /// without its scale and start/end fields.
    pub struct BezierVegetation {
        pub name: Token,
        pub density: U16Tenths,
        pub high_poly_distance: U8Tenths,
    }
}

wire_struct! {
    pub struct Model {
        pub model: Token,
        pub look: Token,
        pub variant: Token,
        pub additional_parts: Vec<Token>,
        pub node_uid: u64,
        pub scale: Float3,
        pub terrain_material: Token,
        pub terrain_color: u32,
        pub terrain_rotation: f32,
    }

    pub struct Buildings {
        pub scheme: Token,
        pub look: Token,
        pub node_uids: [u64; 2],
        pub length: f32,
        pub random_seed: u32,
        pub stretch_coef: f32,
        pub height_offsets: Vec<f32>,
    }

    pub struct Subcurve {
        pub model: Token,
        pub flags: u32,
        pub random_seed: u32,
        pub stretch_coef: f32,
        pub scale: f32,
        pub fixed_step: f32,
        pub terrain_material: Token,
        pub terrain_color: u32,
        pub terrain_rotation: f32,
        pub first_part: Token,
        pub last_part: Token,
        pub center_part_variation: Token,
        pub look: Token,
        pub height_offsets: Vec<f32>,
        pub initial_height_offset: f32,
        pub start_offset: [f32; 2],
        pub end_offset: [f32; 2],
    }

    pub struct FarModelEntry {
        pub model: Token,
        pub scale: Float3,
    }

    pub struct FarModel {
        pub half_size: [f32; 2],
        pub models: Vec<FarModelEntry>,
        pub child_uids: Vec<u64>,
        pub node_uids: Vec<u64>,
    }

    pub struct BezierPatch {
        pub control_points: [Float3; 16],
        pub x_tessellation: u16,
        pub z_tessellation: u16,
        pub node_uid: u64,
        pub random_seed: u32,
        pub vegetation: [BezierVegetation; 3],
        pub vegetation_spheres: Vec<VegetationSphere>,
        pub terrain: QuadInfo,
    }

    pub struct Mover {
        pub tags: Vec<Token>,
        pub model: Token,
        pub look: Token,
        pub variant: Token,
        pub speed: f32,
        pub end_delay: f32,
        pub width: f32,
        pub count: u32,
        pub lengths: Vec<f32>,
        pub node_uids: Vec<u64>,
    }

    pub struct Walker {
        pub name_prefix: Token,
        pub speed: f32,
        pub end_delay: f32,
        pub count: u32,
        pub width: f32,
        pub angle: f32,
        pub lengths: Vec<f32>,
        pub node_uids: Vec<u64>,
    }

    pub struct EnvironmentArea {
        pub half_size: [f32; 2],
        pub fog_mask_preset: i32,
        pub climate: Since<901, Token>,
        pub reflection_cube: Since<901, Token>,
        pub node_uid: u64,
    }

    pub struct Hinge {
        pub model: Token,
        pub look: Token,
        pub node_uid: u64,
        pub min_rotation: f32,
        pub max_rotation: f32,
    }

    pub struct AnimatedModel {
        pub tags: Vec<Token>,
        pub model: Token,
        pub node_uid: u64,
    }

    pub struct CameraPoint {
        pub tags: Vec<Token>,
        pub node_uid: u64,
    }

    pub struct Keyframe {
        pub speed_easing: i32,
        pub rotation_easing: i32,
        pub speed_multiplier: f32,
        pub fov: f32,
        pub control_point1: Float3,
        pub control_point2: Float3,
    }

    pub struct CameraPath {
        pub tags: Vec<Token>,
        pub node_uids: Vec<u64>,
        pub track_node_uids: Vec<u64>,
        pub curve_control_node_uids: Vec<u64>,
        pub keyframes: Vec<Keyframe>,
        pub camera_speed: f32,
    }

    pub struct Hookup {
        pub name: ScsString,
        pub node_uid: u64,
    }

    pub struct Sound {
        pub sound: Token,
        pub reverb: Token,
        pub area_size: [f32; 2],
        pub node_uid: u64,
    }

    pub struct SignBoard {
        pub road: Token,
        pub city1: Token,
        pub city2: Token,
    }

    pub struct SignAttributeOverride {
        pub id: u32,
        pub area_name: Token,
        pub attributes: Vec<SignAttribute>,
    }

    /// An item grouping `.aux` items; their data and nodes live inside it.
    pub struct Compound {
        pub node_uid: u64,
        pub items: Vec<Item>,
        pub nodes: Vec<Node>,
    }
}

/// A curve model placed along a path. Up to version 906 a curve places one
/// scheme; 907 allows four, selected by a slot mask.
#[derive(Debug, Clone, PartialEq)]
pub enum Curve {
    Single(CurveSingle),
    Multi(CurveMulti),
}

impl Default for Curve {
    fn default() -> Self {
        Self::Multi(CurveMulti::default())
    }
}

wire_struct! {
    /// Layout before version 907.
    pub struct CurveSingle {
        pub model: Token,
        pub node_uids: [u64; 4],
        pub length: f32,
        pub random_seed: u32,
        pub stretch_coef: f32,
        pub scale: f32,
        pub fixed_step: f32,
        pub terrain_material: Token,
        pub terrain_color: u32,
        pub terrain_rotation: f32,
        pub first_part: Token,
        pub last_part: Token,
        pub center_part_variation: Token,
        pub look: Token,
        pub height_offsets: Vec<f32>,
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct CurveMulti {
    pub node_uids: [u64; 4],
    pub length: f32,
    pub subcurve_mask: u32,
    /// One per set bit of the mask, lowest slot first.
    pub subcurves: Vec<Subcurve>,
}

impl Wire for Curve {
    fn read(r: &mut Reader<'_>) -> WireResult<Self> {
        if r.version < 907 {
            return Ok(Self::Single(r.read()?));
        }
        let node_uids = r.read()?;
        let length = r.read()?;
        let subcurve_mask: u32 = r.read()?;
        let subcurves = r.list((subcurve_mask & 0xf).count_ones() as usize)?;
        Ok(Self::Multi(CurveMulti {
            node_uids,
            length,
            subcurve_mask,
            subcurves,
        }))
    }
    /// The variant must match the writer's version.
    fn write(&self, w: &mut Writer) {
        match self {
            Self::Single(curve) => {
                assert!(
                    w.version < 907,
                    "single-scheme curve cannot be written as version 907"
                );
                w.put(curve);
            }
            Self::Multi(curve) => {
                assert!(w.version >= 907, "multi-scheme curve needs version 907");
                assert_eq!(
                    curve.subcurves.len(),
                    (curve.subcurve_mask & 0xf).count_ones() as usize,
                    "curve needs one subcurve per mask bit"
                );
                w.put(&curve.node_uids);
                w.put(&curve.length);
                w.put(&curve.subcurve_mask);
                w.list(&curve.subcurves);
            }
        }
    }
}

/// Value of an overridden sign template attribute.
#[derive(Debug, Clone, PartialEq)]
pub enum SignValue {
    Byte(i8),
    Int(i32),
    Uint(u32),
    Float(f32),
    Text(ScsString),
    Ulong(u64),
}

#[derive(Debug, Clone, PartialEq)]
pub struct SignAttribute {
    pub index: u32,
    pub value: SignValue,
}

impl Default for SignAttribute {
    fn default() -> Self {
        Self {
            index: 0,
            value: SignValue::Byte(0),
        }
    }
}

impl Wire for SignAttribute {
    fn read(r: &mut Reader<'_>) -> WireResult<Self> {
        let kind: u16 = r.read()?;
        let index = r.read()?;
        let value = match kind {
            1 => SignValue::Byte(r.read()?),
            2 => SignValue::Int(r.read()?),
            3 => SignValue::Uint(r.read()?),
            4 => SignValue::Float(r.read()?),
            5 => SignValue::Text(r.read()?),
            6 => SignValue::Ulong(r.read()?),
            other => return Err(r.error(format!("unknown sign attribute type {other}"))),
        };
        Ok(Self { index, value })
    }
    fn write(&self, w: &mut Writer) {
        let kind: u16 = match self.value {
            SignValue::Byte(_) => 1,
            SignValue::Int(_) => 2,
            SignValue::Uint(_) => 3,
            SignValue::Float(_) => 4,
            SignValue::Text(_) => 5,
            SignValue::Ulong(_) => 6,
        };
        w.put(&kind);
        w.put(&self.index);
        match &self.value {
            SignValue::Byte(v) => w.put(v),
            SignValue::Int(v) => w.put(v),
            SignValue::Uint(v) => w.put(v),
            SignValue::Float(v) => w.put(v),
            SignValue::Text(v) => w.put(v),
            SignValue::Ulong(v) => w.put(v),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Sign {
    pub model: Token,
    pub node_uid: u64,
    pub look: Token,
    pub variant: Token,
    /// Legacy navigation boards, counted by a single byte.
    pub boards: Vec<SignBoard>,
    pub override_template: ScsString,
    /// The two lists below exist only when `override_template` is not empty.
    pub board_overrides: Since<906, Vec<BoardOverride>>,
    pub overrides: Vec<SignAttributeOverride>,
}

impl Wire for Sign {
    fn read(r: &mut Reader<'_>) -> WireResult<Self> {
        let model = r.read()?;
        let node_uid = r.read()?;
        let look = r.read()?;
        let variant = r.read()?;
        let board_count: u8 = r.read()?;
        let boards = r.list(usize::from(board_count))?;
        let override_template: ScsString = r.read()?;
        let (board_overrides, overrides) = if override_template.is_empty() {
            (Since(None), Vec::new())
        } else {
            (r.read()?, r.read()?)
        };
        Ok(Self {
            model,
            node_uid,
            look,
            variant,
            boards,
            override_template,
            board_overrides,
            overrides,
        })
    }
    fn write(&self, w: &mut Writer) {
        crate::wire::set_field("model");
        w.put(&self.model);
        w.put(&self.node_uid);
        crate::wire::set_field("look");
        w.put(&self.look);
        crate::wire::set_field("variant");
        w.put(&self.variant);
        w.put(&u8::try_from(self.boards.len()).expect("more than 255 sign boards"));
        w.list(&self.boards);
        w.put(&self.override_template);
        if !self.override_template.is_empty() {
            w.put(&self.board_overrides);
            w.put(&self.overrides);
        }
    }
}

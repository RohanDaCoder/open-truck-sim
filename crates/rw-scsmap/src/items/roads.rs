//! Roads, prefabs and terrain, including the `.data` payloads.

use super::*;

wire_struct! {
    pub struct Railing {
        pub model: Token,
        pub offset: S16Hundredths,
    }

    pub struct RailingPair {
        pub right: Railing,
        pub left: Railing,
    }

    /// Base part of a road.
    pub struct Road {
        pub road_flags: u32,
        pub road_look: Token,
        pub right_lanes_variant: Token,
        pub left_lanes_variant: Token,
        pub right_template_variant: Token,
        pub left_template_variant: Token,
        pub right_edge_right: Token,
        pub right_edge_left: Token,
        pub left_edge_right: Token,
        pub left_edge_left: Token,
        pub right_profile: Token,
        pub right_profile_coef: f32,
        pub left_profile: Token,
        pub left_profile_coef: f32,
        pub right_template_look: Token,
        pub left_template_look: Token,
        pub road_material: Token,
        pub railings: [RailingPair; 3],
        pub right_road_height: S32Hundredths,
        pub left_road_height: S32Hundredths,
        pub node0_uid: u64,
        pub node1_uid: u64,
        pub length: f32,
    }

    pub struct RoadModel {
        pub model: Token,
        pub offset: S16Hundredths,
        pub distance: S16Hundredths,
    }

    pub struct RoadSide {
        pub models: [RoadModel; 2],
        pub terrain_size: U16Tenths,
        pub vegetation: [Vegetation; 3],
        pub sidewalk: Token,
        pub terrain: QuadInfo,
    }

    pub struct EdgeOverride {
        pub position: i16,
        pub count: u16,
        pub edge: Token,
        pub look: Since<905, Token>,
    }

    pub struct VariantOverride {
        pub position: i16,
        pub count: u16,
        pub variant: Token,
    }

    pub struct EdgeLooks {
        pub right_edge_right: Token,
        pub right_edge_left: Token,
        pub left_edge_right: Token,
        pub left_edge_left: Token,
    }

    /// `.data` payload of a road.
    pub struct RoadData {
        pub overlay_scheme: Token,
        pub right: RoadSide,
        pub left: RoadSide,
        pub center_material: Token,
        pub center_material_color: u32,
        pub center_material_rotation: u16,
        pub random_seed: u32,
        pub previous_length: Since<903, f32>,
        pub center_vegetation: Token,
        pub center_vegetation_density: u16,
        pub center_vegetation_scale: u8,
        pub center_vegetation_offset: u8,
        pub left_detail_vegetation_min: u16,
        pub right_detail_vegetation_min: u16,
        pub left_detail_vegetation: u16,
        pub right_detail_vegetation: u16,
        pub vegetation_spheres: Vec<VegetationSphere>,
        pub left_additional_parts: Vec<Token>,
        pub right_additional_parts: Vec<Token>,
        pub left_edge_overrides: Vec<EdgeOverride>,
        pub right_edge_overrides: Vec<EdgeOverride>,
        pub left_variant_overrides: Vec<VariantOverride>,
        pub right_variant_overrides: Vec<VariantOverride>,
        pub edge_looks: Since<905, EdgeLooks>,
    }

    pub struct PrefabNode {
        pub terrain_profile: Token,
        pub terrain_profile_coef: f32,
    }

    /// Base part of a prefab.
    pub struct PrefabHead {
        pub model: Token,
        pub variant: Token,
        pub additional_parts: Vec<Token>,
        pub node_uids: Vec<u64>,
        pub slave_uids: Vec<u64>,
        pub ferry_link_uid: u64,
        pub origin_index: u16,
    }

    pub struct PrefabNodeTerrain {
        pub terrain_size: U16Tenths,
        pub detail_vegetation_min: u16,
        pub detail_vegetation_max: u16,
        pub vegetation: [Vegetation; 2],
    }

    /// A named planting part of a prefab (`veg_1`..`veg_4`) with two vegetation
    /// sets, 32 bytes. The wiki leaves this struct undocumented; the layout is
    /// from the private behavior spec `format-unknowns.md` ("Prefab item"),
    /// read from value statistics over the stock map.
    pub struct PrefabVegetationPart {
        pub part_name: Token,
        pub vegetation1: Token,
        pub density1: U16Tenths,
        pub scale1: u16,
        pub vegetation2: Token,
        pub density2: U16Tenths,
        pub scale2: u16,
    }

    pub struct PrefabCorner {
        pub model: Token,
        pub variant: Token,
        pub look: Token,
    }

    /// `.data` payload of a prefab.
    pub struct PrefabData {
        pub look: Token,
        pub node_terrain: [PrefabNodeTerrain; 6],
        pub vegetation_parts: Vec<PrefabVegetationPart>,
        pub random_seed: u32,
        pub vegetation_spheres: Vec<VegetationSphere>,
        pub corners: [PrefabCorner; 6],
        pub quads: [QuadInfo; 6],
    }

    pub struct TerrainSide {
        pub terrain_size: U16Tenths,
        pub profile: Token,
        pub profile_coef: f32,
        /// Profile of the previous terrain in the chain.
        pub previous_profile: Token,
        pub previous_profile_coef: f32,
        pub vegetation: [Vegetation; 3],
        pub detail_vegetation_min: u16,
        pub detail_vegetation_max: u16,
    }

    pub struct Terrain {
        pub node0_uid: u64,
        pub node1_uid: u64,
        pub node0_offset: Float3,
        pub node1_offset: Float3,
        pub length: f32,
        pub previous_length: Since<903, f32>,
        pub random_seed: u32,
        pub railings: [Railing; 3],
        pub right: TerrainSide,
        pub left: TerrainSide,
        pub vegetation_spheres: Vec<VegetationSphere>,
        pub right_terrain: QuadInfo,
        pub left_terrain: QuadInfo,
        pub right_edge: Token,
        pub right_edge_look: Token,
        pub left_edge: Token,
        pub left_edge_look: Token,
    }
}

/// Base part of a prefab, followed by per-node terrain and the semaphore
/// profile. The per-node list has no count of its own.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Prefab {
    pub head: PrefabHead,
    pub nodes: Vec<PrefabNode>,
    pub semaphore_profile: Token,
}

impl Wire for Prefab {
    fn read(r: &mut Reader<'_>) -> WireResult<Self> {
        let head: PrefabHead = r.read()?;
        let nodes = r.list(head.node_uids.len())?;
        Ok(Self {
            head,
            nodes,
            semaphore_profile: r.read()?,
        })
    }
    fn write(&self, w: &mut Writer) {
        assert_eq!(
            self.nodes.len(),
            self.head.node_uids.len(),
            "prefab needs one node info per node"
        );
        w.put(&self.head);
        w.list(&self.nodes);
        crate::wire::set_field("semaphore_profile");
        w.put(&self.semaphore_profile);
    }
}

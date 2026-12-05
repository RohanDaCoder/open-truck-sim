//! Headless Vulkan renderer.
//!
//! - **Bindless:** one descriptor set holds every buffer and a variable-size
//!   array of all textures; materials index into it.
//! - **GPU-driven:** a compute pass culls every draw item against the frustum
//!   and the view distance, picks its LOD from projected error, and writes
//!   indirect commands per material bucket (opaque, cut-out, blended). The
//!   draws use the counts it wrote (`vkCmdDrawIndexedIndirectCount`, or with
//!   mesh shaders `vkCmdDrawMeshTasksIndirectCountEXT`, where a task shader
//!   also culls each meshlet).
//! - **Streamed chunks:** the scene lives in shared GPU arrays ("arenas") with
//!   free-range lists. [`Renderer::add_chunk`] places one sector's meshes,
//!   instances and materials into free ranges and queues its bytes; every
//!   frame copies a bounded slice of the queue through one staging buffer, and
//!   the chunk appears when its last slice has landed.
//!   [`Renderer::remove_chunk`] gives the ranges and textures back for reuse.
//!   Nothing is rebuilt and no frame waits for an upload.
//! - **Camera-relative:** positions are 64-bit on the CPU. A chunk stores
//!   sector-local 32-bit positions; its offset from the camera is computed in
//!   64-bit every frame (`wts_stream::to_render_space`) and passed as 32-bit.
//!   The whole-scene path (`set_scene`) stores each instance origin as two
//!   32-bit halves and subtracts the camera's halves in the shader. Either
//!   way precision does not depend on the distance from the map origin.
//! - **View distance:** one step ([`ViewDistance`]) sets the object, shadow and
//!   vegetation distances together.
//! - Reverse-Z depth with an infinite far plane.
//!
//! A frame records about forty commands and allocates nothing.

pub mod chunks;
pub mod ctx;
pub mod gpu_types;
pub mod scene;
pub mod view;

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Result, bail};
use ash::vk;
use glam::{DVec3, Vec3, Vec4};
use gpu_allocator::MemoryLocation;
use wts_cook::CookedTexture;
use wts_formats::texture::Format;

pub use crate::chunks::{ArenaReserve, ChunkId, FrameStats, GpuMemory};
use crate::chunks::Ranges;
use crate::ctx::{Buf, Ctx, Img, Wants};
use crate::gpu_types::{Frame, MAX_CHUNKS, NO_TEXTURE, split};
use crate::scene::Flat;
pub use crate::view::{CASCADE_FAR, ViewDistance, ViewParams};
pub use wts_stream::{SectorId, WorldPos};

macro_rules! spv {
    ($name:literal) => {
        include_bytes!(concat!(env!("OUT_DIR"), "/", $name, ".spv"))
    };
}

const COLOR: vk::Format = vk::Format::R8G8B8A8_SRGB;
const DEPTH: vk::Format = vk::Format::D32_SFLOAT;
/// Camera passes: opaque, cut-out, blended.
const CAMERA_BUCKETS: u32 = 3;
/// Sun-shadow cascades, one command bucket each (after the camera buckets).
const CASCADES: u32 = 4;
const BUCKETS: u64 = (CAMERA_BUCKETS + CASCADES) as u64;
/// Side of one cascade in the 2x2 shadow atlas, texels. Matches SHADOW_RES in common.glsl.
const SHADOW_RES: u32 = 2048;
/// Half depth of the shadow boxes along the sun direction, metres.
const SHADOW_DEPTH: f32 = 1500.0;
/// Timestamps: frame start, after uploads + cull, after shadows, after opaque + cut-out + sky, after blend.
const STAMPS: u32 = 5;

/// The shared scene arrays.
const A_VERT: usize = 0;
const A_INDEX: usize = 1;
const A_MESHLET: usize = 2;
const A_MVERT: usize = 3;
const A_MTRI: usize = 4;
const A_DRAW: usize = 5;
const A_INST: usize = 6;
const A_MAT: usize = 7;
/// Bytes per element.
const ELEM: [u64; 8] = [24, 4, 48, 4, 4, 128, 80, 32];
const ARENA_NAME: [&str; 8] = ["vertices", "indices", "meshlets", "meshlet vertices", "meshlet triangles", "draws", "instances", "materials"];
/// Descriptor binding of each array (the index array is bound as an index buffer only).
const ARENA_BINDING: [Option<u32>; 8] = [Some(4), None, Some(5), Some(6), Some(7), Some(1), Some(2), Some(3)];
/// Upload order: draws last, so a draw item never points at data that is not there yet.
const UPLOAD_ORDER: [usize; 8] = [A_VERT, A_INDEX, A_MESHLET, A_MVERT, A_MTRI, A_MAT, A_INST, A_DRAW];
/// Texture slots in the bindless array (fewer when the device allows fewer).
const TEX_SLOTS_MAX: u32 = 16384;
/// The staging buffer. One frame copies at most `RenderConfig::upload_bytes_per_frame` of it.
const STAGING: u64 = 8 << 20;
/// A job that belongs to no chunk (a shared texture).
const NO_CHUNK: u32 = u32::MAX;

#[derive(Debug, Clone, Copy)]
pub struct Camera {
    pub position: [f64; 3],
    /// Degrees; 0 looks north (-Z), 90 east (+X).
    pub yaw: f64,
    /// Degrees down.
    pub pitch: f64,
    /// Vertical field of view, degrees.
    pub fov_y: f32,
    pub near: f32,
}

impl Camera {
    pub fn forward(&self) -> DVec3 {
        let (y, p) = (self.yaw.to_radians(), self.pitch.to_radians());
        DVec3::new(y.sin() * p.cos(), -p.sin(), -y.cos() * p.cos())
    }
}

#[derive(Debug, Clone)]
pub struct Options {
    pub width: u32,
    pub height: u32,
    /// Supersampling factor per axis (the picture is rendered this much
    /// larger and box-filtered down on readback).
    pub supersample: u32,
    pub mesh_shaders: Option<bool>,
    /// LOD switch: largest allowed projected error, pixels.
    pub lod_pixels: f32,
}

/// Settings beside [`Options`]: view distance and streaming.
#[derive(Debug, Clone)]
pub struct RenderConfig {
    /// The view-distance step. Default: env `WTS_VIEW=0..4`, else `Medium`.
    pub view: ViewDistance,
    /// Chunk bytes copied to the GPU per frame (at most the 8 MiB staging buffer).
    pub upload_bytes_per_frame: u64,
    /// Scene array capacity to set aside before chunks arrive. `None` grows the
    /// arrays on demand (each grow copies the array once on the GPU).
    pub reserve: Option<ArenaReserve>,
}

impl Default for RenderConfig {
    fn default() -> Self {
        RenderConfig { view: ViewDistance::from_env().unwrap_or_default(), upload_bytes_per_frame: 2 << 20, reserve: None }
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct GpuTimes {
    /// Upload copies and culling.
    pub cull_ms: f64,
    pub shadow_ms: f64,
    pub opaque_ms: f64,
    pub blend_ms: f64,
    pub total_ms: f64,
    /// Render-thread time of the frame without the wait for the GPU.
    pub cpu_ms: f64,
}

#[derive(Debug, Default, Clone)]
pub struct SceneInfo {
    pub draws: usize,
    pub instances: usize,
    pub vertices: usize,
    pub triangles: usize,
    pub meshlets: usize,
    pub textures: usize,
    pub texture_bytes: u64,
    pub geometry_bytes: u64,
    pub missing_textures: usize,
    pub dropped_textures: usize,
    pub hidden_draws: usize,
    pub vegetation_draws: usize,
}

struct Pipes {
    layout: vk::PipelineLayout,
    set_layout: vk::DescriptorSetLayout,
    cull: vk::Pipeline,
    sky: vk::Pipeline,
    shadow: vk::Pipeline,
    /// Depth only, for cut-out materials in the camera view.
    prepass: vk::Pipeline,
    /// opaque, cut-out, blended, cut-out after the depth pre-pass
    draw: [vk::Pipeline; 4],
}

struct Arena {
    buf: Buf,
    ranges: Ranges,
}

struct TexEntry {
    img: Img,
    refs: u32,
    bytes: u64,
    /// Keeps the cooked texture alive: its address is the key in `tex_ids`.
    tex: Arc<CookedTexture>,
}

struct Chunk {
    generation: u32,
    /// `None` for the whole scene of `set_scene`.
    sector: Option<SectorId>,
    /// (first element, count) in each arena.
    ranges: [(u32, u32); 8],
    textures: Vec<u32>,
    /// Visible once every upload job up to this one is done.
    ready_seq: u64,
    visible: bool,
    info: SceneInfo,
}

enum JobKind {
    Buffer { arena: usize, dst: u64, data: Arc<Flat>, done: u64 },
    Tex { slot: u32, tex: Arc<CookedTexture>, mip: u32, row: u32, started: bool },
}

struct Job {
    seq: u64,
    chunk: u32,
    bytes: u64,
    kind: JobKind,
}

/// One shadow cascade as it was last drawn, in world terms, so it can be
/// sampled from a later camera position.
#[derive(Default, Clone, Copy)]
struct Casc {
    anchor: DVec3,
    /// Box centre on the light's right and up axes and along the light, relative to `anchor`.
    sx: f64,
    sy: f64,
    sz: f64,
    r: f32,
    texel: f32,
}

pub struct Renderer {
    ctx: Ctx,
    opts: Options,
    config: RenderConfig,
    view: ViewParams,
    pipes: Pipes,
    sampler: vk::Sampler,
    shadow_sampler: vk::Sampler,
    color: Img,
    depth: Img,
    shadow: Img,
    /// The atlas has been drawn once (its layout is "read only" between frames).
    shadow_ready: bool,
    /// Unit vector towards the sun.
    sun: Vec3,
    readback: Buf,
    frame_ubo: Buf,
    queries: vk::QueryPool,
    cb: vk::CommandBuffer,
    fence: vk::Fence,
    mesh: bool,
    /// Cut-outs get a depth pre-pass (env `WTS_PREPASS`).
    prepass: bool,
    /// Far shadow cascades take turns (env `WTS_SHADOW_STAGGER`).
    stagger: bool,

    arenas: [Arena; 8],
    cmds: Buf,
    counts: Buf,
    /// Host copy of `counts` after each frame.
    stats_buf: Buf,
    /// One vec4 per chunk slot: offset from the camera, visible flag.
    chunk_buf: Buf,
    staging: Buf,
    pool: vk::DescriptorPool,
    set: vk::DescriptorSet,

    tex: Vec<Option<TexEntry>>,
    tex_free: Vec<u32>,
    tex_ids: HashMap<usize, u32>,
    tex_slots: u32,
    tex_bytes: u64,
    dropped_textures: usize,

    chunks: Vec<Option<Chunk>>,
    chunk_free: Vec<u32>,
    generation: u32,
    legacy: Option<Chunk>,

    queue: VecDeque<Job>,
    next_seq: u64,
    done_seq: u64,
    queued_bytes: u64,
    /// Byte ranges of the draw array to zero before the next uploads.
    fills: Vec<(u64, u64)>,
    /// (old, new, bytes): array contents to carry over after a grow.
    grow_copies: Vec<(vk::Buffer, vk::Buffer, u64)>,
    /// Buffers to free once the next submit has finished.
    deferred: Vec<Buf>,

    frame_no: u64,
    casc: [Casc; CASCADES as usize],
    casc_valid: u32,
    stats: FrameStats,
    stat_frames: u64,
    stat_camera_tris: u64,
    stat_shadow_tris: u64,
    stat_camera_draws: u64,
}

fn shader(d: &ash::Device, code: &[u8]) -> Result<vk::ShaderModule> {
    let words: Vec<u32> = code.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
    Ok(unsafe { d.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&words), None)? })
}

fn vk_format(f: Format, srgb: bool) -> vk::Format {
    use vk::Format as F;
    match (f, srgb) {
        (Format::Bc1, true) => F::BC1_RGBA_SRGB_BLOCK,
        (Format::Bc1, false) => F::BC1_RGBA_UNORM_BLOCK,
        (Format::Bc2, true) => F::BC2_SRGB_BLOCK,
        (Format::Bc2, false) => F::BC2_UNORM_BLOCK,
        (Format::Bc3, true) => F::BC3_SRGB_BLOCK,
        (Format::Bc3, false) => F::BC3_UNORM_BLOCK,
        (Format::Bc4, _) => F::BC4_UNORM_BLOCK,
        (Format::Bc5, _) => F::BC5_UNORM_BLOCK,
        (Format::Bc7, true) => F::BC7_SRGB_BLOCK,
        (Format::Bc7, false) => F::BC7_UNORM_BLOCK,
        (Format::Rgba8, true) => F::R8G8B8A8_SRGB,
        (Format::Rgba8, false) => F::R8G8B8A8_UNORM,
        (Format::Bgra8, true) => F::B8G8R8A8_SRGB,
        (Format::Bgra8, false) => F::B8G8R8A8_UNORM,
        (Format::Rg16, _) => F::R16G16_UNORM,
    }
}

fn barrier(d: &ash::Device, cb: vk::CommandBuffer, src: (vk::PipelineStageFlags2, vk::AccessFlags2), dst: (vk::PipelineStageFlags2, vk::AccessFlags2)) {
    let m = [vk::MemoryBarrier2::default().src_stage_mask(src.0).src_access_mask(src.1).dst_stage_mask(dst.0).dst_access_mask(dst.1)];
    unsafe { d.cmd_pipeline_barrier2(cb, &vk::DependencyInfo::default().memory_barriers(&m)) };
}

#[allow(clippy::too_many_arguments)]
fn image_barrier(
    d: &ash::Device,
    cb: vk::CommandBuffer,
    image: vk::Image,
    aspect: vk::ImageAspectFlags,
    old: vk::ImageLayout,
    new: vk::ImageLayout,
    src: (vk::PipelineStageFlags2, vk::AccessFlags2),
    dst: (vk::PipelineStageFlags2, vk::AccessFlags2),
) {
    let b = [vk::ImageMemoryBarrier2::default()
        .image(image)
        .old_layout(old)
        .new_layout(new)
        .src_stage_mask(src.0)
        .src_access_mask(src.1)
        .dst_stage_mask(dst.0)
        .dst_access_mask(dst.1)
        .subresource_range(vk::ImageSubresourceRange::default().aspect_mask(aspect).level_count(vk::REMAINING_MIP_LEVELS).layer_count(1))];
    unsafe { d.cmd_pipeline_barrier2(cb, &vk::DependencyInfo::default().image_memory_barriers(&b)) };
}

/// Texel block side and bytes per block.
fn block(f: Format) -> (u32, u64) {
    match f {
        Format::Bc1 | Format::Bc4 => (4, 8),
        Format::Bc2 | Format::Bc3 | Format::Bc5 | Format::Bc7 => (4, 16),
        Format::Rgba8 | Format::Bgra8 | Format::Rg16 => (1, 4),

    }
}

fn arena_bytes(f: &Flat, arena: usize) -> &[u8] {
    match arena {
        A_VERT => &f.vertices,
        A_INDEX => bytemuck::cast_slice(&f.indices),
        A_MESHLET => &f.meshlets,
        A_MVERT => bytemuck::cast_slice(&f.meshlet_vertices),
        A_MTRI => bytemuck::cast_slice(&f.meshlet_triangles),
        A_DRAW => bytemuck::cast_slice(&f.draws),
        A_INST => bytemuck::cast_slice(&f.instances),
        _ => bytemuck::cast_slice(&f.materials),
    }
}

fn flat_info(f: &Flat) -> SceneInfo {
    SceneInfo {
        draws: f.draws.len(),
        instances: f.instances.len(),
        vertices: f.vertices.len() / 24,
        triangles: f.draws.iter().map(|x| x.lods[0][1] as usize / 3).sum(),
        meshlets: f.meshlets.len() / 48,
        missing_textures: f.missing_textures,
        hidden_draws: f.hidden_draws,
        vegetation_draws: f.vegetation_draws,
        ..Default::default()
    }
}

fn env_flag(name: &str, default: bool) -> bool {
    std::env::var(name).ok().and_then(|v| v.parse::<u32>().ok()).map_or(default, |v| v != 0)
}

impl Renderer {
    /// A renderer with the default [`RenderConfig`] (view distance from env `WTS_VIEW`).
    pub fn new(opts: Options) -> Result<Self> {
        Self::with_config(opts, RenderConfig::default())
    }

    pub fn with_config(opts: Options, config: RenderConfig) -> Result<Self> {
        let mut ctx = Ctx::new(&Wants { mesh_shaders: opts.mesh_shaders })?;
        let mesh = ctx.mesh.is_some();
        let d = ctx.device.clone();
        let pipes = Self::pipelines(&d, mesh, ctx.max_textures, ctx.update_after_bind)?;
        let anisotropy = ctx.props.limits.max_sampler_anisotropy.min(16.0);
        let sampler = unsafe {
            d.create_sampler(
                &vk::SamplerCreateInfo::default()
                    .mag_filter(vk::Filter::LINEAR)
                    .min_filter(vk::Filter::LINEAR)
                    .mipmap_mode(vk::SamplerMipmapMode::LINEAR)
                    .address_mode_u(vk::SamplerAddressMode::REPEAT)
                    .address_mode_v(vk::SamplerAddressMode::REPEAT)
                    .anisotropy_enable(anisotropy > 1.0)
                    .max_anisotropy(anisotropy)
                    .max_lod(vk::LOD_CLAMP_NONE),
                None,
            )?
        };
        let (w, h) = (opts.width * opts.supersample, opts.height * opts.supersample);
        let extent = vk::Extent3D { width: w, height: h, depth: 1 };
        let color = ctx.image(
            &vk::ImageCreateInfo::default()
                .image_type(vk::ImageType::TYPE_2D)
                .format(COLOR)
                .extent(extent)
                .mip_levels(1)
                .array_layers(1)
                .samples(vk::SampleCountFlags::TYPE_1)
                .usage(vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::TRANSFER_SRC),
            vk::ImageAspectFlags::COLOR,
            "color",
        )?;
        let depth = ctx.image(
            &vk::ImageCreateInfo::default()
                .image_type(vk::ImageType::TYPE_2D)
                .format(DEPTH)
                .extent(extent)
                .mip_levels(1)
                .array_layers(1)
                .samples(vk::SampleCountFlags::TYPE_1)
                .usage(vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT),
            vk::ImageAspectFlags::DEPTH,
            "depth",
        )?;
        let shadow = ctx.image(
            &vk::ImageCreateInfo::default()
                .image_type(vk::ImageType::TYPE_2D)
                .format(DEPTH)
                .extent(vk::Extent3D { width: SHADOW_RES * 2, height: SHADOW_RES * 2, depth: 1 })
                .mip_levels(1)
                .array_layers(1)
                .samples(vk::SampleCountFlags::TYPE_1)
                .usage(vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT | vk::ImageUsageFlags::SAMPLED),
            vk::ImageAspectFlags::DEPTH,
            "shadow atlas",
        )?;
        // Reverse-Z: lit when the point is at least as near the sun as the stored depth.
        let shadow_sampler = unsafe {
            d.create_sampler(
                &vk::SamplerCreateInfo::default()
                    .mag_filter(vk::Filter::LINEAR)
                    .min_filter(vk::Filter::LINEAR)
                    .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_EDGE)
                    .address_mode_v(vk::SamplerAddressMode::CLAMP_TO_EDGE)
                    .compare_enable(true)
                    .compare_op(vk::CompareOp::GREATER_OR_EQUAL),
                None,
            )?
        };
        let readback = ctx.buffer(u64::from(w * h * 4), vk::BufferUsageFlags::TRANSFER_DST, MemoryLocation::GpuToCpu, "readback")?;
        let frame_ubo = ctx.buffer(size_of::<Frame>() as u64, vk::BufferUsageFlags::UNIFORM_BUFFER, MemoryLocation::CpuToGpu, "frame")?;
        let queries = unsafe { d.create_query_pool(&vk::QueryPoolCreateInfo::default().query_type(vk::QueryType::TIMESTAMP).query_count(STAMPS), None)? };
        let cb = unsafe { d.allocate_command_buffers(&vk::CommandBufferAllocateInfo::default().command_pool(ctx.pool).command_buffer_count(1))?[0] };
        let fence = unsafe { d.create_fence(&vk::FenceCreateInfo::default(), None)? };

        // The scene arrays start empty and grow on first use (or to `config.reserve`).
        let storage = vk::BufferUsageFlags::STORAGE_BUFFER;
        let mut arenas = Vec::with_capacity(8);
        for a in 0..8 {
            arenas.push(Arena { buf: ctx.buffer(16, Self::arena_usage(a), MemoryLocation::GpuOnly, ARENA_NAME[a])?, ranges: Ranges::new(0) });
        }
        let Ok(arenas) = <[Arena; 8]>::try_from(arenas) else { unreachable!() };
        let cmds = ctx.buffer(BUCKETS * 24, storage | vk::BufferUsageFlags::INDIRECT_BUFFER, MemoryLocation::GpuOnly, "commands")?;
        let counts = ctx.buffer(
            BUCKETS * 8,
            storage | vk::BufferUsageFlags::INDIRECT_BUFFER | vk::BufferUsageFlags::TRANSFER_DST | vk::BufferUsageFlags::TRANSFER_SRC,
            MemoryLocation::GpuOnly,
            "counts",
        )?;
        let mut stats_buf = ctx.buffer(BUCKETS * 8, vk::BufferUsageFlags::TRANSFER_DST, MemoryLocation::GpuToCpu, "stats")?;
        stats_buf.mapped()[..(BUCKETS * 8) as usize].fill(0);
        let mut chunk_buf = ctx.buffer(u64::from(MAX_CHUNKS) * 16, storage, MemoryLocation::CpuToGpu, "chunk offsets")?;
        chunk_buf.mapped()[..(MAX_CHUNKS * 16) as usize].fill(0);
        let staging = ctx.buffer(STAGING, vk::BufferUsageFlags::TRANSFER_SRC, MemoryLocation::CpuToGpu, "staging")?;

        let tex_slots = ctx.max_textures.min(TEX_SLOTS_MAX);
        let sizes = [
            vk::DescriptorPoolSize { ty: vk::DescriptorType::UNIFORM_BUFFER, descriptor_count: 1 },
            vk::DescriptorPoolSize { ty: vk::DescriptorType::STORAGE_BUFFER, descriptor_count: 10 },
            vk::DescriptorPoolSize { ty: vk::DescriptorType::SAMPLER, descriptor_count: 1 },
            vk::DescriptorPoolSize { ty: vk::DescriptorType::COMBINED_IMAGE_SAMPLER, descriptor_count: 1 },
            vk::DescriptorPoolSize { ty: vk::DescriptorType::SAMPLED_IMAGE, descriptor_count: tex_slots },
        ];
        let pool_flags = if ctx.update_after_bind { vk::DescriptorPoolCreateFlags::UPDATE_AFTER_BIND } else { vk::DescriptorPoolCreateFlags::empty() };
        let pool = unsafe { d.create_descriptor_pool(&vk::DescriptorPoolCreateInfo::default().flags(pool_flags).max_sets(1).pool_sizes(&sizes), None)? };
        let counts_var = [tex_slots];
        let mut var = vk::DescriptorSetVariableDescriptorCountAllocateInfo::default().descriptor_counts(&counts_var);
        let set = unsafe { d.allocate_descriptor_sets(&vk::DescriptorSetAllocateInfo::default().descriptor_pool(pool).set_layouts(&[pipes.set_layout]).push_next(&mut var))?[0] };

        let view = config.view.params().with_env_overrides();
        let mut r = Renderer {
            ctx,
            opts,
            config,
            view,
            pipes,
            sampler,
            shadow_sampler,
            color,
            depth,
            shadow,
            shadow_ready: false,
            sun: sun_dir(120.0, 42.0),
            readback,
            frame_ubo,
            queries,
            cb,
            fence,
            mesh,
            prepass: env_flag("WTS_PREPASS", DEFAULT_PREPASS),
            stagger: env_flag("WTS_SHADOW_STAGGER", true),
            arenas,
            cmds,
            counts,
            stats_buf,
            chunk_buf,
            staging,
            pool,
            set,
            tex: Vec::new(),
            tex_free: Vec::new(),
            tex_ids: HashMap::new(),
            tex_slots,
            tex_bytes: 0,
            dropped_textures: 0,
            chunks: Vec::new(),
            chunk_free: Vec::new(),
            generation: 0,
            legacy: None,
            queue: VecDeque::new(),
            next_seq: 1,
            done_seq: 0,
            queued_bytes: 0,
            fills: Vec::new(),
            grow_copies: Vec::new(),
            deferred: Vec::new(),
            frame_no: 0,
            casc: [Casc::default(); CASCADES as usize],
            casc_valid: 0,
            stats: FrameStats::default(),
            stat_frames: 0,
            stat_camera_tris: 0,
            stat_shadow_tris: 0,
            stat_camera_draws: 0,
        };
        r.write_buffer_descriptors();
        if let Some(reserve) = r.config.reserve {
            r.reserve_arenas(&reserve)?;
        }
        Ok(r)
    }

    pub fn device_name(&self) -> &str {
        &self.ctx.name
    }

    pub fn mesh_shaders(&self) -> bool {
        self.mesh
    }

    /// Totals over the whole scene and every chunk.
    pub fn scene_info(&self) -> SceneInfo {
        let mut t = SceneInfo::default();
        for c in self.legacy.iter().chain(self.chunks.iter().flatten()) {
            t.draws += c.info.draws;
            t.instances += c.info.instances;
            t.vertices += c.info.vertices;
            t.triangles += c.info.triangles;
            t.meshlets += c.info.meshlets;
            t.missing_textures += c.info.missing_textures;
            t.hidden_draws += c.info.hidden_draws;
            t.vegetation_draws += c.info.vegetation_draws;
        }
        t.textures = self.tex_ids.len();
        t.texture_bytes = self.tex_bytes;
        t.geometry_bytes = [A_VERT, A_INDEX, A_MESHLET, A_MVERT, A_MTRI].iter().map(|&a| u64::from(self.arenas[a].ranges.used()) * ELEM[a]).sum();
        t.dropped_textures = self.dropped_textures;
        t
    }

    pub fn view_distance(&self) -> ViewDistance {
        self.config.view
    }

    /// Sets the view-distance step (object, shadow and vegetation distances together).
    pub fn set_view_distance(&mut self, view: ViewDistance) {
        self.config.view = view;
        self.set_view_params(view.params());
    }

    pub fn view_params(&self) -> ViewParams {
        self.view
    }

    /// Sets single view values (a step changed by hand).
    pub fn set_view_params(&mut self, params: ViewParams) {
        self.view = params;
        self.casc_valid = 0;
    }

    /// What the GPU culling emitted in the last frame.
    pub fn frame_stats(&self) -> FrameStats {
        self.stats
    }

    /// Chunk bytes still waiting for their upload slice.
    pub fn pending_upload_bytes(&self) -> u64 {
        self.queued_bytes
    }

    pub fn chunk_count(&self) -> usize {
        self.chunks.iter().flatten().count()
    }

    /// True once the chunk's last upload slice has been drawn with.
    pub fn chunk_ready(&self, id: ChunkId) -> bool {
        self.chunks.get(id.slot as usize).and_then(|c| c.as_ref()).is_some_and(|c| c.generation == id.generation && c.visible)
    }

    /// GPU memory in use. Walks the allocator, so call it outside the frame loop.
    pub fn gpu_memory(&self) -> GpuMemory {
        let report = self.ctx.alloc.as_ref().unwrap().generate_report();
        GpuMemory {
            allocated: report.total_allocated_bytes,
            reserved: report.total_capacity_bytes,
            arena_capacity: (0..8).map(|a| u64::from(self.arenas[a].ranges.cap()) * ELEM[a]).sum(),
            arena_used: (0..8).map(|a| u64::from(self.arenas[a].ranges.used()) * ELEM[a]).sum(),
            texture_bytes: self.tex_bytes,
            textures: self.tex_ids.len() as u32,
            chunks: self.chunk_count() as u32,
        }
    }

    fn arena_usage(a: usize) -> vk::BufferUsageFlags {
        let u = vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::TRANSFER_DST | vk::BufferUsageFlags::TRANSFER_SRC;
        if a == A_INDEX { u | vk::BufferUsageFlags::INDEX_BUFFER } else { u }
    }

    /// Points every buffer binding at the current buffers. Only between frames.
    fn write_buffer_descriptors(&self) {
        let info = |b: vk::Buffer| [vk::DescriptorBufferInfo::default().buffer(b).range(vk::WHOLE_SIZE)];
        let ubo = info(self.frame_ubo.buf);
        let mut ssbos: [(u32, [vk::DescriptorBufferInfo; 1]); 10] = [(0, info(vk::Buffer::null())); 10];
        let mut n = 0;
        for a in 0..8 {
            if let Some(binding) = ARENA_BINDING[a] {
                ssbos[n] = (binding, info(self.arenas[a].buf.buf));
                n += 1;
            }
        }
        ssbos[7] = (8, info(self.cmds.buf));
        ssbos[8] = (9, info(self.counts.buf));
        ssbos[9] = (12, info(self.chunk_buf.buf));
        let samp = [vk::DescriptorImageInfo::default().sampler(self.sampler)];
        let shadow_info = [vk::DescriptorImageInfo::default().sampler(self.shadow_sampler).image_view(self.shadow.view).image_layout(vk::ImageLayout::DEPTH_READ_ONLY_OPTIMAL)];
        let mut writes = [vk::WriteDescriptorSet::default(); 13];
        writes[0] = vk::WriteDescriptorSet::default().dst_set(self.set).dst_binding(0).descriptor_type(vk::DescriptorType::UNIFORM_BUFFER).buffer_info(&ubo);
        for (i, (binding, info)) in ssbos.iter().enumerate() {
            writes[1 + i] = vk::WriteDescriptorSet::default().dst_set(self.set).dst_binding(*binding).descriptor_type(vk::DescriptorType::STORAGE_BUFFER).buffer_info(info);
        }
        writes[11] = vk::WriteDescriptorSet::default().dst_set(self.set).dst_binding(10).descriptor_type(vk::DescriptorType::SAMPLER).image_info(&samp);
        writes[12] = vk::WriteDescriptorSet::default().dst_set(self.set).dst_binding(11).descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER).image_info(&shadow_info);
        unsafe { self.ctx.device.update_descriptor_sets(&writes, &[]) };
    }

    fn pipelines(d: &ash::Device, mesh: bool, max_textures: u32, uab: bool) -> Result<Pipes> {
        let n = |b: u32, t: vk::DescriptorType, stages: vk::ShaderStageFlags| vk::DescriptorSetLayoutBinding::default().binding(b).descriptor_type(t).descriptor_count(1).stage_flags(stages);
        let all = vk::ShaderStageFlags::ALL;
        let ssbo = vk::DescriptorType::STORAGE_BUFFER;
        let mut bindings = vec![n(0, vk::DescriptorType::UNIFORM_BUFFER, all)];
        bindings.extend((1..=9).map(|b| n(b, ssbo, all)));
        bindings.push(n(10, vk::DescriptorType::SAMPLER, vk::ShaderStageFlags::FRAGMENT));
        bindings.push(n(11, vk::DescriptorType::COMBINED_IMAGE_SAMPLER, vk::ShaderStageFlags::FRAGMENT));
        bindings.push(n(12, ssbo, all));
        bindings.push(n(13, vk::DescriptorType::SAMPLED_IMAGE, vk::ShaderStageFlags::FRAGMENT).descriptor_count(max_textures));
        let mut flags = vec![vk::DescriptorBindingFlags::empty(); 13];
        let uab_flag = if uab { vk::DescriptorBindingFlags::UPDATE_AFTER_BIND } else { vk::DescriptorBindingFlags::empty() };
        flags.push(vk::DescriptorBindingFlags::PARTIALLY_BOUND | vk::DescriptorBindingFlags::VARIABLE_DESCRIPTOR_COUNT | uab_flag);
        let layout_flags = if uab { vk::DescriptorSetLayoutCreateFlags::UPDATE_AFTER_BIND_POOL } else { vk::DescriptorSetLayoutCreateFlags::empty() };
        let mut flag_info = vk::DescriptorSetLayoutBindingFlagsCreateInfo::default().binding_flags(&flags);
        let set_layout = unsafe { d.create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().flags(layout_flags).bindings(&bindings).push_next(&mut flag_info), None)? };
        let push = [vk::PushConstantRange::default().stage_flags(all).size(4)];
        let layout = unsafe { d.create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().set_layouts(&[set_layout]).push_constant_ranges(&push), None)? };

        let cull_m = shader(d, spv!("cull.comp"))?;
        let cull = unsafe {
            d.create_compute_pipelines(
                vk::PipelineCache::null(),
                &[vk::ComputePipelineCreateInfo::default()
                    .layout(layout)
                    .stage(vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::COMPUTE).module(cull_m).name(c"main"))],
                None,
            )
            .map_err(|(_, e)| e)?[0]
        };
        let vert = shader(d, spv!("draw.vert"))?;
        let task = shader(d, spv!("draw.task"))?;
        let meshm = shader(d, spv!("draw.mesh"))?;
        let frag = shader(d, spv!("draw.frag"))?;
        let sky_v = shader(d, spv!("sky.vert"))?;
        let sky_f = shader(d, spv!("sky.frag"))?;

        let graphics = |stages: &[vk::PipelineShaderStageCreateInfo<'_>], depth_write: bool, depth_test: bool, blend: bool, shadow: bool, compare: vk::CompareOp, color_write: bool| -> Result<vk::Pipeline> {
            let formats = [COLOR];
            let mut rendering = vk::PipelineRenderingCreateInfo::default().depth_attachment_format(DEPTH);
            if !shadow {
                rendering = rendering.color_attachment_formats(&formats);
            }
            // Reverse-Z: a positive bias means closer. Decals come toward the camera;
            // shadow casters go away from the sun.
            let (bias, slope) = if blend { (4.0, 1.0) } else if shadow { (-1.0, -1.5) } else { (0.0, 0.0) };
            let input = vk::PipelineInputAssemblyStateCreateInfo::default().topology(vk::PrimitiveTopology::TRIANGLE_LIST);
            let viewport = vk::PipelineViewportStateCreateInfo::default().viewport_count(1).scissor_count(1);
            // Blend pass = decals (lane paint, .over): pull them toward the camera.
            // Reverse-Z, so a positive bias means closer.
            let raster = vk::PipelineRasterizationStateCreateInfo::default()
                .polygon_mode(vk::PolygonMode::FILL)
                .cull_mode(vk::CullModeFlags::NONE)
                .line_width(1.0)
                .depth_bias_enable(blend || shadow)
                .depth_bias_constant_factor(bias)
                .depth_bias_slope_factor(slope);
            let ms = vk::PipelineMultisampleStateCreateInfo::default().rasterization_samples(vk::SampleCountFlags::TYPE_1);
            let ds = vk::PipelineDepthStencilStateCreateInfo::default()
                .depth_test_enable(depth_test)
                .depth_write_enable(depth_write)
                .depth_compare_op(compare);
            let att = [vk::PipelineColorBlendAttachmentState::default()
                .blend_enable(blend)
                .src_color_blend_factor(vk::BlendFactor::SRC_ALPHA)
                .dst_color_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
                .color_blend_op(vk::BlendOp::ADD)
                .src_alpha_blend_factor(vk::BlendFactor::ZERO)
                .dst_alpha_blend_factor(vk::BlendFactor::ONE)
                .alpha_blend_op(vk::BlendOp::ADD)
                .color_write_mask(if color_write { vk::ColorComponentFlags::RGBA } else { vk::ColorComponentFlags::empty() })];
            let cb = if shadow { vk::PipelineColorBlendStateCreateInfo::default() } else { vk::PipelineColorBlendStateCreateInfo::default().attachments(&att) };
            let dynamic = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
            let dyn_state = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamic);
            let vin = vk::PipelineVertexInputStateCreateInfo::default();
            let info = vk::GraphicsPipelineCreateInfo::default()
                .stages(stages)
                .vertex_input_state(&vin)
                .input_assembly_state(&input)
                .viewport_state(&viewport)
                .rasterization_state(&raster)
                .multisample_state(&ms)
                .depth_stencil_state(&ds)
                .color_blend_state(&cb)
                .dynamic_state(&dyn_state)
                .layout(layout)
                .push_next(&mut rendering);
            Ok(unsafe { d.create_graphics_pipelines(vk::PipelineCache::null(), &[info], None).map_err(|(_, e)| e)?[0] })
        };
        let sky = graphics(
            &[
                vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::VERTEX).module(sky_v).name(c"main"),
                vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::FRAGMENT).module(sky_f).name(c"main"),
            ],
            false,
            true,
            false,
            false,
            vk::CompareOp::GREATER_OR_EQUAL,
            true,
        )?;
        let shadow_f = shader(d, spv!("shadow.frag"))?;
        let (shadow, prepass) = {
            let fs = vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::FRAGMENT).module(shadow_f).name(c"main");
            let stages: Vec<vk::PipelineShaderStageCreateInfo<'_>> = if mesh {
                vec![
                    vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::TASK_EXT).module(task).name(c"main"),
                    vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::MESH_EXT).module(meshm).name(c"main"),
                    fs,
                ]
            } else {
                vec![vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::VERTEX).module(vert).name(c"main"), fs]
            };
            // The pre-pass is the same depth-only shader in the camera view: no bias, colour writes off.
            (graphics(&stages, true, true, false, true, vk::CompareOp::GREATER_OR_EQUAL, true)?, graphics(&stages, true, true, false, false, vk::CompareOp::GREATER_OR_EQUAL, false)?)
        };
        let mut draw = [vk::Pipeline::null(); 4];
        for (pass, p) in draw.iter_mut().enumerate() {
            let value = (pass as u32).to_le_bytes();
            let entries = [vk::SpecializationMapEntry::default().constant_id(0).offset(0).size(4)];
            let spec = vk::SpecializationInfo::default().map_entries(&entries).data(&value);
            let fs = vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::FRAGMENT).module(frag).name(c"main").specialization_info(&spec);
            let stages: Vec<vk::PipelineShaderStageCreateInfo<'_>> = if mesh {
                vec![
                    vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::TASK_EXT).module(task).name(c"main"),
                    vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::MESH_EXT).module(meshm).name(c"main"),
                    fs,
                ]
            } else {
                vec![vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::VERTEX).module(vert).name(c"main"), fs]
            };
            let compare = if pass == 3 { vk::CompareOp::EQUAL } else { vk::CompareOp::GREATER_OR_EQUAL };
            *p = graphics(&stages, pass < 2, true, pass == 2, false, compare, true)?;
        }
        unsafe {
            for m in [cull_m, vert, task, meshm, frag, shadow_f, sky_v, sky_f] {
                d.destroy_shader_module(m, None);
            }
        }
        Ok(Pipes { layout, set_layout, cull, sky, shadow, prepass, draw })
    }

    // ---- scene arrays -------------------------------------------------------

    /// Grows every scene array to at least `reserve`, so later chunks fit without a grow.
    pub fn reserve_arenas(&mut self, reserve: &ArenaReserve) -> Result<()> {
        for (a, &want) in reserve.as_array().iter().enumerate() {
            if self.arenas[a].ranges.cap() < want {
                self.grow_arena(a, want)?;
            }
        }
        self.flush_uploads()
    }

    /// Replaces an array by a larger one. The old contents are copied over on
    /// the GPU by the next submit; the old buffer is freed after it.
    fn grow_arena(&mut self, a: usize, cap: u32) -> Result<()> {
        wts_trace::zone!("grow scene array");
        let new = self.ctx.buffer(u64::from(cap) * ELEM[a], Self::arena_usage(a), MemoryLocation::GpuOnly, ARENA_NAME[a])?;
        let arena = &mut self.arenas[a];
        let live = u64::from(arena.ranges.high_water()) * ELEM[a];
        let old = std::mem::replace(&mut arena.buf, new);
        if live > 0 {
            self.grow_copies.push((old.buf, arena.buf.buf, live));
        }
        self.deferred.push(old);
        arena.ranges.grow(cap);
        if a == A_DRAW {
            // Free draw slots are all zero: clear everything past the copied part.
            self.fills.push((live, u64::from(cap) * ELEM[a] - live));
            let cmds = self.ctx.buffer(BUCKETS * u64::from(cap) * 24, vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::INDIRECT_BUFFER, MemoryLocation::GpuOnly, "commands")?;
            self.deferred.push(std::mem::replace(&mut self.cmds, cmds));
        }
        self.write_buffer_descriptors();
        Ok(())
    }

    /// A free range of `n` elements; grows the array when none is left.
    fn alloc_range(&mut self, a: usize, n: u32, min_cap: u32) -> Result<u32> {
        if let Some(start) = self.arenas[a].ranges.alloc(n) {
            return Ok(start);
        }
        let r = &self.arenas[a].ranges;
        let need = u64::from(r.high_water()) + u64::from(n);
        let cap = if r.cap() == 0 { need.max(u64::from(min_cap)) } else { need.max(u64::from(r.cap()) * 2).max(u64::from(min_cap)) };
        if cap > u64::from(u32::MAX) {
            bail!("scene array {} is full", ARENA_NAME[a]);
        }
        self.grow_arena(a, cap as u32)?;
        self.arenas[a].ranges.alloc(n).ok_or_else(|| anyhow::anyhow!("scene array {} is full", ARENA_NAME[a]))
    }

    // ---- textures -----------------------------------------------------------

    /// The bindless slot of a texture, created and queued for upload when new.
    /// `NO_TEXTURE` when every slot is taken.
    fn tex_acquire(&mut self, t: &Arc<CookedTexture>) -> Result<u32> {
        let key = Arc::as_ptr(t) as usize;
        if let Some(&slot) = self.tex_ids.get(&key) {
            self.tex[slot as usize].as_mut().unwrap().refs += 1;
            return Ok(slot);
        }
        if t.mips.is_empty() || t.width == 0 || t.height == 0 {
            return Ok(NO_TEXTURE);
        }
        if self.tex_free.is_empty() && self.tex.len() as u32 >= self.tex_slots {
            self.dropped_textures += 1;
            return Ok(NO_TEXTURE);
        }
        let img = self.ctx.image(
            &vk::ImageCreateInfo::default()
                .image_type(vk::ImageType::TYPE_2D)
                .format(vk_format(t.format, t.srgb))
                .extent(vk::Extent3D { width: t.width, height: t.height, depth: 1 })
                .mip_levels(t.mips.len() as u32)
                .array_layers(1)
                .samples(vk::SampleCountFlags::TYPE_1)
                .usage(vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST),
            vk::ImageAspectFlags::COLOR,
            "texture",
        )?;
        let slot = self.tex_free.pop().unwrap_or_else(|| {
            self.tex.push(None);
            self.tex.len() as u32 - 1
        });
        let info = [vk::DescriptorImageInfo::default().image_view(img.view).image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)];
        let write = [vk::WriteDescriptorSet::default().dst_set(self.set).dst_binding(13).dst_array_element(slot).descriptor_type(vk::DescriptorType::SAMPLED_IMAGE).image_info(&info)];
        unsafe { self.ctx.device.update_descriptor_sets(&write, &[]) };
        let bytes: u64 = t.mips.iter().map(|m| m.len() as u64).sum();
        self.tex[slot as usize] = Some(TexEntry { img, refs: 1, bytes, tex: t.clone() });
        self.tex_ids.insert(key, slot);
        self.tex_bytes += bytes;
        self.push_job(NO_CHUNK, bytes, JobKind::Tex { slot, tex: t.clone(), mip: 0, row: 0, started: false });
        Ok(slot)
    }

    fn tex_release(&mut self, slot: u32) {
        let e = self.tex[slot as usize].as_mut().unwrap();
        e.refs -= 1;
        if e.refs > 0 {
            return;
        }
        let e = self.tex[slot as usize].take().unwrap();
        self.tex_ids.remove(&(Arc::as_ptr(&e.tex) as usize));
        self.tex_bytes -= e.bytes;
        // Its upload may still be queued.
        let mut cancelled = 0;
        self.queue.retain(|j| {
            let hit = matches!(&j.kind, JobKind::Tex { slot: s, .. } if *s == slot);
            if hit {
                cancelled += j.bytes;
            }
            !hit
        });
        self.queued_bytes -= cancelled;
        self.ctx.free_image(e.img);
        self.tex_free.push(slot);
    }

    fn push_job(&mut self, chunk: u32, bytes: u64, kind: JobKind) {
        self.queue.push_back(Job { seq: self.next_seq, chunk, bytes, kind });
        self.next_seq += 1;
        self.queued_bytes += bytes;
    }

    // ---- chunks -------------------------------------------------------------

    /// Places `flat` in free ranges of the scene arrays and acquires its
    /// textures. On error everything taken so far is given back.
    fn place(&mut self, flat: &Flat, reserve: [u32; 8]) -> Result<([(u32, u32); 8], Vec<u32>, Vec<u32>)> {
        let counts = [
            flat.vertices.len() / 24,
            flat.indices.len(),
            flat.meshlets.len() / 48,
            flat.meshlet_vertices.len(),
            flat.meshlet_triangles.len(),
            flat.draws.len(),
            flat.instances.len(),
            flat.materials.len(),
        ];
        let mut ranges = [(0u32, 0u32); 8];
        let mut slots = Vec::with_capacity(flat.textures.len());
        let mut held = Vec::with_capacity(flat.textures.len());
        let mut failed = None;
        for a in 0..8 {
            match self.alloc_range(a, counts[a] as u32, reserve[a]) {
                Ok(start) => ranges[a] = (start, counts[a] as u32),
                Err(e) => {
                    failed = Some(e);
                    break;
                }
            }
        }
        if failed.is_none() {
            for t in &flat.textures {
                match self.tex_acquire(t) {
                    Ok(slot) => {
                        slots.push(slot);
                        if slot != NO_TEXTURE {
                            held.push(slot);
                        }
                    }
                    Err(e) => {
                        failed = Some(e);
                        break;
                    }
                }
            }
        }
        if let Some(e) = failed {
            for a in 0..8 {
                self.arenas[a].ranges.free(ranges[a].0, ranges[a].1);
            }
            for slot in held {
                self.tex_release(slot);
            }
            self.sync_done();
            return Err(e);
        }
        Ok((ranges, slots, held))
    }

    /// Adds one sector's content while frames keep rendering. Returns at once:
    /// the data is copied to the GPU in slices over the next frames and the
    /// chunk appears when the last slice is in ([`Renderer::chunk_ready`]).
    ///
    /// `flat` must come from [`scene::flatten_chunk`] or [`scene::assemble`]
    /// with the sector origin: instance positions are sector-local. The
    /// chunk's offset from the camera is computed in 64-bit every frame.
    pub fn add_chunk(&mut self, sector: SectorId, mut flat: Flat) -> Result<ChunkId> {
        wts_trace::zone!("add chunk");
        let slot = match self.chunk_free.pop() {
            Some(s) => s,
            None => {
                if self.chunks.len() as u32 >= MAX_CHUNKS {
                    bail!("more than {MAX_CHUNKS} chunks");
                }
                self.chunks.push(None);
                self.chunks.len() as u32 - 1
            }
        };
        let reserve = self.config.reserve.unwrap_or_default().as_array();
        let (ranges, slots, textures) = match self.place(&flat, reserve) {
            Ok(p) => p,
            Err(e) => {
                self.chunk_free.push(slot);
                return Err(e);
            }
        };
        // Indices inside the chunk become indices into the shared arrays.
        for m in &mut flat.materials {
            if m.m[0] != NO_TEXTURE {
                m.m[0] = slots.get(m.m[0] as usize).copied().unwrap_or(NO_TEXTURE);
            }
        }
        for i in &mut flat.instances {
            i.lo = [0.0, 0.0, 0.0, (slot + 1) as f32];
        }
        for d in &mut flat.draws {
            d.a[0] += ranges[A_INST].0;
            d.a[1] += ranges[A_MAT].0;
            d.a[2] += ranges[A_VERT].0;
            d.a[3] += ranges[A_INDEX].0;
            d.b[0] += ranges[A_MESHLET].0;
            d.b[1] += ranges[A_MVERT].0;
            d.b[2] += ranges[A_MTRI].0;
        }
        let info = flat_info(&flat);
        let data = Arc::new(flat);
        for a in UPLOAD_ORDER {
            let bytes = arena_bytes(&data, a).len() as u64;
            if bytes > 0 {
                self.push_job(slot, bytes, JobKind::Buffer { arena: a, dst: u64::from(ranges[a].0) * ELEM[a], data: data.clone(), done: 0 });
            }
        }
        self.generation += 1;
        self.chunks[slot as usize] = Some(Chunk { generation: self.generation, sector: Some(sector), ranges, textures, ready_seq: self.next_seq - 1, visible: false, info });
        Ok(ChunkId { slot, generation: self.generation })
    }

    /// Takes a chunk out. It is not drawn from the next frame on, and its
    /// array ranges and textures are free for the next chunk at once.
    pub fn remove_chunk(&mut self, id: ChunkId) -> bool {
        wts_trace::zone!("remove chunk");
        let Some(entry) = self.chunks.get_mut(id.slot as usize) else { return false };
        if entry.as_ref().is_none_or(|c| c.generation != id.generation) {
            return false;
        }
        let chunk = entry.take().unwrap();
        self.release(chunk, id.slot);
        self.chunk_free.push(id.slot);
        true
    }

    fn release(&mut self, chunk: Chunk, slot: u32) {
        if slot != NO_CHUNK {
            let mut cancelled = 0;
            self.queue.retain(|j| {
                if j.chunk == slot {
                    cancelled += j.bytes;
                }
                j.chunk != slot
            });
            self.queued_bytes -= cancelled;
        }
        let (first, n) = chunk.ranges[A_DRAW];
        if n > 0 {
            self.fills.push((u64::from(first) * ELEM[A_DRAW], u64::from(n) * ELEM[A_DRAW]));
        }
        for a in 0..8 {
            self.arenas[a].ranges.free(chunk.ranges[a].0, chunk.ranges[a].1);
        }
        for t in chunk.textures {
            self.tex_release(t);
        }
        self.sync_done();
    }

    /// With an empty queue every job ever issued is done or cancelled.
    fn sync_done(&mut self) {
        if self.queue.is_empty() {
            self.done_seq = self.next_seq - 1;
            self.queued_bytes = 0;
        }
    }

    /// Removes the whole scene and every chunk.
    pub fn clear(&mut self) {
        if let Some(c) = self.legacy.take() {
            self.release(c, NO_CHUNK);
        }
        for slot in 0..self.chunks.len() {
            if let Some(c) = self.chunks[slot].take() {
                self.release(c, slot as u32);
                self.chunk_free.push(slot as u32);
            }
        }
        self.dropped_textures = 0;
        self.casc_valid = 0;
    }

    /// Replaces everything by one static scene and waits for its upload.
    pub fn set_scene(&mut self, flat: &Flat) -> Result<()> {
        wts_trace::zone!("upload scene");
        self.clear();
        let (ranges, slots, textures) = self.place(flat, [0; 8])?;
        // Pending clears and grow copies first, then the arrays, then the textures.
        self.flush_transfers(false)?;
        let mats: Vec<gpu_types::Material> = flat
            .materials
            .iter()
            .map(|m| {
                let mut m = *m;
                if m.m[0] != NO_TEXTURE {
                    m.m[0] = slots.get(m.m[0] as usize).copied().unwrap_or(NO_TEXTURE);
                }
                m
            })
            .collect();
        let mut draws = flat.draws.clone();
        if ranges.iter().any(|r| r.0 != 0) {
            for d in &mut draws {
                d.a[0] += ranges[A_INST].0;
                d.a[1] += ranges[A_MAT].0;
                d.a[2] += ranges[A_VERT].0;
                d.a[3] += ranges[A_INDEX].0;
                d.b[0] += ranges[A_MESHLET].0;
                d.b[1] += ranges[A_MVERT].0;
                d.b[2] += ranges[A_MTRI].0;
            }
        }
        for a in UPLOAD_ORDER {
            let bytes = match a {
                A_MAT => bytemuck::cast_slice(&mats),
                A_DRAW => bytemuck::cast_slice(&draws),
                _ => arena_bytes(flat, a),
            };
            self.upload_now(a, ranges[a].0, bytes)?;
        }
        self.flush_transfers(true)?;
        self.legacy = Some(Chunk { generation: 0, sector: None, ranges, textures, ready_seq: 0, visible: true, info: flat_info(flat) });
        Ok(())
    }

    fn submit_wait(&self) -> Result<()> {
        let d = &self.ctx.device;
        unsafe {
            d.reset_fences(&[self.fence])?;
            d.queue_submit(self.ctx.queue, &[vk::SubmitInfo::default().command_buffers(&[self.cb])], self.fence)?;
            d.wait_for_fences(&[self.fence], true, u64::MAX)?;
        }
        Ok(())
    }

    fn free_deferred(&mut self) {
        while let Some(b) = self.deferred.pop() {
            self.ctx.free_buffer(b);
        }
    }

    /// Copies `bytes` into an array now, in staging-sized pieces.
    fn upload_now(&mut self, a: usize, first: u32, bytes: &[u8]) -> Result<()> {
        let mut done = 0usize;
        while done < bytes.len() {
            let n = (bytes.len() - done).min(STAGING as usize);
            self.staging.mapped()[..n].copy_from_slice(&bytes[done..done + n]);
            let d = &self.ctx.device;
            unsafe {
                d.reset_command_buffer(self.cb, vk::CommandBufferResetFlags::empty())?;
                d.begin_command_buffer(self.cb, &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT))?;
                let region = [vk::BufferCopy::default().dst_offset(u64::from(first) * ELEM[a] + done as u64).size(n as u64)];
                d.cmd_copy_buffer(self.cb, self.staging.buf, self.arenas[a].buf.buf, &region);
                d.end_command_buffer(self.cb)?;
            }
            self.submit_wait()?;
            done += n;
        }
        Ok(())
    }

    /// Finishes every queued upload now, without drawing. For loading screens and tests.
    pub fn flush_uploads(&mut self) -> Result<()> {
        self.flush_transfers(true)
    }

    fn flush_transfers(&mut self, uploads: bool) -> Result<()> {
        while !self.fills.is_empty() || !self.grow_copies.is_empty() || (uploads && !self.queue.is_empty()) {
            unsafe {
                self.ctx.device.reset_command_buffer(self.cb, vk::CommandBufferResetFlags::empty())?;
                self.ctx.device.begin_command_buffer(self.cb, &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT))?;
            }
            self.record_transfers(if uploads { STAGING } else { 0 });
            unsafe { self.ctx.device.end_command_buffer(self.cb)? };
            self.submit_wait()?;
        }
        self.free_deferred();
        self.update_visibility();
        Ok(())
    }

    /// Records the pending array copies and clears, then upload slices from
    /// the front of the queue until `budget` bytes of staging are used.
    fn record_transfers(&mut self, budget: u64) {
        let d = &self.ctx.device;
        let cb = self.cb;
        let budget = budget.min(STAGING);
        unsafe {
            for (old, new, bytes) in self.grow_copies.drain(..) {
                d.cmd_copy_buffer(cb, old, new, &[vk::BufferCopy::default().size(bytes)]);
            }
            if !self.fills.is_empty() {
                for (offset, bytes) in self.fills.drain(..) {
                    d.cmd_fill_buffer(cb, self.arenas[A_DRAW].buf.buf, offset, bytes, 0);
                }
                // A new chunk's draws may land on a range cleared just above.
                let xfer = (vk::PipelineStageFlags2::COPY | vk::PipelineStageFlags2::CLEAR, vk::AccessFlags2::TRANSFER_WRITE);
                barrier(d, cb, xfer, xfer);
            }
        }
        let mut used = 0u64;
        let stage = self.staging.buf;
        'queue: while let Some(job) = self.queue.front_mut() {
            match &mut job.kind {
                JobKind::Buffer { arena, dst, data, done } => {
                    let bytes = arena_bytes(data, *arena);
                    let elem = ELEM[*arena];
                    let n = ((budget.saturating_sub(used)) / elem * elem).min(bytes.len() as u64 - *done);
                    if n == 0 {
                        break 'queue;
                    }
                    self.staging.mapped()[used as usize..(used + n) as usize].copy_from_slice(&bytes[*done as usize..(*done + n) as usize]);
                    let region = [vk::BufferCopy::default().src_offset(used).dst_offset(*dst + *done).size(n)];
                    unsafe { d.cmd_copy_buffer(cb, stage, self.arenas[*arena].buf.buf, &region) };
                    *done += n;
                    used += n;
                    self.queued_bytes = self.queued_bytes.saturating_sub(n);
                    if *done < bytes.len() as u64 {
                        break 'queue;
                    }
                }
                JobKind::Tex { slot, tex, mip, row, started } => {
                    let image = self.tex[*slot as usize].as_ref().unwrap().img.image;
                    let (bd, bpb) = block(tex.format);
                    let xfer = (vk::PipelineStageFlags2::COPY, vk::AccessFlags2::TRANSFER_WRITE);
                    let mut finished = false;
                    loop {
                        let level = *mip as usize;
                        let (w, h) = ((tex.width >> level).max(1), (tex.height >> level).max(1));
                        let row_bytes = u64::from(w.div_ceil(bd)) * bpb;
                        let rows = h.div_ceil(bd);
                        // Copies start on a 16-byte boundary (covers every block size).
                        let at = used.div_ceil(16) * 16;
                        let fit = (budget.saturating_sub(at) / row_bytes).min(u64::from(rows - *row)) as u32;
                        if fit == 0 {
                            break;
                        }
                        let src = &tex.mips[level];
                        let from = (u64::from(*row) * row_bytes) as usize;
                        let n = ((u64::from(fit) * row_bytes) as usize).min(src.len().saturating_sub(from));
                        self.staging.mapped()[at as usize..at as usize + n].copy_from_slice(&src[from..from + n]);
                        if !*started {
                            let none = (vk::PipelineStageFlags2::NONE, vk::AccessFlags2::NONE);
                            image_barrier(d, cb, image, vk::ImageAspectFlags::COLOR, vk::ImageLayout::UNDEFINED, vk::ImageLayout::TRANSFER_DST_OPTIMAL, none, xfer);
                            *started = true;
                        }
                        let y = *row * bd;
                        let region = [vk::BufferImageCopy::default()
                            .buffer_offset(at)
                            .image_subresource(vk::ImageSubresourceLayers::default().aspect_mask(vk::ImageAspectFlags::COLOR).mip_level(*mip).layer_count(1))
                            .image_offset(vk::Offset3D { x: 0, y: y as i32, z: 0 })
                            .image_extent(vk::Extent3D { width: w, height: (fit * bd).min(h - y), depth: 1 })];
                        unsafe { d.cmd_copy_buffer_to_image(cb, stage, image, vk::ImageLayout::TRANSFER_DST_OPTIMAL, &region) };
                        used = at + u64::from(fit) * row_bytes;
                        self.queued_bytes = self.queued_bytes.saturating_sub(u64::from(fit) * row_bytes);
                        *row += fit;
                        if *row == rows {
                            *row = 0;
                            *mip += 1;
                            if *mip as usize == tex.mips.len() {
                                finished = true;
                                break;
                            }
                        }
                    }
                    if !finished {
                        break 'queue;
                    }
                    image_barrier(
                        d,
                        cb,
                        image,
                        vk::ImageAspectFlags::COLOR,
                        vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                        vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                        xfer,
                        (vk::PipelineStageFlags2::FRAGMENT_SHADER, vk::AccessFlags2::SHADER_SAMPLED_READ),
                    );
                }
            }
            self.done_seq = job.seq;
            self.queue.pop_front();
        }
        if self.queue.is_empty() {
            self.done_seq = self.next_seq - 1;
            self.queued_bytes = 0;
        }
    }

    /// Chunks whose last slice was recorded become visible.
    fn update_visibility(&mut self) {
        let done = self.done_seq;
        for c in self.chunks.iter_mut().flatten() {
            if !c.visible && c.ready_seq <= done {
                c.visible = true;
            }
        }
    }

    /// Each chunk's origin minus the camera, in 64-bit, stored as 32-bit.
    fn write_chunk_offsets(&mut self, cam: &Camera) {
        let camera = WorldPos(DVec3::from_array(cam.position));
        let out: &mut [[f32; 4]] = bytemuck::cast_slice_mut(&mut self.chunk_buf.mapped()[..self.chunks.len() * 16]);
        for (slot, c) in self.chunks.iter().enumerate() {
            out[slot] = match c {
                Some(Chunk { sector: Some(sector), visible: true, .. }) => {
                    let o = wts_stream::to_render_space(camera, *sector);
                    [o.x, o.y, o.z, 1.0]
                }
                _ => [0.0; 4],
            };
        }
    }

    // ---- frame --------------------------------------------------------------

    /// Records the frame: pending transfers, culling, shadows, the camera passes.
    fn record(&mut self, cascade_mask: u32) -> Result<()> {
        let cb = self.cb;
        unsafe {
            let d = &self.ctx.device;
            d.reset_command_buffer(cb, vk::CommandBufferResetFlags::empty())?;
            d.begin_command_buffer(cb, &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT))?;
            d.cmd_reset_query_pool(cb, self.queries, 0, STAMPS);
            d.cmd_write_timestamp2(cb, vk::PipelineStageFlags2::TOP_OF_PIPE, self.queries, 0);
        }
        self.record_transfers(self.config.upload_bytes_per_frame.max(1 << 16));
        let d = &self.ctx.device;
        let (w, h) = (self.opts.width * self.opts.supersample, self.opts.height * self.opts.supersample);
        let draw_cap = self.arenas[A_DRAW].ranges.cap().max(1);
        let draw_top = self.arenas[A_DRAW].ranges.high_water();
        let maxd = u64::from(draw_cap);
        let stride: u64 = if self.mesh { 16 } else { 24 };
        let (cmds, counts, index) = (self.cmds.buf, self.counts.buf, self.arenas[A_INDEX].buf.buf);
        let prepass = self.prepass;
        let geometry = if self.mesh { vk::PipelineStageFlags2::TASK_SHADER_EXT | vk::PipelineStageFlags2::MESH_SHADER_EXT } else { vk::PipelineStageFlags2::VERTEX_SHADER | vk::PipelineStageFlags2::INDEX_INPUT };
        unsafe {
            d.cmd_fill_buffer(cb, counts, 0, BUCKETS * 8, 0);
            // Uploads and clears are done before any shader reads the arrays.
            barrier(
                d,
                cb,
                (vk::PipelineStageFlags2::COPY | vk::PipelineStageFlags2::CLEAR | vk::PipelineStageFlags2::DRAW_INDIRECT, vk::AccessFlags2::TRANSFER_WRITE | vk::AccessFlags2::INDIRECT_COMMAND_READ),
                (
                    vk::PipelineStageFlags2::COMPUTE_SHADER | geometry | vk::PipelineStageFlags2::FRAGMENT_SHADER,
                    vk::AccessFlags2::SHADER_STORAGE_READ | vk::AccessFlags2::SHADER_STORAGE_WRITE | if self.mesh { vk::AccessFlags2::NONE } else { vk::AccessFlags2::INDEX_READ },
                ),
            );
            d.cmd_bind_descriptor_sets(cb, vk::PipelineBindPoint::COMPUTE, self.pipes.layout, 0, &[self.set], &[]);
            d.cmd_bind_pipeline(cb, vk::PipelineBindPoint::COMPUTE, self.pipes.cull);
            d.cmd_dispatch(cb, draw_top.div_ceil(64).max(1), 1, 1);
            d.cmd_write_timestamp2(cb, vk::PipelineStageFlags2::COMPUTE_SHADER, self.queries, 1);
            barrier(
                d,
                cb,
                (vk::PipelineStageFlags2::COMPUTE_SHADER, vk::AccessFlags2::SHADER_STORAGE_WRITE),
                (
                    vk::PipelineStageFlags2::DRAW_INDIRECT | vk::PipelineStageFlags2::COPY | if self.mesh { vk::PipelineStageFlags2::TASK_SHADER_EXT } else { vk::PipelineStageFlags2::VERTEX_SHADER },
                    vk::AccessFlags2::INDIRECT_COMMAND_READ | vk::AccessFlags2::SHADER_STORAGE_READ | vk::AccessFlags2::TRANSFER_READ,
                ),
            );
            let none = (vk::PipelineStageFlags2::NONE, vk::AccessFlags2::NONE);
            image_barrier(
                d,
                cb,
                self.color.image,
                vk::ImageAspectFlags::COLOR,
                vk::ImageLayout::UNDEFINED,
                vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
                none,
                (vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT, vk::AccessFlags2::COLOR_ATTACHMENT_WRITE),
            );
            image_barrier(
                d,
                cb,
                self.depth.image,
                vk::ImageAspectFlags::DEPTH,
                vk::ImageLayout::UNDEFINED,
                vk::ImageLayout::DEPTH_ATTACHMENT_OPTIMAL,
                none,
                (
                    vk::PipelineStageFlags2::EARLY_FRAGMENT_TESTS | vk::PipelineStageFlags2::LATE_FRAGMENT_TESTS,
                    vk::AccessFlags2::DEPTH_STENCIL_ATTACHMENT_WRITE | vk::AccessFlags2::DEPTH_STENCIL_ATTACHMENT_READ,
                ),
            );
            // Sun shadows: the cascades share one 2x2 depth atlas. Only the
            // cascades in `cascade_mask` are redrawn; the others keep last frame's depth.
            let shadow_write = (
                vk::PipelineStageFlags2::EARLY_FRAGMENT_TESTS | vk::PipelineStageFlags2::LATE_FRAGMENT_TESTS,
                vk::AccessFlags2::DEPTH_STENCIL_ATTACHMENT_WRITE | vk::AccessFlags2::DEPTH_STENCIL_ATTACHMENT_READ,
            );
            let old = if self.shadow_ready { vk::ImageLayout::DEPTH_READ_ONLY_OPTIMAL } else { vk::ImageLayout::UNDEFINED };
            image_barrier(d, cb, self.shadow.image, vk::ImageAspectFlags::DEPTH, old, vk::ImageLayout::DEPTH_ATTACHMENT_OPTIMAL, none, shadow_write);
            let clear_depth = vk::ClearValue { depth_stencil: vk::ClearDepthStencilValue { depth: 0.0, stencil: 0 } };
            let shadow_att = vk::RenderingAttachmentInfo::default()
                .image_view(self.shadow.view)
                .image_layout(vk::ImageLayout::DEPTH_ATTACHMENT_OPTIMAL)
                .load_op(if self.shadow_ready { vk::AttachmentLoadOp::LOAD } else { vk::AttachmentLoadOp::CLEAR })
                .store_op(vk::AttachmentStoreOp::STORE)
                .clear_value(clear_depth);
            let atlas = vk::Rect2D { offset: vk::Offset2D::default(), extent: vk::Extent2D { width: SHADOW_RES * 2, height: SHADOW_RES * 2 } };
            d.cmd_begin_rendering(cb, &vk::RenderingInfo::default().render_area(atlas).layer_count(1).depth_attachment(&shadow_att));
            d.cmd_bind_descriptor_sets(cb, vk::PipelineBindPoint::GRAPHICS, self.pipes.layout, 0, &[self.set], &[]);
            d.cmd_bind_pipeline(cb, vk::PipelineBindPoint::GRAPHICS, self.pipes.shadow);
            if !self.mesh {
                d.cmd_bind_index_buffer(cb, index, 0, vk::IndexType::UINT32);
            }
            for k in 0..CASCADES {
                if cascade_mask >> k & 1 == 0 {
                    continue;
                }
                let (x, y) = ((k & 1) * SHADOW_RES, (k >> 1) * SHADOW_RES);
                let rect = vk::Rect2D { offset: vk::Offset2D { x: x as i32, y: y as i32 }, extent: vk::Extent2D { width: SHADOW_RES, height: SHADOW_RES } };
                d.cmd_set_viewport(cb, 0, &[vk::Viewport { x: x as f32, y: y as f32, width: SHADOW_RES as f32, height: SHADOW_RES as f32, min_depth: 0.0, max_depth: 1.0 }]);
                d.cmd_set_scissor(cb, 0, &[rect]);
                if self.shadow_ready {
                    let att = [vk::ClearAttachment::default().aspect_mask(vk::ImageAspectFlags::DEPTH).clear_value(clear_depth)];
                    d.cmd_clear_attachments(cb, &att, &[vk::ClearRect { rect, base_array_layer: 0, layer_count: 1 }]);
                }
                let bucket = CAMERA_BUCKETS + k;
                d.cmd_push_constants(cb, self.pipes.layout, vk::ShaderStageFlags::ALL, 0, &bucket.to_le_bytes());
                let offset = u64::from(bucket) * maxd * stride;
                if let Some(m) = &self.ctx.mesh {
                    m.cmd_draw_mesh_tasks_indirect_count(cb, cmds, offset, counts, u64::from(bucket) * 4, draw_cap, stride as u32);
                } else {
                    d.cmd_draw_indexed_indirect_count(cb, cmds, offset, counts, u64::from(bucket) * 4, draw_cap, stride as u32);
                }
            }
            d.cmd_end_rendering(cb);
            image_barrier(
                d,
                cb,
                self.shadow.image,
                vk::ImageAspectFlags::DEPTH,
                vk::ImageLayout::DEPTH_ATTACHMENT_OPTIMAL,
                vk::ImageLayout::DEPTH_READ_ONLY_OPTIMAL,
                shadow_write,
                (vk::PipelineStageFlags2::FRAGMENT_SHADER, vk::AccessFlags2::SHADER_SAMPLED_READ),
            );
            d.cmd_write_timestamp2(cb, vk::PipelineStageFlags2::LATE_FRAGMENT_TESTS, self.queries, 2);
            let color_att = [vk::RenderingAttachmentInfo::default()
                .image_view(self.color.view)
                .image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                .load_op(vk::AttachmentLoadOp::DONT_CARE)
                .store_op(vk::AttachmentStoreOp::STORE)];
            let depth_att = vk::RenderingAttachmentInfo::default()
                .image_view(self.depth.view)
                .image_layout(vk::ImageLayout::DEPTH_ATTACHMENT_OPTIMAL)
                .load_op(vk::AttachmentLoadOp::CLEAR)
                .store_op(vk::AttachmentStoreOp::DONT_CARE)
                .clear_value(clear_depth);
            let area = vk::Rect2D { offset: vk::Offset2D::default(), extent: vk::Extent2D { width: w, height: h } };
            d.cmd_begin_rendering(cb, &vk::RenderingInfo::default().render_area(area).layer_count(1).color_attachments(&color_att).depth_attachment(&depth_att));
            d.cmd_set_viewport(cb, 0, &[vk::Viewport { x: 0.0, y: 0.0, width: w as f32, height: h as f32, min_depth: 0.0, max_depth: 1.0 }]);
            d.cmd_set_scissor(cb, 0, &[area]);
            d.cmd_bind_descriptor_sets(cb, vk::PipelineBindPoint::GRAPHICS, self.pipes.layout, 0, &[self.set], &[]);
            let draw_bucket = |bucket: u32| {
                d.cmd_push_constants(cb, self.pipes.layout, vk::ShaderStageFlags::ALL, 0, &bucket.to_le_bytes());
                let offset = u64::from(bucket) * maxd * stride;
                if let Some(m) = &self.ctx.mesh {
                    m.cmd_draw_mesh_tasks_indirect_count(cb, cmds, offset, counts, u64::from(bucket) * 4, draw_cap, stride as u32);
                } else {
                    d.cmd_draw_indexed_indirect_count(cb, cmds, offset, counts, u64::from(bucket) * 4, draw_cap, stride as u32);
                }
            };
            for bucket in 0..CAMERA_BUCKETS {
                if bucket == 2 {
                    // The sky goes after everything that writes depth, so it
                    // shades only the pixels left at the far plane.
                    d.cmd_bind_pipeline(cb, vk::PipelineBindPoint::GRAPHICS, self.pipes.sky);
                    d.cmd_draw(cb, 3, 1, 0, 0);
                    d.cmd_write_timestamp2(cb, vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT, self.queries, 3);
                }
                if bucket == 1 && prepass {
                    // Cut-outs overlap a lot (leaves): lay their depth down first with a
                    // cheap shader, then shade each pixel once with an "equal" depth test.
                    d.cmd_bind_pipeline(cb, vk::PipelineBindPoint::GRAPHICS, self.pipes.prepass);
                    draw_bucket(1);
                    d.cmd_bind_pipeline(cb, vk::PipelineBindPoint::GRAPHICS, self.pipes.draw[3]);
                } else {
                    d.cmd_bind_pipeline(cb, vk::PipelineBindPoint::GRAPHICS, self.pipes.draw[bucket as usize]);
                }
                draw_bucket(bucket);
            }
            d.cmd_end_rendering(cb);
            d.cmd_write_timestamp2(cb, vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT, self.queries, 4);
            image_barrier(
                d,
                cb,
                self.color.image,
                vk::ImageAspectFlags::COLOR,
                vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                (vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT, vk::AccessFlags2::COLOR_ATTACHMENT_WRITE),
                (vk::PipelineStageFlags2::COPY, vk::AccessFlags2::TRANSFER_READ),
            );
            // Draw and triangle counts of this frame, for `frame_stats`.
            d.cmd_copy_buffer(cb, counts, self.stats_buf.buf, &[vk::BufferCopy::default().size(BUCKETS * 8)]);
            d.end_command_buffer(cb)?;
        }
        self.shadow_ready = true;
        Ok(())
    }

    fn frame_data(&self, cam: &Camera, cascade_mask: u32) -> Frame {
        let (w, h) = (self.opts.width as f32, self.opts.height as f32);
        let fwd = cam.forward().as_vec3();
        // glam 0.34 camera module: right-handed Y-up view; the Vulkan projection
        // is reverse-Z (near -> 1, infinity -> 0) and already flips Y down.
        let view = glam::camera::rh::view::look_to_mat4(Vec3::ZERO, fwd, Vec3::Y);
        let proj = glam::camera::rh::proj::vulkan::perspective_infinite_reverse(cam.fov_y.to_radians(), w / h, cam.near);
        let vp = proj * view;
        let (r0, r1, r2, r3) = (vp.row(0), vp.row(1), vp.row(2), vp.row(3));
        let plane = |p: Vec4| (p / p.truncate().length()).to_array();
        let planes = [plane(r3 + r0), plane(r3 - r0), plane(r3 + r1), plane(r3 - r1), plane(r3 - r2)];
        let (hx, lx) = split(cam.position[0]);
        let (hy, ly) = split(cam.position[1]);
        let (hz, lz) = split(cam.position[2]);
        let sun = self.sun;
        let (shadow_vp, shadow_info) = self.cascade_matrices(cam);
        let ss = self.opts.supersample as f32;
        let proj_scale = self.opts.height as f32 * ss / (2.0 * (cam.fov_y.to_radians() * 0.5).tan());
        let v = &self.view;
        Frame {
            view_proj: vp.to_cols_array_2d(),
            inv_view_proj: vp.inverse().to_cols_array_2d(),
            cam_hi: [hx, hy, hz, 0.0],
            cam_lo: [lx, ly, lz, 0.0],
            planes,
            sun: [sun.x, sun.y, sun.z, 0.0],
            fog: [FOG[0], FOG[1], FOG[2], 0.00012],
            horizon: [FOG[0], FOG[1], FOG[2], 1.0],
            zenith: [0.07, 0.20, 0.66, 1.0],
            params: [proj_scale, self.opts.lod_pixels * ss, self.arenas[A_DRAW].ranges.high_water() as f32, self.arenas[A_DRAW].ranges.cap().max(1) as f32],
            flags: [u32::from(self.mesh), debug_view(), self.cascade_count(), cascade_mask],
            shadow_vp,
            shadow_info,
            sun_color: [SUN[0], SUN[1], SUN[2], EXPOSURE],
            sky_amb: SKY_AMB,
            ground_amb: GROUND_AMB,
            view: [v.object_m, v.vegetation_m, v.min_pixels * ss, v.veg_lod_scale],
            veg: [v.tree_shadow_m, v.plant_shadow_m, v.plant_radius_m, v.veg_soft_shadow_m],
        }
    }

    /// Points the sun: azimuth in degrees clockwise from north, elevation in degrees up.
    pub fn set_sun(&mut self, azimuth: f32, elevation: f32) {
        self.sun = sun_dir(azimuth, elevation);
        self.casc_valid = 0;
    }

    /// Shadow cascades in use: the view step's, unless env `WTS_CASCADES` says otherwise.
    fn cascade_count(&self) -> u32 {
        cascade_override().unwrap_or(self.view.cascades).min(CASCADES)
    }

    fn light_axes(&self) -> (DVec3, DVec3, DVec3) {
        let l = self.sun;
        let right = Vec3::Y.cross(l).normalize();
        let up = l.cross(right);
        (right.as_dvec3(), up.as_dvec3(), l.as_dvec3())
    }

    /// Picks the cascades to redraw this frame and fits their boxes; returns
    /// the mask. The two near cascades are redrawn every frame; the far ones
    /// take turns, one per frame, and are sampled from where they were drawn.
    ///
    /// A box is fitted to the bounding sphere of its slice of the view
    /// frustum. A sphere keeps the box the same size as the camera turns, and
    /// its centre moves in whole texels, so shadow edges do not crawl.
    fn plan_cascades(&mut self, cam: &Camera) -> u32 {
        let stagger = self.stagger;
        let (right, up, l) = self.light_axes();
        let aspect = self.opts.width as f32 / self.opts.height as f32;
        let fwd = cam.forward();
        let pos = DVec3::from_array(cam.position);
        // The texel grid hangs on the camera's sector for chunks (so a picture does not
        // depend on how far out the sector is) and on the world origin for a whole scene.
        let anchor = if self.legacy.is_some() { DVec3::ZERO } else { WorldPos(pos).sector().origin() };
        let rel = pos - anchor;
        let half = (cam.fov_y.to_radians() * 0.5).tan();
        // Squared tangent of the angle from the view axis to a frustum corner.
        let t2 = half * half * (1.0 + aspect * aspect);
        let mut mask = 0;
        for k in 0..self.cascade_count() as usize {
            let due = k < 2 || !stagger || self.casc_valid >> k & 1 == 0 || (self.frame_no + k as u64) % 2 == 0;
            if !due {
                continue;
            }
            let near = if k == 0 { cam.near } else { CASCADE_FAR[k - 1] };
            let far = CASCADE_FAR[k];
            let c = (0.5 * (near + far) * (1.0 + t2)).min(far);
            let r = ((far - c) * (far - c) + far * far * t2).sqrt().ceil();
            let texel = f64::from(2.0 * r / SHADOW_RES as f32);
            let centre = rel + fwd * f64::from(c);
            self.casc[k] = Casc { anchor, sx: (centre.dot(right) / texel).floor() * texel, sy: (centre.dot(up) / texel).floor() * texel, sz: centre.dot(l), r, texel: texel as f32 };
            self.casc_valid |= 1 << k;
            mask |= 1 << k;
        }
        mask
    }

    /// Camera-relative shadow matrices for the cascades as they were last drawn.
    fn cascade_matrices(&self, cam: &Camera) -> ([[[f32; 4]; 4]; CASCADES as usize], [[f32; 4]; CASCADES as usize]) {
        let l = self.sun;
        let right = Vec3::Y.cross(l).normalize();
        let up = l.cross(right);
        let (right64, up64, l64) = self.light_axes();
        let pos = DVec3::from_array(cam.position);
        let mut vps = [[[0.0f32; 4]; 4]; CASCADES as usize];
        let mut info = [[0.0f32; 4]; CASCADES as usize];
        for k in 0..self.cascade_count() as usize {
            let c = &self.casc[k];
            if self.casc_valid >> k & 1 == 0 {
                continue;
            }
            let rel = pos - c.anchor;
            let r = c.r;
            let tx = ((rel.dot(right64) - c.sx) / f64::from(r)) as f32;
            let ty = ((rel.dot(up64) - c.sy) / f64::from(r)) as f32;
            let tz = 0.5 + ((rel.dot(l64) - c.sz) / f64::from(2.0 * SHADOW_DEPTH)) as f32;
            let (xr, yr, zr) = (right / r, up / r, l / (2.0 * SHADOW_DEPTH));
            vps[k] = [[xr.x, yr.x, zr.x, 0.0], [xr.y, yr.y, zr.y, 0.0], [xr.z, yr.z, zr.z, 0.0], [tx, ty, tz, 1.0]];
            info[k] = [1.0 / r, c.texel, 0.0, 0.0];
        }
        (vps, info)
    }

    /// Renders one frame and waits for it. Returns the GPU and render-thread times.
    pub fn render(&mut self, cam: &Camera) -> Result<GpuTimes> {
        wts_trace::zone!("render frame");
        let t0 = Instant::now();
        let mask = self.plan_cascades(cam);
        self.record(mask)?;
        self.update_visibility();
        self.write_chunk_offsets(cam);
        let frame = self.frame_data(cam, mask);
        self.frame_ubo.mapped()[..size_of::<Frame>()].copy_from_slice(bytemuck::bytes_of(&frame));
        let before = t0.elapsed();
        {
            wts_trace::zone!("gpu wait");
            self.submit_wait()?;
        }
        let t1 = Instant::now();
        self.free_deferred();
        self.frame_no += 1;
        let mut stamps = [0u64; STAMPS as usize];
        unsafe { self.ctx.device.get_query_pool_results(self.queries, 0, &mut stamps, vk::QueryResultFlags::TYPE_64 | vk::QueryResultFlags::WAIT)? };
        let period = f64::from(self.ctx.props.limits.timestamp_period) / 1e6;
        let ms = |a: usize, b: usize| stamps[b].saturating_sub(stamps[a]) as f64 * period;
        let counts: [u32; 14] = bytemuck::pod_read_unaligned(&self.stats_buf.mapped()[..56]);
        for b in 0..7 {
            self.stats.draws[b] = counts[b];
            self.stats.triangles[b] = counts[7 + b];
        }
        self.stat_frames += 1;
        self.stat_camera_tris += self.stats.camera_triangles();
        self.stat_shadow_tris += self.stats.shadow_triangles();
        self.stat_camera_draws += self.stats.camera_draws();
        let cpu_ms = (before + t1.elapsed()).as_secs_f64() * 1e3;
        let t = GpuTimes { cull_ms: ms(0, 1), shadow_ms: ms(1, 2), opaque_ms: ms(2, 3), blend_ms: ms(3, 4), total_ms: ms(0, 4), cpu_ms };
        wts_trace::gpu_time("gpu shadow", t.shadow_ms);
        wts_trace::gpu_time("gpu cull", t.cull_ms);
        wts_trace::gpu_time("gpu opaque+cutout+sky", t.opaque_ms);
        wts_trace::gpu_time("gpu blend", t.blend_ms);
        wts_trace::gpu_time("gpu frame", t.total_ms);
        wts_trace::gpu_time("render thread (no gpu wait)", t.cpu_ms);
        Ok(t)
    }

    /// The last frame as RGBA8 (sRGB), at the output size.
    pub fn read_rgba(&mut self) -> Result<Vec<u8>> {
        wts_trace::zone!("readback");
        let ss = self.opts.supersample;
        let (w, h) = (self.opts.width * ss, self.opts.height * ss);
        let (img, buf) = (self.color.image, self.readback.buf);
        let d = self.ctx.device.clone();
        self.ctx.once(|cb| unsafe {
            d.cmd_copy_image_to_buffer(
                cb,
                img,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                buf,
                &[vk::BufferImageCopy::default()
                    .image_subresource(vk::ImageSubresourceLayers::default().aspect_mask(vk::ImageAspectFlags::COLOR).layer_count(1))
                    .image_extent(vk::Extent3D { width: w, height: h, depth: 1 })],
            )
        })?;
        let src = self.readback.mapped();
        if ss == 1 {
            return Ok(src[..(w * h * 4) as usize].to_vec());
        }
        // Box filter in linear light.
        let to_lin: Vec<f32> = (0..256).map(|i| srgb_to_linear(i as f32 / 255.0)).collect();
        let (ow, oh) = (self.opts.width, self.opts.height);
        let mut out = vec![0u8; (ow * oh * 4) as usize];
        let n = (ss * ss) as f32;
        for y in 0..oh {
            for x in 0..ow {
                let mut acc = [0.0f32; 4];
                for sy in 0..ss {
                    for sx in 0..ss {
                        let i = (((y * ss + sy) * w + x * ss + sx) * 4) as usize;
                        for c in 0..3 {
                            acc[c] += to_lin[src[i + c] as usize];
                        }
                        acc[3] += f32::from(src[i + 3]);
                    }
                }
                let o = ((y * ow + x) * 4) as usize;
                for c in 0..3 {
                    out[o + c] = (linear_to_srgb(acc[c] / n) * 255.0 + 0.5) as u8;
                }
                out[o + 3] = (acc[3] / n + 0.5) as u8;
            }
        }
        Ok(out)
    }
}

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn linear_to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        // Env WTS_STATS: what the culling emitted, as a mean over the frames rendered.
        if std::env::var_os("WTS_STATS").is_some() && self.stat_frames > 0 {
            let n = self.stat_frames as f64;
            let info = self.scene_info();
            println!(
                "render stats: view step {} ({}) | frames {} | camera draws {:.0} triangles {:.0} | shadow triangles {:.0} | scene draws {} (vegetation {}) triangles {}",
                self.config.view.step(),
                self.config.view.name(),
                self.stat_frames,
                self.stat_camera_draws as f64 / n,
                self.stat_camera_tris as f64 / n,
                self.stat_shadow_tris as f64 / n,
                info.draws,
                info.vegetation_draws,
                info.triangles
            );
        }
        unsafe {
            let _ = self.ctx.device.device_wait_idle();
        }
        self.clear();
        self.queue.clear();
        self.free_deferred();
        let d = self.ctx.device.clone();
        unsafe {
            d.destroy_descriptor_pool(self.pool, None);
            d.destroy_fence(self.fence, None);
            d.destroy_query_pool(self.queries, None);
            d.destroy_sampler(self.sampler, None);
            d.destroy_sampler(self.shadow_sampler, None);
            d.destroy_pipeline(self.pipes.shadow, None);
            d.destroy_pipeline(self.pipes.prepass, None);
            for p in self.pipes.draw {
                d.destroy_pipeline(p, None);
            }
            d.destroy_pipeline(self.pipes.cull, None);
            d.destroy_pipeline(self.pipes.sky, None);
            d.destroy_pipeline_layout(self.pipes.layout, None);
            d.destroy_descriptor_set_layout(self.pipes.set_layout, None);
        }
        let no_img = || Img { image: vk::Image::null(), view: vk::ImageView::null(), alloc: None };
        let no_buf = || Buf { buf: vk::Buffer::null(), alloc: None, size: 0 };
        for img in [&mut self.color, &mut self.depth, &mut self.shadow] {
            let i = std::mem::replace(img, no_img());
            self.ctx.free_image(i);
        }
        for a in 0..8 {
            let b = std::mem::replace(&mut self.arenas[a].buf, no_buf());
            self.ctx.free_buffer(b);
        }
        for buf in [&mut self.readback, &mut self.frame_ubo, &mut self.cmds, &mut self.counts, &mut self.stats_buf, &mut self.chunk_buf, &mut self.staging] {
            let b = std::mem::replace(buf, no_buf());
            self.ctx.free_buffer(b);
        }
    }
}

/// Debug view from env `WTS_DEBUG`, read once (1 = UV, 2 = unlit texture, 3 = material id).
fn debug_view() -> u32 {
    static VIEW: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *VIEW.get_or_init(|| std::env::var("WTS_DEBUG").ok().and_then(|v| v.parse().ok()).unwrap_or(0))
}

/// Scene-linear light levels for a clear late morning. Placeholders until the
/// game's own climate profiles (`def/climate/*`) are read.
const SUN: [f32; 3] = [4.2, 3.6, 2.8];
const SKY_AMB: [f32; 4] = [0.22, 0.30, 0.45, 0.0];
const GROUND_AMB: [f32; 4] = [0.15, 0.13, 0.11, 0.0];
const FOG: [f32; 3] = [0.55, 0.78, 1.20];
const EXPOSURE: f32 = 1.0;

/// Unit vector towards the sun from a compass azimuth and an elevation, degrees.
fn sun_dir(azimuth: f32, elevation: f32) -> Vec3 {
    let (a, e) = (azimuth.to_radians(), elevation.to_radians());
    Vec3::new(a.sin() * e.cos(), e.sin(), -a.cos() * e.cos())
}

/// The cut-out depth pre-pass, unless env `WTS_PREPASS` says otherwise.
const DEFAULT_PREPASS: bool = false;

/// Env `WTS_CASCADES` (0 turns sun shadows off), read once. Overrides the view step.
fn cascade_override() -> Option<u32> {
    static N: std::sync::OnceLock<Option<u32>> = std::sync::OnceLock::new();
    *N.get_or_init(|| std::env::var("WTS_CASCADES").ok().and_then(|v| v.parse().ok()))
}

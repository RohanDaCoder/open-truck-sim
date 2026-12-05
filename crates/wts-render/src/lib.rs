//! Headless Vulkan renderer.
//!
//! - **Bindless:** one descriptor set holds every buffer and a variable-size
//!   array of all textures; materials index into it.
//! - **GPU-driven:** a compute pass culls every draw item against the frustum,
//!   picks its LOD from projected error, and writes indirect commands per
//!   material bucket (opaque, cut-out, blended). The draws use the counts it
//!   wrote (`vkCmdDrawIndexedIndirectCount`, or with mesh shaders
//!   `vkCmdDrawMeshTasksIndirectCountEXT`, where a task shader also culls
//!   each meshlet).
//! - **Camera-relative:** positions are 64-bit on the CPU. Each instance
//!   stores its origin as two 32-bit halves, and the shaders subtract the
//!   camera's halves before anything is multiplied, so precision does not
//!   depend on how far from the map origin the camera is.
//! - Reverse-Z depth with an infinite far plane.
//!
//! The commands for a frame do not change with the camera, so they are
//! recorded once per scene and resubmitted; a frame writes only the frame
//! uniform. Nothing is allocated per frame.

pub mod ctx;
pub mod gpu_types;
pub mod scene;

use std::sync::Arc;

use anyhow::{Context, Result};
use ash::vk;
use glam::{DVec3, Vec3, Vec4};
use gpu_allocator::MemoryLocation;
use wts_cook::CookedTexture;
use wts_formats::texture::Format;

use crate::ctx::{Buf, Ctx, Img, Wants};
use crate::gpu_types::{Frame, split};
use crate::scene::Flat;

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
/// Far edge of each cascade, metres from the camera.
const CASCADE_FAR: [f32; CASCADES as usize] = [20.0, 70.0, 250.0, 900.0];
/// Half depth of the shadow boxes along the sun direction, metres.
const SHADOW_DEPTH: f32 = 1500.0;
/// Timestamps: frame start, after cull, after shadows, after opaque + cut-out + sky, after blend.
const STAMPS: u32 = 5;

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

#[derive(Debug, Default, Clone, Copy)]
pub struct GpuTimes {
    pub cull_ms: f64,
    pub shadow_ms: f64,
    pub opaque_ms: f64,
    pub blend_ms: f64,
    pub total_ms: f64,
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
}

struct Pipes {
    layout: vk::PipelineLayout,
    set_layout: vk::DescriptorSetLayout,
    cull: vk::Pipeline,
    sky: vk::Pipeline,
    shadow: vk::Pipeline,
    /// opaque, cut-out, blended
    draw: [vk::Pipeline; 3],
}

struct GpuScene {
    bufs: Vec<Buf>,
    index: vk::Buffer,
    cmds: vk::Buffer,
    counts: vk::Buffer,
    textures: Vec<Img>,
    pool: vk::DescriptorPool,
    set: vk::DescriptorSet,
    draws: u32,
    info: SceneInfo,
}

pub struct Renderer {
    ctx: Ctx,
    opts: Options,
    pipes: Pipes,
    sampler: vk::Sampler,
    shadow_sampler: vk::Sampler,
    color: Img,
    depth: Img,
    shadow: Img,
    /// Unit vector towards the sun.
    sun: Vec3,
    readback: Buf,
    frame_ubo: Buf,
    queries: vk::QueryPool,
    cb: vk::CommandBuffer,
    fence: vk::Fence,
    scene: Option<GpuScene>,
    mesh: bool,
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

impl Renderer {
    pub fn new(opts: Options) -> Result<Self> {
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
        Ok(Renderer { ctx, opts, pipes, sampler, shadow_sampler, color, depth, shadow, sun: sun_dir(120.0, 42.0), readback, frame_ubo, queries, cb, fence, scene: None, mesh })
    }

    pub fn device_name(&self) -> &str {
        &self.ctx.name
    }

    pub fn mesh_shaders(&self) -> bool {
        self.mesh
    }

    pub fn scene_info(&self) -> SceneInfo {
        self.scene.as_ref().map(|s| s.info.clone()).unwrap_or_default()
    }

    fn pipelines(d: &ash::Device, mesh: bool, max_textures: u32, uab: bool) -> Result<Pipes> {
        let n = |b: u32, t: vk::DescriptorType, stages: vk::ShaderStageFlags| vk::DescriptorSetLayoutBinding::default().binding(b).descriptor_type(t).descriptor_count(1).stage_flags(stages);
        let all = vk::ShaderStageFlags::ALL;
        let ssbo = vk::DescriptorType::STORAGE_BUFFER;
        let mut bindings = vec![n(0, vk::DescriptorType::UNIFORM_BUFFER, all)];
        bindings.extend((1..=9).map(|b| n(b, ssbo, all)));
        bindings.push(n(10, vk::DescriptorType::SAMPLER, vk::ShaderStageFlags::FRAGMENT));
        bindings.push(n(11, vk::DescriptorType::COMBINED_IMAGE_SAMPLER, vk::ShaderStageFlags::FRAGMENT));
        bindings.push(n(12, vk::DescriptorType::SAMPLED_IMAGE, vk::ShaderStageFlags::FRAGMENT).descriptor_count(max_textures));
        let mut flags = vec![vk::DescriptorBindingFlags::empty(); 12];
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

        let graphics = |stages: &[vk::PipelineShaderStageCreateInfo<'_>], depth_write: bool, depth_test: bool, blend: bool, shadow: bool| -> Result<vk::Pipeline> {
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
                .depth_compare_op(vk::CompareOp::GREATER_OR_EQUAL);
            let att = [vk::PipelineColorBlendAttachmentState::default()
                .blend_enable(blend)
                .src_color_blend_factor(vk::BlendFactor::SRC_ALPHA)
                .dst_color_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
                .color_blend_op(vk::BlendOp::ADD)
                .src_alpha_blend_factor(vk::BlendFactor::ZERO)
                .dst_alpha_blend_factor(vk::BlendFactor::ONE)
                .alpha_blend_op(vk::BlendOp::ADD)
                .color_write_mask(vk::ColorComponentFlags::RGBA)];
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
        )?;
        let shadow_f = shader(d, spv!("shadow.frag"))?;
        let shadow = {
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
            graphics(&stages, true, true, false, true)?
        };
        let mut draw = [vk::Pipeline::null(); 3];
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
            *p = graphics(&stages, pass != 2, true, pass == 2, false)?;
        }
        unsafe {
            for m in [cull_m, vert, task, meshm, frag, shadow_f, sky_v, sky_f] {
                d.destroy_shader_module(m, None);
            }
        }
        Ok(Pipes { layout, set_layout, cull, sky, shadow, draw })
    }

    /// Uploads textures (batched through one staging buffer) and returns the images.
    fn upload_textures(&mut self, textures: &[Arc<CookedTexture>]) -> Result<(Vec<Img>, u64)> {
        wts_trace::zone!("upload textures");
        const STAGING: u64 = 64 << 20;
        let mut staging = self.ctx.buffer(STAGING, vk::BufferUsageFlags::TRANSFER_SRC, MemoryLocation::CpuToGpu, "tex staging")?;
        let mut images = Vec::with_capacity(textures.len());
        let mut bytes = 0u64;
        // (image, copies) waiting for the staging buffer to be flushed.
        let mut pending: Vec<(vk::Image, Vec<vk::BufferImageCopy>)> = Vec::new();
        let mut used = 0u64;
        let d = self.ctx.device.clone();
        let flush = |ctx: &Ctx, pending: &mut Vec<(vk::Image, Vec<vk::BufferImageCopy>)>, src: vk::Buffer| -> Result<()> {
            if pending.is_empty() {
                return Ok(());
            }
            ctx.once(|cb| {
                for (img, copies) in pending.iter() {
                    let none = (vk::PipelineStageFlags2::NONE, vk::AccessFlags2::NONE);
                    let xfer = (vk::PipelineStageFlags2::COPY, vk::AccessFlags2::TRANSFER_WRITE);
                    image_barrier(&d, cb, *img, vk::ImageAspectFlags::COLOR, vk::ImageLayout::UNDEFINED, vk::ImageLayout::TRANSFER_DST_OPTIMAL, none, xfer);
                    unsafe { d.cmd_copy_buffer_to_image(cb, src, *img, vk::ImageLayout::TRANSFER_DST_OPTIMAL, copies) };
                    image_barrier(
                        &d,
                        cb,
                        *img,
                        vk::ImageAspectFlags::COLOR,
                        vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                        vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                        xfer,
                        (vk::PipelineStageFlags2::FRAGMENT_SHADER, vk::AccessFlags2::SHADER_SAMPLED_READ),
                    );
                }
            })?;
            pending.clear();
            Ok(())
        };
        for t in textures {
            let size: u64 = t.mips.iter().map(|m| m.len() as u64).sum();
            if size > STAGING {
                // Larger than the staging buffer: drop top mips until it fits.
                anyhow::bail!("texture of {size} bytes exceeds the staging buffer");
            }
            if used + size > STAGING {
                flush(&self.ctx, &mut pending, staging.buf)?;
                used = 0;
            }
            let format = vk_format(t.format, t.srgb);
            let img = self.ctx.image(
                &vk::ImageCreateInfo::default()
                    .image_type(vk::ImageType::TYPE_2D)
                    .format(format)
                    .extent(vk::Extent3D { width: t.width, height: t.height, depth: 1 })
                    .mip_levels(t.mips.len() as u32)
                    .array_layers(1)
                    .samples(vk::SampleCountFlags::TYPE_1)
                    .usage(vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST),
                vk::ImageAspectFlags::COLOR,
                "texture",
            )?;
            let mut copies = Vec::with_capacity(t.mips.len());
            for (level, data) in t.mips.iter().enumerate() {
                // Copies start on a 16-byte boundary (covers every block size).
                used = used.div_ceil(16) * 16;
                staging.mapped()[used as usize..used as usize + data.len()].copy_from_slice(data);
                copies.push(
                    vk::BufferImageCopy::default()
                        .buffer_offset(used)
                        .image_subresource(vk::ImageSubresourceLayers::default().aspect_mask(vk::ImageAspectFlags::COLOR).mip_level(level as u32).layer_count(1))
                        .image_extent(vk::Extent3D { width: (t.width >> level).max(1), height: (t.height >> level).max(1), depth: 1 }),
                );
                used += data.len() as u64;
            }
            bytes += size;
            pending.push((img.image, copies));
            images.push(img);
        }
        flush(&self.ctx, &mut pending, staging.buf)?;
        self.ctx.free_buffer(staging);
        Ok((images, bytes))
    }

    /// Replaces the scene on the GPU and records the frame's commands.
    pub fn set_scene(&mut self, flat: &Flat) -> Result<()> {
        wts_trace::zone!("upload scene");
        self.drop_scene();
        let storage = vk::BufferUsageFlags::STORAGE_BUFFER;
        let ctx = &mut self.ctx;
        let vertices = ctx.upload(&flat.vertices, storage, "vertices")?;
        let indices = ctx.upload(bytemuck::cast_slice(&flat.indices), storage | vk::BufferUsageFlags::INDEX_BUFFER, "indices")?;
        let meshlets = ctx.upload(&flat.meshlets, storage, "meshlets")?;
        let mverts = ctx.upload(bytemuck::cast_slice(&flat.meshlet_vertices), storage, "meshlet vertices")?;
        let mtris = ctx.upload(bytemuck::cast_slice(&flat.meshlet_triangles), storage, "meshlet triangles")?;
        let draws = ctx.upload(bytemuck::cast_slice(&flat.draws), storage, "draws")?;
        let instances = ctx.upload(bytemuck::cast_slice(&flat.instances), storage, "instances")?;
        // Textures past the device limit are dropped (their materials draw untextured).
        let max_tex = ctx.max_textures as usize;
        let dropped_textures = flat.textures.len().saturating_sub(max_tex);
        let mats: Vec<gpu_types::Material> = flat
            .materials
            .iter()
            .map(|m| {
                let mut m = *m;
                if m.m[0] != gpu_types::NO_TEXTURE && m.m[0] as usize >= max_tex {
                    m.m[0] = gpu_types::NO_TEXTURE;
                }
                m
            })
            .collect();
        let materials = ctx.upload(bytemuck::cast_slice(&mats), storage, "materials")?;
        let n = flat.draws.len().max(1) as u64;
        let cmds = ctx.buffer(BUCKETS * n * 6 * 4, storage | vk::BufferUsageFlags::INDIRECT_BUFFER, MemoryLocation::GpuOnly, "commands")?;
        let counts = ctx.buffer(BUCKETS * 4, storage | vk::BufferUsageFlags::INDIRECT_BUFFER | vk::BufferUsageFlags::TRANSFER_DST, MemoryLocation::GpuOnly, "counts")?;
        let (textures, texture_bytes) = self.upload_textures(&flat.textures[..flat.textures.len() - dropped_textures])?;
        let ctx = &mut self.ctx;
        let d = &ctx.device;

        let tex_count = (textures.len() as u32).max(1);
        let sizes = [
            vk::DescriptorPoolSize { ty: vk::DescriptorType::UNIFORM_BUFFER, descriptor_count: 1 },
            vk::DescriptorPoolSize { ty: vk::DescriptorType::STORAGE_BUFFER, descriptor_count: 9 },
            vk::DescriptorPoolSize { ty: vk::DescriptorType::SAMPLER, descriptor_count: 1 },
            vk::DescriptorPoolSize { ty: vk::DescriptorType::COMBINED_IMAGE_SAMPLER, descriptor_count: 1 },
            vk::DescriptorPoolSize { ty: vk::DescriptorType::SAMPLED_IMAGE, descriptor_count: tex_count },
        ];
        let pool = unsafe { d.create_descriptor_pool(&vk::DescriptorPoolCreateInfo::default().flags(if ctx.update_after_bind { vk::DescriptorPoolCreateFlags::UPDATE_AFTER_BIND } else { vk::DescriptorPoolCreateFlags::empty() }).max_sets(1).pool_sizes(&sizes), None)? };
        let counts_var = [tex_count];
        let mut var = vk::DescriptorSetVariableDescriptorCountAllocateInfo::default().descriptor_counts(&counts_var);
        let set = unsafe { d.allocate_descriptor_sets(&vk::DescriptorSetAllocateInfo::default().descriptor_pool(pool).set_layouts(&[self.pipes.set_layout]).push_next(&mut var))?[0] };
        let ubo = [vk::DescriptorBufferInfo::default().buffer(self.frame_ubo.buf).range(vk::WHOLE_SIZE)];
        let ssbos: Vec<[vk::DescriptorBufferInfo; 1]> = [draws.buf, instances.buf, materials.buf, vertices.buf, meshlets.buf, mverts.buf, mtris.buf, cmds.buf, counts.buf]
            .iter()
            .map(|&b| [vk::DescriptorBufferInfo::default().buffer(b).range(vk::WHOLE_SIZE)])
            .collect();
        let samp = [vk::DescriptorImageInfo::default().sampler(self.sampler)];
        let shadow_info = [vk::DescriptorImageInfo::default().sampler(self.shadow_sampler).image_view(self.shadow.view).image_layout(vk::ImageLayout::DEPTH_READ_ONLY_OPTIMAL)];
        let images: Vec<vk::DescriptorImageInfo> = textures.iter().map(|t| vk::DescriptorImageInfo::default().image_view(t.view).image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)).collect();
        let mut writes = vec![vk::WriteDescriptorSet::default().dst_set(set).dst_binding(0).descriptor_type(vk::DescriptorType::UNIFORM_BUFFER).buffer_info(&ubo)];
        for (i, info) in ssbos.iter().enumerate() {
            writes.push(vk::WriteDescriptorSet::default().dst_set(set).dst_binding(1 + i as u32).descriptor_type(vk::DescriptorType::STORAGE_BUFFER).buffer_info(info));
        }
        writes.push(vk::WriteDescriptorSet::default().dst_set(set).dst_binding(10).descriptor_type(vk::DescriptorType::SAMPLER).image_info(&samp));
        writes.push(vk::WriteDescriptorSet::default().dst_set(set).dst_binding(11).descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER).image_info(&shadow_info));
        if !images.is_empty() {
            writes.push(vk::WriteDescriptorSet::default().dst_set(set).dst_binding(12).descriptor_type(vk::DescriptorType::SAMPLED_IMAGE).image_info(&images));
        }
        unsafe { d.update_descriptor_sets(&writes, &[]) };

        let triangles = flat.draws.iter().map(|x| x.lods[0][1] as usize / 3).sum();
        let info = SceneInfo {
            draws: flat.draws.len(),
            instances: flat.instances.len(),
            vertices: flat.vertices.len() / 24,
            triangles,
            meshlets: flat.meshlets.len() / 48,
            textures: textures.len(),
            texture_bytes,
            geometry_bytes: [&vertices, &indices, &meshlets, &mverts, &mtris].iter().map(|b| b.size).sum(),
            missing_textures: flat.missing_textures,
            dropped_textures,
            hidden_draws: flat.hidden_draws,
        };
        let (index, cmd_buf, count_buf) = (indices.buf, cmds.buf, counts.buf);
        self.scene = Some(GpuScene {
            bufs: vec![vertices, indices, meshlets, mverts, mtris, draws, instances, materials, cmds, counts],
            index,
            cmds: cmd_buf,
            counts: count_buf,
            textures,
            pool,
            set,
            draws: flat.draws.len() as u32,
            info,
        });
        self.record()
    }

    fn record(&mut self) -> Result<()> {
        let s = self.scene.as_ref().context("no scene")?;
        let d = &self.ctx.device;
        let cb = self.cb;
        let (w, h) = (self.opts.width * self.opts.supersample, self.opts.height * self.opts.supersample);
        let maxd = u64::from(s.draws.max(1));
        let stride: u64 = if self.mesh { 16 } else { 24 };
        unsafe {
            d.reset_command_buffer(cb, vk::CommandBufferResetFlags::empty())?;
            d.begin_command_buffer(cb, &vk::CommandBufferBeginInfo::default())?;
            d.cmd_reset_query_pool(cb, self.queries, 0, STAMPS);
            d.cmd_write_timestamp2(cb, vk::PipelineStageFlags2::TOP_OF_PIPE, self.queries, 0);
            d.cmd_fill_buffer(cb, s.counts, 0, BUCKETS * 4, 0);
            barrier(
                d,
                cb,
                (vk::PipelineStageFlags2::CLEAR | vk::PipelineStageFlags2::DRAW_INDIRECT, vk::AccessFlags2::TRANSFER_WRITE | vk::AccessFlags2::INDIRECT_COMMAND_READ),
                (vk::PipelineStageFlags2::COMPUTE_SHADER, vk::AccessFlags2::SHADER_STORAGE_READ | vk::AccessFlags2::SHADER_STORAGE_WRITE),
            );
            d.cmd_bind_descriptor_sets(cb, vk::PipelineBindPoint::COMPUTE, self.pipes.layout, 0, &[s.set], &[]);
            d.cmd_bind_pipeline(cb, vk::PipelineBindPoint::COMPUTE, self.pipes.cull);
            d.cmd_dispatch(cb, s.draws.div_ceil(64).max(1), 1, 1);
            d.cmd_write_timestamp2(cb, vk::PipelineStageFlags2::COMPUTE_SHADER, self.queries, 1);
            barrier(
                d,
                cb,
                (vk::PipelineStageFlags2::COMPUTE_SHADER, vk::AccessFlags2::SHADER_STORAGE_WRITE),
                (
                    vk::PipelineStageFlags2::DRAW_INDIRECT | if self.mesh { vk::PipelineStageFlags2::TASK_SHADER_EXT } else { vk::PipelineStageFlags2::VERTEX_SHADER },
                    vk::AccessFlags2::INDIRECT_COMMAND_READ | vk::AccessFlags2::SHADER_STORAGE_READ,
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
            // Sun shadows: the four cascades into one 2x2 depth atlas.
            let shadow_write = (
                vk::PipelineStageFlags2::EARLY_FRAGMENT_TESTS | vk::PipelineStageFlags2::LATE_FRAGMENT_TESTS,
                vk::AccessFlags2::DEPTH_STENCIL_ATTACHMENT_WRITE | vk::AccessFlags2::DEPTH_STENCIL_ATTACHMENT_READ,
            );
            image_barrier(d, cb, self.shadow.image, vk::ImageAspectFlags::DEPTH, vk::ImageLayout::UNDEFINED, vk::ImageLayout::DEPTH_ATTACHMENT_OPTIMAL, none, shadow_write);
            let shadow_att = vk::RenderingAttachmentInfo::default()
                .image_view(self.shadow.view)
                .image_layout(vk::ImageLayout::DEPTH_ATTACHMENT_OPTIMAL)
                .load_op(vk::AttachmentLoadOp::CLEAR)
                .store_op(vk::AttachmentStoreOp::STORE)
                .clear_value(vk::ClearValue { depth_stencil: vk::ClearDepthStencilValue { depth: 0.0, stencil: 0 } });
            let atlas = vk::Rect2D { offset: vk::Offset2D::default(), extent: vk::Extent2D { width: SHADOW_RES * 2, height: SHADOW_RES * 2 } };
            d.cmd_begin_rendering(cb, &vk::RenderingInfo::default().render_area(atlas).layer_count(1).depth_attachment(&shadow_att));
            d.cmd_bind_descriptor_sets(cb, vk::PipelineBindPoint::GRAPHICS, self.pipes.layout, 0, &[s.set], &[]);
            d.cmd_bind_pipeline(cb, vk::PipelineBindPoint::GRAPHICS, self.pipes.shadow);
            if !self.mesh {
                d.cmd_bind_index_buffer(cb, s.index, 0, vk::IndexType::UINT32);
            }
            for k in 0..CASCADES {
                let (x, y) = ((k & 1) * SHADOW_RES, (k >> 1) * SHADOW_RES);
                d.cmd_set_viewport(cb, 0, &[vk::Viewport { x: x as f32, y: y as f32, width: SHADOW_RES as f32, height: SHADOW_RES as f32, min_depth: 0.0, max_depth: 1.0 }]);
                d.cmd_set_scissor(cb, 0, &[vk::Rect2D { offset: vk::Offset2D { x: x as i32, y: y as i32 }, extent: vk::Extent2D { width: SHADOW_RES, height: SHADOW_RES } }]);
                let bucket = CAMERA_BUCKETS + k;
                d.cmd_push_constants(cb, self.pipes.layout, vk::ShaderStageFlags::ALL, 0, &bucket.to_le_bytes());
                let offset = u64::from(bucket) * maxd * stride;
                if let Some(m) = &self.ctx.mesh {
                    m.cmd_draw_mesh_tasks_indirect_count(cb, s.cmds, offset, s.counts, u64::from(bucket) * 4, s.draws, stride as u32);
                } else {
                    d.cmd_draw_indexed_indirect_count(cb, s.cmds, offset, s.counts, u64::from(bucket) * 4, s.draws, stride as u32);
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
                .clear_value(vk::ClearValue { depth_stencil: vk::ClearDepthStencilValue { depth: 0.0, stencil: 0 } });
            let area = vk::Rect2D { offset: vk::Offset2D::default(), extent: vk::Extent2D { width: w, height: h } };
            d.cmd_begin_rendering(cb, &vk::RenderingInfo::default().render_area(area).layer_count(1).color_attachments(&color_att).depth_attachment(&depth_att));
            d.cmd_set_viewport(cb, 0, &[vk::Viewport { x: 0.0, y: 0.0, width: w as f32, height: h as f32, min_depth: 0.0, max_depth: 1.0 }]);
            d.cmd_set_scissor(cb, 0, &[area]);
            d.cmd_bind_descriptor_sets(cb, vk::PipelineBindPoint::GRAPHICS, self.pipes.layout, 0, &[s.set], &[]);
            for bucket in 0..CAMERA_BUCKETS {
                if bucket == 2 {
                    // The sky goes after everything that writes depth, so it
                    // shades only the pixels left at the far plane.
                    d.cmd_bind_pipeline(cb, vk::PipelineBindPoint::GRAPHICS, self.pipes.sky);
                    d.cmd_draw(cb, 3, 1, 0, 0);
                    d.cmd_write_timestamp2(cb, vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT, self.queries, 3);
                }
                d.cmd_bind_pipeline(cb, vk::PipelineBindPoint::GRAPHICS, self.pipes.draw[bucket as usize]);
                d.cmd_push_constants(cb, self.pipes.layout, vk::ShaderStageFlags::ALL, 0, &bucket.to_le_bytes());
                let offset = u64::from(bucket) * maxd * stride;
                if let Some(m) = &self.ctx.mesh {
                    m.cmd_draw_mesh_tasks_indirect_count(cb, s.cmds, offset, s.counts, u64::from(bucket) * 4, s.draws, stride as u32);
                } else {
                    d.cmd_draw_indexed_indirect_count(cb, s.cmds, offset, s.counts, u64::from(bucket) * 4, s.draws, stride as u32);
                }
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
            d.end_command_buffer(cb)?;
        }
        Ok(())
    }

    fn frame_data(&self, cam: &Camera) -> Frame {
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
        let (shadow_vp, shadow_info) = self.cascades(cam, w / h);
        let proj_scale = self.opts.height as f32 * self.opts.supersample as f32 / (2.0 * (cam.fov_y.to_radians() * 0.5).tan());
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
            params: [proj_scale, self.opts.lod_pixels * self.opts.supersample as f32, self.scene.as_ref().map_or(0, |s| s.draws) as f32, self.scene.as_ref().map_or(1, |s| s.draws.max(1)) as f32],
            flags: [u32::from(self.mesh), debug_view(), cascade_count(), 0],
            shadow_vp,
            shadow_info,
            sun_color: [SUN[0], SUN[1], SUN[2], EXPOSURE],
            sky_amb: SKY_AMB,
            ground_amb: GROUND_AMB,
        }
    }

    /// Points the sun: azimuth in degrees clockwise from north, elevation in degrees up.
    pub fn set_sun(&mut self, azimuth: f32, elevation: f32) {
        self.sun = sun_dir(azimuth, elevation);
    }

    /// One orthographic box per cascade, fitted to the bounding sphere of its
    /// slice of the view frustum. A sphere keeps the box the same size as the
    /// camera turns, and its centre moves in whole texels, so shadow edges
    /// do not crawl.
    fn cascades(&self, cam: &Camera, aspect: f32) -> ([[[f32; 4]; 4]; CASCADES as usize], [[f32; 4]; CASCADES as usize]) {
        let l = self.sun;
        let right = Vec3::Y.cross(l).normalize();
        let up = l.cross(right);
        let (l64, right64, up64) = (l.as_dvec3(), right.as_dvec3(), up.as_dvec3());
        let fwd = cam.forward();
        let pos = DVec3::from_array(cam.position);
        let half = (cam.fov_y.to_radians() * 0.5).tan();
        // Squared tangent of the angle from the view axis to a frustum corner.
        let t2 = half * half * (1.0 + aspect * aspect);
        let mut vps = [[[0.0f32; 4]; 4]; CASCADES as usize];
        let mut info = [[0.0f32; 4]; CASCADES as usize];
        let mut near = cam.near;
        for k in 0..CASCADES as usize {
            let far = CASCADE_FAR[k];
            let c = (0.5 * (near + far) * (1.0 + t2)).min(far);
            let r = ((far - c) * (far - c) + far * far * t2).sqrt().ceil();
            let texel = f64::from(2.0 * r / SHADOW_RES as f32);
            let centre = pos + fwd * f64::from(c);
            let sx = (centre.dot(right64) / texel).floor() * texel;
            let sy = (centre.dot(up64) / texel).floor() * texel;
            let tx = ((pos.dot(right64) - sx) / f64::from(r)) as f32;
            let ty = ((pos.dot(up64) - sy) / f64::from(r)) as f32;
            let tz = 0.5 - (fwd.dot(l64) * f64::from(c)) as f32 / (2.0 * SHADOW_DEPTH);
            let (xr, yr, zr) = (right / r, up / r, l / (2.0 * SHADOW_DEPTH));
            vps[k] = [[xr.x, yr.x, zr.x, 0.0], [xr.y, yr.y, zr.y, 0.0], [xr.z, yr.z, zr.z, 0.0], [tx, ty, tz, 1.0]];
            info[k] = [1.0 / r, texel as f32, 0.0, 0.0];
            near = far;
        }
        (vps, info)
    }

    /// Renders one frame and waits for it. Returns the GPU times.
    pub fn render(&mut self, cam: &Camera) -> Result<GpuTimes> {
        wts_trace::zone!("render frame");
        let frame = self.frame_data(cam);
        self.frame_ubo.mapped()[..size_of::<Frame>()].copy_from_slice(bytemuck::bytes_of(&frame));
        let d = &self.ctx.device;
        {
            wts_trace::zone!("gpu wait");
            unsafe {
                d.reset_fences(&[self.fence])?;
                d.queue_submit(self.ctx.queue, &[vk::SubmitInfo::default().command_buffers(&[self.cb])], self.fence)?;
                d.wait_for_fences(&[self.fence], true, u64::MAX)?;
            }
        }
        let mut stamps = [0u64; STAMPS as usize];
        unsafe { d.get_query_pool_results(self.queries, 0, &mut stamps, vk::QueryResultFlags::TYPE_64 | vk::QueryResultFlags::WAIT)? };
        let period = f64::from(self.ctx.props.limits.timestamp_period) / 1e6;
        let ms = |a: usize, b: usize| stamps[b].saturating_sub(stamps[a]) as f64 * period;
        let t = GpuTimes { cull_ms: ms(0, 1), shadow_ms: ms(1, 2), opaque_ms: ms(2, 3), blend_ms: ms(3, 4), total_ms: ms(0, 4) };
        wts_trace::gpu_time("gpu shadow", t.shadow_ms);
        wts_trace::gpu_time("gpu cull", t.cull_ms);
        wts_trace::gpu_time("gpu opaque+cutout+sky", t.opaque_ms);
        wts_trace::gpu_time("gpu blend", t.blend_ms);
        wts_trace::gpu_time("gpu frame", t.total_ms);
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

    fn drop_scene(&mut self) {
        if let Some(s) = self.scene.take() {
            unsafe {
                let _ = self.ctx.device.device_wait_idle();
                self.ctx.device.destroy_descriptor_pool(s.pool, None);
            }
            for b in s.bufs {
                self.ctx.free_buffer(b);
            }
            for t in s.textures {
                self.ctx.free_image(t);
            }
        }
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
        self.drop_scene();
        let d = self.ctx.device.clone();
        unsafe {
            let _ = d.device_wait_idle();
            d.destroy_fence(self.fence, None);
            d.destroy_query_pool(self.queries, None);
            d.destroy_sampler(self.sampler, None);
            d.destroy_sampler(self.shadow_sampler, None);
            d.destroy_pipeline(self.pipes.shadow, None);
            for p in self.pipes.draw {
                d.destroy_pipeline(p, None);
            }
            d.destroy_pipeline(self.pipes.cull, None);
            d.destroy_pipeline(self.pipes.sky, None);
            d.destroy_pipeline_layout(self.pipes.layout, None);
            d.destroy_descriptor_set_layout(self.pipes.set_layout, None);
        }
        let color = std::mem::replace(&mut self.color, Img { image: vk::Image::null(), view: vk::ImageView::null(), alloc: None });
        let depth = std::mem::replace(&mut self.depth, Img { image: vk::Image::null(), view: vk::ImageView::null(), alloc: None });
        self.ctx.free_image(color);
        self.ctx.free_image(depth);
        let shadow = std::mem::replace(&mut self.shadow, Img { image: vk::Image::null(), view: vk::ImageView::null(), alloc: None });
        self.ctx.free_image(shadow);
        let rb = std::mem::replace(&mut self.readback, Buf { buf: vk::Buffer::null(), alloc: None, size: 0 });
        let ubo = std::mem::replace(&mut self.frame_ubo, Buf { buf: vk::Buffer::null(), alloc: None, size: 0 });
        self.ctx.free_buffer(rb);
        self.ctx.free_buffer(ubo);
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

/// Cascades drawn unless `WTS_CASCADES` says otherwise: sun shadows out to 250 m.
/// The fourth (to 900 m) redraws most of the scene and costs more than the first
/// three together (0.35 ms against 0.18 ms at Barstow), so it waits for cached far cascades.
const DEFAULT_CASCADES: u32 = 3;

/// Shadow cascades in use, from env `WTS_CASCADES` (0 turns sun shadows off), read once.
fn cascade_count() -> u32 {
    static N: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *N.get_or_init(|| std::env::var("WTS_CASCADES").ok().and_then(|v| v.parse().ok()).unwrap_or(DEFAULT_CASCADES).min(CASCADES))
}

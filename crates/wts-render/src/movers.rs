//! A second set of moving instances (traffic vehicles, lit signal lenses)
//! beside the one moving object of `dynamic.rs`.
//!
//! It is a [`SharedChunk`] too. What differs from the moving object: every
//! instance has its own pose, set by the caller each frame relative to one
//! 64-bit origin ([`Renderer::set_movers_origin`], kept near the camera), and
//! an instance that is not shown gets a zero basis, which draws nothing.
//!
//! Nothing here allocates per frame.

use anyhow::{Result, bail};
use ash::vk;
use glam::{DVec3, Mat3, Vec3};
use gpu_allocator::MemoryLocation;
use wts_stream::SectorId;

use crate::chunks::ChunkId;
use crate::ctx::Buf;
use crate::gpu_types::Instance;
use crate::shared::SharedChunk;
use crate::{A_INST, Camera, ELEM, Renderer};

/// Most instances of the set (32 vehicles of up to 24 parts, and the lenses of a town's signals).
pub const MAX_MOVER_INSTANCES: usize = 2048;

pub(crate) struct Movers {
    chunk: Option<ChunkId>,
    buf: Option<Buf>,
    /// Position relative to the origin, largest scale, basis columns.
    locals: Vec<(Vec3, f32, Mat3)>,
    origin: DVec3,
}

impl Default for Movers {
    fn default() -> Self {
        Movers {
            chunk: None,
            buf: None,
            locals: Vec::new(),
            origin: DVec3::ZERO,
        }
    }
}

impl Renderer {
    /// Adds the set. All instances start hidden. One set at a time.
    pub fn add_movers(&mut self, chunk: SharedChunk) -> Result<ChunkId> {
        if self.movers.chunk.is_some() {
            bail!("there is a set of moving instances already");
        }
        let n = chunk.flat.instances.len();
        if n > MAX_MOVER_INSTANCES {
            bail!("the moving set has at most {MAX_MOVER_INSTANCES} instances, got {n}");
        }
        self.movers.locals = chunk
            .flat
            .instances
            .iter()
            .map(|i| (Vec3::ZERO, i.hi[3], Mat3::ZERO))
            .collect();
        if self.movers.buf.is_none() {
            self.movers.buf = Some(self.ctx.buffer(
                MAX_MOVER_INSTANCES as u64 * ELEM[A_INST],
                vk::BufferUsageFlags::TRANSFER_SRC,
                MemoryLocation::CpuToGpu,
                "mover instances",
            )?);
        }
        let id = self.add_chunk_shared(SectorId::new(0, 0), chunk)?;
        self.movers.chunk = Some(id);
        Ok(id)
    }

    pub fn remove_movers(&mut self) {
        if let Some(id) = self.movers.chunk.take() {
            self.remove_chunk(id);
        }
        if let Some(b) = self.movers.buf.take() {
            self.deferred.push(b);
        }
        self.movers.locals.clear();
    }

    /// World position the instances' positions are relative to.
    pub fn set_movers_origin(&mut self, origin: [f64; 3]) {
        self.movers.origin = DVec3::from_array(origin);
    }

    pub fn movers_origin(&self) -> [f64; 3] {
        self.movers.origin.to_array()
    }

    /// Places one instance: position relative to the origin and basis columns.
    pub fn set_mover(&mut self, index: usize, local: Vec3, basis: Mat3) {
        if let Some(l) = self.movers.locals.get_mut(index) {
            l.0 = local;
            l.1 = basis
                .x_axis
                .length()
                .max(basis.y_axis.length())
                .max(basis.z_axis.length());
            l.2 = basis;
        }
    }

    /// Takes one instance out of the picture.
    pub fn hide_mover(&mut self, index: usize) {
        if let Some(l) = self.movers.locals.get_mut(index) {
            l.2 = Mat3::ZERO;
        }
    }

    pub(crate) fn record_movers(&mut self) {
        let Some(id) = self.movers.chunk else { return };
        let Some(c) = self
            .chunks
            .get(id.slot as usize)
            .and_then(|c| c.as_ref())
            .filter(|c| c.generation == id.generation)
        else {
            return;
        };
        if c.ready_seq > self.done_seq {
            return;
        }
        let (slot, first, count) = (id.slot, c.ranges[A_INST].0, c.ranges[A_INST].1);
        let n = (count as usize).min(self.movers.locals.len());
        let (Some(buf), true) = (self.movers.buf.as_mut(), n > 0) else {
            return;
        };
        let out: &mut [Instance] =
            bytemuck::cast_slice_mut(&mut buf.mapped()[..n * ELEM[A_INST] as usize]);
        for (o, (p, scale, b)) in out.iter_mut().zip(&self.movers.locals) {
            *o = Instance {
                hi: [p.x, p.y, p.z, *scale],
                lo: [0.0, 0.0, 0.0, (slot + 1) as f32],
                c0: [b.x_axis.x, b.x_axis.y, b.x_axis.z, 0.0],
                c1: [b.y_axis.x, b.y_axis.y, b.y_axis.z, 0.0],
                c2: [b.z_axis.x, b.z_axis.y, b.z_axis.z, 0.0],
            };
        }
        let region = [vk::BufferCopy::default()
            .dst_offset(u64::from(first) * ELEM[A_INST])
            .size(n as u64 * ELEM[A_INST])];
        unsafe {
            self.ctx
                .device
                .cmd_copy_buffer(self.cb, buf.buf, self.arenas[A_INST].buf.buf, &region)
        };
    }

    pub(crate) fn write_movers_offset(&mut self, cam: &Camera) {
        let Some(id) = self.movers.chunk else { return };
        let o = (self.movers.origin - DVec3::from_array(cam.position)).as_vec3();
        let at = id.slot as usize * 16;
        let Some(out) = self.chunk_buf.mapped().get_mut(at..at + 16) else {
            return;
        };
        let out: &mut [f32; 4] = bytemuck::from_bytes_mut(out);
        if out[3] != 0.0 {
            *out = [o.x, o.y, o.z, 1.0];
        }
    }
}

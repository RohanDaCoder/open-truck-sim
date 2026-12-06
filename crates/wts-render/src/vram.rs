//! The video memory report (`ots play --vram-report`, `docs/vram.md`): what the
//! renderer holds, by kind, from the allocator's own numbers, next to what the
//! driver counts for the whole process (`VK_EXT_memory_budget`).
//!
//! Builds strings and walks the allocator: call it outside the frame loop.

use std::collections::BTreeMap;
use std::fmt::Write;

use crate::sparse::SPARSE_PAGE;
use crate::{ARENA_NAME, ELEM, Renderer, vk_format};

/// Report rows, in print order. Each allocation name belongs to one.
const KINDS: [&str; 7] = ["vertex/index pools", "scene tables", "texture pool", "render targets", "per-frame buffers", "staging", "other"];

fn kind(name: &str) -> usize {
    match name {
        "vertices" | "indices" | "meshlets" | "meshlet vertices" | "meshlet triangles" => 0,
        "draws" | "instances" | "materials" | "commands" | "chunk offsets" => 1,
        "texture" => 2,
        "color" | "depth" | "shadow atlas" => 3,
        "frame" | "counts" | "stats" | "readback" | "dynamic instances" | "mover instances" | "overlay vertices" | "overlay indices" | "overlay lines" => 4,
        "staging" | "overlay staging" => 5,
        _ => 6,
    }
}

fn mib(b: u64) -> f64 {
    b as f64 / 1048576.0
}

/// The totals of one report, for tests and one-line summaries.
#[derive(Debug, Default, Clone, Copy)]
pub struct VramTotals {
    /// Bytes of every live buffer and image.
    pub live: u64,
    /// Memory blocks the allocator holds from the driver.
    pub reserved: u64,
    /// The driver's count for this process on the device-local heaps (0 without the extension).
    pub driver_usage: u64,
    pub driver_budget: u64,
    /// Capacity and live part of the eight scene arrays.
    pub arena_capacity: u64,
    pub arena_used: u64,
    pub texture_bytes: u64,
}

impl Renderer {
    /// Bytes of memory behind scene array `a`: what is bound for a sparse array, the whole array otherwise.
    pub(crate) fn arena_held(&self, a: usize) -> u64 {
        match &self.arenas[a].sparse {
            Some(s) => s.committed_bytes(),
            None => u64::from(self.arenas[a].ranges.cap()) * ELEM[a],
        }
    }

    pub fn vram_totals(&self) -> VramTotals {
        let report = self.ctx.alloc.as_ref().unwrap().generate_report();
        let heaps = self.ctx.heaps();
        VramTotals {
            live: self.ctx.live_bytes,
            reserved: report.total_capacity_bytes + self.ctx.sparse_bytes,
            driver_usage: heaps.iter().filter(|h| h.device_local).map(|h| h.usage).sum(),
            driver_budget: heaps.iter().filter(|h| h.device_local).map(|h| h.budget).sum(),
            arena_capacity: (0..8).map(|a| self.arena_held(a)).sum(),
            arena_used: (0..8).map(|a| u64::from(self.arenas[a].ranges.used()) * ELEM[a]).sum(),
            texture_bytes: self.tex_bytes,
        }
    }

    /// The memory report as text, MiB throughout.
    pub fn vram_report(&self) -> String {
        let mut s = String::with_capacity(8192);
        let tags = &self.ctx.tags;
        let report = self.ctx.alloc.as_ref().unwrap().generate_report();
        let _ = writeln!(s, "vram report ({}), MiB", self.ctx.name);

        let _ = writeln!(s, "  by kind                      now      peak   buffers/images");
        for (k, kind_name) in KINDS.iter().enumerate() {
            let mine = || tags.iter().filter(|t| kind(&t.name) == k);
            let (now, peak, count): (u64, u64, u32) = mine().fold((0, 0, 0), |a, t| (a.0 + t.bytes, a.1 + t.peak, a.2 + t.count));
            if peak == 0 {
                continue;
            }
            let _ = writeln!(s, "  {kind_name:<24} {:>9.1} {:>9.1} {count:>8}", mib(now), mib(peak));
            let mut rows: Vec<_> = mine().filter(|t| t.peak >= 1 << 16).collect();
            rows.sort_by_key(|t| std::cmp::Reverse(t.bytes));
            if rows.len() > 1 || rows.first().is_some_and(|t| t.name != *kind_name) {
                for t in rows {
                    let _ = writeln!(s, "    {:<22} {:>9.1} {:>9.1} {:>8}   made {}", t.name, mib(t.bytes), mib(t.peak), t.count, t.made);
                }
            }
        }
        let _ = writeln!(
            s,
            "  total live {:.1}; allocator: {:.1} handed out, {:.1} held from the driver in {} blocks ({:.1} unused inside blocks)",
            mib(self.ctx.live_bytes),
            mib(report.total_allocated_bytes),
            mib(report.total_capacity_bytes),
            report.blocks.len(),
            mib(report.total_capacity_bytes.saturating_sub(report.total_allocated_bytes))
        );

        if self.ctx.sparse_bytes > 0 {
            let _ = writeln!(s, "  sparse pages (mesh arrays, one driver allocation per {} MiB page, outside the allocator): {:.1}", SPARSE_PAGE >> 20, mib(self.ctx.sparse_bytes));
        }
        let _ = writeln!(s, "  scene arrays                 memory    in use  address range  most memory   grows {}", self.arena_grows);
        for a in 0..8 {
            let r = &self.arenas[a].ranges;
            let (range, used) = (u64::from(r.cap()) * ELEM[a], u64::from(r.used()) * ELEM[a]);
            match &self.arenas[a].sparse {
                Some(sp) => {
                    let _ = writeln!(
                        s,
                        "    {:<22} {:>9.1} {:>9.1} {:>9.1} {:>9.1}   sparse: {} pages made, allocating took {:.1} ms in all, worst {:.2} ms; {:.1} handed back",
                        ARENA_NAME[a],
                        mib(sp.committed_bytes()),
                        mib(used),
                        mib(range),
                        mib(sp.peak_bytes()),
                        sp.pages_made,
                        sp.alloc_ms,
                        sp.worst_alloc_ms,
                        mib(sp.trimmed)
                    );
                }
                None => {
                    let _ = writeln!(s, "    {:<22} {:>9.1} {:>9.1} {:>9.1} {:>9.1}", ARENA_NAME[a], mib(range), mib(used), mib(range), mib(range));
                }
            }
        }
        let _ = writeln!(s, "    {:<22} {:>9.1}   (indirect commands: {} buckets x 24 bytes per draw slot)", "commands", mib(self.cmds.size), crate::BUCKETS);
        if self.ctx.sparse {
            let q = &self.ctx.sparse_q;
            let _ = writeln!(s, "    sparse bind calls {}: {:.1} ms in all on the main thread, worst {:.2} ms (no wait for the GPU; the next submit waits on the bind's semaphore)", q.calls, q.call_ms, q.worst_call_ms);
        } else {
            let _ = writeln!(s, "    no sparse buffers on this device (or WTS_NO_SPARSE): the arrays are whole buffers, reserved at start");
        }

        // Textures: by format, by first mip on the GPU, by size of that mip.
        let mut by_format: BTreeMap<String, (u32, u64, u64)> = BTreeMap::new();
        let mut by_base: BTreeMap<u32, (u32, u64, u64)> = BTreeMap::new();
        let mut by_side: BTreeMap<u32, (u32, u64)> = BTreeMap::new();
        let (mut pinned, mut streamed, mut pending) = ((0u32, 0u64), (0u32, 0u64, 0u64), (0u32, 0u64));
        for e in self.tex.iter().flatten() {
            let f = by_format.entry(format!("{:?}", vk_format(e.tex.format, e.tex.srgb))).or_default();
            *f = (f.0 + 1, f.1 + e.bytes, f.2 + e.full);
            let b = by_base.entry(e.base).or_default();
            *b = (b.0 + 1, b.1 + e.bytes, b.2 + e.full);
            let side = by_side.entry((e.tex.width.max(e.tex.height) >> e.base).max(1)).or_default();
            *side = (side.0 + 1, side.1 + e.bytes);
            if e.pinned {
                pinned = (pinned.0 + 1, pinned.1 + e.bytes);
            } else {
                streamed = (streamed.0 + 1, streamed.1 + e.bytes, streamed.2 + e.full);
            }
            if let Some((_, _, bytes)) = &e.pending {
                pending = (pending.0 + 1, pending.1 + bytes);
            }
        }
        let _ = writeln!(
            s,
            "  textures: {} in {:.1} (budget for streamed {:.1}, {} steps over); streamed {} in {:.1} of {:.1} at full size; pinned whole {} in {:.1}; replacements being uploaded {} in {:.1}; dropped for want of a slot {}",
            self.tex_ids.len(),
            mib(self.tex_bytes),
            mib(self.texture_budget()),
            self.tex_bias,
            streamed.0,
            mib(streamed.1),
            mib(streamed.2),
            pinned.0,
            mib(pinned.1),
            pending.0,
            mib(pending.1),
            self.dropped_textures
        );
        let _ = writeln!(s, "    by format                 count    on GPU  full chain");
        for (name, (n, bytes, full)) in &by_format {
            let _ = writeln!(s, "    {name:<22} {n:>8} {:>9.1} {:>9.1}", mib(*bytes), mib(*full));
        }
        let _ = writeln!(s, "    by first mip on GPU       count    on GPU  full chain");
        for (base, (n, bytes, full)) in &by_base {
            let _ = writeln!(s, "    mip {base:<18} {n:>8} {:>9.1} {:>9.1}", mib(*bytes), mib(*full));
        }
        let _ = writeln!(s, "    by size of that mip       count    on GPU");
        for (side, (n, bytes)) in by_side.iter().rev() {
            let _ = writeln!(s, "    {side:<22} {n:>8} {:>9.1}", mib(*bytes));
        }

        if self.ctx.has_budget {
            for (i, h) in self.ctx.heaps().iter().enumerate() {
                let _ = writeln!(
                    s,
                    "  driver heap {i} ({}): size {:.0}, this process holds {:.1}, budget {:.0}",
                    if h.device_local { "video memory" } else { "system memory" },
                    mib(h.size),
                    mib(h.usage),
                    mib(h.budget)
                );
            }
            let t = self.vram_totals();
            let _ = writeln!(
                s,
                "  video memory the driver counts beyond the allocator's blocks (swapchain, pipelines, driver tables; host-visible blocks may sit on the other heap): {:.1}",
                mib(t.driver_usage) - mib(t.reserved)
            );
        } else {
            let _ = writeln!(s, "  driver budget: VK_EXT_memory_budget is not available on this device");
        }
        s
    }
}

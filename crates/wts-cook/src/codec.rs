//! The mesh filter the pack files use before zstd ([`crate::store::CODEC_MESH`]).
//!
//! A mesh blob's index sections go through meshoptimizer's codecs
//! (zeux/meshoptimizer, MIT; `meshopt` crate): the triangle list through the
//! index codec, meshlet vertex lists through the index sequence codec (the
//! vertex codec exists behind a mask bit but is off, see [`MASK_DEFAULT`]).
//! Everything else (header, vertices, meshlet triangles, meshlets, submeshes,
//! names) is copied. The result is a byte stream that zstd then shrinks
//! further.

//!
//! ```text
//! u32 vertex bytes, u32 index bytes, u32 meshlet-vertex bytes, u32 mask
//! blob[..vertices.offset]            header and padding
//! vertices, indices, meshlet vertices: encoded where the mask bit (1, 2, 4)
//!                                    is set, else the section's own bytes
//! blob[meshlet_triangles.offset..]   the rest, as it is
//! ```
//!
//! Unpacking gives back the flat blob byte for byte, with one condition: the
//! index codec may rotate the three corners of a triangle (same triangle, same
//! winding, another first corner). [`canonical_mesh`] applies that rotation
//! once at cook time, so what the cooker calls "the blob" is already the form
//! the codec returns.

use std::mem::size_of;

use anyhow::{Result, ensure};
use meshopt::ffi;

use crate::blob::{MESH_MAGIC, MeshHeader, Sec};
use crate::mesh::Vertex;

const PREFIX: usize = 16;

struct Layout {
    v: Sec,
    i: Sec,
    m: Sec,
    tail: usize,
}

fn end(s: Sec, size: usize) -> usize {
    (s.offset as usize + s.count as usize * size).next_multiple_of(16)
}

/// The section layout this filter understands, read from a blob's first bytes.
fn layout(head: &[u8], raw_len: usize) -> Option<Layout> {
    let h: MeshHeader = bytemuck::try_pod_read_unaligned(head.get(..size_of::<MeshHeader>())?).ok()?;
    let (v, i, m, t) = (h.vertices, h.indices, h.meshlet_vertices, h.meshlet_triangles.offset as usize);
    let ok = h.magic == MESH_MAGIC
        && v.offset as usize >= size_of::<MeshHeader>()
        && end(v, size_of::<Vertex>()) == i.offset as usize
        && end(i, 4) == m.offset as usize
        && end(m, 4) == t
        && t <= raw_len
        && i.count.is_multiple_of(3);
    ok.then_some(Layout { v, i, m, tail: t })
}

fn words(b: &[u8]) -> Vec<u32> {
    b.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
}

/// The filtered stream of a mesh blob; None when the bytes are not a mesh
/// blob in the expected layout (the caller then stores them with plain zstd).
pub fn mesh_pack(blob: &[u8]) -> Option<Vec<u8>> {
    mesh_pack_with(blob, MASK_DEFAULT)
}

/// Sections the cooker's default sends through a meshopt codec.
/// Vertices stay out: on the sample of 500 ATS meshes the vertex codec made
/// the zstd result larger (float positions and UVs), while the two index
/// filters took the ratio from 3.04 to 4.46 (docs/bench-cook.md).
pub const MASK_DEFAULT: u32 = 6;

/// [`mesh_pack`] with a choice of which sections are encoded (bit 0 vertices,
/// bit 1 indices, bit 2 meshlet vertices).
pub fn mesh_pack_with(blob: &[u8], mask: u32) -> Option<Vec<u8>> {
    let l = layout(blob, blob.len())?;
    let vs = size_of::<Vertex>();
    let (vn, inn, mn) = (l.v.count as usize, l.i.count as usize, l.m.count as usize);
    let vertices = &blob[l.v.offset as usize..l.v.offset as usize + vn * vs];
    let indices = words(&blob[l.i.offset as usize..l.i.offset as usize + inn * 4]);
    let meshlet = words(&blob[l.m.offset as usize..l.m.offset as usize + mn * 4]);
    // SAFETY (all calls below): each encoder reads `count` elements of the
    // slice passed with it and writes at most `bound` bytes into `buf`.
    let mut enc: [Vec<u8>; 3] = Default::default();
    unsafe {
        if vn > 0 && mask & 1 != 0 {
            let bound = ffi::meshopt_encodeVertexBufferBound(vn, vs);
            enc[0] = vec![0; bound];
            let n = ffi::meshopt_encodeVertexBuffer(enc[0].as_mut_ptr(), bound, vertices.as_ptr().cast(), vn, vs);
            enc[0].truncate(n);
        }
        if inn > 0 && mask & 2 != 0 {
            let bound = ffi::meshopt_encodeIndexBufferBound(inn, vn.max(1));
            enc[1] = vec![0; bound];
            let n = ffi::meshopt_encodeIndexBuffer(enc[1].as_mut_ptr(), bound, indices.as_ptr(), inn);
            enc[1].truncate(n);
        }
        if mn > 0 && mask & 4 != 0 {
            let bound = ffi::meshopt_encodeIndexSequenceBound(mn, vn.max(1));
            enc[2] = vec![0; bound];
            let n = ffi::meshopt_encodeIndexSequence(enc[2].as_mut_ptr(), bound, meshlet.as_ptr(), mn);
            enc[2].truncate(n);
        }
    }
    if (vn > 0 && mask & 1 != 0 && enc[0].is_empty()) || (inn > 0 && mask & 2 != 0 && enc[1].is_empty()) || (mn > 0 && mask & 4 != 0 && enc[2].is_empty()) {
        return None;
    }
    if mask & 1 == 0 {
        enc[0] = vertices.to_vec();
    }
    if mask & 2 == 0 {
        enc[1] = blob[l.i.offset as usize..l.i.offset as usize + inn * 4].to_vec();
    }
    if mask & 4 == 0 {
        enc[2] = blob[l.m.offset as usize..l.m.offset as usize + mn * 4].to_vec();
    }
    let head = &blob[..l.v.offset as usize];
    let tail = &blob[l.tail..];
    let mut out = Vec::with_capacity(PREFIX + head.len() + enc.iter().map(Vec::len).sum::<usize>() + tail.len());
    for e in &enc {
        out.extend_from_slice(&(e.len() as u32).to_le_bytes());
    }
    out.extend_from_slice(&mask.to_le_bytes());
    out.extend_from_slice(head);
    for e in &enc {
        out.extend_from_slice(e);
    }
    out.extend_from_slice(tail);
    Some(out)
}

/// Rebuilds the flat blob from a [`mesh_pack`] stream. `out` is the whole
/// blob (its length comes from the index) and must be 4-byte aligned.
pub fn mesh_unpack(stream: &[u8], out: &mut [u8]) -> Result<()> {
    ensure!(stream.len() >= PREFIX + size_of::<MeshHeader>() && out.as_ptr() as usize % 4 == 0, "mesh stream cut short or output not aligned");
    let u = |at: usize| u32::from_le_bytes([stream[at], stream[at + 1], stream[at + 2], stream[at + 3]]) as usize;
    let lens = [u(0), u(4), u(8)];
    let mask = u(12);
    let l = layout(&stream[PREFIX..], out.len()).ok_or_else(|| anyhow::anyhow!("mesh stream header is not a mesh blob"))?;
    let head = l.v.offset as usize;
    let tail_len = out.len() - l.tail;
    ensure!(stream.len() == PREFIX + head + lens[0] + lens[1] + lens[2] + tail_len, "mesh stream length does not match its header");
    out[..head].copy_from_slice(&stream[PREFIX..PREFIX + head]);
    let mut at = PREFIX + head;
    let vs = size_of::<Vertex>();
    let parts = [(l.v, vs, l.i.offset as usize), (l.i, 4, l.m.offset as usize), (l.m, 4, l.tail)];
    for (k, (sec, size, next)) in parts.into_iter().enumerate() {
        let (from, n) = (sec.offset as usize, sec.count as usize);
        let src = &stream[at..at + lens[k]];
        at += lens[k];
        out[from + n * size..next].fill(0);
        if n == 0 {
            continue;
        }
        if mask & (1 << k) == 0 {
            ensure!(src.len() == n * size, "mesh stream section {k} has the wrong length");
            out[from..from + n * size].copy_from_slice(src);
            continue;
        }

        let dst = out[from..from + n * size].as_mut_ptr().cast();
        // SAFETY: `dst` has room for `n` elements of `size` bytes and is
        // 4-byte aligned (checked above; section offsets are multiples of 16).
        let rc = unsafe {
            match k {
                0 => ffi::meshopt_decodeVertexBuffer(dst, n, size, src.as_ptr(), src.len()),
                1 => ffi::meshopt_decodeIndexBuffer(dst, n, size, src.as_ptr(), src.len()),
                _ => ffi::meshopt_decodeIndexSequence(dst, n, size, src.as_ptr(), src.len()),
            }
        };
        ensure!(rc == 0, "meshopt decode of section {k} failed ({rc})");
    }
    out[l.tail..].copy_from_slice(&stream[at..]);
    Ok(())
}

/// A zeroed, 16-byte aligned buffer of `len` bytes (as `u128` words).
pub fn aligned(len: usize) -> Vec<u128> {
    vec![0u128; len.div_ceil(16)]
}

/// The blob in the form [`mesh_unpack`] returns it: triangle corners rotated
/// the way the index codec stores them. Blobs the filter does not take come
/// back unchanged.
pub fn canonical_mesh(blob: Vec<u8>) -> Vec<u8> {
    let Some(stream) = mesh_pack(&blob) else { return blob };
    let mut buf = aligned(blob.len());
    let out = &mut bytemuck::cast_slice_mut::<u128, u8>(&mut buf)[..blob.len()];
    match mesh_unpack(&stream, out) {
        Ok(()) => out.to_vec(),
        Err(_) => blob,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blob::{MeshView, ModelMeta, mesh_blob};
    use crate::mesh::{MeshInput, cook_mesh};

    /// A generated grid mesh survives every mask, and the canonical form is
    /// stable: packing it again gives the same blob back.
    #[test]
    fn mesh_filter_round_trip() {
        let n = 24usize;
        let p: Vec<[f32; 3]> = (0..n * n).map(|i| [(i % n) as f32, ((i * 7) % 5) as f32 * 0.1, (i / n) as f32]).collect();
        let nrm = vec![[0.0, 1.0, 0.0]; n * n];
        let uv: Vec<[f32; 2]> = (0..n * n).map(|i| [(i % n) as f32 / n as f32, (i / n) as f32 / n as f32]).collect();
        let mut idx = Vec::new();
        for z in 0..n - 1 {
            for x in 0..n - 1 {
                let a = (z * n + x) as u32;
                idx.extend([a + 1, a, a + n as u32, a + 1, a + n as u32, a + n as u32 + 1]);
            }
        }
        let mesh = cook_mesh(&[MeshInput { material: 0, part: 0, positions: &p, normals: &nrm, uvs: &uv, indices: &idx }]);
        let meta = ModelMeta { looks: vec![1], variants: vec![2], part_names: vec![3], visible: vec![vec![true]], materials: vec![vec!["/a/b.mat".into()]] };
        let canon = canonical_mesh(mesh_blob(&mesh, &meta));
        for mask in 0..8 {
            let stream = mesh_pack_with(&canon, mask).expect("layout");
            let mut buf = aligned(canon.len());
            let out = &mut bytemuck::cast_slice_mut::<u128, u8>(&mut buf)[..canon.len()];
            mesh_unpack(&stream, out).expect("unpack");
            assert!(out == &canon[..], "mask {mask} changed the blob");
            let view = MeshView::new(out).expect("view");
            assert_eq!(view.vertices().len(), mesh.vertices.len());
        }
        assert!(mesh_pack(&canon).expect("layout").len() < canon.len());
    }
}

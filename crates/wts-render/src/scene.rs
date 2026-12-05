//! Turns a built world scene into the renderer's flat GPU arrays, and its
//! materials into texture indices and flags.

use std::collections::HashMap;
use std::sync::Arc;

use wts_cook::{Cache, CookedTexture};
use wts_formats::material::{Material as Mat, MaterialClass};
use wts_formats::vfs::Vfs;
use wts_jobs::Jobs;
use wts_world::Scene;

use crate::gpu_types::{DrawItem, Instance, MAT_BLEND, MAT_CUTOUT, MAT_WATER, Material, NO_TEXTURE, split};

/// Everything the GPU reads, flattened.
#[derive(Default)]
pub struct Flat {
    pub vertices: Vec<u8>,
    pub indices: Vec<u32>,
    pub meshlets: Vec<u8>,
    pub meshlet_vertices: Vec<u32>,
    pub meshlet_triangles: Vec<u32>,
    pub draws: Vec<DrawItem>,
    pub instances: Vec<Instance>,
    pub materials: Vec<Material>,
    pub textures: Vec<Arc<CookedTexture>>,
    pub hidden_draws: usize,
    pub missing_textures: usize,
}

struct Resolved {
    class: MaterialClass,
    tint: [f32; 3],
    texture: Option<Arc<CookedTexture>>,
}

/// Loads every material and its base texture (cooked through the cache) on the jobs.
fn resolve(vfs: &Vfs, jobs: &Jobs, cache: &Cache, paths: &[String]) -> Vec<Resolved> {
    wts_trace::zone!("materials");
    jobs.map(paths, 1, &|p| match Mat::load(vfs, p.rsplit_once('#').map_or(p.as_str(), |(path, _)| path)) {
        Ok(m) => {
            // A `#rrggbb` suffix is a terrain colour (sRGB) multiplied into the material.
            let lin = |v: u32| ((v & 0xff) as f32 / 255.0).powf(2.2);
            let color = p.rsplit_once('#').and_then(|(_, hex)| u32::from_str_radix(hex, 16).ok()).map_or([1.0; 3], |c| [lin(c >> 16), lin(c >> 8), lin(c)]);
            let d = m.diffuse();
            let m_tint = [d[0] * color[0], d[1] * color[1], d[2] * color[2]];
            let texture = m.base_texture().and_then(|t| cache.texture(vfs, t));
            if std::env::var_os("WTS_MATDUMP").is_some() {
                let t = texture.as_ref().map(|t| format!("{}x{} {:?} srgb {}", t.width, t.height, t.format, t.srgb)).unwrap_or_else(|| "NONE".into());
                eprintln!("mat {p} | {} | {:?} | tex {:?} {t}", m.effect, m.diffuse(), m.base_texture());
            }
            Resolved { class: m.class(), tint: m_tint, texture }
        }
        Err(e) => {
            if std::env::var_os("WTS_VERBOSE").is_some() {
                eprintln!("material {p}: {e:#}");
            }
            // A material that will not load is hidden, not drawn magenta.
            Resolved { class: MaterialClass::Hidden, tint: [1.0, 1.0, 1.0], texture: None }
        }
    })
}

pub fn flatten(scene: &Scene, vfs: &Vfs, jobs: &Jobs, cache: &Cache) -> Flat {
    let resolved = resolve(vfs, jobs, cache, &scene.materials);
    wts_trace::zone!("flatten");
    let mut f = Flat::default();
    let mut tex_ids: HashMap<*const CookedTexture, u32> = HashMap::new();
    let mut hidden = vec![false; resolved.len()];
    for (i, r) in resolved.iter().enumerate() {
        let flags = match r.class {
            MaterialClass::AlphaTest => MAT_CUTOUT,
            MaterialClass::Blend => MAT_BLEND,
            MaterialClass::Water => MAT_WATER,
            MaterialClass::Hidden => {
                hidden[i] = true;
                0
            }
            MaterialClass::Opaque => 0,
        };
        let tex = match &r.texture {
            Some(t) => *tex_ids.entry(Arc::as_ptr(t)).or_insert_with(|| {
                f.textures.push(t.clone());
                f.textures.len() as u32 - 1
            }),
            None => {
                f.missing_textures += 1;
                NO_TEXTURE
            }
        };
        f.materials.push(Material { m: [tex, flags, 0, 0], tint: [r.tint[0], r.tint[1], r.tint[2], 1.0] });
    }
    // Meshes, one after another.
    struct Base {
        vertex: u32,
        index: u32,
        meshlet: u32,
        mv: u32,
        mt: u32,
    }
    let mut bases = Vec::with_capacity(scene.meshes.len());
    for m in &scene.meshes {
        bases.push(Base {
            vertex: (f.vertices.len() / 24) as u32,
            index: f.indices.len() as u32,
            meshlet: (f.meshlets.len() / 48) as u32,
            mv: f.meshlet_vertices.len() as u32,
            mt: f.meshlet_triangles.len() as u32,
        });
        f.vertices.extend_from_slice(bytemuck::cast_slice(&m.vertices));
        f.indices.extend_from_slice(&m.indices);
        f.meshlets.extend_from_slice(bytemuck::cast_slice(&m.meshlets));
        f.meshlet_vertices.extend_from_slice(&m.meshlet_vertices);
        f.meshlet_triangles.extend_from_slice(&m.meshlet_triangles);
    }
    for i in &scene.instances {
        let (hx, lx) = split(i.position[0]);
        let (hy, ly) = split(i.position[1]);
        let (hz, lz) = split(i.position[2]);
        let b = i.basis;
        let len = |c: [f32; 3]| (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt();
        let scale = len(b[0]).max(len(b[1])).max(len(b[2]));
        f.instances.push(Instance {
            hi: [hx, hy, hz, scale],
            lo: [lx, ly, lz, 0.0],
            c0: [b[0][0], b[0][1], b[0][2], 0.0],
            c1: [b[1][0], b[1][1], b[1][2], 0.0],
            c2: [b[2][0], b[2][1], b[2][2], 0.0],
        });
    }
    for d in &scene.draws {
        if hidden[d.material as usize] {
            f.hidden_draws += 1;
            continue;
        }
        let base = &bases[d.mesh as usize];
        let s = &scene.meshes[d.mesh as usize].submeshes[d.submesh as usize];
        let mut item = DrawItem {
            a: [d.instance, d.material, base.vertex + s.vertex_base, base.index],
            b: [base.meshlet, base.mv, base.mt, s.lod_count.max(1)],
            sphere: [s.center[0], s.center[1], s.center[2], s.radius],
            ..Default::default()
        };
        for (l, lod) in s.lods.iter().enumerate().take(4) {
            item.lods[l] = [lod.first_index, lod.index_count, lod.first_meshlet, lod.meshlet_count];
            item.lod_error[l] = lod.error;
        }
        f.draws.push(item);
    }
    f
}

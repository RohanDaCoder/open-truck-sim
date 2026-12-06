//! Turns a built world scene into the renderer's flat GPU arrays, and its
//! materials into texture indices and flags.

use std::collections::HashMap;
use std::sync::Arc;

use wts_cook::{Cache, CookedTexture};
use wts_formats::material::{Material as Mat, MaterialClass};
use wts_formats::vfs::Vfs;
use wts_jobs::Jobs;
use wts_world::Scene;

use glam::DVec3;
use wts_cook::CookedMesh;
use wts_stream::SectorId;

use crate::gpu_types::{DrawItem, FX_AMOD, FX_DIF, FX_GRASS, FX_LEAVES, FX_MULT, FX_MULT_IAMOD, FX_OCLU, FX_OVER_OPAC, FX_WEIGHT, Instance, MAT_BLEND, MAT_CUTOUT, MAT_GLOW, MAT_LIGHT, MAT_VEG, MAT_WATER, Material, NO_TEXTURE, split};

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
    /// Draws whose material is vegetation.
    pub vegetation_draws: usize,
}

struct Resolved {
    class: MaterialClass,
    tint: [f32; 3],
    texture: Option<Arc<CookedTexture>>,
    vegetation: bool,
    shading: Shading,
}

/// What a material needs beyond its base texture: the effect's formula, its
/// extra texture layers and its light attributes.
#[derive(Clone, Default)]
pub struct Shading {
    /// `FX_*`.
    pub kind: u32,
    /// Second and third layer (which slots depends on the kind, see [`effect_kind`]).
    pub layers: [Option<Arc<CookedTexture>>; 2],
    pub add_ambient: f32,
    pub specular: [f32; 3],
    pub shininess: f32,
}

/// The formula an effect name stands for and the texture slots of its second
/// and third layer. Names and slots: docs/materials.md section 4 (SCS Blender
/// Tools `eut2/*/__init__.py`, SCS modding wiki "Supported shaders").
pub fn effect_kind(effect: &str) -> (u32, [&'static str; 2]) {
    let e = effect;
    // `tg1`: the second layer's UV is generated from the world position, which
    // the shader does not do yet; such a material draws its base layer only.
    if e.contains(".tg1") {
        return (FX_DIF, ["", ""]);
    }
    if e.contains(".amod.") {
        (FX_AMOD, ["texture_over", "texture_mask"])
    } else if e.contains(".iamod.") {
        (FX_MULT_IAMOD, ["texture_mult", "texture_iamod"])
    } else if e.contains(".mult.dif") {
        (FX_MULT, ["texture_mult", ""])
    } else if e.contains(".weight.dif") {
        (FX_WEIGHT, ["texture_over", ""])
    } else if e.contains(".over.dif.opac") {
        (FX_OVER_OPAC, ["texture_over", ""])
    } else if e.contains(".oclu") {
        (FX_OCLU, ["texture_oclu", ""])
    } else if e.contains(".leaves") {
        (FX_LEAVES, ["texture_mask", ""])
    } else if e.contains(".grass") {
        (FX_GRASS, ["", ""])
    } else {
        (FX_DIF, ["", ""])
    }
}

fn shading(m: &Mat, load: &dyn Fn(&str) -> Option<Arc<CookedTexture>>) -> Shading {
    let (mut kind, slots) = effect_kind(&m.effect);
    let layers = slots.map(|s| if s.is_empty() { None } else { m.texture(s).and_then(load) });
    // A layered effect whose second layer will not load draws its base alone.
    if !slots[0].is_empty() && layers[0].is_none() && kind != FX_LEAVES {
        kind = FX_DIF;
    }
    let one = |k: &str, d: f32| m.attribute(k).and_then(|v| v.first().copied()).unwrap_or(d);
    // Only effects with a `spec` part, and leaves, have a highlight (docs/materials.md section 4).
    let has_spec = kind == FX_LEAVES || m.effect.split('.').any(|p| p == "spec");
    let specular = match m.attribute("specular") {
        Some(v) if has_spec && v.len() >= 3 => [v[0], v[1], v[2]],
        _ => [0.0; 3],
    };
    Shading { kind, layers, add_ambient: one("add_ambient", 0.0), specular, shininess: one("shininess", 1.0) }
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
            let vegetation = is_vegetation(&m.effect, m.base_texture());
            let shading = shading(&m, &|t| cache.texture(vfs, t));
            if std::env::var_os("WTS_MATDUMP").is_some() {
                eprintln!("    kind {} layers {:?} add_ambient {} specular {:?} shininess {}", shading.kind, shading.layers.iter().map(Option::is_some).collect::<Vec<_>>(), shading.add_ambient, shading.specular, shading.shininess);
            }
            Resolved { class: m.class(), tint: m_tint, texture, vegetation, shading }
        }
        Err(e) => {
            if std::env::var_os("WTS_VERBOSE").is_some() {
                eprintln!("material {p}: {e:#}");
            }
            // A material that will not load is hidden, not drawn magenta.
            Resolved { class: MaterialClass::Hidden, tint: [1.0, 1.0, 1.0], texture: None, vegetation: false, shading: Shading::default() }
        }
    })
}

/// One material as the renderer needs it.
#[derive(Default)]
pub struct MaterialDesc {
    /// `MAT_*` bits.
    pub flags: u32,
    pub tint: [f32; 3],
    pub texture: Option<Arc<CookedTexture>>,
    /// Draws with this material are left out.
    pub hidden: bool,
    /// Effect formula, extra layers and light attributes.
    pub shading: Shading,
}

/// Trees, bushes and grass: the `leaves` and `billboard` effects (named on the
/// SCS modding wiki), or a base texture kept under a `vegetation` folder (trunks).
fn is_vegetation(effect: &str, texture: Option<&str>) -> bool {
    effect.contains(".leaves") || effect.contains(".billboard") || texture.is_some_and(|t| t.contains("/vegetation/") && !t.contains("/decal/"))
}

fn describe(resolved: &[Resolved], paths: &[String]) -> Vec<MaterialDesc> {
    resolved
        .iter()
        .zip(paths)
        .map(|(r, path)| {
            let class = match r.class {
                MaterialClass::AlphaTest => MAT_CUTOUT,
                MaterialClass::Blend => MAT_BLEND,
                MaterialClass::Water => MAT_WATER,
                MaterialClass::Hidden | MaterialClass::Opaque => 0,
            };
            let _ = path;
            let veg = if r.vegetation { MAT_VEG } else { 0 };
            MaterialDesc { flags: class | veg, tint: r.tint, texture: r.texture.clone(), hidden: matches!(r.class, MaterialClass::Hidden), shading: r.shading.clone() }
        })
        .collect()
}

/// The whole scene with 64-bit world positions split into two floats per
/// instance. For the static scene of `Renderer::set_scene`.
pub fn flatten(scene: &Scene, vfs: &Vfs, jobs: &Jobs, cache: &Cache) -> Flat {
    let resolved = resolve(vfs, jobs, cache, &scene.materials);
    wts_trace::zone!("flatten");
    assemble(&scene.meshes, &scene.instances, &scene.draws, &describe(&resolved, &scene.materials), None)
}

/// One sector's scene for `Renderer::add_chunk`: instance positions are stored
/// relative to the sector origin (subtracted in 64-bit), so no absolute
/// 32-bit world position reaches the GPU.
pub fn flatten_chunk(scene: &Scene, sector: SectorId, vfs: &Vfs, jobs: &Jobs, cache: &Cache) -> Flat {
    let resolved = resolve(vfs, jobs, cache, &scene.materials);
    wts_trace::zone!("flatten chunk");
    assemble(&scene.meshes, &scene.instances, &scene.draws, &describe(&resolved, &scene.materials), Some(sector.origin()))
}

/// Flattens meshes, instances, draws and materials into GPU arrays. With an
/// `origin`, instance positions are stored as `position - origin` in 32-bit
/// (chunk content); without, as two 32-bit halves of the 64-bit position.
pub fn assemble(meshes: &[Arc<CookedMesh>], instances: &[wts_world::Instance], draws: &[wts_world::Draw], materials: &[MaterialDesc], origin: Option<DVec3>) -> Flat {
    let mut f = Flat::default();
    let mut tex_ids: HashMap<*const CookedTexture, u32> = HashMap::new();
    for m in materials {
        let mut id = |t: &Arc<CookedTexture>| {
            *tex_ids.entry(Arc::as_ptr(t)).or_insert_with(|| {
                f.textures.push(t.clone());
                f.textures.len() as u32 - 1
            })
        };
        let tex = m.texture.as_ref().map(&mut id);
        let layers = [0, 1].map(|l| m.shading.layers[l].as_ref().map(&mut id).unwrap_or(NO_TEXTURE));
        if tex.is_none() {
            f.missing_textures += 1;
        }
        let s = &m.shading;
        f.materials.push(Material {
            m: [tex.unwrap_or(NO_TEXTURE), m.flags, layers[0], layers[1]],
            tint: [m.tint[0], m.tint[1], m.tint[2], s.add_ambient],
            k: [s.kind, 0, 0, 0],
            spec: [s.specular[0], s.specular[1], s.specular[2], s.shininess.max(1.0)],
        });
    }
    // Meshes, one after another.
    struct Base {
        vertex: u32,
        index: u32,
        meshlet: u32,
        mv: u32,
        mt: u32,
        /// Vertices of the mesh when its extras follow them in the vertex array, else 0.
        extras: u32,
    }
    let mut bases = Vec::with_capacity(meshes.len());
    for m in meshes {
        bases.push(Base {
            vertex: (f.vertices.len() / 24) as u32,
            index: f.indices.len() as u32,
            meshlet: (f.meshlets.len() / 48) as u32,
            mv: f.meshlet_vertices.len() as u32,
            mt: f.meshlet_triangles.len() as u32,
            extras: if !m.vertices.is_empty() && m.extras.len() == m.vertices.len() { m.vertices.len() as u32 } else { 0 },
        });
        f.vertices.extend_from_slice(bytemuck::cast_slice(&m.vertices));
        // The extras (colour, UV sets 1 and 2) of vertex i sit `vertices.len()` elements after it.
        if m.extras.len() == m.vertices.len() {
            f.vertices.extend_from_slice(bytemuck::cast_slice(&m.extras));
        }
        f.indices.extend_from_slice(&m.indices);
        f.meshlets.extend_from_slice(bytemuck::cast_slice(&m.meshlets));
        f.meshlet_vertices.extend_from_slice(&m.meshlet_vertices);
        f.meshlet_triangles.extend_from_slice(&m.meshlet_triangles);
    }
    for i in instances {
        let b = i.basis;
        let len = |c: [f32; 3]| (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt();
        let scale = len(b[0]).max(len(b[1])).max(len(b[2]));
        let (hi, lo) = match origin {
            Some(o) => {
                let p = (DVec3::from_array(i.position) - o).as_vec3();
                ([p.x, p.y, p.z, scale], [0.0; 4])
            }
            None => {
                let (hx, lx) = split(i.position[0]);
                let (hy, ly) = split(i.position[1]);
                let (hz, lz) = split(i.position[2]);
                ([hx, hy, hz, scale], [lx, ly, lz, 0.0])
            }
        };
        f.instances.push(Instance { hi, lo, c0: [b[0][0], b[0][1], b[0][2], 0.0], c1: [b[1][0], b[1][1], b[1][2], 0.0], c2: [b[2][0], b[2][1], b[2][2], 0.0] });
    }
    for d in draws {
        let mat = &materials[d.material as usize];
        if mat.hidden {
            f.hidden_draws += 1;
            continue;
        }
        if mat.flags & MAT_VEG != 0 {
            f.vegetation_draws += 1;
        }
        let base = &bases[d.mesh as usize];
        let s = &meshes[d.mesh as usize].submeshes[d.submesh as usize];
        let mut item = DrawItem {
            a: [d.instance, d.material, base.vertex + s.vertex_base, base.index],
            b: [base.meshlet, base.mv, base.mt, s.lod_count.max(1) | base.extras << 3],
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

/// One material file as the renderer needs it, its texture named but not loaded.
/// For callers that load textures themselves (streamed chunks).
pub struct MaterialInfo {
    /// `MAT_*` bits.
    pub flags: u32,
    pub tint: [f32; 3],
    /// The base texture (`.tobj` path).
    pub texture: Option<String>,
    pub hidden: bool,
    /// `FX_LEAVES`, `FX_GRASS` or `FX_DIF`: the formulas that need no second UV
    /// set or vertex colour, which streamed meshes do not carry yet.
    pub kind: u32,
    /// The leaves mask (`texture_mask`, a `.tobj` path) of an `FX_LEAVES` material.
    pub mask: Option<String>,
    pub add_ambient: f32,
    pub specular: [f32; 3],
    pub shininess: f32,
}

/// Reads a material the way [`flatten`] does. `path` may carry a `#rrggbb`
/// suffix (a terrain colour multiplied into the material). A material that
/// will not load is hidden.
pub fn material_info(vfs: &Vfs, path: &str) -> MaterialInfo {
    let (file, hex) = path.rsplit_once('#').map_or((path, None), |(p, h)| (p, Some(h)));
    match Mat::load(vfs, file) {
        Ok(m) => material_info_of(&m, hex),
        Err(_) => MaterialInfo::hidden(),
    }
}

impl MaterialInfo {
    /// What a material that will not load becomes.
    pub fn hidden() -> Self {
        MaterialInfo { flags: 0, tint: [1.0; 3], texture: None, hidden: true, kind: FX_DIF, mask: None, add_ambient: 0.0, specular: [0.0; 3], shininess: 1.0 }
    }
}

/// [`material_info`] of a material already in hand (a streamed load takes it
/// from the cooked cache, not from the game archives). `hex` is the `rrggbb`
/// of the name's suffix, if it has one.
pub fn material_info_of(m: &Mat, hex: Option<&str>) -> MaterialInfo {
    let lin = |v: u32| ((v & 0xff) as f32 / 255.0).powf(2.2);
    let color = hex.and_then(|h| u32::from_str_radix(h, 16).ok()).map_or([1.0; 3], |c| [lin(c >> 16), lin(c >> 8), lin(c)]);
    let d = m.diffuse();
    let class = match m.class() {
        MaterialClass::AlphaTest => MAT_CUTOUT,
        MaterialClass::Blend => MAT_BLEND,
        MaterialClass::Water => MAT_WATER,
        MaterialClass::Hidden | MaterialClass::Opaque => 0,
    };
    let veg = if is_vegetation(&m.effect, m.base_texture()) { MAT_VEG } else { 0 };
    // Light attributes and the leaves formula, as `shading` gives them to `flatten`.
    let s = shading(m, &|_| None);
    let kind = if s.kind >= FX_LEAVES { s.kind } else { FX_DIF };
    let mask = if kind == FX_LEAVES { m.texture("texture_mask").map(str::to_string) } else { None };
    // Night light (docs/day-night.md): textures that shine by their alpha, and quads that
    // only add light. The second kind is hidden by day in the shader, not left out here.
    let e = m.effect.as_str();
    let light = (e.contains("light.tex") || e.contains("lightmap.night")) && m.base_texture().is_some();
    let glow = if e.contains(".lum") || e.starts_with("eut2.building") { MAT_GLOW } else { 0 };
    let class = if light { MAT_BLEND | MAT_LIGHT } else { class | glow };
    MaterialInfo {
        flags: class | veg,
        tint: [d[0] * color[0], d[1] * color[1], d[2] * color[2]],
        texture: m.base_texture().map(str::to_string),
        hidden: matches!(m.class(), MaterialClass::Hidden) && !light,
        kind,
        mask,
        add_ambient: s.add_ambient,
        specular: s.specular,
        shininess: s.shininess,
    }
}

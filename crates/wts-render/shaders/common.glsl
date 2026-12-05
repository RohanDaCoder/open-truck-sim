// Shared layout of the renderer's one descriptor set. Keep in step with
// src/gpu_types.rs (the Rust side of every struct here).
#extension GL_EXT_nonuniform_qualifier : require

struct DrawItem {
    uvec4 a;        // instance, material, vertex base, index base (global)
    uvec4 b;        // meshlet base, meshlet-vertex base, meshlet-triangle base, lod count
    vec4 sphere;    // bounds in model space: centre, radius
    uvec4 lods[4];  // first index, index count, first meshlet, meshlet count
    vec4 lod_error; // per LOD, model units
};

struct Instance {
    vec4 hi;        // position, high part; w: largest axis scale
    vec4 lo;        // position, low part (64-bit position = hi + lo); w: chunk slot + 1, or 0
                    // for a whole-scene instance. A chunk instance keeps its sector-local
                    // position in hi and the chunk's offset from the camera comes per frame.
    vec4 c0;        // basis columns (rotation times scale)
    vec4 c1;
    vec4 c2;
};

struct Material {
    uvec4 m;        // texture index (~0 = none), flags, -, -
    vec4 tint;
};

struct Meshlet {
    uvec4 m;        // vertex offset, triangle offset, counts (v | t << 8), -
    vec4 sphere;
    vec4 cone;
};

const uint MAT_CUTOUT = 1u;
const uint MAT_BLEND = 2u;
const uint MAT_WATER = 4u;
const uint MAT_VEG = 8u;
const uint MAX_CHUNKS = 1024u;

layout(set = 0, binding = 0, std140) uniform Frame {
    mat4 view_proj;     // camera-relative
    mat4 inv_view_proj;
    vec4 cam_hi;
    vec4 cam_lo;
    vec4 planes[5];     // camera-relative, inside when dot(n, p) + d >= 0
    vec4 sun;           // xyz towards the sun; w ambient
    vec4 fog;           // rgb haze; w density per metre
    vec4 horizon;
    vec4 zenith;
    vec4 params;        // x projection scale (px per unit at 1 m), y LOD pixel error, z draw count, w max draws
    uvec4 flags;        // x: 1 = mesh-shader commands, y: debug view, z: shadow cascades in use,
                        // w: bit k set = cascade k is redrawn this frame
    mat4 shadow_vp[4];  // camera-relative to shadow clip (xy -1..1, z reverse: 1 nearest the sun)
    vec4 shadow_info[4]; // x: 1 / cascade radius, y: texel size in metres
    vec4 sun_color;     // rgb sun radiance; w exposure
    vec4 sky_amb;       // rgb light from the sky on an up-facing surface
    vec4 ground_amb;    // rgb bounce light on a down-facing surface
    vec4 view;          // x object draw distance, y vegetation draw distance, z smallest radius drawn (px), w vegetation LOD scale
    vec4 veg;           // x tree shadow distance, y small-plant shadow distance, z small-plant radius, w soft-shadow distance
} F;

layout(set = 0, binding = 1, std430) readonly buffer Draws { DrawItem draws[]; };
layout(set = 0, binding = 2, std430) readonly buffer Instances { Instance inst[]; };
layout(set = 0, binding = 3, std430) readonly buffer Materials { Material mats[]; };
layout(set = 0, binding = 4, std430) readonly buffer Verts { float verts[]; };
layout(set = 0, binding = 5, std430) readonly buffer Meshlets { Meshlet meshlets[]; };
layout(set = 0, binding = 6, std430) readonly buffer MeshletVerts { uint mverts[]; };
layout(set = 0, binding = 7, std430) readonly buffer MeshletTris { uint mtris[]; };
layout(set = 0, binding = 8, std430) buffer Commands { uint cmds[]; };
layout(set = 0, binding = 9, std430) buffer Counts { uint counts[]; };
layout(set = 0, binding = 10) uniform sampler samp;
layout(set = 0, binding = 11) uniform sampler2DShadow shadow_map;
layout(set = 0, binding = 12, std430) readonly buffer Chunks { vec4 chunk_off[]; }; // xyz: chunk origin - camera; w: 1 when visible
layout(set = 0, binding = 13) uniform texture2D textures[];

layout(push_constant) uniform Push { uint bucket; } pc;

mat3 basis(Instance i) { return mat3(i.c0.xyz, i.c1.xyz, i.c2.xyz); }

// The instance origin relative to the camera. A chunk instance adds its sector-local
// position to the chunk offset the CPU computed in 64-bit this frame; a whole-scene
// instance subtracts the camera from two 32-bit halves each.
vec3 origin_rel(Instance i) {
    uint c = min(uint(i.lo.w), MAX_CHUNKS);
    if (c != 0u) return chunk_off[c - 1u].xyz + i.hi.xyz;
    return (i.hi.xyz - F.cam_hi.xyz) + (i.lo.xyz - F.cam_lo.xyz);
}

bool chunk_visible(Instance i) {
    uint c = min(uint(i.lo.w), MAX_CHUNKS);
    return c == 0u || chunk_off[c - 1u].w != 0.0;
}

bool sphere_visible(vec3 c, float r) {
    for (int p = 0; p < 5; ++p) {
        if (dot(F.planes[p].xyz, c) + F.planes[p].w < -r) return false;
    }
    return true;
}

// Buckets 0..2 are the camera passes; 3..6 are the sun-shadow cascades.
const uint SHADOW_BUCKET = 3u;
const uint CASCADES = 4u;
const float SHADOW_RES = 2048.0;

bool shadow_visible(uint k, vec3 c, float r) {
    float s = r * F.shadow_info[k].x;
    // Under about six texels across: its shadow would be a smudge, not worth a draw.
    if (s * SHADOW_RES < 6.0) return false;
    vec4 p = F.shadow_vp[k] * vec4(c, 1.0);
    return all(lessThanEqual(abs(p.xy), vec2(1.0 + s)));
}

bool view_visible(vec3 c, float r) {
    return pc.bucket < SHADOW_BUCKET ? sphere_visible(c, r) : shadow_visible(pc.bucket - SHADOW_BUCKET, c, r);
}

vec4 view_clip(vec3 rel) {
    if (pc.bucket < SHADOW_BUCKET) return F.view_proj * vec4(rel, 1.0);
    return F.shadow_vp[pc.bucket - SHADOW_BUCKET] * vec4(rel, 1.0);
}

// Scene-linear radiance to display-linear (the target is sRGB-encoded).
// ACES fit by Krzysztof Narkowicz (public domain).
vec3 tonemap(vec3 x) {
    x *= F.sun_color.w;
    return clamp((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14), 0.0, 1.0);
}

vec3 oct_decode(uint n) {
    vec2 e = unpackSnorm2x16(n);
    vec3 v = vec3(e, 1.0 - abs(e.x) - abs(e.y));
    if (v.z < 0.0) {
        vec2 s = mix(vec2(-1.0), vec2(1.0), greaterThanEqual(v.xy, vec2(0.0)));
        v.xy = (1.0 - abs(v.yx)) * s;
    }
    return normalize(v);
}

void fetch_vertex(uint i, out vec3 pos, out vec3 nrm, out vec2 uv) {
    uint o = i * 6u;
    pos = vec3(verts[o], verts[o + 1u], verts[o + 2u]);
    nrm = oct_decode(floatBitsToUint(verts[o + 3u]));
    uv = vec2(verts[o + 4u], verts[o + 5u]);
}

// ---- models bent along a curve in the vertex stage (--gpu-bend) ----------------
// A bent draw is every copy of one straight piece (a submesh) with one
// material in one recipe mesh. Its b.w keeps the LOD count in bits 0..2, the
// number of copies in 3..26 and the copies per mesh-shader group in 27..31.
// Each copy is one entry of a list in mverts, at b.y + uint(sphere.x):
// copy number k in bits 0..11, the curve's number within its mesh above;
// the list is sorted. Instances:
//   the draw's (a.x): hi = middle of its bounds (sector-local), 1; basis zero;
//           c0.w = how many instances before it the mesh's instance sits
//   the mesh's: hi = mesh centre (sector-local), 1; then two per curve:
//   curve 0: hi = start - mesh centre, copies along the curve;  c0 = end - start, kind;
//           c1 = start tangent, cover * copies;  c2 = end tangent, z_hi
//   curve 1: hi = div, scale, offset, -;  c0 = start offset, end offset
// The math is wts-world/src/bent.rs (BendParams::bend) in 32-bit, relative to
// the mesh centre; wts-world/src/bent_gpu.rs (bend_f32) is its Rust twin.
uint lod_count(DrawItem d) { return d.b.w & 7u; }
uint bent_copies(DrawItem d) { return (d.b.w >> 3u) & 0xFFFFFFu; }
uint bent_batch(DrawItem d) { return max(d.b.w >> 27u, 1u); }
// The instance of a bent draw's mesh, and entry `i` of its copy list.
uint bent_mesh(DrawItem d) { return d.a.x - uint(inst[d.a.x].c0.w); }
uint bent_entry(DrawItem d, uint i) { return mverts[d.b.y + uint(d.sphere.x) + i]; }

// Position (relative to the mesh centre) and normal of straight vertex `v`,
// normal `n`, in the copy of list entry `e` of the mesh at instance `mesh`.
void bend_vertex(uint mesh, uint e, vec3 v, vec3 n, out vec3 pos, out vec3 nrm) {
    Instance A = inst[mesh + 1u + 2u * (e >> 12u)];
    Instance B = inst[mesh + 2u + 2u * (e >> 12u)];
    float k = float(e & 0xFFFu);
    float copies = A.hi.w;
    float along = clamp((A.c2.w - v.z) / B.hi.x, 0.0, 1.0);
    // A GPU division may be an ulp short of 1; the end of a copy must be exactly the start of the next.
    if (along > 0.999999) along = 1.0;
    float t, x, y;
    vec3 nn = n;
    if (A.c0.w == 0.0) {
        t = min((k + along * A.c1.w) / copies, 1.0);
        x = v.x * B.hi.y + B.c0.x * (1.0 - t) + B.c0.z * t;
        y = v.y * B.hi.y + B.c0.y * (1.0 - t) + B.c0.w * t;
    } else {
        x = v.x + B.hi.z;
        if (A.c0.w == 2.0) {
            along = 1.0 - along;
            x = -x;
            nn.xz = -n.xz;
        }
        t = (k + along) / copies;
        y = v.y;
    }
    float t2 = t * t, t3 = t2 * t;
    vec3 p = A.hi.xyz + (3.0 * t2 - 2.0 * t3) * A.c0.xyz + (t3 - 2.0 * t2 + t) * A.c1.xyz + (t3 - t2) * A.c2.xyz;
    vec3 dv = (6.0 * t - 6.0 * t2) * A.c0.xyz + (3.0 * t2 - 4.0 * t + 1.0) * A.c1.xyz + (3.0 * t2 - 2.0 * t) * A.c2.xyz;
    float fl = length(dv.xz);
    vec2 flat2 = fl > 1e-12 ? dv.xz / fl : vec2(0.0, -1.0);
    vec3 right = vec3(-flat2.y, 0.0, flat2.x);
    float dl = length(dv);
    vec3 fwd = dl > 1e-12 ? dv / dl : vec3(0.0, 0.0, -1.0);
    vec3 up = cross(right, fwd);
    float ul = length(up);
    up = ul > 1e-12 ? up / ul : vec3(0.0, 1.0, 0.0);
    pos = p + right * x + up * y;
    nrm = right * nn.x + up * nn.y - fwd * nn.z;
}

// A sphere (relative to the mesh centre) around the copies from list entry
// `e0` to `e1` (same curve, e0 <= e1) of a straight meshlet with bounds
// `sphere`: the middle of their stretch of the curve, half the stretch at the
// curve's top speed, and the cross-section.
vec4 bent_bounds(uint mesh, uint e0, uint e1, vec4 sphere) {
    Instance A = inst[mesh + 1u + 2u * (e0 >> 12u)];
    Instance B = inst[mesh + 2u + 2u * (e0 >> 12u)];
    float copies = A.hi.w;
    float ta = float(e0 & 0xFFFu) / copies, tb = min(float((e1 & 0xFFFu) + 1u) / copies, 1.0);
    float t = 0.5 * (ta + tb);
    float t2 = t * t, t3 = t2 * t;
    vec3 p = A.hi.xyz + (3.0 * t2 - 2.0 * t3) * A.c0.xyz + (t3 - 2.0 * t2 + t) * A.c1.xyz + (t3 - t2) * A.c2.xyz;
    // The derivative is a quadratic Bezier of these three: none of it is faster.
    float top = max(length(A.c1.xyz), max(length(A.c2.xyz), length(3.0 * A.c0.xyz - A.c1.xyz - A.c2.xyz)));
    vec2 e = abs(sphere.xy) + sphere.w;
    if (A.c0.w == 0.0) {
        e = e * abs(B.hi.y) + max(abs(B.c0.xy), abs(B.c0.zw));
    } else {
        e.x += abs(B.hi.z);
    }
    return vec4(p, 0.5 * (tb - ta) * top * 1.001 + length(e) + 0.01);
}

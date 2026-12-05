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
    vec4 lo;        // position, low part (64-bit position = hi + lo)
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
    uvec4 flags;        // x: 1 = mesh-shader commands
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
layout(set = 0, binding = 11) uniform texture2D textures[];

layout(push_constant) uniform Push { uint bucket; } pc;

mat3 basis(Instance i) { return mat3(i.c0.xyz, i.c1.xyz, i.c2.xyz); }

// The instance origin relative to the camera, from two 32-bit halves each.
vec3 origin_rel(Instance i) { return (i.hi.xyz - F.cam_hi.xyz) + (i.lo.xyz - F.cam_lo.xyz); }

bool sphere_visible(vec3 c, float r) {
    for (int p = 0; p < 5; ++p) {
        if (dot(F.planes[p].xyz, c) + F.planes[p].w < -r) return false;
    }
    return true;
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

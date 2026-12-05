// Shared layout of the renderer's one descriptor set. Keep in step with
// src/gpu_types.rs (the Rust side of every struct here).
#extension GL_EXT_nonuniform_qualifier : require

struct DrawItem {
    uvec4 a;        // instance, material, vertex base, index base (global)
    uvec4 b;        // meshlet base, meshlet-vertex base, meshlet-triangle base, lod count (low 3 bits) | extras offset << 3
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
    uvec4 m;        // base texture (~0 = none), flags, second layer, third layer
    vec4 tint;      // diffuse colour; a: add_ambient
    uvec4 k;        // effect kind (FX_*), -, -, -
    vec4 spec;      // specular colour; a: shininess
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
// Effect kinds: keep in step with gpu_types.rs.
const uint FX_DIF = 0u, FX_AMOD = 1u, FX_MULT = 2u, FX_MULT_IAMOD = 3u, FX_WEIGHT = 4u, FX_OVER_OPAC = 5u, FX_OCLU = 6u, FX_LEAVES = 7u, FX_GRASS = 8u;
// Set on the material index a vertex stage hands on: the mesh has colour and UV sets 1 and 2.
const uint HAS_EXTRAS = 0x80000000u;

layout(set = 0, binding = 0, std140) uniform Frame {
    mat4 view_proj;     // camera-relative
    mat4 inv_view_proj;
    vec4 cam_hi;
    vec4 cam_lo;
    vec4 planes[5];     // camera-relative, inside when dot(n, p) + d >= 0
    vec4 sun;           // xyz towards the sun; w ambient
    vec4 fog;           // rgb fog colour away from the sun; w clear distance (m)
    vec4 horizon;       // rgb fog colour towards the sun; w halvings per metre
    vec4 zenith;        // x fog height offset (m), y halvings of fog density per metre up
    vec4 params;        // x projection scale (px per unit at 1 m), y LOD pixel error, z draw count, w max draws
    uvec4 flags;        // x: 1 = mesh-shader commands, y: debug view, z: shadow cascades in use,
                        // w: bit k set = cascade k is redrawn this frame
    mat4 shadow_vp[4];  // camera-relative to shadow clip (xy -1..1, z reverse: 1 nearest the sun)
    vec4 shadow_info[4]; // x: 1 / cascade radius, y: texel size in metres
    vec4 sun_color;     // rgb sun radiance; w exposure
    vec4 sky_amb;       // rgb flat ambient light
    vec4 ground_amb;    // unused (same as sky_amb)
    vec4 view;          // x object draw distance, y vegetation draw distance, z smallest radius drawn (px), w vegetation LOD scale
    vec4 veg;           // x tree shadow distance, y small-plant shadow distance, z small-plant radius, w soft-shadow distance
    vec4 band;          // measuring filter for culling: x min distance, y max distance (0 = off), z 1 plants only / 2 no plants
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

// Distance fog of the stock game's clear day (behaviour spec of the stock frame): none for
// the first F.fog.w metres, then the light let through halves every 1 / F.horizon.w
// metres, thinner with height above the camera. The fog colour leans from F.fog.rgb to
// F.horizon.rgb as the view turns to the sun. The sky dome shows the fog colour itself.
vec3 fog_color(vec3 dir) {
    float s = clamp(dot(dir, F.sun.xyz), 0.0, 1.0);
    return mix(F.fog.rgb, F.horizon.rgb, s * s);
}

vec3 apply_fog(vec3 col, vec3 rel) {
    float dist = length(rel);
    float thin = min(exp2(-F.zenith.y * (rel.y + F.zenith.x)), 1.0);
    float t = min(exp2(-F.horizon.w * max(dist - F.fog.w, 0.0) * thin), 1.0);
    return mix(fog_color(rel / max(dist, 1e-4)), col, t);
}

// Scene-linear radiance to display-linear (the target is sRGB-encoded): the stock game's
// tone curve, from our behaviour spec of its day frame. It works on the luminance of the
// exposed colour in log2 steps (toe, straight middle of slope 1.2376, shoulder reaching
// white at 11.52) and scales the colour by the result, so hue is kept.
vec3 tonemap(vec3 c) {
    c *= F.sun_color.w;
    float lum = dot(c, vec3(0.2126, 0.7152, 0.0722));
    if (lum <= 1e-8) return vec3(0.0);
    float x = log2(lum), y;
    if (x < -10.404) y = pow(max(x + 17.288, 0.0), 1.704) * exp2(-2.420) - 17.288;
    else if (x <= -1.512) y = 1.2376 * (x + 10.404) - 12.288;
    else y = -pow(max(3.526 - x, 0.0), 4.858) * exp2(-10.973);
    return clamp(c * (exp2(y) / lum), 0.0, 1.0);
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

// Colour (as stored, 0..1) and UV sets 1 and 2 of vertex `i`. `offset` is the
// draw's extras offset (DrawItem.b.w >> 3): the extras of a mesh follow its
// vertices in the same array, 6 words each. Zero means the mesh has none; the
// result is then colour 0.5 (times 2 = unchanged) and UV set 0 three times.
void fetch_extra(uint i, uint offset, vec2 uv0, out vec4 col, out vec4 uv12) {
    if (offset == 0u) {
        col = vec4(0.5);
        uv12 = vec4(uv0, uv0);
        return;
    }
    uint o = (i + offset) * 6u;
    col = unpackUnorm4x8(floatBitsToUint(verts[o]));
    uv12 = vec4(verts[o + 1u], verts[o + 2u], verts[o + 3u], verts[o + 4u]);
}

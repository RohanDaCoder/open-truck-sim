#version 460
#include "common.glsl"
// 0 opaque, 1 cut-out (alpha test), 2 blended (decals, glass), 3 cut-out after a
// depth pre-pass (the depth test is "equal", so nothing is discarded here).
layout(constant_id = 0) const uint PASS = 0u;

layout(location = 0) in vec3 i_rel;
layout(location = 1) in vec3 i_nrm;
layout(location = 2) in vec2 i_uv;
layout(location = 3) flat in uint i_mat;
layout(location = 0) out vec4 o_color;

// Fraction of sunlight reaching the point: first cascade that holds it, 3x3 PCF
// on hardware-filtered comparisons. The lookup is moved along the normal by a
// texel or so, which removes acne without a large depth bias.
float sun_shadow(vec3 rel, vec3 n, bool soft) {
    for (uint k = 0u; k < F.flags.z; ++k) {
        float texel = F.shadow_info[k].y;
        vec4 q = F.shadow_vp[k] * vec4(rel + n * texel * 1.5, 1.0);
        if (any(greaterThan(abs(q.xy), vec2(0.985)))) continue;
        vec2 uv = (q.xy * 0.5 + 0.5 + vec2(float(k & 1u), float(k >> 1u))) * 0.5;
        float ts = 0.5 / SHADOW_RES;
        float s = 0.0;
        if (soft) {
            // Four bilinear comparison taps three quarters of a texel out: close to
            // the 3x3 kernel's softness at under half its cost.
            vec2 o = vec2(0.75, -0.75) * ts;
            s = texture(shadow_map, vec3(uv + o.xx, q.z + 0.00002)) + texture(shadow_map, vec3(uv + o.xy, q.z + 0.00002))
              + texture(shadow_map, vec3(uv + o.yx, q.z + 0.00002)) + texture(shadow_map, vec3(uv + o.yy, q.z + 0.00002));
            s *= 0.25;
        } else {
            s = texture(shadow_map, vec3(uv, q.z + 0.00002));
        }
        // The last cascade in use fades out towards its edge, so shadows do not end on a line.
        if (k + 1u == F.flags.z) s = mix(s, 1.0, smoothstep(0.8, 0.985, max(abs(q.x), abs(q.y))));
        return s;
    }
    return 1.0;
}

void main() {
    Material M = mats[i_mat];
    vec4 c = vec4(1.0);
    if (M.m.x != 0xFFFFFFFFu) c = texture(sampler2D(textures[nonuniformEXT(M.m.x)], samp), i_uv);
    c.rgb *= M.tint.rgb;
    if (PASS == 1u && c.a < 0.5) discard;
    if (PASS == 2u && c.a < 0.02) discard;
    if ((M.m.y & MAT_WATER) != 0u) c = vec4(0.16, 0.24, 0.27, 1.0);
    vec3 n = normalize(i_nrm);
    // Two-sided: light the side that faces the camera. Not gl_FrontFacing, because
    // the generated road strips and the terrain wind opposite ways.
    if (dot(n, i_rel) > 0.0) n = -n;
    float d = dot(n, F.sun.xyz);
    // Leaves are thin: light passes through, so both sides take the sun.
    if (PASS == 1u || PASS == 3u) d = abs(d) * 0.8 + 0.2;
    // Far vegetation takes one filtered shadow tap instead of four.
    bool soft = (M.m.y & MAT_VEG) == 0u || dot(i_rel, i_rel) < F.veg.w * F.veg.w;
    float sh = d > 0.0 ? sun_shadow(i_rel, n, soft) : 0.0;
    vec3 amb = mix(F.ground_amb.rgb, F.sky_amb.rgb, n.y * 0.5 + 0.5);
    vec3 col = c.rgb * (F.sun_color.rgb * max(d, 0.0) * sh + amb);
    float f = 1.0 - exp(-length(i_rel) * F.fog.w);
    col = tonemap(mix(col, F.fog.rgb, f));
    // Debug views (env WTS_DEBUG): 1 = UV fract, 2 = unlit texture, 3 = material id hash,
    // 4 = sun shadow term, 5 = vertex normal, 6 = facing (green front, red back).
    if (F.flags.y == 1u) col = vec3(fract(i_uv), 0.0);
    if (F.flags.y == 2u) col = c.rgb;
    if (F.flags.y == 3u) col = vec3(float(i_mat % 7u) / 6.0, float(i_mat % 5u) / 4.0, float(i_mat % 3u) / 2.0);
    if (F.flags.y == 4u) col = vec3(sh);
    if (F.flags.y == 5u) col = normalize(i_nrm) * 0.5 + 0.5;
    if (F.flags.y == 6u) col = gl_FrontFacing ? vec3(0.0, 1.0, 0.0) : vec3(1.0, 0.0, 0.0);
    o_color = vec4(col, PASS == 2u ? c.a : 1.0);
}

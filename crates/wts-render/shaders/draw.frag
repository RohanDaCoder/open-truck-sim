#version 460
#include "common.glsl"
// 0 opaque, 1 cut-out (alpha test), 2 blended (decals, glass).
layout(constant_id = 0) const uint PASS = 0u;

layout(location = 0) in vec3 i_rel;
layout(location = 1) in vec3 i_nrm;
layout(location = 2) in vec2 i_uv;
layout(location = 3) flat in uint i_mat;
layout(location = 0) out vec4 o_color;

void main() {
    Material M = mats[i_mat];
    vec4 c = vec4(1.0);
    if (M.m.x != 0xFFFFFFFFu) c = texture(sampler2D(textures[nonuniformEXT(M.m.x)], samp), i_uv);
    c.rgb *= M.tint.rgb;
    if (PASS == 1u && c.a < 0.5) discard;
    if (PASS == 2u && c.a < 0.02) discard;
    if ((M.m.y & MAT_WATER) != 0u) c = vec4(0.16, 0.24, 0.27, 1.0);
    vec3 n = normalize(i_nrm);
    if (!gl_FrontFacing) n = -n;
    float d = dot(n, F.sun.xyz);
    if (PASS == 1u) d = abs(d) * 0.8 + 0.2;
    vec3 col = c.rgb * (max(d, 0.0) * 0.85 + F.sun.w);
    float f = 1.0 - exp(-length(i_rel) * F.fog.w);
    col = mix(col, F.fog.rgb, f);
    // Debug views (env WTS_DEBUG): 1 = UV fract, 2 = unlit texture, 3 = material id hash.
    if (F.flags.y == 1u) col = vec3(fract(i_uv), 0.0);
    if (F.flags.y == 2u) col = c.rgb;
    if (F.flags.y == 3u) col = vec3(float(i_mat % 7u) / 6.0, float(i_mat % 5u) / 4.0, float(i_mat % 3u) / 2.0);
    o_color = vec4(col, PASS == 2u ? c.a : 1.0);
}

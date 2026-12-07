#version 460
// Sun-shadow pass: depth only. Cut-out materials test their alpha.
#include "common.glsl"
layout(location = 2) in vec2 i_uv;
layout(location = 3) flat in uint i_mat;

void main() {
    Material M = mats[i_mat & ~HAS_EXTRAS];
    // What is printed on a sign board lies a few millimetres over the panel and casts no shadow.
    if (M.k.x == FX_SIGN || M.k.x == FX_MSDF) discard;
    if ((M.m.y & MAT_CUTOUT) != 0u && M.m.x != 0xFFFFFFFFu) {
        // Leaves test the mask texture's alpha in the shadow pass (behaviour spec of the stock game's
        // `leaves.shadow`); never the vertex alpha, which is the wind weight.
        uint t = M.k.x == FX_LEAVES && M.m.z != 0xFFFFFFFFu ? M.m.z : M.m.x;
        if (texture(sampler2D(textures[nonuniformEXT(t)], samp), i_uv).a < 0.05) discard;
    }
}

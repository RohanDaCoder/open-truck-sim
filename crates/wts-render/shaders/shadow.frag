#version 460
// Sun-shadow pass: depth only. Cut-out materials test their alpha.
#include "common.glsl"
layout(location = 2) in vec2 i_uv;
layout(location = 3) flat in uint i_mat;

void main() {
    Material M = mats[i_mat & ~HAS_EXTRAS];
    if ((M.m.y & MAT_CUTOUT) != 0u && M.m.x != 0xFFFFFFFFu) {
        if (texture(sampler2D(textures[nonuniformEXT(M.m.x)], samp), i_uv).a < 0.05) discard;
    }
}

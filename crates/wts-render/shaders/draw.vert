#version 460
// Classic path: indexed indirect draws, vertices pulled from the storage buffer.
#include "common.glsl"

layout(location = 0) out vec3 o_rel;
layout(location = 1) out vec3 o_nrm;
layout(location = 2) out vec2 o_uv;
layout(location = 3) flat out uint o_mat;

void main() {
    uint at = pc.bucket * uint(F.params.w) + uint(gl_DrawID);
    DrawItem d = draws[cmds[at * 6u + 5u]];
    Instance I = inst[d.a.x];
    vec3 pos, nrm;
    vec2 uv;
    fetch_vertex(uint(gl_VertexIndex), pos, nrm, uv);
    mat3 B = basis(I);
    o_rel = origin_rel(I) + B * pos;
    o_nrm = B * nrm;
    o_uv = uv;
    o_mat = d.a.y;
    gl_Position = F.view_proj * vec4(o_rel, 1.0);
}

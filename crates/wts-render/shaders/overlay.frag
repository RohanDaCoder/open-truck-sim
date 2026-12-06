#version 460
// 2D overlay (src/overlay.rs): vertex colour times the atlas texel. The font
// atlas is one channel, viewed as (1, 1, 1, coverage).

layout(set = 0, binding = 0) uniform sampler2D atlas;

layout(location = 0) in vec2 in_uv;
layout(location = 1) in vec4 in_color;

layout(location = 0) out vec4 out_color;

void main() {
    out_color = in_color * texture(atlas, in_uv);
}

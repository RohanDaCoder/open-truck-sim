#version 460
// The overlay's line set: a solid colour with the edge smoothed over one pixel.

layout(location = 0) in vec4 in_color;
layout(location = 1) in vec2 in_across;

layout(location = 0) out vec4 out_color;

void main() {
    float cover = clamp(in_across.y + 0.5 - abs(in_across.x), 0.0, 1.0);
    out_color = vec4(in_color.rgb, in_color.a * cover);
}

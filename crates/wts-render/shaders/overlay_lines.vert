#version 460
// The overlay's line set (src/overlay.rs, Overlay::lines): one instance per
// segment, six vertices made here. Ends are in metres; the push block places,
// turns and zooms them onto the window. The quad is half a pixel wider than
// the line on each side so the fragment shader can smooth the edge.

layout(push_constant) uniform Push {
    vec2 scale;   // 2 / window size
    vec2 origin;  // window pixel where `center` lands
    vec2 center;  // metres
    vec2 rot;     // cos, sin of the turn
    float zoom;   // pixels per metre
    float width_scale;
    float min_half_px;
    float grow_px;
    vec4 over;    // linear rgb, and how much it replaces the segment's colour
} pc;

layout(location = 0) in vec4 in_ends;       // a.xy, b.xy
layout(location = 1) in float in_half_width; // metres
layout(location = 2) in vec4 in_color;      // sRGB-encoded

layout(location = 0) out vec4 out_color;
layout(location = 1) out vec2 out_across; // distance from the centre line, half width; pixels

vec2 place(vec2 m) {
    vec2 d = (m - pc.center) * pc.zoom;
    return pc.origin + vec2(d.x * pc.rot.x - d.y * pc.rot.y, d.x * pc.rot.y + d.y * pc.rot.x);
}

void main() {
    const vec2 corner[6] = vec2[6](vec2(0, -1), vec2(1, -1), vec2(0, 1), vec2(0, 1), vec2(1, -1), vec2(1, 1));
    vec2 c = corner[gl_VertexIndex];
    vec2 a = place(in_ends.xy);
    vec2 b = place(in_ends.zw);
    vec2 along = b - a;
    float len = length(along);
    along = len > 1e-5 ? along / len : vec2(1.0, 0.0);
    vec2 normal = vec2(-along.y, along.x);
    float half_px = max(in_half_width * pc.width_scale * pc.zoom, pc.min_half_px) + pc.grow_px;
    // Ends reach past the joint so a bend has no notch.
    float cap = half_px * 0.6;
    vec2 p = mix(a - along * cap, b + along * cap, c.x) + normal * c.y * (half_px + 0.5);
    out_across = vec2(c.y * (half_px + 0.5), half_px);
    vec3 s = in_color.rgb;
    vec3 lin = mix(s / 12.92, pow((s + 0.055) / 1.055, vec3(2.4)), step(vec3(0.04045), s));
    out_color = vec4(mix(lin, pc.over.rgb, pc.over.a), in_color.a);
    gl_Position = vec4(p * pc.scale - 1.0, 0.0, 1.0);
}

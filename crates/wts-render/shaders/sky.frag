#version 460
#include "common.glsl"
layout(location = 0) in vec2 i_ndc;
layout(location = 0) out vec4 o_color;
void main() {
    // Reverse-Z: depth 1 is the near plane, so this point lies on the view ray.
    vec4 p = F.inv_view_proj * vec4(i_ndc, 1.0, 1.0);
    vec3 dir = normalize(p.xyz / p.w);
    float h = clamp(dir.y, 0.0, 1.0);
    vec3 sky = mix(F.horizon.rgb, F.zenith.rgb, pow(h, 0.6));
    float sun = pow(max(dot(dir, F.sun.xyz), 0.0), 600.0);
    o_color = vec4(sky + vec3(1.0, 0.95, 0.85) * sun, 1.0);
}

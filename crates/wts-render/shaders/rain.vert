#version 460
// Falling rain streaks in a tiled 3D volume around the camera.
// Each instance wraps modulo the box size in world coordinates so camera motion
// never drags drops along with it.
#include "common.glsl"

layout(location = 0) out vec2 o_uv;
layout(location = 1) flat out float o_alpha;

float hash11(float p) {
    p = fract(p * 0.1031);
    p *= p + 33.33;
    p *= p + p;
    return fract(p);
}

void main() {
    uint i = uint(gl_InstanceIndex);
    int k = int[6](0, 1, 2, 2, 1, 3)[gl_VertexIndex];
    vec2 c = vec2(float(k & 1), float(k >> 1));

    // Random position in a 44 m x 24 m x 44 m cell around the camera.
    vec3 box = vec3(44.0, 24.0, 44.0);
    vec3 seed = vec3(
        hash11(float(i) * 1.13 + 0.7),
        hash11(float(i) * 2.71 + 1.3),
        hash11(float(i) * 4.37 + 2.9)
    );
    vec3 vel = vec3(-0.9, -15.5, -0.3);
    vec3 cam = F.cam_hi.xyz + F.cam_lo.xyz;
    vec3 world_pos = seed * box + vel * F.weather2.x;
    vec3 rel = mod(world_pos - cam + box * 0.5, box) - box * 0.5;

    float dist = length(rel);
    float fade_near = smoothstep(2.0, 4.5, dist);
    float fade_far = 1.0 - smoothstep(15.0, 22.0, dist);
    o_alpha = F.weather.y * F.weather2.w * fade_near * fade_far * (0.45 + 0.55 * seed.y);

    // Streak aligned along fall velocity, widened perpendicular to the view ray.
    vec3 up_dir = normalize(-vel);
    vec3 view_dir = rel / max(dist, 0.01);
    vec3 raw_right = cross(up_dir, view_dir);
    float rl = length(raw_right);
    vec3 right_dir = rl > 1e-4 ? raw_right / rl : vec3(1.0, 0.0, 0.0);
    float half_w = 0.015;
    float half_h = 0.48;
    vec3 pos = rel + right_dir * ((c.x * 2.0 - 1.0) * half_w) + up_dir * ((c.y * 2.0 - 1.0) * half_h);

    gl_Position = F.view_proj * vec4(pos, 1.0);
    o_uv = c;
}

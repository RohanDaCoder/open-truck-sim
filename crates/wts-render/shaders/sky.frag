#version 460
// Sky: drawn after the opaque passes at the far plane, so it shades only the
// pixels nothing covered. Fog colour, sun disc and glow, and one cloud layer
// from value noise on a flat sheet.
#include "common.glsl"
layout(location = 0) in vec2 i_ndc;
layout(location = 0) out vec4 o_color;

float hash(vec2 p) {
    p = fract(p * vec2(0.1031, 0.1030));
    p += dot(p, p.yx + 33.33);
    return fract((p.x + p.y) * p.x);
}

float noise(vec2 p) {
    vec2 i = floor(p), f = fract(p);
    f = f * f * (3.0 - 2.0 * f);
    return mix(mix(hash(i), hash(i + vec2(1, 0)), f.x), mix(hash(i + vec2(0, 1)), hash(i + vec2(1, 1)), f.x), f.y);
}

float fbm(vec2 p) {
    float a = 0.5, s = 0.0;
    for (int i = 0; i < 4; ++i) {
        s += a * noise(p);
        p = p * 2.03 + vec2(17.0, 5.0);
        a *= 0.5;
    }
    return s;
}

void main() {
    // Reverse-Z: depth 1 is the near plane, so this point lies on the view ray.
    vec4 p = F.inv_view_proj * vec4(i_ndc, 1.0, 1.0);
    vec3 dir = normalize(p.xyz / p.w);
    // The stock dome shows the fog colour (common.glsl); clouds and the sun disc are ours.
    vec3 sky = fog_color(dir);
    // With a clock: the game's night sky colour towards the zenith, and stars. Both stand in
    // for the game's sky and star textures (docs/day-night.md).
    sky += F.sky_top.rgb * smoothstep(0.0, 0.6, dir.y);
    if (F.sun_disc.w > 0.0 && dir.y > 0.0) {
        vec3 g = dir * 190.0, cell = floor(g);
        float h = hash(cell.xy + cell.z * 37.0);
        float dot_ = 1.0 - smoothstep(0.0, 0.3, length(fract(g) - 0.5));
        sky += vec3(F.sun_disc.w) * dot_ * smoothstep(0.985, 1.0, h) * (0.3 + 0.7 * hash(cell.zy)) * smoothstep(0.0, 0.15, dir.y);
    }
    float sd = max(dot(dir, F.sun_disc.xyz), 0.0);
    sky += F.disc_color.rgb * (pow(sd, 2000.0) * 8.0 + pow(sd, 24.0) * 0.06);
    if (dir.y > 0.01) {
        // A sheet 2 km up; the world position keeps clouds fixed as the camera moves.
        vec2 at = (F.cam_hi.xz + F.cam_lo.xz + dir.xz * (2000.0 / dir.y)) * 0.00022;
        float v = fbm(at);
        float cover = smoothstep(0.50, 0.66, v);
        // Thick middles are brighter than thin edges; one noise lookup serves both.
        float lit = 0.7 + 0.3 * smoothstep(0.55, 0.80, v);
        vec3 cloud = (F.sun_color.rgb * 0.55 + F.ground_amb.rgb * 0.7) * lit;
        sky = mix(sky, cloud, cover * smoothstep(0.01, 0.12, dir.y));
    }
    o_color = vec4(tonemap(sky), 1.0);
}

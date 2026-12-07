// Base family of draw.frag: texture lookups and the sun shadow, used by every other family.
// Included by draw.frag only (after its inputs); not a shader on its own.
vec4 tex(uint id, vec2 uv) { return texture(sampler2D(textures[nonuniformEXT(id)], samp), uv); }
vec4 tex_or_white(uint id, vec2 uv) { return id != 0xFFFFFFFFu ? tex(id, uv) : vec4(1.0); }

// Fraction of sunlight reaching the point: first cascade that holds it, 3x3 PCF
// on hardware-filtered comparisons. The lookup is moved along the normal by a
// texel or so, which removes acne without a large depth bias.
float sun_shadow(vec3 rel, vec3 n, bool soft) {
    for (uint k = 0u; k < F.flags.z; ++k) {
        float texel = F.shadow_info[k].y;
        vec4 q = F.shadow_vp[k] * vec4(rel + n * texel * 1.5, 1.0);
        if (any(greaterThan(abs(q.xy), vec2(0.985)))) continue;
        vec2 uv = (q.xy * 0.5 + 0.5 + vec2(float(k & 1u), float(k >> 1u))) * 0.5;
        float ts = 0.5 / SHADOW_RES;
        float s = 0.0;
        if (soft) {
            // Four bilinear comparison taps three quarters of a texel out: close to
            // the 3x3 kernel's softness at under half its cost.
            vec2 o = vec2(0.75, -0.75) * ts;
            s = texture(shadow_map, vec3(uv + o.xx, q.z + 0.00002)) + texture(shadow_map, vec3(uv + o.xy, q.z + 0.00002))
              + texture(shadow_map, vec3(uv + o.yx, q.z + 0.00002)) + texture(shadow_map, vec3(uv + o.yy, q.z + 0.00002));
            s *= 0.25;
        } else {
            s = texture(shadow_map, vec3(uv, q.z + 0.00002));
        }
        // The last cascade in use fades out towards its edge, so shadows do not end on a line.
        if (k + 1u == F.flags.z) s = mix(s, 1.0, smoothstep(0.8, 0.985, max(abs(q.x), abs(q.y))));
        return s;
    }
    return 1.0;
}

// The `mult` blend flavor (docs/materials.md section 5, from SCS Blender Tools flavors/blend_mult.py):
// the layer's colour multiplies what is behind it; unlit, where its alpha is 0 it changes nothing.
// The blended pass has one blend state (source over), so the product is written as a source-over
// pair: cover = 1 - the smallest channel, colour = what is left of the factor above that. That is
// the exact product for a grey factor or a white surface behind, and close on the pale panels
// these layers lie on; on a dark surface a coloured factor comes out a little too bright.
vec4 mult_blend(vec4 c) {
    vec3 s = mix(vec3(1.0), clamp(c.rgb, 0.0, 1.0), c.a);
    float lo = min(s.r, min(s.g, s.b));
    float a = 1.0 - lo;
    return vec4((s - lo) / max(a, 0.001), a);
}

// Display-linear colour (what the mirror sheet holds) back to scene-linear radiance: the inverse
// of `tonemap` in common.glsl, segment by segment, then the climate's colour saturation undone
// and the exposure divided out.
vec3 untonemap(vec3 d) {
    float shown = dot(d, vec3(0.2126, 0.7152, 0.0722));
    if (shown <= 1e-6) return vec3(0.0);
    float y = log2(min(shown, 0.999)), x;
    if (y < -12.288) x = pow(max(y + 17.288, 0.0) * exp2(2.420), 1.0 / 1.704) - 17.288;
    else if (y <= -1.283) x = (y + 12.288) / 1.2376 - 10.404;
    else x = 3.526 - pow(-y * exp2(10.973), 1.0 / 4.858);
    vec3 c = max(vec3(shown) + (d - vec3(shown)) / max(F.sky_amb.w, 0.05), 0.0);
    return c * (exp2(x) / shown) / max(F.sun_color.w, 1e-4);
}

// The live vehicle reflection cube towards `d` (scene-linear): six faces in a row at the bottom
// of the mirror sheet, drawn a face or two a frame by src/mirrors.rs (`CUBE_FACES` there is the
// same table: +X, -X, +Y, -Y, +Z, -Z; up is +Y but -Z for +Y and +Z for -Y; right = forward x up).
// Only for the camera's own passes: a cube or mirror view must not read the sheet it draws into.
vec3 cube_color(vec3 d) {
    vec3 a = abs(d);
    uint face;
    vec3 fw, up = vec3(0.0, 1.0, 0.0);
    if (a.x >= a.y && a.x >= a.z) {
        face = d.x > 0.0 ? 0u : 1u;
        fw = vec3(d.x > 0.0 ? 1.0 : -1.0, 0.0, 0.0);
    } else if (a.y >= a.z) {
        face = d.y > 0.0 ? 2u : 3u;
        fw = vec3(0.0, d.y > 0.0 ? 1.0 : -1.0, 0.0);
        up = vec3(0.0, 0.0, d.y > 0.0 ? -1.0 : 1.0);
    } else {
        face = d.z > 0.0 ? 4u : 5u;
        fw = vec3(0.0, 0.0, d.z > 0.0 ? 1.0 : -1.0);
    }
    vec2 p = vec2(dot(d, cross(fw, up)), dot(d, up)) / dot(d, fw);
    vec2 size = vec2(textureSize(sampler2D(textures[nonuniformEXT(F.mirror_n.y)], samp), 0));
    float top = F.mirror_view.z, f = float(face);
    vec2 uv = vec2((f + p.x * 0.5 + 0.5) / 6.0, top + (0.5 - p.y * 0.5) * (1.0 - top));
    vec2 lo = vec2(f / 6.0, top) + 0.5 / size, hi = vec2((f + 1.0) / 6.0, 1.0) - 0.5 / size;
    return untonemap(textureLod(sampler2D(textures[nonuniformEXT(F.mirror_n.y)], samp), clamp(uv, lo, hi), 0.0).rgb);
}

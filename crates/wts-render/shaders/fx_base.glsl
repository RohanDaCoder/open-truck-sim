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

// The live vehicle cube (src/cube.rs) along the mirrored view ray `rd` of a point `d` metres from
// the eye. Behaviour spec of the stock game: the ray's height is stretched with distance,
// 1 + 20 x sat((d^2 - 1) / 90000) (1.2 at 30 m, 21 from 300 m), so far surfaces mirror almost
// straight up or down; the mip level is the hardware's own pick from the screen derivatives.
vec3 cube_env(vec3 rd, float d) {
    rd.y *= 1.0 + 20.0 * clamp((d * d - 1.0) / 90000.0, 0.0, 1.0);
    return texture(samplerCube(env_cube, samp), rd).rgb;
}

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

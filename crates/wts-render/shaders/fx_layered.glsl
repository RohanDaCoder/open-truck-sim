// Layered family of draw.frag: effects that lay a second texture over the base by a weight
// (`amod`, `dif.weight.dif`, `dif.spec.over.dif.opac`). Formulas: docs/materials.md section 4, from
// SCS Blender Tools (GPL-2.0-or-later) eut2/dif_weight_dif/__init__.py and
// eut2/dif_spec_over_dif_opac/__init__.py; `amod` has no public graph and follows our behaviour
// spec of the stock frame (layer by mask times vertex alpha). Included by draw.frag only.

// `c` is the tinted base, `va` the vertex alpha.
vec4 amod_layer(Material M, vec4 base, vec4 c, float va) {
    // Vertex alpha above 0.5 multiplies the over layer onto the base, below 0.5
    // replaces the base with it, exactly 0.5 shows the base alone.
    float s = 2.0 * va - 1.0;
    float w = tex_or_white(M.m.w, i_uv12.xy).r * abs(s);
    vec4 over = tex(M.m.z, i_uv12.xy);
    if (s > 0.0) over *= base;
    c = mix(c, over, w);
    return c;
}

vec3 weight_layer(Material M, vec4 base, float va) {
    return M.tint.rgb * mix(base.rgb, tex(M.m.z, i_uv12.xy).rgb, clamp(2.0 * va, 0.0, 1.0));
}

vec3 over_opac_layer(Material M, vec4 base) {
    vec4 over = tex(M.m.z, i_uv12.xy);
    return M.tint.rgb * mix(base.rgb, over.rgb, over.a);
}

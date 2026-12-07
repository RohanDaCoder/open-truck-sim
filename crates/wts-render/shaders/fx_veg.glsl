// Vegetation family of draw.frag: the distance fade of plants and the lighting of leaf cards.
// Included by draw.frag only.

// Metres a sun-grazing leaf card's shadow lookup is lifted towards the sun (a look choice,
// not measured from the stock frame).
const float LEAF_LIFT = 4.0;

// and our behaviour spec of the stock frame). Plants fade out over the last fifth of
// their draw distance through a screen dither; the stock dither changes every frame
// and is smoothed by its temporal pass, ours is fixed.
void veg_fade(uint kind) {
    float d = length(i_rel);
    // eut2.leaves cards (trees, hi and sprite): fully drawn to 240 m, dithered out by 300 m, gone beyond
    // (game_data leaves_lod_start/end class 0; specs/yard-rows-14-17.md 8.4). Other plants keep the fifth.
    float fade = kind == FX_LEAVES ? clamp((300.0 - d) / 60.0, 0.0, 1.0) : clamp(5.0 - 5.0 * d / F.view.y, 0.0, 1.0);
    // Interleaved gradient noise (Jorge Jimenez, 2014).
    if (fade <= fract(52.9829189 * fract(dot(gl_FragCoord.xy, vec2(0.06711056, 0.00583715))))) discard;
}

void leaves_shading(Material M, vec3 L, float dist, inout vec3 n, inout vec3 spec_c, inout float add_amb, inout float graze) {
    // Leaves (behaviour spec of the stock frame): mask green weights the highlight,
    // mask red adds ambient, and near leaves are lit as if they faced up or the sun.
    vec4 mask = tex_or_white(M.m.z, i_uv);
    if (M.m.z == 0xFFFFFFFFu) mask = vec4(0.0, 1.0, 0.0, 1.0);
    spec_c = M.spec.rgb * mask.g;
    // effects/leaves.md 5: add ambient = mask.r != 0 ? 2 mask.r : the material additional_ambient (kept in add_amb).
    if (mask.r != 0.0) add_amb = 2.0 * mask.r;
    // A leaf card that lies almost along the sun's rays cannot be resolved by the shadow
    // map: every point on a line along the rays reads the same texel, so the leaves just
    // above it draw long streaks down the card. Such a card takes its shadow from a point
    // lifted towards the sun past its own twig instead (LEAF_LIFT).
    // The card's own plane comes from screen derivatives: tree vertex normals are
    // rounded over the crown and say nothing about how the card lies.
    graze = smoothstep(0.25, 0.7, abs(dot(normalize(cross(dFdx(i_rel), dFdy(i_rel))), L)));
    float k = pow(0.5 + 0.5 * dot(n, L), 4.0);
    vec3 Fv = normalize(mix(vec3(0.0, 1.0, 0.0), L, k));
    float w = mask.r != 0.0 ? 1.0 - 0.75 * (1.0 - clamp((dist - 50.0) / 400.0, 0.0, 1.0)) : 1.0;
    n = normalize(Fv + w * (n - Fv));
}

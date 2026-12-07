#version 460
#include "common.glsl"
// 0 opaque, 1 cut-out (alpha test), 2 blended (decals, glass), 3 cut-out after a
// depth pre-pass (the depth test is "equal", so nothing is discarded here), 4 that
// pre-pass itself (the cut-out discard rule, then nothing).
layout(constant_id = 0) const uint PASS = 0u;
#ifdef WTS_EARLY
// The opaque pass has no discard (see main), so depth is tested and written before shading.
layout(early_fragment_tests) in;
#endif

// Relative to the main camera, and to the eye of the view being drawn (the camera, or a mirror's).
layout(location = 0) in vec3 i_cam;
vec3 i_rel;
layout(location = 1) in vec3 i_nrm;
layout(location = 2) in vec2 i_uv;
layout(location = 3) flat in uint i_mat;
layout(location = 4) in vec4 i_col;
layout(location = 5) in vec4 i_uv12;
layout(location = 0) out vec4 o_color;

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

// Metres a sun-grazing leaf card's shadow lookup is lifted towards the sun (a look choice,
// not measured from the stock frame).
const float LEAF_LIFT = 4.0;

// Radiance of a texture that shines at night, per unit of texture colour (fitted, see main).
const float GLOW_LUM = 0.6;
const float GLOW_LIGHT = 1.0;
const float LIGHT_COVER = 16.0;
// Dashboard backlight: display brightness of a full-white backlit texel, before the tone curve (fitted).
const float GLOW_CAB = 1.0;
// The same per unit of the material's `luminance_night` (fitted: the W900's gauges carry 10).
const float GLOW_CAB_LUM = 0.35;
// How much brighter than the ground under it a lamp head shines (fitted; the flare is drawn over it).
const float LAMP_HEAD = 8.0;
// Share of a street lamp's light that fills the cab from the seat (fitted, see the map lights loop).
const float CAB_FILL = 0.3;

vec4 tex(uint id, vec2 uv) { return texture(sampler2D(textures[nonuniformEXT(id)], samp), uv); }
vec4 tex_or_white(uint id, vec2 uv) { return id != 0xFFFFFFFFu ? tex(id, uv) : vec4(1.0); }

// Colour and alpha of the surface before lighting: the effect's texture layers,
// the material's diffuse colour and the vertex colour times 2.
// Formulas: docs/materials.md section 4, from SCS Blender Tools (GPL-2.0-or-later)
// eut2/dif/__init__.py, eut2/dif_spec_mult_dif_spec/__init__.py,
// eut2/dif_spec_mult_dif_spec_iamod_dif_spec/__init__.py, eut2/dif_weight_dif/__init__.py,
// eut2/dif_spec_over_dif_opac/__init__.py, eut2/dif_spec_oclu/__init__.py and
// eut2/std_node_groups/vcolor_input_ng.py; `amod` has no public graph and follows
// our behaviour spec of the stock frame (layer by mask times vertex alpha).
vec4 surface(Material M, bool extras, out float base_a, out vec3 vc2, out float env_strength) {
    vec4 base = tex_or_white(M.m.x, i_uv);
    vc2 = extras ? 2.0 * i_col.rgb : vec3(1.0);
    env_strength = 1.0;
    float va = extras ? i_col.a : 0.5;
    // A mesh with no second UV set or colour draws the base layer of any effect.
    uint kind = extras || M.k.x >= FX_LEAVES ? M.k.x : FX_DIF;
    vec4 c = base;
    base_a = base.a;
    c.rgb *= M.tint.rgb;
    if (kind == FX_AMOD) {
        // Vertex alpha above 0.5 multiplies the over layer onto the base, below 0.5
        // replaces the base with it, exactly 0.5 shows the base alone.
        float s = 2.0 * va - 1.0;
        float w = tex_or_white(M.m.w, i_uv12.xy).r * abs(s);
        vec4 over = tex(M.m.z, i_uv12.xy);
        if (s > 0.0) over *= base;
        c = mix(c, over, w);
    } else if (kind == FX_MULT) {
        c *= tex(M.m.z, i_uv12.xy);
    } else if (kind == FX_MULT_IAMOD) {
        c *= tex(M.m.z, i_uv12.xy) * mix(tex_or_white(M.m.w, i_uv12.zw), vec4(1.0), clamp(2.0 * va, 0.0, 1.0));
    } else if (kind == FX_WEIGHT) {
        c.rgb = M.tint.rgb * mix(base.rgb, tex(M.m.z, i_uv12.xy).rgb, clamp(2.0 * va, 0.0, 1.0));
    } else if (kind == FX_OVER_OPAC) {
        vec4 over = tex(M.m.z, i_uv12.xy);
        c.rgb = M.tint.rgb * mix(base.rgb, over.rgb, over.a);
    } else if (kind == FX_OCLU) {
        // The occlusion also scales the reflection (docs/materials.md section 4.17).
        env_strength = tex(M.m.z, i_uv12.xy).r;
        c.rgb *= env_strength;
    } else if (kind == FX_MSDF) {
        // Sign text: the font page is a multi-channel signed distance field (the effect is
        // named `ui.font.msdf`). Coverage is the median channel against one half, scaled by
        // how many screen pixels the field's range spans (Chlumsky, "Shape Decomposition for
        // Multi-channel Distance Fields", 2015). The colour is the text colour alone.
        float sd = max(min(base.r, base.g), min(max(base.r, base.g), base.b));
        vec2 texels = vec2(textureSize(sampler2D(textures[nonuniformEXT(M.m.x)], samp), 0));
        float px = max(0.5 * dot(M.spec.a / texels, 1.0 / max(fwidth(i_uv), vec2(1e-6))), 1.0);
        // The cut is MSDF_CUT, not one half: stock strokes are about 1.3 times as wide as the
        // half contour of the same page (docs/signs.md, "Letter weight"; fitted to a stock picture).
        c = vec4(M.tint.rgb, clamp((sd - MSDF_CUT) * px + 0.5, 0.0, 1.0));
        base_a = 0.0;
        return c;
    } else if (kind == FX_SIGN) {
        // Sign images and frames: texture times colour, alpha as stored.
        base_a = 0.0;
        return c;
    } else if (kind == FX_GLASS) {
        // Glass has no base colour: diffuse times tint (docs/materials.md section 4.18).
        c.rgb = M.tint.rgb * unpackUnorm4x8(M.k.w).rgb;
    }
    // Plants keep wind sway weights in green, blue and alpha (behaviour spec of the stock
    // frame); only red is baked shade.
    c.rgb *= kind == FX_LEAVES || kind == FX_GRASS ? vec3(vc2.r) : vc2;
    // Alpha is base alpha times vertex alpha times 2 where the effect uses alpha at all.
    if (kind == FX_DIF) c.a = base.a * clamp(2.0 * va, 0.0, 1.0);
    return c;
}

void main() {
    bool extras = (i_mat & HAS_EXTRAS) != 0u;
    uint mat = i_mat & ~HAS_EXTRAS;
    Material M = mats[mat];
    i_rel = i_cam - view_eye();
    if ((M.m.y & MAT_MIRROR) != 0u) {
        o_color = vec4(mirror_color(M.k.y & 1u, i_uv, i_cam), 1.0);
        return;
    }
    float base_a;
    vec3 vc2;
    float env_strength;
    vec4 c = surface(M, extras, base_a, vc2, env_strength);
    // Cut-outs keep every pixel with alpha of 0.05 or more (docs/materials.md section 4.1
    // and our behaviour spec of the stock frame). Plants fade out over the last fifth of
    // their draw distance through a screen dither; the stock dither changes every frame
    // and is smoothed by its temporal pass, ours is fixed.
    if (PASS == 1u || PASS == 4u) {
        // Sign images are cut at half alpha: their soft edges would otherwise draw as a dark rim.
        if (c.a < (M.k.x == FX_SIGN ? 0.5 : 0.05)) discard;
        if ((M.m.y & MAT_VEG) != 0u) {
            float fade = clamp(5.0 - 5.0 * length(i_rel) / F.view.y, 0.0, 1.0);
            // Interleaved gradient noise (Jorge Jimenez, 2014).
            if (fade <= fract(52.9829189 * fract(dot(gl_FragCoord.xy, vec2(0.06711056, 0.00583715))))) discard;
        }
    }
    // Board sheets (text, images, frames) face the reader only; from behind the panel shows.
    if ((M.k.x == FX_SIGN || M.k.x == FX_MSDF) && dot(i_nrm, i_rel) > 0.0) discard;
    // Glass keeps every pixel: its base alpha is a specular map, not coverage.
    // Vehicle glass is one-sided (SCS Blender Tools eut2/glass/__init__.py turns back-face culling
    // on): a pane has an outer and an inner sheet, and each is seen from its own side only.
#ifdef WTS_OLD
    if (M.k.x == FX_GLASS && (M.k.y & ENV_VEHICLE) != 0u && dot(i_nrm, i_rel) > 0.0) discard;
#else
    // Glass is never in the opaque pass (its class is blended, or cut-out), and night-light quads
    // are always blended (scene.rs), so the opaque variant holds no discard and keeps early depth.
    if (PASS != 0u && M.k.x == FX_GLASS && (M.k.y & ENV_VEHICLE) != 0u && dot(i_nrm, i_rel) > 0.0) discard;
#endif
    // The depth pre-pass ends here: it needs the cut-out, board and glass rules above and nothing else.
    if (PASS == 4u) {
        o_color = vec4(0.0);
        return;
    }
    if (PASS == 2u && c.a < 0.02 && M.k.x != FX_GLASS && (M.m.y & MAT_LIGHT) == 0u) discard;
#ifndef WTS_OLD
    if (PASS == 2u && (M.m.y & MAT_LIGHT) != 0u) {
        // `light.tex` and `lightmap.night` (docs/materials.md 4.8 and 4.9, from SCS Blender
        // Tools eut2/light_tex/__init__.py): unlit, blended by the luminance of the texture.
        // Drawn at night only here; the wiki has `light.tex` on by day too. Unlit, so it
        // leaves before the lighting (by day the culling pass does not emit these draws at all).
        // LIGHT_COVER is fitted: the lit panes of the Los Angeles houses are dim texels (about 0.07
        // linear), and with their plain luminance as cover they kept a fourteenth of that over the
        // dark wall. The stock panes show the texture at its own brightness, as adding it would.
        float a = clamp(dot(c.rgb, vec3(0.2126, 0.7152, 0.0722)) * LIGHT_COVER, 0.0, 1.0) * F.sun.w;
        if (a < 0.02) discard;
        o_color = vec4(tonemap(apply_fog(c.rgb * GLOW_LIGHT, i_rel)), a);
        return;
    }
#endif
    if ((M.m.y & MAT_WATER) != 0u) c = vec4(0.16, 0.24, 0.27, 1.0);
    vec3 n = normalize(i_nrm);
    // Two-sided: light the side that faces the camera. Not gl_FrontFacing, because
    // the generated road strips and the terrain wind opposite ways.
    if (dot(n, i_rel) > 0.0) n = -n;
    vec3 L = F.sun.xyz;
    vec3 V = -normalize(i_rel);
    float dist = length(i_rel);
    // Highlight colour: the material's specular times the base alpha (docs/materials.md
    // sections 3.6 and 4.2, from SCS Blender Tools eut2/dif_spec/__init__.py); zero on
    // effects with no `spec` part.
    vec3 spec_c = M.spec.rgb * base_a;
    float add_amb = M.tint.a;
    float graze = 1.0;
    if (M.k.x == FX_GRASS) n = vec3(0.0, 1.0, 0.0);
    if (M.k.x == FX_LEAVES) {
        // Leaves (behaviour spec of the stock frame): mask green weights the highlight,
        // mask red adds ambient, and near leaves are lit as if they faced up or the sun.
        vec4 mask = tex_or_white(M.m.z, i_uv);
        if (M.m.z == 0xFFFFFFFFu) mask = vec4(0.0, 1.0, 0.0, 1.0);
        spec_c = M.spec.rgb * mask.g;
        add_amb = 2.0 * mask.r;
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
    float d = dot(n, L);
    // Far vegetation takes one filtered shadow tap instead of four.
    bool soft = (M.m.y & MAT_VEG) == 0u || dot(i_rel, i_rel) < F.veg.w * F.veg.w;
    float sh = d > 0.0 ? sun_shadow(i_cam, n, soft) : 0.0;
    if (graze < 1.0 && d > 0.0) sh = mix(sun_shadow(i_cam + L * LEAF_LIFT, n, false), sh, graze);
    sh = mix(1.0, sh, F.weather2.y);
    // Wet surfaces during rain: upward-facing roads/ground/vehicles darken and gain specular + Fresnel sheen.
    float wet = 0.0;
    float wet_puddle = 0.0;
    float spec_exp = M.spec.a;
    if (F.weather.x > 0.001 && (M.m.y & (MAT_VEG | MAT_WATER | MAT_LIGHT | MAT_LAMP | MAT_MIRROR)) == 0u && M.k.x != FX_GLASS && M.k.x != FX_LEAVES && M.k.x != FX_GRASS) {
        float up = smoothstep(0.65, 0.94, n.y);
        vec2 wpos = i_cam.xz + F.cam_hi.xz + F.cam_lo.xz;
        wet_puddle = smoothstep(0.35, 0.75, sky_noise(wpos * 0.14));
        wet = F.weather.x * up;
        c.rgb *= mix(1.0, mix(0.76, 0.60, wet_puddle), wet);
        spec_c = mix(spec_c, max(spec_c, vec3(0.35 * F.weather.z)), wet * mix(0.6, 1.0, wet_puddle));
        spec_exp = mix(spec_exp, max(spec_exp, 52.0), wet);
    }
    // Ambient weight (behaviour spec of the stock frame): less on faces that look down or
    // away from the sun, less on near faces seen head-on. The stock frame also multiplies
    // by screen-space occlusion, which we do not have yet (taken as 1).
    float c0 = 0.6 + 0.4 * min(dist * dist * 0.000044, 1.0);
    float A = (1.0 - 0.75 * clamp(-n.y, 0.0, 1.0)) * (1.0 - 0.27 * clamp(0.5 - 0.5 * d, 0.0, 1.0))
        * min(c0 + (1.0 - c0) * pow(1.0 - clamp(dot(n, V), 0.0, 1.0), 5.0), 1.0);
    vec3 diffuse = F.sun_color.rgb * max(d, 0.0) * sh + (F.sky_amb.rgb + F.lamp_fill.rgb) * A;
    vec3 H = normalize(L + V);
    vec3 specular = F.sun_spec.rgb * pow(clamp(dot(n, H), 0.0, 1.0), spec_exp) * min(10.0 * max(d, 0.0), 1.0) * sh;
    // Truck paint: the highlight is also scaled by the vertex colour (docs/materials.md
    // section 4.19, from SCS Blender Tools eut2/truckpaint/__init__.py).
    if (M.k.x == FX_PAINT) spec_c *= vc2;
    vec3 body = c.rgb * (diffuse + add_amb * (F.sky_amb.rgb + F.lamp_fill.rgb));
    vec3 shine = spec_c * specular;
    if (wet > 0.001) {
        float nv = clamp(dot(n, V), 0.0, 1.0);
        float fresnel = 0.04 + 0.96 * pow(1.0 - nv, 4.0);
        vec3 refl = env_radiance(reflect(-V, n));
        shine += refl * (F.weather.w * wet * mix(0.22, 0.55, wet_puddle) * fresnel);
    }
    // Headlights: up to two spot lights (docs/day-night.md). Range, colour and beam size
    // are the truck's own (`accessory_head_lights_data`); the falloff with distance and
    // the shape inside the beam stand in for the game's beam mask texture. No shadows.
    for (int s = 0; s < 2; ++s) {
        float range = F.spot_pos[s].w;
        if (range <= 0.0) continue;
        vec3 to = F.spot_pos[s].xyz - i_cam;
        float dl = length(to);
        if (dl >= range) continue;
        vec3 Ls = to / dl;
        vec3 fwd = F.spot_dir[s].xyz, right = F.spot_right[s].xyz;
        float z = dot(-Ls, fwd);
        if (z <= 0.0) continue;
        vec2 q = vec2(dot(-Ls, right) / (z * F.spot_dir[s].w), dot(-Ls, cross(right, fwd)) / (z * F.spot_right[s].w));
        // Full inside 60% of the beam, gone at its edge; a low beam is cut down above its axis.
        float beam = (1.0 - smoothstep(0.6, 1.0, length(q))) * mix(1.0, 0.2, smoothstep(-0.1, 0.35, q.y));
        float fall = 1.0 - dl / range;
        float w = beam * fall * fall;
        // A quarter of the beam reaches a surface at any angle: plain cosine shading leaves
        // the road ahead (lit at 2 degrees) near black, and stock low beams light it. A guess.
        float nl = dot(n, Ls);
        float ds = (0.25 + 0.75 * max(nl, 0.0)) * smoothstep(-0.1, 0.05, nl);
        vec3 Hs = normalize(Ls + V);
        body += F.spot_col[s].rgb * w * c.rgb * ds;
        shine += F.spot_col[s].rgb * w * spec_c * F.spot_col[s].w * pow(clamp(dot(n, Hs), 0.0, 1.0), spec_exp) * min(10.0 * ds, 1.0);
    }
    // Map lights (docs/day-night.md): the nearest street lamps and other `light_source`
    // units of the map, at night only (the count is 0 by day). Colour, range, cut range
    // and the two cone angles are the game's own numbers; how they combine is ours: full
    // strength out to the cut range, then a fade to nothing at the range; the cone fades from the inner to the outer angle.
    // No shadows. Geometry within a metre of the light (the lamp head) shines by itself.
    // There are no shadows from these lights, so a lamp over the truck would light the cab's
    // inside through its roof. Surfaces within arm's reach of the camera take none of it: that
    // keeps the cab dark from the driver's seat, as in the stock picture.
    // The lamps' `ambient_color` has no direction and reaches the cab too: the stock cab under a
    // street lamp is lit evenly and warm, the roof lining included.
    float lamp_reach = smoothstep(1.2, 2.6, dist);
    // Lamp light falling on level ground at this point, for what a vehicle's shiny parts reflect.
    vec3 lamp_ground = vec3(0.0);
    for (uint i = 0u; i < F.lamp_n.x; ++i) {
        vec3 to = F.lamp_pos[i].xyz - i_cam;
        float d2 = dot(to, to), r2 = F.lamp_pos[i].w * F.lamp_pos[i].w;
        if (d2 >= r2) continue;
        vec3 Ll = to * inversesqrt(max(d2, 1e-6));
        float co = F.lamp_col[i].w;
        float cone = co < -1.5 ? 1.0 : smoothstep(co, max(F.lamp_dir[i].w, co + 0.01), dot(-Ll, F.lamp_dir[i].xyz));
        // Full strength out to the cut range, then a smooth fade to nothing at the range.
        float cut = F.lamp_amb[i].w;
        float fall = 1.0 - smoothstep(abs(cut), F.lamp_pos[i].w, sqrt(d2));
        // A vehicle lamp (negative cut range): the colour is the light one metre away, and it
        // thins with the square of the distance, fading out over the range past the cut.
        if (cut < 0.0) fall *= min(1.0 / max(d2, 0.01), 16.0);
        float nl = max(dot(n, Ll), 0.0);
        if (cut > 0.0) lamp_ground += (F.lamp_col[i].rgb * max(Ll.y, 0.0) * cone + F.lamp_amb[i].rgb) * fall;
        body += c.rgb * F.lamp_amb[i].rgb * fall;
        // Within arm's reach of the camera (the cab from the seat) a street lamp's light comes in
        // through the windows and off the cab's own surfaces: CAB_FILL of it from no direction,
        // fitted to the stock 10:00 pm cab picture at Barstow (dashboard top against the road).
        if (cut > 0.0) body += c.rgb * F.lamp_col[i].rgb * (cone * fall * (1.0 - lamp_reach) * CAB_FILL);
        fall *= lamp_reach;
        vec3 lit = F.lamp_col[i].rgb * (cone * fall);
        body += c.rgb * lit * nl;
        shine += lit * spec_c * pow(clamp(dot(n, normalize(Ll + V)), 0.0, 1.0), spec_exp) * min(10.0 * nl, 1.0);
// The glowing part is as wide as the light is big: a metre for a tall street lamp, a
        // hand's width for a signal lamp.
        float head = clamp(cut * 0.12, 0.12, 1.0);
        if (cut > 0.0) body += (F.lamp_col[i].rgb + F.lamp_amb[i].rgb) * ((1.0 - smoothstep(0.35 * head, head, sqrt(d2))) * LAMP_HEAD);
    }
    // Night glow (F.sun.w is 1 when lamps are on). `dif.lum` and `building.*`: the texture
    // shines by itself where its alpha says so (docs/materials.md 4.5 and 4.10, from SCS
    // Blender Tools eut2/std_passes/lum.py). The strength stands in for `aux[5]`, whose
    // mapping to light units is not known.
    if ((M.m.y & MAT_CABGLOW) != 0u) {
        // Bits 16 and up of the flags: the material's `luminance_night`, when the loader read one.
        float lum = float((M.m.y >> 16u) & 255u);
        // A truck whose `backlight_with_lights` is false, and every screen, glows without the light switch.
        float on = (M.m.y & MAT_GLOW_ON) != 0u ? 1.0 : F.lamps.x;
        // By day the material's `luminance_output` (nits, stored over 10 in bits 24 and up), taking
        // sunlit white paper (about 30,000 nits) as 21 scene units. The game's own scale is not known.
        float day = float(M.m.y >> 24u) * (10.0 / 1400.0);
        body += c.rgb * base_a * on * mix(day, (lum > 0.0 ? lum * GLOW_CAB_LUM : GLOW_CAB) / F.sun_color.w, F.sun.w);
    }
    else if ((M.m.y & MAT_GLOW) != 0u) body += c.rgb * base_a * base_a * (GLOW_LUM * F.sun.w);
#ifdef WTS_OLD
    if ((M.m.y & MAT_LIGHT) != 0u) {
        // `light.tex` and `lightmap.night` (docs/materials.md 4.8 and 4.9, from SCS Blender
        // Tools eut2/light_tex/__init__.py): unlit, blended by the luminance of the texture.
        // Drawn at night only here; the wiki has `light.tex` on by day too.
        float a = clamp(dot(c.rgb, vec3(0.2126, 0.7152, 0.0722)), 0.0, 1.0) * F.sun.w;
        if (a < 0.02) discard;
        o_color = vec4(tonemap(apply_fog(c.rgb * GLOW_LIGHT, i_rel)), a);
        return;
    }
#endif
    // Environment reflection (docs/materials.md section 3.4, from SCS Blender Tools (GPL-2.0-or-later)
    // eut2/std_passes/add_env.py, eut2/std_node_groups/add_env_ng.py, fresnel_legacy_ng.py and
    // fresnel_schlick_ng.py): what lies along the mirrored view ray, times env_factor, the
    // specular colour, the base alpha and a Fresnel term. The stock cube map is not read yet;
    // env_radiance (common.glsl) is the sky this renderer draws over a flat ground.
    uint ek = M.k.y;
    if ((ek & ENV_ON) != 0u) {
        vec3 ef = vec3(ek & 255u, (ek >> 8u) & 255u, (ek >> 16u) & 255u) * (2.0 / 255.0);
        vec2 fr = vec2(M.k.z & 0xFFFFu, M.k.z >> 16u) * (4.0 / 65535.0);
        float nv = clamp(dot(n, V), 0.0, 1.0);
        float fk = (ek & ENV_NOFRESNEL) != 0u ? 1.0
            : (ek & ENV_SCHLICK) != 0u ? clamp(pow(1.0 - nv, 5.0) * (1.0 - fr.x) + fr.x, 0.0, 1.0)
            : clamp((1.0 - nv) * fr.y + fr.x, 0.0, 1.0);
        vec3 w = (ek & ENV_WEIGHT) != 0u ? vc2 : vec3(1.0);
        vec3 rd = reflect(-V, n);
        vec3 env = (ek & ENV_VEHICLE) != 0u ? env_vehicle(rd, (ek & ENV_SOFT) != 0u) : env_radiance(rd);
        // At night the road under the truck is lit by street lamps, and the stock cube map shows it.
        // `env_vehicle` knows only sun and sky, so the lamp-lit road (its albedo there, 0.07) is added here.
        if ((ek & ENV_VEHICLE) != 0u) env += vec3(0.07, 0.068, 0.064) * lamp_ground * smoothstep(0.0, (ek & ENV_SOFT) != 0u ? 0.3 : 0.06, -rd.y);
        shine += env * ef * M.spec.rgb * base_a * w * fk * env_strength;
    }
    // Lamps (docs/materials.md section 4.7, from SCS Blender Tools eut2/lamp/__init__.py,
    // eut2/std_node_groups/lampmask_mixer_ng.py and the wiki's lamp system page): the mask
    // (UV 1) says which lamp a texel belongs to, the whole part of UV1.x which corner of the
    // vehicle. A lit lamp adds its base colour; the gain is ours (4 at display exposure),
    // BT's preview has none and the game's HDR scale is not known.
    if (M.k.x == FX_LAMP && M.m.z != 0xFFFFFFFFu) {
        vec4 m = tex(M.m.z, i_uv12.xy);
        float tile = floor(i_uv12.x);
        float on = F.lamps.x * m.a;
        if (tile < 2.0 || tile >= 4.0) on += F.lamps.y * m.b;
        else on += F.lamps.z * m.g + F.lamps.w * m.b;
        shine += tex_or_white(M.m.x, i_uv).rgb * on * (20.0 / F.sun_color.w);
    }
    vec3 col = tonemap(apply_fog(body + shine, i_rel));
    float alpha = c.a;
    if (M.k.x == FX_GLASS) {
        // Glass (docs/materials.md section 4.18, from SCS Blender Tools eut2/glass/__init__.py):
        // it is as opaque as its reflection is bright, or as its tint is dark, coloured or
        // marked opaque. BT works in display range; here both parts are tone-mapped first and
        // laid over the picture behind (premultiplied, then divided for the blend).
        vec4 tint = unpackUnorm4x8(M.k.w);
        float hi = max(tint.r, max(tint.g, tint.b)), lo = min(tint.r, min(tint.g, tint.b));
        float va2 = extras ? 2.0 * i_col.a : 1.0;
        float tint_a = clamp(max(max(1.0 - hi, hi > 0.0 ? (hi - lo) / hi : 0.0), tint.a * va2), 0.0, 1.0);
        vec3 refl = tonemap(shine);
        float own = tint_a;
        if ((M.k.y & ENV_VEHICLE) != 0u) {
            // Vehicle glass: the tint multiplies what is behind the pane (a grey tint of 0.6 lets
            // 60% through and adds nothing of its own); `tint_opacity` is how much of the pane is
            // the lit tint colour instead. BT's preview rule above paints the pane with its lit
            // tint, which turned pale-tinted windshields white. The game's own blend is not
            // public; this one is ours.
            own = clamp(tint.a * va2, 0.0, 1.0);
            // The pane's vertex colour darkens it as the tint does (BT: Cd = diffuse * tint * vc2).
            // VEHICLE_GLASS is fitted, not read: in the stock picture from the W900's cab at Barstow the road
            // through the windshield is 0.63 as bright (linear) as the same road in the mirror widget, and
            // the file's tint (0.933) with the pane's vertex colour (0.76 to 1) does not reach that.
            const float VEHICLE_GLASS = 0.675;
            tint_a = 1.0 - dot(tint.rgb * min(vc2, vec3(1.0)), vec3(0.2126, 0.7152, 0.0722)) * VEHICLE_GLASS * (1.0 - own);
        }
        alpha = max(clamp(max(refl.r, max(refl.g, refl.b)), 0.0, 1.0), tint_a);
        col = min((refl + own * tonemap(body)) / max(alpha, 0.001), vec3(1.0));
    }
    if ((M.m.y & MAT_LAMP) != 0u) col = M.tint.rgb;
    // Debug views (env WTS_DEBUG): 1 = UV fract, 2 = unlit texture, 3 = material id hash,
    // 4 = sun shadow term, 5 = vertex normal, 6 = facing (green front, red back).
    if (F.flags.y == 1u) col = vec3(fract(i_uv), 0.0);
    if (F.flags.y == 2u) col = c.rgb;
    if (F.flags.y == 3u) col = vec3(float(mat % 7u) / 6.0, float(mat % 5u) / 4.0, float(mat % 3u) / 2.0);
    if (F.flags.y == 4u) col = vec3(sh);
    if (F.flags.y == 5u) col = normalize(i_nrm) * 0.5 + 0.5;
    if (F.flags.y == 6u) col = gl_FrontFacing ? vec3(0.0, 1.0, 0.0) : vec3(1.0, 0.0, 0.0);
    // 7 = vertex colour as stored, 8 = vertex alpha, 9 = UV set 1, 10 = effect kind.
    if (F.flags.y == 7u) col = i_col.rgb;
    if (F.flags.y == 8u) col = vec3(i_col.a);
    if (F.flags.y == 9u) col = vec3(fract(i_uv12.xy), extras ? 1.0 : 0.0);
    if (F.flags.y == 10u) col = vec3(float(M.k.x % 3u) / 2.0, float(M.k.x % 4u) / 3.0, float(M.k.x) / 8.0);
    // 11 = lamps: red the UV1.x tile / 5, green and blue the mask's green and alpha; 12 = the mask's rgb.
    if (F.flags.y == 11u || F.flags.y == 12u) {
        vec4 m = M.k.x == FX_LAMP && M.m.z != 0xFFFFFFFFu ? tex(M.m.z, i_uv12.xy) : vec4(0.0);
        col = M.k.x != FX_LAMP ? vec3(0.1) : F.flags.y == 11u ? vec3(floor(i_uv12.x) / 5.0, m.g, m.a) : m.rgb;
    }
    // 15 = the pass: blue opaque, red cut-out, green blended, yellow cut-out after pre-pass.
    if (F.flags.y == 15u) col = PASS == 0u ? vec3(0.0, 0.0, 1.0) : PASS == 1u ? vec3(1.0, 0.0, 0.0) : PASS == 2u ? vec3(0.0, 1.0, 0.0) : vec3(1.0, 1.0, 0.0);
    // 13 = the lit diffuse part alone, 14 = highlight and reflection alone (both tone-mapped).
    if (F.flags.y == 13u) col = tonemap(body);
    if (F.flags.y == 14u) col = tonemap(shine);
    o_color = vec4(col, PASS == 2u ? alpha : 1.0);
}

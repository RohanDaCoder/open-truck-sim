#version 460
// Falling rain streak billboard, sampling material/environment/rain.tobj.
#include "common.glsl"

layout(location = 0) in vec2 i_uv;
layout(location = 1) flat in float i_alpha;
layout(location = 0) out vec4 o_color;

void main() {
    uint slot = floatBitsToUint(F.weather2.z);
    if (slot == 0xFFFFFFFFu) discard;
    vec4 t = texture(sampler2D(textures[nonuniformEXT(slot)], samp), i_uv);
    // Subtle translucent pale-gray streak lit by overcast ambient + fog.
    vec3 env_lit = tonemap(F.sky_amb.rgb * 0.55 + F.fog.rgb * 0.45 + F.lamp_fill.rgb * 2.0);
    vec3 col = mix(vec3(0.68), clamp(env_lit * 1.5, vec3(0.25), vec3(0.92)), 0.6) * max(t.rgb, vec3(0.65));
    float alpha = t.a * i_alpha * 0.58;
    if (alpha < 0.004) discard;
    o_color = vec4(col, alpha);
}

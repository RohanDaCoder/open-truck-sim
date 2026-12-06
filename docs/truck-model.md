# The truck model in `ots play`

`ots play` draws the game's own truck, read from the player's install at start-up. `--boxes`
brings back the stand-in boxes. The code is `crates/wts-app/src/truck_model.rs` (assembly and
cooking), `crates/wts-app/src/play.rs` (per-frame poses) and `crates/wts-formats/src/locator.rs`
(attachment points). `ots probe model PATH.pmd [LOOK]` prints the parts, variants, looks,
materials and locators of one model.

Numbers below are for the Kenworth W900 on the 6x4 mid chassis, ATS 1.5x install, 2026-12-05.

## What is read, and from where

| File | What is taken from it |
| --- | --- |
| `def/vehicle/truck/<truck>/data.sii` (`accessory_truck_data`) | `defaults[]` and `fallback[]` (which unit fills each slot), `interior_camera` |
| `chassis/<name>.sii` (`accessory_chassis_data`) | `model`, `variant`, `look`, `defaults[]` |
| `cabin/<name>.sii` (`accessory_cabin_data`) | `model`, `variant`, `look`, `defaults[]`; `wiper_model` and `windows_model` are noted and skipped |
| `interior/<name>.sii` (`accessory_interior_data`) | `model`, `variant`, `look` (driver's seat), `ext_model`, `ext_variant`, `ext_look` (the cab's inside seen from outside); `animated_model` is noted and skipped |
| `paint_job/<name>.sii` (`accessory_paint_job_data`) | `base_color`; `paint_job_mask` is noted and skipped |
| `accessory/<type>/<name>.sii` (`accessory_addon_data`) | `exterior_model`, `interior_model`, `variant`, `look`, `defaults[]` |
| `def/vehicle/{f,r}_{tire,disc,hub,nuts}/<name>.sii` (`accessory_wheel_data`, `accessory_rim_data`) | `model`, `look` |
| `def/camera/units/interior_<truck>.sui` | `head_offset`, `camera_fov`, `mouse_up_down_default` |
| Each model's `.pmd` and `.pmg` | pieces, parts, variants, looks, materials, locators |
| Each material's `.mat` and its `.tobj` files | effect, diffuse and specular color, class, base texture, `texture_mask` or `texture_oclu`, `env_factor`, `fresnel`, glass tint |

How the set is put together:

1. One unit per slot. The slot of a unit is its folder (`chassis`, `cabin`, `interior`,
   `accessory/<type>`, `f_tire`, and so on). The first unit taken for a slot wins.
2. Order: the chosen chassis, then each unit's `defaults[]` depth first, then the truck's
   `defaults[]`, then the truck's `fallback[]`.
3. Chassis and cabin models are in the truck's frame. Every other model is placed at the locator
   named after its slot on a model already placed. Wheel models go to the chassis locators
   `wheel_f_*` and `wheel_r_*`, with the `left` or `right` variant by side.
4. The driver's head is the cabin's `interior` locator plus the camera unit's `head_offset`.

Sources: the SCS modding wiki (units and accessory data), ConverterPIX `pmg_0x15.h` (locator and
part records).

## What is drawn

- 44 parts from 40 definition files: 44 models, 86 materials, 63 textures (11 MiB), 59 instances,
  197 draws. Triangles: 69,894 always, 46,874 more from outside, 104,071 more from the seat.
- One moving object in the renderer. Each frame rewrites its instance poses; nothing is allocated.
- Body: follows the `wts-drive` truck pose.
- Wheels: at the chassis wheel locators; they spin with `wheel_speed`, the front pair turns with
  `steer_angle`, and each moves up and down with `suspension` (relative to the rest compression,
  limited to 0.25 m either way).
- Chase view: chassis, cabin, exterior addons, the cab's inside as seen through the windows.
- Interior view: the interior model and interior addons in place of the cabin shell, camera at
  the driver's head. The steering wheel turns with the steering input.
- Materials: the same reading as world models (`wts_render::scene::material_info`), plus the
  paint, glass, reflection and lamp handling in "Looks" below.
- Loading: read and cooked in memory on the job system in 0.12 to 0.19 s. Nothing is written to
  the cook cache and its version is unchanged.

## Looks: paint, glass, reflections, lamps

Formulas are in `docs/materials.md` (3.4, 4.7, 4.17, 4.18, 4.19), written from the SCS Blender
Tools shader graphs. The GLSL is `crates/wts-render/shaders/draw.frag`; the sky it reflects is
`env_radiance` in `common.glsl`.

- Vertex extras: the truck's vertices now carry vertex color and the second and third UV sets,
  as world chunks do. `SharedChunk::draw_extras` records where they sit.
- Paint (`truckpaint`): base texture times the paint job's `base_color`, the material's own
  specular, and a sky reflection with the material's `env_factor` and `fresnel`. The default W900
  paint job is `color3` ("lilly white", `base_color` 0.6), so a white cab is the stock default.
- Glass (`eut2.glass`): drawn in the blend pass after the opaque pass and the sky. Tint color and
  `glass_tint_opacity` set how much of the scene behind is covered; the sky reflection is added on
  top with the material's `fresnel`. The W900 glass has tint opacity 0, so only the reflection
  covers the view. Seen from outside and from the seat.
- Reflections (`add.env` effects): the reflected direction looks up the engine's own procedural
  sky (clouds, sun glow, a flat ground color below the horizon). Strength is `env_factor` times
  specular times base alpha times Fresnel; `weight` variants scale by vertex color alpha, `oclu`
  variants by the occlusion map's red channel.
- Lamps (`eut2.lamp`): base color times the mask at the second UV set is added on top of the lit
  surface. The UV tile picks the corner of the truck and the mask channel picks the lamp (4.7).
  `Renderer::set_lamps` sets four states: parking, low beam, brake, reverse. In `ots play` the
  brake pedal lights the brake lamps, reverse gear the reverse lamps, and key L (or the
  `OTS_LIGHTS` variable) the parking and low-beam faces. No light is cast on the road.
- Texture sharpness: the moving object's textures were streamed by the distance to sector (0,0),
  so they stayed at the coarsest mip and the mudflap lettering was a smear. They now load at full
  size.
- Debug views: `WTS_DEBUG=11` paints lamp surfaces with the UV tile (red), mask green and mask
  alpha; `WTS_DEBUG=12` paints the mask color.

The scripted run saves a third picture, `chase-brake.png`, 6 s before the end while the driver
brakes.

## Compared with the stock game (2026-12-05)

Stock pictures: `A:/dev/wts-parity/set/barstow.game.png` (chase view) and the interior shot from
the M0 runs. The stock profile's W900 has a red paint job, a different cab and a black interior,
so color and cab shape are not comparable. Differences by position, worst first:

Chase view, from behind:
1. Sleeper back wall: stock shows a glossy clear coat with streaked reflections of the scene;
   ours is an even pale gray with no visible reflection.
2. Exhaust stacks, both sides of the cab: stock chrome is dark and mirror-like; ours is pale and
   close to matte, because the sunlit diffuse term is as bright as the reflection.
3. Center of the sleeper back: stock has the red and blue trailer air lines; ours has none.
4. Ground under the truck: stock has a dark contact shadow; ours has none.
5. Brake lamps, outer pair above the mudflaps: ours light as a small bright spot with a dim
   ring and no glow around it. No stock picture with the brakes on was taken, so brightness and
   shape are unjudged.
6. Frame, fuel tanks and fifth wheel: stock shows surface relief from normal maps; ours is
   smooth.

Interior view:
1. Left mirror, upper left: stock shows a live mirror picture; ours is a black rectangle.
2. Air cleaner, lower left outside the door: stock is mirror chrome; ours is light gray with the
   perforation pattern and little reflection.
3. Hood, center: stock paint is glossy with highlights; ours is near white with no detail.
4. Gauges: stock has needles and lit faces; ours has faces only. The dashboard screen and GPS
   show their placeholder words.
5. Door window, left: stock has glass in a frame; ours has no door glass (animated model, not
   drawn).
6. Whole cab: ours is brighter and flatter than stock; stock has darker shading under the
   roof console and around the windshield.

## Assumptions not yet checked against the game

- `camera_fov 70` is taken as the horizontal angle of a 4:3 picture, which gives 55.4 degrees
  vertical. The chase camera's 70 matched the game the same way.
- The steering wheel turns 900 degrees lock to lock, about its own Z axis. The range and the
  direction have not been compared with the game.
- The paint color is applied as a plain multiply.
- Reflections use the engine's sky in place of the game's `vehicle_reflection` cube map, so
  their color and brightness are ours.
- Lamp brightness (20 over the exposure) is picked by eye; the game's value is not known.
- Parking and low-beam lamps with key L were not checked in a picture from the front.

## Still missing

| What | Why |
| --- | --- |
| Paint job mask, flake, clear coat | `paint_job_mask` is not applied (the default paint job has none); no flake layer; the clear coat is only the sky reflection |
| Mirror-like chrome | reflections use the procedural sky, not the game's cube map, and no normal maps (`tsnmap`) are applied; the bumper, air cleaners and stacks read pale and matte in sunlight |
| Door windows, wipers | `windows_model` and `wiper_model` are animated models; not drawn |
| Lights | no headlight beam or light on the road, no glow or flare around a lit lamp, no turn signals; marker lamps on accessories light only where their material is `eut2.lamp` |
| Contact shadow | the truck casts no shadow on the ground |
| Mirrors | `eut2.reflective` mirror faces are black; there is no mirror pass |
| Gauges, dashboard screen, GPS | the placeholder textures show; no needles, no UI |
| Animated interior | `animated_model` (steering column, sticks, pedals) is skinned; not drawn |
| Trailer cables | the model looks for a `trlr_cables` locator; the chassis has `trlr_cables1` |
| Cabin suspension, `tire_shift`, fake shadow | not read |
| Driver, plates, the player's own accessories | the default set of the chassis is always used |

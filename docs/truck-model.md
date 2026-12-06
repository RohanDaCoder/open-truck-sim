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
| Each material's `.mat` and its base `.tobj` | effect, diffuse color, class, base texture |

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
- Materials: the same reading as world models (`wts_render::scene::material_info`). Materials
  with a `truckpaint` effect are multiplied by the paint job's `base_color`.
- Loading: read and cooked in memory on the job system in 0.12 to 0.19 s. Nothing is written to
  the cook cache and its version is unchanged.

## Assumptions not yet checked against the game

- `camera_fov 70` is taken as the horizontal angle of a 4:3 picture, which gives 55.4 degrees
  vertical. The chase camera's 70 matched the game the same way.
- The steering wheel turns 900 degrees lock to lock, about its own Z axis. The range and the
  direction have not been compared with the game.
- The paint color is applied as a plain multiply.

## Still missing

| What | Why |
| --- | --- |
| Paint job mask and paint shading | `paint_job_mask` is not applied; `truckpaint` has no flake, clear coat or reflection |
| Chrome and reflections | no environment map on moving objects; stacks, tanks, grille and bumper come out flat gray |
| Glass | `eut2.glass` and decal materials are drawn without blending: the windshield and sleeper window are opaque black from outside |
| Door windows, wipers | `windows_model` and `wiper_model` are animated models; not drawn |
| Lights | `eut2.lamp` materials are drawn unlit; no headlight, tail light or marker light state |
| Mirrors | `eut2.reflective` mirror faces are black; there is no mirror pass |
| Gauges, dashboard screen, GPS | the placeholder textures show; no needles, no UI |
| Animated interior | `animated_model` (steering column, sticks, pedals) is skinned; not drawn |
| Trailer cables | the model looks for a `trlr_cables` locator; the chassis has `trlr_cables1` |
| Cabin suspension, `tire_shift`, fake shadow | not read |
| Driver, plates, the player's own accessories | the default set of the chassis is always used |

# Time of day, night glow and headlights

First build and the map-light pass, both 2026-12-05. `ots play` and `ots fly` take a clock. Without `--time` the picture is
the fixed 1:00 pm frame, unchanged from before this work.

## How to use it

```
ots play --spot barstow --time 23:00 --headlights
ots fly  --spot barstow --time 19:30
```

| Switch or key | What it does |
|---|---|
| `--time HH:MM` | Start the clock at that hour. The clock stands still until Y is pressed. |
| `--time-rate X` | Game hours per real second while the clock runs. Default 0.1. |
| `--headlights` | Start with the low beams on (`play` only). |
| T / G | Clock forward / back 30 minutes (`play`). The first press starts from 1:00 pm. |
| Y | Clock runs or stops (`play`). |
| L | Lights on or off (`play`): the lamp lenses (truck looks work) and the two beams together. |

`fly` takes `--time` only; it has no keys for the clock yet.

Code: `crates/wts-render/src/daylight.rs` (clock, sun, light per hour), `crates/wts-app/src/daynight.rs`
(switches, keys, beams), `crates/wts-app/src/maplights.rs` (map lights), `draw.frag` and `sky.frag` (beams, glow, night sky). A dump tool prints
the light through a day: `cargo run --release -p wts-render --example climate -- day 60`.

## What is read from the game's files

All of it is read from the player's install at run time. Nothing is copied into the repo.

| Thing | File | Keys |
|---|---|---|
| Sun and ambient color, fog colors, fog start and density, sun disc color | `def/climate/default/nice.sii`, 34 `sun_profile` units by sun elevation, rising and setting apart | `diffuse`, `specular`, `ambient`, `fog_color`, `fog_color2`, `fog_offset`, `fog_density`, `fog_vgradient`, `sun_color` |
| Daytime exposure bounds | same | `min_scale`, `max_scale`, `target_gray` |
| Sun elevation where lamps switch on (5 degrees) | `def/env_data.sii` | `lamps_on_elevation` |
| Low beams: color, range 80 m, beam angle 65 degrees, aspect 2, reflector positions, turn of each beam | `def/vehicle/truck/<truck>/head_light/standard.sii` (halogen; the first file by name when a truck has no `standard.sii`) | `low_beam_color`, `low_beam_color_specular`, `low_beam_range`, `low_beam_angle`, `low_beam_aspect`, `reflectors_offset`, `reflectors_distance`, `low_beam_left_rot`, `low_beam_right_rot` |
| Map lights: color, range, cut range, cone angles | `unit/hookup/**.sii`, `light_source` units. A model names its lights in the hookup string of its `.pmg` locators (field layout from ConverterPIX `pmg_locator_t`) | `setup`, `diffuse_color`, `ambient_color`, `range`, `cut_range`, `inner_angle`, `outer_angle`, `type` |
| Red signal lamps: position | same folder, `flare_traffic_light` units named `flare.traffic.red*` | name only |

Check against the stock frames in the behavior spec: at 1:00 pm the sun and ambient colors are
within 4% of the measured ones, and at 11:00 pm the ambient color matches.

## What is approximated

1. **Sun path.** One fixed day: latitude 34.6, summer solstice, solar noon at 12:47. It is
   fitted so 1:00 pm gives the measured sun direction. The game's own sun path, the map's
   latitude and the date are not read. Sunset lands near 19:55; 19:30 has the sun 5 degrees up.
2. **Weather variant.** Each key holds 13 values, one per weather variant. We always take
   entry 5, the closest single fit to the measured 1:00 pm frame. The game blends variants
   over time.
3. **Exposure.** The game adapts exposure to the picture with a histogram. We use a curve:
   by day, the value a scene lit by that hour's sun and sky would settle at, inside the file's
   bounds; once dark, one fitted value (1.0), set so the lamp-lit road at the Barstow junction measures
   the same as the stock 11:00 pm picture.
   Dusk between the two is an interpolation with no stock picture behind it.
4. **Night light direction.** The directional light comes from the point opposite the sun,
   never lower than 8 degrees. The night diffuse color is the file's value over 4.5 (measured).
   There is no moon in the sky.
5. **Night sky.** Zenith tint and stars are our own: a hash star field and the file's sky color
   scaled to a fixed screen brightness. The game's sky and star textures are not used. Clouds
   are our noise layer and go black at night.
6. **Map lights.** Every `light_source` hookup on a model in the 3x3 sectors round the truck
   becomes a light; the nearest 64 to the truck reach the shader, the last fifth of them faded
   so the 65th does not pop. Ours, not the game's: full strength out to the cut range, then a
   smooth fade to zero at the range; a smooth cone edge between the outer and inner angle; the
   cone points down the locator's -Z axis; `#height:;target:` templates scale range and cut
   range together. Lumens and lux turn into scene units through one fitted factor (0.06). With
   it the lit road measures sRGB (51, 43, 24) against stock (53, 42, 18). No light casts a
   shadow, so lamps light the far side of walls and the inside of tree crowns. Model variants
   are ignored, so a light on a hidden part still shines. Lamp light is faded out within 8.5 ft
   of the camera to keep it off the cab interior. A lamp head is drawn as a glow in the surfaces
   within 1 ft to 3 ft of the light, since flare sprites are not drawn. A small flat warm fill
   (stock lamp color times 0.015) stays in the ambient light. `fly` has no map lights.
7. **Glow.** Materials whose effect has `.lum`, or starts with `eut2.building`, add their own
   texture color where the texture alpha says so. `light.tex` and `lightmap.night` quads are
   drawn at night only, blended by brightness. Both strengths are 1.0, a guess; the file value
   that sets them (`aux[5]`) is not mapped to light units. `window.night`, lamp masks on world models and flare sprites are not done. Red signal
   lamps are small red lights placed at the `flare.traffic.red` hookups: all of them shine at
   once, with no signal phases. On the truck and trailer, `.lum` materials follow the light
   switch, not the hour, which gives the dashboard its backlight (strength 1.0, a guess).
8. **Beams.** Two spot lights with an elliptical cone. The beam mask texture is not used; a
   smooth edge and a cut above the beam axis stand in for it. Falloff is `(1 - d/range)^2`.
   A quarter of the light reaches a surface at any angle, since plain cosine shading left the
   road near black. The three rotation numbers are taken as pitch, yaw, roll, which is a guess.
   Beam color is the file's times 0.6, fitted so beam-lit concrete does not clip. No shadows
   from the beams and no high beams.
9. **Night tone curve.** The stock night frame uses slightly different curve numbers and a
   low-light desaturation of 0.7. We keep the day curve.

## Pictures

Kept outside the repo in `A:/dev/wts-parity/daynight/` (they show game content):

| File | What |
|---|---|
| `ours-1200-chase.png` | Barstow junction, 12:00 |
| `ours-1930-chase.png` | 19:30, sun 5 degrees up |
| `ours-2300-headlights-chase.png`, `ours-2300-headlights-interior.png` | 23:00, low beams on |
| `ours-2300-lamps-chase.png`, `ours-2300-lamps-chase-brake.png`, `ours-2300-lamps-interior.png` | 23:00 after the map-light pass, low beams on, trailer coupled in the chase shots |
| `triptych-2300-lights-off.png`, `triptych-2300-lights-on.png` | Before the map-light pass, after it, stock; interior camera at the junction. Stock has its lights off in both. |
| `stock-2300-interior.png` | Stock game, same junction, 11:00 pm, interior camera, lights off, 1280x720 with the HUD. Taken earlier today for the frame capture. |

A fresh stock capture with the low beams on could not be taken: `rw-run` exited after 2.5 s
with code 53 twice, and Steam was not running on the PC. So no stock picture shows a beam.

### Our pictures, defects by position

- 12:00: right-hand tree (x 0.75 to 0.9, upper half) has blocky black holes in its crown. Sky is
  a flat blue with our noise clouds. Both were there before this work.
- 19:30: the sky stays a mid blue with pale yellow clouds; there is no orange band at the
  horizon and no sun glow in view. The road is very dark against bright buildings (center
  right), so the exposure is probably too low for the ground or too high for the walls.
  Long shadows cross the road from the left; their far ends are soft blobs.
- 23:00 chase, after the map-light pass: the drive-in restaurant (x 0.47 to 0.58, y 0.34 to
  0.42) is close to white, far brighter than anything in the stock picture. The trailer's tail
  and marker lamps are red dots a few pixels wide (x 0.29 to 0.36, y 0.72); stock draws a flare
  round each. The left half of the junction (x 0 to 0.3, y 0.45 to 0.7) is near black between
  two pools. Signal heads show all red lamps lit and each lights its own housing red; the right-hand
  signal (x 0.89 to 1.0, y 0.33) throws a red streak along its mast arm.
- 23:00 chase, braking: the trailer is a black shape standing on brightly lit concrete (x 0.18
  to 0.52, y 0.45 to 0.7); the lamp behind it lights the ground and not the trailer side facing
  the camera, and nothing casts a shadow. Brake lamps are two red dots (x 0.5, y 0.56). A
  building at x 0.57 to 0.78, y 0.41 to 0.5 is a flat black box. The concrete is pale gray
  where stock lamp light is orange.
- 23:00 interior: the hood (x 0.45 to 0.62, y 0.57 to 0.62) is lit cream by the lamp above and
  by the beams; the stock hood stays dim. Trees and fence at right (x 0.72 to 1.0, y 0.3 to
  0.65) are lit green from inside their crowns. The gauges are readable but dim; the two
  placeholder panels (dashboard, GPS) glow with them. The mini-map clock reads a morning hour
  at 23:00 (another work stream).

### Night against stock, differences by position

Lights off in both (`triptych-2300-lights-off.png`). Different truck (stock: red hood) and the
stock camera sits a little lower. Measured with `ots regions` on matching surfaces:

| Surface | Stock sRGB | Ours sRGB | Delta E |
|---|---|---|---|
| Lamp-lit road, near | 53, 42, 18 | 51, 43, 24 | 4.0 |
| Gravel, left | 51, 33, 13 | 78, 59, 36 | 12.0 |
| Far side of the junction | 5, 4, 2 | 8, 7, 3 | 1.3 |
| Trees, right | 6, 5, 3 | 21, 23, 17 | 7.0 |
| Sky | 2, 2, 2 | 1, 1, 0 | 0.4 |

1. Road, lower center: both now show warm pools with lane lines and arrows readable to the
   junction. Ours is less orange (blue 24 against 18).
2. Left roadside (x 0.05 to 0.25, y 0.5 to 0.65): our gravel is about twice as bright as stock
   and paler. Stock shows a lit flowering bush there; ours shows none.
3. Hood (x 0.45 to 0.62, y 0.58): ours is lit cream by the lamp overhead; the stock hood is a
   dim dark red. Different paint, but ours is also far brighter.
4. Trees and fence, right (x 0.72 to 1.0, y 0.3 to 0.65): ours are green and three to four
   times brighter than stock, where they are near black. No shadows, so the lamp lights every leaf.
5. Far side of the junction (x 0.5 to 0.6, y 0.46): stock shows a row of bright yellow chevron
   boards. Ours shows none.
6. Left of center (x 0.38 to 0.42, y 0.33 and 0.46): stock has parked vehicles with lights on.
   Ours has none. Our lamp heads there are small glows without a flare.
7. Signal heads, center (x 0.52 to 0.57, y 0.38): both show red. Stock lamps are small points;
   ours also tint the housing and the mast arm red.
8. Signs, right (x 0.67 to 0.85, y 0.3 to 0.4): the stock round sign is a dim dark red and the
   tall pylon is bright. Our round sign and the green one under it glow whiter than stock.
9. Buildings, right (x 0.63 to 0.8, y 0.4 to 0.5): stock walls are near black with small warm
   lit patches. Ours are lit evenly brown by the nearest lamp.
10. Sky: both near black. The stock mirror shows a navy band near the horizon; ours has none.
11. Cab: both are dark silhouettes with lights off. With lights on ours shows dim gauges; there
    is no stock picture of a lit dashboard to compare.

Frame time, 20 s scripted run, GPU to itself, mean: day 1.29 ms before and 1.31 ms after; night
with beams and trailer 1.42 ms before and 1.77 ms after (GPU 1.22 to 1.55 ms). The 64 lights
cost about 0.35 ms at night at 1920x1080 and nothing by day.

## Next

- Flare sprites (`flare.street.lamp.*`, vehicle lamp flares). They need a sprite pass; without
  them tail, brake and marker lamps stay dots.
- Shadows or at least a facing test from the lamp for the 2 or 3 nearest lights, to stop light
  inside tree crowns and behind walls.
- Lamp masks on world models (signal phases, chevron boards) and `window.night`.
- Model variants, so lights of hidden parts stay off.
- One stock capture at night with low beams on, to fit beam brightness, mask and sign response.
- Histogram exposure, which removes the fitted night value and the dusk interpolation.
- Map lights in `fly`.

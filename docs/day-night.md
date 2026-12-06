# Time of day, night glow and headlights

First build, 2026-12-05. `ots play` and `ots fly` take a clock. Without `--time` the picture is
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
(switches, keys, beams), `draw.frag` and `sky.frag` (beams, glow, night sky). A dump tool prints
the light through a day: `cargo run --release -p wts-render --example climate -- day 60`.

## What is read from the game's files

All of it is read from the player's install at run time. Nothing is copied into the repo.

| Thing | File | Keys |
|---|---|---|
| Sun and ambient color, fog colors, fog start and density, sun disc color | `def/climate/default/nice.sii`, 34 `sun_profile` units by sun elevation, rising and setting apart | `diffuse`, `specular`, `ambient`, `fog_color`, `fog_color2`, `fog_offset`, `fog_density`, `fog_vgradient`, `sun_color` |
| Daytime exposure bounds | same | `min_scale`, `max_scale`, `target_gray` |
| Sun elevation where lamps switch on (5 degrees) | `def/env_data.sii` | `lamps_on_elevation` |
| Low beams: color, range 80 m, beam angle 65 degrees, aspect 2, reflector positions, turn of each beam | `def/vehicle/truck/<truck>/head_light/standard.sii` (halogen; the first file by name when a truck has no `standard.sii`) | `low_beam_color`, `low_beam_color_specular`, `low_beam_range`, `low_beam_angle`, `low_beam_aspect`, `reflectors_offset`, `reflectors_distance`, `low_beam_left_rot`, `low_beam_right_rot` |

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
   bounds; once dark, one fitted value (0.6), chosen by eye against the stock 11:00 pm picture.
   Dusk between the two is an interpolation with no stock picture behind it.
4. **Night light direction.** The directional light comes from the point opposite the sun,
   never lower than 8 degrees. The night diffuse color is the file's value over 4.5 (measured).
   There is no moon in the sky.
5. **Night sky.** Zenith tint and stars are our own: a hash star field and the file's sky color
   scaled to a fixed screen brightness. The game's sky and star textures are not used. Clouds
   are our noise layer and go black at night.
6. **Street lamps.** No lamp light pools. In their place a flat warm fill is added to the
   ambient light at night: the stock lamp color (2.22, 1.60, 0.57) times 0.025. It lights
   everything equally, town or desert.
7. **Glow.** Materials whose effect has `.lum`, or starts with `eut2.building`, add their own
   texture color where the texture alpha says so. `light.tex` and `lightmap.night` quads are
   drawn at night only, blended by brightness. Both strengths are 1.0, a guess; the file value
   that sets them (`aux[5]`) is not mapped to light units. `window.night`, lamp masks, traffic
   lights and flare sprites are not done.
8. **Beams.** Two spot lights with an elliptical cone. The beam mask texture is not used; a
   smooth edge and a cut above the beam axis stand in for it. Falloff is `(1 - d/range)^2`.
   A quarter of the light reaches a surface at any angle, since plain cosine shading left the
   road near black. The three rotation numbers are taken as pitch, yaw, roll, which is a guess.
   No shadows from the beams, no high beams, and the truck's own lamp lenses do not light up.
9. **Night tone curve.** The stock night frame uses slightly different curve numbers and a
   low-light desaturation of 0.7. We keep the day curve.

## Pictures

Kept outside the repo in `A:/dev/wts-parity/daynight/` (they show game content):

| File | What |
|---|---|
| `ours-1200-chase.png` | Barstow junction, 12:00 |
| `ours-1930-chase.png` | 19:30, sun 5 degrees up |
| `ours-2300-headlights-chase.png`, `ours-2300-headlights-interior.png` | 23:00, low beams on |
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
- 23:00 chase: the beam ends in a sharp arc across the road about 30 ft ahead of the truck
  (y 0.52), with the road black between the truck and the arc. The truck's back wall is a flat
  warm gray, lit by the fill. Tail lights are off.
- 23:00 interior: the beam edge is a visible curve at right (x 0.85, y 0.62). A gray blob sits
  on the station wall (x 0.69, y 0.41): a lamp glow quad drawn without its warm color.

### Night against stock, differences by position

Different truck (stock picture: red hood), camera a little lower, and stock lights off, ours on.

1. Road, lower center: stock has warm lamp pools with lane lines and turn arrows readable to
   the junction. Ours has none; outside the beam the road is near black.
2. Signal heads, center (x 0.52 to 0.57, y 0.38): stock shows red lamps lit. Ours are dark boxes.
3. Far side of the junction (x 0.5 to 0.6, y 0.46): stock shows a row of bright yellow chevron
   boards. Ours shows none.
4. Left of center (x 0.38 to 0.42, y 0.33 and 0.46): stock has lit lamp heads and parked
   vehicles with lights. Ours has dark poles and no vehicles.
5. Left roadside (x 0.05 to 0.25, y 0.5): stock gravel and a flowering bush are lit warm. Ours is black.
6. Signs, right (x 0.67 to 0.85, y 0.3 to 0.4): the stock round sign is a dim dark red and one
   tall pylon is bright. Our round sign and the green one under it glow brighter and whiter
   than stock.
7. Buildings, right (x 0.63 to 0.8, y 0.4 to 0.5): stock walls are near black with small warm
   lit patches. Ours are evenly brown in the beam.
8. Sky: both near black with few stars. The stock mirror shows a navy band near the horizon; ours has none.
9. Cab: both are dark silhouettes. Ours shows two placeholder panels (dashboard, GPS) from
   another work stream.

## Next

- Lamp pools from the map's lamp models (position, the stock 7 m range and 65 degree cone).
- Traffic light lamps, `window.night`, flare sprites, truck lamp lenses.
- One stock capture at night with low beams on, to fit beam brightness, mask and sign response.
- Histogram exposure, which removes the fitted night value and the dusk interpolation.

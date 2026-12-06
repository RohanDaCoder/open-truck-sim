# The game's on-screen UI: where it lives and what we can read

Survey of 2026-12-05, from the ATS install through `ots probe ls` and `ots probe cat`. Nothing here
came from the executable. Every file named below is read from the player's install at run time;
none of it is in this repository.

## Where the pieces are

| Piece | Files | Format | Readable today |
|---|---|---|---|
| Screen layouts | `/ui/*.sii` (410 or so; `adviser_gps.sii`, `adviser_tachometer.sii`, `gps.sii`, `map.sii`) | SII text units: `ui::window`, `ui::group`, `ui::linear_layout`, `ui::text`, `ui::text_common`, `ui_map`, `ui_gauge`, `ui::portal` | Yes, with the SII parser we already have |
| Which widgets the route advisor has | `/ui/adviser.sii` | SII: three `adviser_hud_configuration` units (right: GPS panel; left: tachometer and lamp bar; center: bus only) | Yes |
| Text styles | `/ui/template/text.sii`, `text.ats.sii`, `button.sii` | SII: `ui::text_template` with a markup string and `%0 %1 ...` slots | Yes |
| Colors | `/locale/ui_colors.sui` | `key[]` / `val[]` pairs, 8 hex digits in A B G R order (`clr_red` is `FF4C4CFC`) | Yes |
| Fonts | `/font/*.font` plus `<name>_<n>.mat` and `.tobj` | Text file that documents itself in its header comments: distance-field atlases, one line per glyph (atlas rectangle, pen offsets, advance, atlas number; every column in texels of its atlas). The atlases are multi-channel fields: the distance is the median of red, green and blue | Yes |
| Icons | `/material/ui/adviser/*.mat`, `/material/ui/map/*.mat`, `/material/ui/*.mat` | `.mat` text (`effect : "ui.rfx"` or `"ui.sdf.rfx"`, one `texture` with a `.tobj`) | Yes; the texture goes to the GPU in its stored format. A `ui.sdf.rfx` icon with one shape is a multi-channel field like the fonts; one with two shapes keeps them in red and green, colored by `aux[1]` and `aux[2]`; `aux[0]` is the size in design units |
| Map colors, zoom levels, sizes | `/def/map_data.sii` | SII: road and prefab colors (A B G R), `zoom_uplift[0..7]`, `player_size`, `road_size_factor`, camera limits | Yes |
| World map background | `/material/ui/map/map0.mat` to `map3.mat` | Four textures | Loads; where the four tiles sit in the world is not in the data we read (see below) |
| Roads for the map | Map sectors (`/map/usa/*.base`), already read by `wts-nav` | Road items and prefab curves | Yes: the lane graph |
| City names and places | `/def/city/*.sii`, city items in the sectors | SII and sector items | Yes (`ots probe cities`) |
| Truck dashboard screens | `/ui/dashboard/<truck>.sii`, `/ui/template/dashboard_text.<truck>.sii` | Same UI units, drawn onto a texture in the cab | Parses; not drawn yet |
| Strings | `/locale/<lang>/local*.sii`, `localization.sui` | `key[]` / `val[]`; `@@key@@` in markup looks a key up | Yes |

## The layout script

- Coordinates are in a 1440 x 900 design space, y up, origin at the bottom left. Each unit has
  `coords_l/r/t/b`. The values in the shipped files are already laid out, so the linear layouts do
  not have to be solved again to place a widget where stock places it. Some numbers are written as
  `&xxxxxxxx`: the hex bits of a 32-bit float.
- `my_children` gives the tree, `id` is how the game's code finds a unit, `layer` orders drawing.
- A `ui::text_common` has a `look_template` (a `ui::text_template` name) and a `value` whose
  `|`-separated parts fill `%0`, `%1`, ... A `ui::text` carries its markup directly.
- Markup tags seen in the two advisor scripts: `<align hstyle= vstyle=>`, `<font face= xscale=
  yscale=>`, `<color value=>`, `<img src= width= height= color= xscale=stretch yscale=stretch
  left= right= top= bottom=>` (crop: `pN` is pixels, a plain number is a fraction), `<br>`,
  `<ret>` (back to the start, draw over), `<offset hshift= vshift=>`.
- `ui_gauge` is a needle: a material, a pivot (`xref_pos`, `yref_pos`), and `min` / `max` angles in
  degrees for `value_min` / `value_max`.
- `ui_map` is the rectangle the mini-map is drawn in.

## Route advisor ids (from the scripts; what each shows is from playing the game)

GPS panel, `adviser_gps.sii`, group 1000: 1001 background, 1700 map, 1301 speed with the cruise
speed under it, 1302 speed limit sign, 1101 clock, 1108 / 1104 / 1103 fatigue, 1107 / 1106 time to
the next break, 1200 time to the destination, 1401 zoom key.

Tachometer, `adviser_tachometer.sii`, group 2000: 2001 background, 2101 rpm needle, 2110 the
template of a dial mark, 2180 the template of a dial number, 2301 speed, 2302 gear, 2311 / 2312 cruise, 2403 fuel bar. Lamp bar, layout 1000: 1030
parking brake, 1080 hazard, 1090 beacon, 1060 engine, 2401 / 2405 turn signals, 2402 / 2404 beams.

## Not readable from public knowledge, or not found

- Which state shows or hides a unit, and the text a unit gets, is in the game's code. We bind ids
  to our simulation by hand (`crates/wts-app/src/ui/adviser.rs`).
- The placement of the four world-map background tiles in world coordinates.
- The effect files (`ui.rfx`, `ui.sdf.rfx`) are compiled; our shader for them is our own.
- The mini-map's tilted 3D mode. Ours is top-down.
- How opaque the panels are (the script's colors are opaque, the game's panels are see-through):
  62% is measured from a stock picture.
- Which edge of a needle picture `yref_pos` measures to: the near edge matches a stock picture.
- Discovery state (grey roads until driven). Ours draws every road as not driven yet.
- How far a line break moves down in a text: the font's height above the base line fits a stock picture.

## What `ots play` draws (2026-12-05, second pass the same day)

Code: `crates/wts-app/src/ui/` (`mod.rs` scripts, markup, fonts, icons; `adviser.rs` the two
widgets and the id table; `map.rs` roads, mini-map, world map) on `wts_render::overlay`.

- GPS panel, bottom right: speed and unit, speed limit of the lane under the truck (the last
  road's stays up on junction curves; mph rounded to 5 in ATS), the clock, the mini-map and its
  zoom key (F5, three steps).
- The clock is the world's clock (`daynight.rs`), so the hour and the light agree: `--time 23:00`
  reads "Mon 11:00 pm", T and G move it, Y runs it, and the day name steps when it passes midnight.
  Without `--time` the light is the fixed 13:00 frame and the clock stands at "Mon 1:00 pm".
- The script is laid out with the time-to-destination row (1200) under the map. Without a route
  stock hides that row and the map reaches the panel's bottom; ours does the same, and the zoom key
  moves down with it. There is no route in free play, so the row stays blank as in stock. The
  scripted `--route-follow` route is not passed to the overlay yet.
- Mini-map: flat fill in the game's `road_color` (the color of a road not driven yet: there is no
  profile), no outline, widths by `road_size_factor`, truck in the middle, heading up.
- Tachometer, bottom left: rpm needle, a mark and a number every 500 rpm from 0 (the numbers 5, 10,
  15, 20 are hundreds of rpm, as in stock; they are not a speed scale), speed, gear, fuel bar with
  its pump icon (always full: no fuel simulation), turn-signal arrows and beam lamps from the
  button templates (`/ui/template/button.sii`, `btn.adv_*`: `n_pml` unlit, `p_pml` lit). The low
  beam lamp is lit while the lights are on (L); turn signals and high beam have no source and stay
  unlit. The lamp bar shows the parking brake lamp when the brake is on.
- A line break in a text moves down by the font's "max pixels above the line", and the last line
  keeps the whole `vert_span`. That is measured on the two-line speed texts of a stock picture
  (the script and the font file do not say it).
- World map on M: every road, city names from `/def/city.sii` and every `/def/city.<dlc>.sii`, the
  truck's arrow; drag to move, wheel or PageUp / PageDown to zoom.
- Roads are one static GPU line set from the lane graph (2,002,996 segments, 45.8 MiB), with a
  range per sector, so a frame costs no CPU per road.
- Key help (F1), top left, four lines: every key of `ots play`, the new ones included (H, L, T / G /
  Y, F2, F4). A notice moves under the help when the two would touch.
- `--no-hud` draws no overlay at all, for clean pictures (`OTS_HUD=0` does the same).
  `OTS_HUD=map:EAST,SOUTH,SCALE` opens the world map moved that many metres from the truck at SCALE
  metres per design unit; `OTS_HUD=all` also lights the parking brake lamp. Both are for pictures.
- If the game's files do not load, the plain dashboard of `hud.rs` is drawn instead.

Cost, 60 s scripted drive at Barstow (`just drive-check`), 1920x1080 frame, GPU and CPU shared with
other jobs: by day overlay GPU mean 0.0095 ms, CPU build 22.5 us a frame, 268 quads at most,
nothing dropped; at night (`--time 23:00 --headlights`) 0.0077 ms and 30.8 us, 269 quads. The first
pass measured 0.011 ms and 10 to 12 us on 189 quads; the build time moves with what else the PC is
compiling, so only the quad count is a firm change (the indicators, the pump icon, the "0").
World map open: 0.074 ms close in (12 m per unit), 0.98 ms with the whole country in view (150 m
per unit: more than 40 runs of sectors, so the whole line set is drawn).

### Side by side with stock

Stock on the left, ours on the right, GPS panel above the tachometer, both scaled to 1080p and
doubled. Ours is parked at the same Barstow T-junction.

- Day: `out/ui/advisor_day_side.png` (stock `out/ingame/A_chase.png`).
- Night: `out/ui/advisor_night_side.png` (stock `A:/dev/wts-parity/daynight/stock-2300-interior.png`,
  23:00, lights off; ours 23:00 with the lights on).
- Driving, ours only: `out/ui/advisor_driving.png`. Parking brake lamp and key help, ours only:
  `out/ui/advisor_lamps.png`. No overlay: `out/ui/no_hud.png`.

No new stock capture was made: both stock pictures are the existing ones.

What still differs, defects first. It is the same list by day and at night unless a line says so.

GPS panel (bottom right)
1. Mini-map, whole area: stock is a tilted view in perspective (roads lean toward the top middle
   and get larger toward the bottom); ours is flat, seen from straight above. It needs a projection
   in the overlay's line shader (`wts-render`).
2. Mini-map, middle and bottom middle: stock paints the junction and the road the truck stands on
   yellow (driven), as a filled shape; ours is grey everywhere (no discovery state, no prefab
   shapes).
3. Mini-map, bottom middle and bottom right: ours draws a junction's lane curves as bands, so side
   streets show as a loop and stubs under the main road that stock does not draw there.
4. Mini-map, top middle and right of the junction: stock has the interstate shield "15" and a
   photo-spot icon; ours has no icons.
5. Panel, top right: stock has the rest bar and hours ("14 h" by day, "1 h" at night); ours is
   empty there (no fatigue).
6. Above the panel: stock has the money and job bars; ours has none (other widgets, not built).
7. Speed box, top left, by day: stock's box is clearly lighter than the panel; ours is hard to see
   over a bright scene. At night the two match.
8. Truck arrow, middle: stock's arrow and its halo are flattened by the tilt (the halo is an
   ellipse); ours has a round halo and a taller arrow.
9. Clock, top middle: same place and font. By day stock reads 10:01 and runs; ours stands at 1:00 pm
   because the light is fixed without `--time`.
10. Same in both: panel size and place, map rectangle, speed, unit, limit sign "55", zoom key "F5"
    and magnifier, road color, the width of the five-lane road, the arrow's place.

Tachometer (bottom left)
1. Needle: stock's engine is off (needle at 0); ours idles near 600 rpm. The angle cannot be
   compared in these pairs.
2. Fuel bar, bottom middle: stock lights 6 of 11 marks (the tank's level); ours lights all.
3. Low beam lamp, bottom left: lit green in our night picture; the stock picture has the lights
   off, so the lit look has no stock picture to compare with.
4. Same in both: ring, the five marks, numbers 0 to 20, speed, "mph", gear "N", turn arrows, beam
   icons, pump icon.

Lamp bar (right of the tachometer): the parking brake lamp is drawn; no stock picture has it on, so
it is not compared.

Ours also has the key help box at the top left, which stock does not.

World map, ours only (`out/ui/world_map_near.png` at Barstow, 12 m per unit;
`out/ui/world_map_far.png` moved 60 km east and 40 km north, 150 m per unit). No stock picture was
taken. Defects: no terrain or country background; one grey and one width class for every road; no
shields; no route; a city's name sits at the middle of its map items, which is 4 km north of
Barstow's streets; in the far view names cover roads in the east where cities are dense.

### Cab gauges: not done

The needles and lamps of the cab are bones of the interior's `animated_model`, moved by `.pma`
clips named in `/def/vehicle/truck/<truck>/interior/animations.sui` (`oil_pressure_anim` with its
`_min` and `_max`, `blinker_anim`, `parking_stick_anim` and so on). The engine does not read
skinned models or `.pma` clips yet (`truck_model.rs` notes the model as not drawn), so the cab
shows empty gauge holes. That reader and a skinned draw path come first.

## Sources

- SCS modding wiki, "Documentation/Engine/Units" (SII syntax) and "Documentation/Engine/Game data".
- The header comments of the game's own `.font` files (the glyph table columns).
- `def/map_data.sii` comments (what each color is for).

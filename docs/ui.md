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
- Discovery state (grey roads until driven). Ours draws every road as discovered.

## What `ots play` draws (2026-12-05)

Code: `crates/wts-app/src/ui/` (`mod.rs` scripts, markup, fonts, icons; `adviser.rs` the two
widgets and the id table; `map.rs` roads, mini-map, world map) on `wts_render::overlay`.

- GPS panel, bottom right: speed and unit, speed limit of the lane under the truck (the last
  road's stays up on junction curves; mph rounded to 5 in ATS), clock (game time, starts Monday
  10:00, twenty times real time), the mini-map and its zoom key (F5, three steps).
- Tachometer, bottom left: rpm needle and dial (ends at the engine's limit), speed, gear, fuel bar
  (always full: no fuel simulation). The lamp bar shows the parking brake lamp when it is on.
- World map on M: every road, city names, the truck's arrow; drag to move, wheel or PageUp /
  PageDown to zoom.
- Roads are one static GPU line set from the lane graph (2,002,996 segments, 45.8 MiB), with a
  range per sector, so a frame costs no CPU per road.
- If the game's files do not load, the plain dashboard of `hud.rs` is drawn instead.

Cost, 60 s scripted drive at Barstow, 1920x1080 frame, GPU shared with other jobs: overlay GPU
mean 0.011 ms, CPU build 10 to 12 us a frame, 189 quads at most, nothing dropped. World map
open: 0.077 ms.

### Side by side with stock

`out/ui/side_by_side.png`: stock left (`out/ingame/A_chase.png`), ours right
(`out/ui/advisor_start.png`), both at the Barstow start. Differences, defects first:

GPS panel (bottom right)
1. Mini-map, whole area: stock is a tilted 3D view; ours is flat, seen from straight above.
2. Mini-map, roads: stock draws one thin line per road; ours draws every lane direction and
   junction curve, two to three times as thick, so a junction reads as a grid of lines.
3. Mini-map, colors: stock roads are grey (not driven yet) with one yellow line ahead of the
   truck; ours are all the "driven" orange-yellow.
4. Mini-map, top middle: stock has the interstate shield "15" and a photo-spot icon; ours has no
   icons.
5. Panel, top right: stock has the rest bar and "14 h"; ours is empty there.
6. Above the panel: stock has the money and job bars; ours has none (other widgets, not built).
7. Truck arrow: ours is larger and has a wider white rim.
8. Clock, top middle: same place and font; ours reads 10:00, stock 10:01 (ours does not take the
   game's time).
9. Speed, limit sign "55", zoom key "F5" and magnifier: same place, size and font.

Tachometer (bottom left)
1. Bottom row: stock has turn-signal arrows and fuel icons beside the fuel bar; ours has the bar
   only.
2. Dial ring and marks: stock's grey ring and marks are clearly visible; ours are faint.
3. Needle: stock's engine is off (needle at the start of the dial); ours idles at 600 rpm, so the
   needle sits at "5". The two cannot be compared in this pair.
4. Dial numbers 5, 10, 15, 20, the speed, "mph" and "N": same place, size and font.

Ours also has the key help box at the top left, which stock does not.

World map (`out/ui/world_map.png`), no stock picture taken: no terrain or country background, one
color and width for every road, no shields, no route; city names sit at the middle of the city's
map items, which is 4 km north of Barstow's streets; panning and zooming were not exercised by
the scripted run.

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

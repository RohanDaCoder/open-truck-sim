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
| Fonts | `/font/*.font` plus `<name>_<n>.mat` and `.tobj` | Text file that documents itself in its header comments: signed-distance-field atlases, one line per glyph (atlas rectangle, pen offsets, advance, atlas number) | Yes |
| Icons | `/material/ui/adviser/*.mat`, `/material/ui/map/*.mat`, `/material/ui/*.mat` | `.mat` text (`effect : "ui.rfx"` or `"ui.sdf.rfx"`, one `texture` with a `.tobj`) | Yes; the texture goes to the GPU in its stored format |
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

Tachometer, `adviser_tachometer.sii`, group 2000: 2001 background, 2110 rpm needle, 2101 fuel
needle, 2301 speed, 2302 gear, 2311 / 2312 cruise, 2403 fuel bar. Lamp bar, layout 1000: 1030
parking brake, 1080 hazard, 1090 beacon, 1060 engine, 2401 / 2405 turn signals, 2402 / 2404 beams.

## Not readable from public knowledge, or not found

- Which state shows or hides a unit, and the text a unit gets, is in the game's code. We bind ids
  to our simulation by hand (`crates/wts-app/src/ui_adviser.rs`).
- The placement of the four world-map background tiles in world coordinates.
- The effect files (`ui.rfx`, `ui.sdf.rfx`) are compiled; our shader for them is our own.
- The mini-map's tilted 3D mode. Ours is top-down.
- Discovery state (grey roads until driven). Ours draws every road as discovered.

## Sources

- SCS modding wiki, "Documentation/Engine/Units" (SII syntax) and "Documentation/Engine/Game data".
- The header comments of the game's own `.font` files (the glyph table columns).
- `def/map_data.sii` comments (what each color is for).

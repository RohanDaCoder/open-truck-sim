# Slice defect list: Barstow jobs 9 and 11

The live list of what a driver sees along the two jobs of `docs/slice.md`, ours against stock
ATS at the same pose. Each row has a status and the main commit it was last checked at.

Last full read: 2026-12-06, main at `5454ef0`, 54 poses, release build, shared cook.

## How it is made

- Routes: `ots jobs --city barstow --seed 1`. Job 9 is Bitumen to American Lines, 1.99 km.
  Job 11 is Bitumen to Coastline Mining, 6.59 km. The first 600 m are the same road.
- Poses: `ots probe route X1 Z1 X2 Z2 150 PREFIX` walks the lane route and prints one pose
  every 150 m: `a00` to `a13` for job 9, `b04` to `b43` for job 11. `a00` is the pick-up
  yard, `a13` and `b43` are the delivery yards.
- Chase pairs: `ots parity` takes the stock picture through `rw-run` (1:00 pm, fair weather,
  traffic off), then ours at the pose the game reports. All stock poses are within 0.04 m of
  the pose asked for.
- Cab pairs at ten poses: `ots parity --also cam1` (new) saves the stock seat view as
  `<id>.also1.game.png`. Ours is `ots play --stand POSE --cam seat --preview-truck --still`.
- Reading: Sonnet subagents fill one checklist per pair, the letters A to N below.
- Causes: `ots pick` on the faulty pixel, `ots probe near`, `probe roads`, `probe model`,
  then the code. **Not traced** means the surface is named and nothing more.

Positions are fractions of our frame (x from the left, y from the top). "Frame" is the share
of our frame a defect covers, by eye.

### Rerun after a fix lands

1. Build main, then `ots parity --spots A:/dev/wts-parity/slice/spots.json --out A:/dev/wts-parity/slice --ours-only`
   in the GPU queue. It renders all 54 poses in about 3 minutes.
2. Twelve poses keep a full-size stock picture and get a score: `a00`, `a01`, `a05`, `a11`,
   `a13`, `b04`, `b12`, `b20`, `b27`, `b32`, `b33`, `b43`. dE with the clear sky (was at `5454ef0`), in that
   order: 22.9, 24.2, 19.4, 19.4, 18.2, 12.4, 11.5, 20.5, 11.4, 13.4, 15.1, 13.0 (mean 16.8). With the
   cloudy entry on the same build: 22.9, 24.2, 19.9, 21.7, 18.7, 13.5, 11.1, 19.2, 13.6, 15.4, 15.7,
   13.9 (mean 17.5). `b12` and `b20` score 0.4 and 1.3 worse: little sky in view, and the clear
   entry lights the ground slightly cooler.
3. The other poses keep a 640 px stock half in `preview/<id>.side.jpg`. Pair it with the
   new render (the `now/` folder) and read the row's letter again.

## Where the pictures are

All under `A:/dev/wts-parity/slice/`:

- `now/<id>.jpg`: stock left, ours at `5454ef0` right, 1280 px wide
- `preview/<id>.side.jpg`: the first pairs, ours at `bda7291`
- `preview/<id>.cab.jpg`: cab pairs, stock left, ours right
- `preview/yard-*.jpg`, `job9-start.jpg`: ours alone near the yards, cab and chase
- `pick/`: pick and probe records; `spots.json`: the poses; `scores.tsv`: the twelve scores

## Ranked list

One row is one cause. "Poses" is how many of the 54 pairs show it at `5454ef0`. The order is
poses times frame share, with the road surface first because the truck drives on it.

| # | Letter | Defect | Poses | Frame | Cause | File to change | Status |
|---|---|---|---|---|---|---|---|
| 1 | B | Road pieces at crossings and joints: yellow blocks, cracked white bands, tire-tread bands, "STOP" letters, a hard-edged dark rectangle across the lane | 32 (10 of 14 in town, `b04` to `b06`, `b11`, `b16` to `b21`, `b29`, `b30`, `b32` to `b39`, `b41` to `b43`) | 5 to 25%, on the lane | Road pieces of template prefabs and template roads with `asphalt_granulated_drk.tobj` or `_lgt`, effect `eut2.dif.spec.weight.weight.dif.spec.weight.tsnmapcalc`. The over layer reads another band of the same strip texture through UV set 1 and is mixed in at twice the vertex alpha; stock shows none of it at alpha 0.2 to 0.5 (test by worker `ots-meshattrs2`, `docs/parity-defects.md` row 15, second look). Picked here at vertex alpha 1.00 (`a01`, yellow) and 0.23 (`a13`, letters). The dark rectangles are `/material/special/decal_ground_01.tobj` and `/asset/decal/dirt_decal_04_big.tobj` with effect `eut2.dif.spec.decal.over`, drawn at full strength | `crates/wts-render/shaders/draw.frag` lines 99 to 100 (the `FX_WEIGHT` weight); `crates/wts-render/src/scene.rs:53` (`effect_kind` has no case for `decal.over`) | Open at `5454ef0` |
| 2 | D | Sky a flat, more saturated blue where stock is paler with thin cloud wisps (was: white with cloud) | 41 (`a07`, `b04` to `b43`) | 10 to 15% | Was: one fixed entry of the climate arrays, `VARIANT = 5`, a cloudy sky. `def/climate.sii` gives the climate `clear_skyboxes_count: 3`: entries 0 to 2 are the clear skies, and the stock pictures ran weather 0. Now the count is read and entry 0 is used; of the three it scores closest (mean dE of the 12 scored poses: entry 5 17.5, entry 0 16.8, entry 1 17.3, entry 2 17.0) and its sky patch is nearest stock (`b27`: stock 189 212 255, ours 168 209 255, before 238 248 254). Left: the cloud mask (`skycloud_mask_texture`, `/asset/skybox/shared/m_cl_sky.tobj`) is not drawn, and which of the three clear entries stock picks at a given moment is not known | `crates/wts-render/src/daylight.rs` (`clear_variant`); cloud mask: `crates/wts-render/src/lib.rs` sky pass | Better at this landing: white sky gone at all 12 scored poses; wisps and paleness open |
| 3 | C | Small plants: bare sand where stock has dense dry shrubs; some bushes larger than stock | 31 (`a04`, `b06` to `b08`, `b10`, `b12` to `b20`, `b23` to `b28`, `b30` to `b40`) | 5 to 10%, low contrast | Census row 8. Tufts are the detail sprites, whose density is fitted. The large clumps at `a04` are sprites too: the pick hits only the ground material `sand_stones_shrubs_semidry_01` | `crates/wts-world/src/detail.rs`, `crates/wts-cook/src/billboard.rs` | Better at `add79df` plus branch `claude/ots-plants3` (2026-12-06, 54 poses re-rendered, pairs in `A:/dev/wts-parity/plants3/s3/pair/`). Fixed: bushes on the asphalt at `a04` and on the shoulder at `b27` (band plants now count from the road look's real edge, 8.0 m there, not a fixed 4.5 m); tufts on the paved shoulder at `b20` (tufts count from the road edge and from the prefab ground line); bare cells of mixed ground. Still wrong: `a04` bush at 0.85, 0.40 about twice stock size; `b06`, `b08`, `b10` left verge 0.00 to 0.30, 0.25 to 0.40 nearly bare where stock has green shrubs; `b25` to `b28` right verge 0.75 to 0.95, 0.20 to 0.50 misses the row of tall gray shrubs beside the shoulder; `b24` misses the bush at 0.90, 0.47; `b31` left 0.00 to 0.35, 0.60 to 0.90 gravel where stock has a shrub mass; `b32`, `b34` bushes at 0.70 to 0.95, 0.20 to 0.60 larger and greener than stock's low gray ones; `b39`, `b40` left verge fewer and paler than stock's gray shrubs; everywhere the tufts read paler and less yellow than stock (whole frame is brighter) and stones (`|distance|model` entries) are not grown |
| 4 | H | Pale ragged shoulder and gray patches at the lane edge | 27 (`b04` to `b08`, `b10` to `b29`, `b31`, `b40`) | 3% | Census row 3: road edge layer `asphalt_us.tobj` with effect `eut2.dif.spec.weight.a.decal.over`, which `effect_kind` has no case for (picked twice at `b12`) | First `crates/wts-world/src/terrain.rs` (ground under the strip), then `crates/wts-formats/src/material.rs` `class()` or `scene.rs` `material_info_of` | Open. Tried 12-06 at `cd839cc`: `effect_kind` already gives this effect the right formula (alpha = base alpha times twice the vertex alpha); the fault is its class. `a` + `decal.over` is classed cut-out, so every texel above 0.05 draws at full strength. Classed as blended instead, the strip fades as in stock but the sky shows through it along both road edges at `b12` (blue bands, dE 12.3 to 12.7): there is no ground under the strip, the terrain starts at its outer edge. Not landed. The ground has to reach under the road edge first; then the class change is nine lines (kept in `docs/process.md`, 12-06 renderer) |
| 5 | G | Bright green strips along the road edge, green polygons on the sand | 19 (`a03`, `b04` to `b06`, `b20`, `b21`, `b29`, `b30`, `b32` to `b39`, `b41` to `b43`) | 2 to 12% | Two surfaces. `b20`, `a03`: detail sprites with `grass_dry_1.tobj` and a near-white tint (0.98, 1.0, 0.87) in a dense row at the road edge. `b36`, `b42`: the ground itself (`wy_sagebrushes_dry_sparse.tobj`, `ca_sand.tobj`) drawn green; why is **not traced** | `crates/wts-world/src/detail.rs`; ground: `crates/wts-world/src/terrain.rs` | Open at `5454ef0` |
| 6 | J | Sky-blue flat panels on lawns, lots, curbs and shoulders | 11 (`a00`, `a01`, `a04` to `a07`, `a10`, `a11`, `b04`, `b05`, `b11`) | 1 to 12% | Two causes. `a10`: a generated mesh with `/umatlib/special/none_umat.mat` (effect `eut2.none`) is drawn; it should be skipped. `b05`: a hole, 0 surfaces (census row 4) | `crates/wts-world/src/build.rs` (drop `eut2.none` pieces); holes: `terrain.rs`, `sidewalk.rs` | Open at `5454ef0` |
| 7 | I | Signs, poles and domes in the wrong look: company sign a gray board, purple poles, green domes | 10 (`a02`, `b06`, `b32` to `b37`, `b39`, `b40`) | 2 to 6% | Sign at `b36`: `coastline_mining.tobj` with effect `eut2.building.lvcol.day`. Domes: `factory_props_ibe.tobj`, effect `eut2.dif.spec.tsnmap.a`. Poles: `eut2.dif.spec.mult.dif.iamod.dif.add.env.tsnmap` on a plant model 245 m away. `effect_kind` sends the first two to the plain base-texture case. The fault inside each effect is **not traced** | `crates/wts-render/src/scene.rs:53`, `shaders/draw.frag` | Open at `5454ef0` |
| 8 | L | Rumble strips missing on the shoulders | 7 (`b22` to `b28`) | 4% | Road look `us_tmpl12` names them as an added part: `add_parts_right[]: rmbl` in `def/world/road_look.template.sii`. The template model `/road_template/us/us_2_freeway_one_way.pmd` has the parts `rmbl` and `rmb`. No code reads `add_parts_right`, `add_parts_left` or `overlay_schemes` | `crates/wts-world/src/build.rs` (`bend_template`, the `shown` filter near line 531) and the road look reader in `crates/wts-formats/src/defs.rs` | Open at `5454ef0` |
| 9 | M | Black rectangles in the sky, flat black blocks behind walls | 4 (`a10`, `a11`, `b08`, `b13`) and `b07` | 2 to 6% | `a10`: leaf cards of a cottonwood 240 m away (`cottonwood_difopa.tobj`, effect `eut2.leaves.tsnmapcalc.shadow`) drawn black. Same pattern as the black rocks of trace row 12: right near, black far | `crates/wts-render/src/lib.rs`, shaders | Open at `5454ef0` |
| 10 | N | Thin seam line across the road every template length | 6 (`b23` to `b28`) | 1 to 3% | Where two copies of the road template meet. **Not traced** past the mesh (generated mesh, `asphalt_us.tobj`) | `crates/wts-world/src/build.rs` (`bend_template`) | Open at `5454ef0` |
| 11 | F | Pale ice-blue boxes on the verges | 3 (`b27`, `b28`, `b30`); 7 at `bda7291` | 2 to 5% | Detail sprites with `/asset/vegetation/grass/shrubs_3.tobj`, effect `eut2.leaves`, tint 0.47, 0.60, 0.51, drawn as solid quads. Whether the texture or its alpha is lost is **not traced** | `crates/wts-world/src/detail.rs` | Better at `5454ef0` (fewer poses; no fix named for it) |
| 12 | K | Railcars and yard vehicles missing | 1 (`b40`); 10 at `bda7291` | 2% | Parked cars now stand in town (`4344ec7`, hookup and parked vehicles). Railcars behind the fence at the Coastline Mining approach are still missing; not picked | `crates/wts-world/src/items.rs` | Better at `5454ef0` |
| 13 | A | Hill texture over the sky or the whole view, scene dark | 0; 10 at `bda7291` | was 100% | A far model item drawn at the wrong node | fixed by `a63fe28` (far models stand at node i+1) | Fixed at `5454ef0`: `b22` to `b31` show road, light and sky |
| 14 | E | Town asphalt darker and patchier overall | 1 (`b43`); 6 at `bda7291` | 30% at `b43` | The patches are the decals of row 1 (`dirt_decal_04_big.tobj` picked at `a05`, `decal_ground_01.tobj` at `a09`). Counted there | as row 1 | Merged into row 1 |

Other things seen once or twice, none traced: a striped garden wall at `a00` (0.10, 0.35),
orange mesh fence at `a13` (0.10, 0.40), bushes standing on the road at `b25` (0.80, 0.30),
a raised pale curb at `b31` (0.20, 0.70), red polygons on the ground at `b41` and `b42`
(0.10, 0.55; the road piece `asphalt_concrete.tobj`).

## Cab pairs

Ten poses: `a00`, `a01`, `a05`, `a10`, `a13`, `b12`, `b20`, `b27`, `b36`, `b43`.

The stock pictures show a Peterbilt 389, not a W900. Preview mode starts from
`def/initial_save/preview/vehicle.sui`, which includes `peterbilt_389.sui`: chassis `long`,
cabin `exclusive`, interior `hi_std`, mirror `shape03`, paint `color2`. The first cab pairs
set that truck against our W900, so their dashboard, mirror and vent rows were a comparison
gap and are gone. `ots play --preview-truck` (new) reads the same file and builds the same
truck and parts. The 389 did not load before: its chassis part carries one wheel under two
locator suffixes, fixed in `crates/wts-drive/src/data.rs`.

With the same truck on both sides the cab, dashboard, windshield post and mirror arm line up
in all ten pairs. What still differs, the same way in all ten:

| Position | Stock | Ours | Cause | File to change | Status |
|---|---|---|---|---|---|
| 0.55, 0.62, 5% | Saturated red hood | Pale pink hood | Same paint file on both sides (`color2.sii`, 0.18 0.00 0.00). The truck's rear is the right red in chase views, so it is the hood seen at a shallow angle: reflection or fresnel on the paint material. **Not traced** | truck paint material in `crates/wts-render/shaders/draw.frag` | Open at this landing |
| whole frame | Sunlit sand and road bright, cab roof dark | World through the glass about a stop darker, cab lining lighter | Seat-view exposure: ours uses the outside exposure curve; what stock adapts to inside the cab is not read | `crates/wts-render/src/daylight.rs` (exposure) | Open at this landing |
| 0.02, 0.55, 3% | Red mirror housing and glass at the left edge | A flat pale pane; the glass shows plain sky | Mirror `shape03.sii` is placed, its glass picture is not what stock shows. **Not traced** | `crates/wts-app/src/mirrors.rs` | Open at this landing |
| 0.12, 0.90, 4% | Dark perforated air cleaner | Bright chrome cylinder with a blue reflection | Environment reflection too strong on chrome from the seat. **Not traced** | truck materials in `draw.frag` | Open at this landing |
| 0.52, 0.75, 2% | Dark displays | Orange display and map screen lit | Ours draws the dashboard displays lit at 1:00 pm | `crates/wts-app/src/truck_model.rs` (dashboard display parts) | Open at this landing |

## Per pose at `5454ef0`

Letters of the ranked list seen at each pose (`now/<id>.jpg`).

| Pose | Letters | Pose | Letters | Pose | Letters |
|---|---|---|---|---|---|
| `a00` 0 m | J | `b08` 1200 m | C D H M | `b26` 3900 m | C D H L N |
| `a01` 150 m | B J | `b09` 1350 m | D | `b27` 4050 m | C D F H L N |
| `a02` 300 m | B I | `b10` 1500 m | C D H | `b28` 4200 m | C D F H L N |
| `a03` 450 m | B G | `b11` 1650 m | B D H J | `b29` 4350 m | B D G H |
| `a04` 600 m | C J | `b12` 1800 m | C D H | `b30` 4500 m | B C D F G |
| `a05` 750 m | J | `b13` 1950 m | C D H M | `b31` 4650 m | C D H |
| `a06` 900 m | B J | `b14` 2100 m | C D H | `b32` 4800 m | B C D G I |
| `a07` 1050 m | B D J | `b15` 2250 m | C D H | `b33` 4950 m | B C D G I |
| `a08` 1200 m | B | `b16` 2400 m | B C D H | `b34` 5100 m | B C D G I |
| `a09` 1350 m | none seen | `b17` 2550 m | B C D H | `b35` 5250 m | B C D G I |
| `a10` 1500 m | B J M | `b18` 2700 m | B C D H | `b36` 5400 m | B C D G I |
| `a11` 1650 m | B J M | `b19` 2850 m | C D H | `b37` 5550 m | B C D G I |
| `a12` 1800 m | B | `b20` 3000 m | B C D G H | `b38` 5700 m | B C D G |
| `a13` 1950 m | B | `b21` 3150 m | B D G H | `b39` 5850 m | B C D G I |
| `b04` 600 m | B D G H J | `b22` 3300 m | D H L | `b40` 6000 m | C D H I K |
| `b05` 750 m | B D G H J | `b23` 3450 m | C D H L N | `b41` 6150 m | B D G |
| `b06` 900 m | B C D G H I | `b24` 3600 m | C D H L N | `b42` 6300 m | B D G |
| `b07` 1050 m | C D H M | `b25` 3750 m | C D H L N | `b43` 6450 m | B D E G |

## Fix order

1. Row 1. It is on the lane at ten of fourteen town poses and on the last 1.6 km of job 11.
2. Row 2 is better. The cloud mask is not what is left (renderer, 12-06): `skycloud_mask_texture` of every clear entry is `/asset/skybox/shared/m_cl_sky.tobj`, 1024x256 in the sky panorama layout, and holds no cloud shapes: red, green and blue are black above and a white band at the horizon (from about 8% of the height above the bottom), alpha is white below a quarter of the height. So it can only limit or fade something toward the horizon; it cannot draw wisps. The wisps and paler blue have to come from the sky texture itself (`clear_01_40_g.tobj`) or how it is shaded; not traced further.
3. Rows 3, 5 and 11 are one file (`detail.rs`).
4. Rows 4 and 7 are one function (`effect_kind`).

## Not done

- The stock chase pictures of `a10` and `b36` from the second capture are dimmed ("dozing"
  overlay) and are not scored; their first previews are good.
- 42 poses have no full-size stock picture any more, so they are read by eye, not scored.
- Parts marked **not traced** have a surface and no cause.
- Which of the three clear sky entries stock picks at a given moment (row 2) is not known; entry 0 is a fit.
- The route advisor (money and damage rows, rest indicator, tilted mini-map) has its own defect list by position: `docs/ui.md`, "Route advisor against stock, pass of 2026-12-06 (tilted map, money, damage, rest)".

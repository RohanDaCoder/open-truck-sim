# Slice defect list: Barstow jobs 9 and 11

The live list of what a driver sees along the two jobs of `docs/slice.md`, ours against stock
ATS at the same pose. Each row has a status and the main commit it was last checked at.

Last full read: 2026-12-06, main at `8239a76`, 54 chase pairs and 10 cab pairs, release build,
shared cook. All 54 poses now have a full-size stock picture and a score.

## What the first two reads got wrong

Every census picture before `7992cf9` came from one `ots parity` process drawing many poses.
In such a process every pose after the first drew second-layer textures from the wrong GPU
slot (`set_scene` and `add_chunk` remapped only the base texture; found and fixed by the mesh
worker). Rows that were only this fault, and are gone on the fixed build:

- the yellow blocks and cracked white bands on road pieces (old row 1, most of its 32 poses);
- the pale ragged shoulder (old row 4, 27 poses, now 2);
- the pale ice-blue boxes on verges (old row 11);
- the green strips along the road edge at most poses (old row 5, 19 poses, now 2).

The causes written for those rows (the `FX_WEIGHT` weight, the missing `decal.over` case)
were wrong for the pictures; they were read off the wrong textures.

## How it is made

- Routes: `ots jobs --city barstow --seed 1`. Job 9 is Bitumen to American Lines, 1.99 km.
  Job 11 is Bitumen to Coastline Mining, 6.59 km. The first 600 m are the same road.
- Poses: `ots probe route X1 Z1 X2 Z2 150 PREFIX` prints one pose every 150 m: `a00` to `a13`
  for job 9, `b04` to `b43` for job 11. `a00` is the pick-up yard, `a13` and `b43` the
  delivery yards.
- Chase pairs: `ots parity` takes the stock picture through `rw-run` (1:00 pm, weather 0,
  traffic off), then ours at the pose the game reports.
- Cab pairs at ten poses: `ots parity --also cam1` saves the stock seat view as
  `<id>.also1.game.png`. Ours is `ots play --stand POSE --cam seat --preview-truck --still`,
  one process per pose.
- Reading: Sonnet subagents fill one checklist per pair; twelve pairs and three cab pairs
  were checked by the author, and the counts below use the corrected letters.

Positions are fractions of our frame (x from the left, y from the top).

### Rerun after a fix lands

1. Build main, then `ots parity --spots A:/dev/wts-parity/slice/spots.json --out A:/dev/wts-parity/slice --ours-only`
   in the GPU queue: all 54 poses in about 3 minutes, scores in `scores.tsv`.
2. dE at `8239a76`, mean of 54: 14.2. The twelve poses scored since the first read (`a00`,
   `a01`, `a05`, `a11`, `a13`, `b04`, `b12`, `b20`, `b27`, `b32`, `b33`, `b43`): 22.9, 20.5,
   17.9, 17.9, 17.3, 12.4, 12.3, 13.4, 12.5, 10.5, 14.9, 11.4, mean 15.3. At `3abe5f0` they
   were 22.9, 24.2, 19.4, 19.4, 18.2, 12.4, 11.5, 20.5, 11.4, 13.4, 15.1, 13.0, mean 16.8.
   `b12` (+0.8) and `b27` (+1.1) score worse; the cause is not separated (plants, exposure and
   curve changes landed together).
3. `b39` (21.6, ours 16.8 L lighter) is a dimmed stock frame; do not read its score.

## Where the pictures are

All under `A:/dev/wts-parity/slice/`:

- `now/<id>.jpg`: stock left, ours at `8239a76` right, 1280 px wide
- `<id>.side.png`, `<id>.game.png`, `<id>.ours.png`: full size
- `preview/<id>.cab.jpg`: cab pairs, stock left, ours right
- `prev/`: ours at `3abe5f0`, for before and after
- `spots.json`: the poses; `scores.tsv`: the scores

## Ranked list at `8239a76`

One row is one cause. "Poses" is how many of the 54 pairs show it. Largest first, the road
surface ahead of the rest because the truck drives on it.

| # | Defect | Poses | Where | Cause | File to change | Status |
|---|---|---|---|---|---|---|
| 1 | Sky a flat saturated blue where stock is paler with haze at the horizon and thin cloud | 40 (`b04`, `b08` to `b43`) | top 10 to 15% | The clear entry of the climate is in use since `3abe5f0`. The cloud mask (`skycloud_mask_texture`, `/asset/skybox/shared/m_cl_sky.tobj`) is not drawn, and the horizon haze is weaker | sky pass in `crates/wts-render/src/lib.rs` | Better (was white with cloud); open |
| 2 | Small plants: bare sand or sparse tufts where stock has dense dry shrubs (`b12`, `b20`, `b22`, `b24`, `b25`, `b35`, `b36`); bushes larger and greener than stock (`a02`, `a04`, `b27`, `b32` to `b34`, `b38`); one bush on the shoulder or lane edge (`a08` 0.35, 0.40; `b27` 0.65, 0.90) | 18 | verges, 5 to 15% | Detail sprites and band plants; density is fitted. The plants step `0266fff` changed only bands a quad paints off | `crates/wts-world/src/detail.rs`, band plants | Open at `8239a76`; no pose here changed with `0266fff`. The plants worker's `ecbb36b` landed after this read and reports the bushes on the asphalt at `a04` and on the shoulder at `b27` and the tufts on the paved shoulder at `b20` fixed (band plants count from the road look's real edge); its own list of what is left: `b06`, `b08`, `b10` left verge nearly bare, `b25` to `b28` right verge misses the tall gray shrubs, `b32`, `b34` bushes larger and greener than stock. Not re-read here |
| 3 | Dark ribbed bands on the lane where stock has plain asphalt (`a00` 0.40, 0.50; `a01` 0.25, 0.85; `a13` 0.33, 0.85; `b04`, `b05`, `b07`, `b42`, `b43` 0.30, 0.70), and black hashes over the double yellow center line (`b32` 0.45, 0.80; `b40` 0.35, 0.60) with a ribbed band on the right shoulder where stock has none (`b40`) | 10 | on the lane, 2 to 8% | What is left of old row 1 after the texture-slot fix. Traced 12-06: road submeshes 1, 2, 4 of meshes 615, 1201, 469, 640, 1037 carry `decal_ground_01.tobj` (decal.over, `/automat/af/af015b13e607500c.mat`) and `road_lines.tobj`. The look is `road.us_tmpl19` (template `us_1-1_country_1`), whose `add_parts_right[]` lists `rmb_c` and `rmb`. At 5454ef0 (before 7826cbb and a4acc8d) `b40` showed a plain double yellow with no hashes, so the add-parts drawing made the hashes and the shoulder band. Still unknown: the rule that decides which parts a stock look shows (freeway looks show the strip, country looks do not). First test: skip `rmb`/`rmb_c` for `us_tmpl19`, rerun `b40`, `b32` | `crates/wts-world/src/build.rs` (reads `add_parts_right/left`, about line 1298; owner: the worker of a4acc8d) | Open |
| 4 | Railcars, trains and parked vehicles behind the fence missing | 9 (`b32` to `b37`, `b39`, `b40`, `b43`) | 0.05 to 0.40, 0.20 | Not picked. Seen now that these poses have full-size stock pictures | `crates/wts-world/src/items.rs` | Open |
| 5 | Sky-blue flat panels: on the lawn (`a01` 0.90, 0.58), on the road where stock has a sand patch (`b04`, `b05` 0.20, 0.60, `b11` 0.70, 0.47), thin blue curb outlines (`a11`, `a12` 0.90, 0.60 to 0.95) | 6 | 1 to 4% | `a10` earlier: a generated mesh with `/umatlib/special/none_umat.mat` (effect `eut2.none`) is drawn. Traced 12-06: `a01` has holes with 0 pickable surfaces in the ground near (-95776, 13252), so the blue is the sky showing through a missing ground piece. The road patches (`b04`, `b05`, `b11`) are not traced yet | `crates/wts-world/src/terrain.rs` (ground hole), `crates/wts-world/src/build.rs` (`eut2.none` pieces) | Open; `a00`, `a04` to `a07`, `a10` are clear now |
| 6 | Black shapes: a row of black blobs on the horizon (`b25`, `b27` 0.50, 0.10; `b30` 0.80, 0.10), black boxes in the sky (`b11` 0.85, 0.03), a black blob in the yard (`b43` 0.30, 0.10) | 5 | 1 to 3% | Far leaf cards and far models drawn black, as in the old row 9 (`cottonwood_difopa.tobj`, effect `eut2.leaves.tsnmapcalc.shadow`). Rejudged on 634b87c (after cecb43a): the row of black blobs on the horizon is still there at `b25`/`b27`; not traced to a mesh yet (`OTS_SIM_WHAT` near the horizon point is the next step) | `crates/wts-render/src/lib.rs`, shaders | Open |
| 7 | Company sign a blank gray board | 4 (`b35` to `b38`) | 0.92, 0.15 to 0.40 | `coastline_mining.tobj` with effect `eut2.building.lvcol.day`, sent to the plain base-texture case; the fault inside is **not traced** | `crates/wts-render/src/scene.rs` (`effect_kind`), `shaders/draw.frag` | Open; the green domes and purple poles of the old row are gone |
| 8 | Dark pit in the ground beside the road | 5 (`b33`, `b34`, `b36` to `b38`) | 0.85, 0.30 | Traced 12-06: terrain mesh 969 submesh 2 (`wy_sagebrushes_dry_sparse_height.mat`) has black side walls, probable cause: a terrain cell edge drawn without a matching neighbor (not tested) | `crates/wts-world/src/terrain.rs` | New |
| 9 | Green polygons on the yard ground | 2 (`b43` 0.30 and 0.50, 0.30; `b33` ditch edge 0.70, 0.40) | 1 to 3% | The ground itself drawn green (`wy_sagebrushes_dry_sparse.tobj`, `ca_sand.tobj` picked earlier); **not traced** | `crates/wts-world/src/terrain.rs` | Open |
| 10 | Pale ragged patch at the lane edge | 2 (`b05` 0.50, 0.40; `b40` 0.10, 0.90) | 1% | **Not traced** on the fixed build | - | Nearly gone. Renderer note 12-06: the cause found at `cd839cc` is the class of `eut2.dif.spec.weight.a.decal.over` (cut-out, so the soft edge draws at full strength). Classed blended, the sky shows through the strip along both road edges (no ground under it), so that change waits for the ground |
| 11 | Orange netting on the left curb | 1 (`a13` 0.05, 0.50) | 2% | Traced 12-06: generated mesh 2401 submesh 13 at (-96325.3, 20.7, 11923.9), texture `ut_fence_construction.tobj`, effect `eut2.dif.spec.shadow.a`. Probable cause: the fence texture alpha is not applied for this effect, so the orange base shows (not tested) | `crates/wts-render/src/lib.rs` (alpha test for `.a` effects) | Open |
| 12 | Thin seam line across the road | 1 seen (`b27` 0.50, 0.62) | 1% | Where two copies of the road template meet | `crates/wts-world/src/build.rs` (`bend_template`) | Open |

Fixed since the first read:

- Hill texture over the road, `b22` to `b31`: fixed by `a63fe28`; confirmed again here and by
  the renderer worker on `ab47d2e`.
- Rumble strips missing on the freeway shoulders, `b22` to `b28`: fixed by `7826cbb`; all
  seven poses show them.
- The "STOP" letters at `a13` were never a defect: stock paints them, the truck hides them.

## Brightness

All pictures are at 1:00 pm, so nothing here says whether it changes with the hour.

- Chase view, a road patch at 0.27, 0.65 (sRGB mean, ours over stock): `a01` 1.11, `a05` 0.85,
  `b12` 0.84, `b20` 0.83, `b27` 0.87, `b36` 0.89, `b43` 0.98. Ours is darker on open road and
  about equal in the yards. Whole-frame lightness: ours 0.6 L darker on the mean of 54.
- Cab view, a road patch at 0.42, 0.55: `a00` 1.06, `a01` 1.12, `a05` 1.10, `a10` 1.12,
  `a13` 1.19, `b12` 1.02, `b20` 1.11, `b27` 1.02, `b36` 0.97, `b43` 0.92. Ours is 2 to 19%
  lighter in town and equal or darker on the open road. It is not a uniform 1.3 times.

## Cab pairs at `8239a76`

Ten poses: `a00`, `a01`, `a05`, `a10`, `a13`, `b12`, `b20`, `b27`, `b36`, `b43`.

The stock pictures show a Peterbilt 389, not a W900. Preview mode starts from
`def/initial_save/preview/vehicle.sui`, which includes `peterbilt_389.sui`: chassis `long`,
cabin `exclusive`, interior `hi_std`, mirror `shape03`, paint `color2`.
`ots play --preview-truck` reads the same file and builds the same truck and parts.

With the same truck on both sides the cab, dashboard, windshield post and mirror arm line up
in all ten pairs. What still differs, the same way in all ten:

| Position | Stock | Ours | Cause | File to change | Status |
|---|---|---|---|---|---|
| 0.55, 0.65, 5% | Red hood that changes with the light: 187 10 3 at `b12`, 142 13 9 at `a13`, 185 106 108 at `a01` | The same pink at every pose: 188 126 170 | Same paint file on both sides (`color2.sii`). Ours adds a fixed pale reflection from the seat; stock's reflection follows the surroundings. **Not traced** | truck paint material in `crates/wts-render/shaders/draw.frag` | Open |
| 0.50, 0.08, 10% | Roof lining 42 46 54 | 24 28 34, about 0.6 times | Cab interior light | `crates/wts-render/shaders/draw.frag` (interior parts) | Open |
| 0.02, 0.55, 3% | Red mirror housing and glass at the left edge | A flat pale pane; the glass shows plain sky | Mirror `shape03.sii` is placed; its glass picture is not what stock shows. **Not traced** | `crates/wts-app/src/mirrors.rs` | Open |
| 0.12, 0.90, 4% | Dark perforated air cleaner | Bright chrome cylinder with a blue reflection | Environment reflection too strong on chrome from the seat. **Not traced** | truck materials in `draw.frag` | Open |
| 0.52, 0.75, 2% | Dark displays | Orange display and map screen lit | Ours draws the dashboard displays lit at 1:00 pm | `crates/wts-app/src/truck_model.rs` (dashboard display parts) | Open |

## Fix order

1. Row 3: it is on the lane. Trace which template parts the bands are.
2. Row 1: the cloud mask and horizon haze, in view for three quarters of the drive. Renderer note 12-06: `skycloud_mask_texture` of every clear entry is `/asset/skybox/shared/m_cl_sky.tobj` (1024x256, sky panorama layout) and holds no cloud shapes: rgb black above with a white band at the horizon, alpha white below a quarter of the height. It can only fade something toward the horizon (the haze, likely); the thin cloud has to come from the sky texture or its shading.
3. Row 2: plants, one file family.
4. Row 4: railcars and yard vehicles along the last 1.6 km of job 11.

## Not done

- Rows marked **not traced** have a position and no cause.
- The per-pose letters come from quick subagent reads; twelve chase pairs were checked by the
  author. Counts for rows 2, 4 and 6 can be off by a few poses.
- Brightness is measured at one hour only.
- The Peterbilt 389 was stood at ten poses, not driven.
- The stock chase picture of `b39` is a dimmed frame and its score is not read.
- The route advisor (money and damage rows, rest indicator, tilted mini-map) has its own defect list by position: `docs/ui.md`, "Route advisor against stock, pass of 2026-12-06 (tilted map, money, damage, rest)".

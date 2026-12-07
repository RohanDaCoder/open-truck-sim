# Slice defect census: Barstow jobs 9 and 11 (2026-12-06)

What a driver sees along the two jobs of `docs/slice.md`, ours against stock ATS at the same
pose. Engine: `coord-batch5` at `bda7291` plus the two tools of this branch, release build,
shared cook. No engine code was changed apart from the paint flag and the route probe.

## How it was made

- Routes: `ots jobs --city barstow --seed 1`. Job 9 is Bitumen to American Lines, 1.99 km.
  Job 11 is Bitumen to Coastline Mining, 6.59 km. The first 600 m are the same road.
- Poses: `ots probe route X1 Z1 X2 Z2 150 PREFIX` (new) walks the lane route and prints one
  pose every 150 m. 14 poses for job 9 (`a00` to `a13`) and 40 for job 11 (`b04` to `b43`).
  `a00` is the pick-up yard, `a13` and `b43` are the two delivery yards.
- Pictures: `ots parity` takes the stock picture through `rw-run` (1:00 pm, fair weather,
  traffic off, chase camera), then ours at the pose the game reports. All 51 stock poses are
  within 0.1 m of the pose asked for.
- Not pictured: `b04`, `b32`, `b33` (the game run ended before them) and `a11` (the stock
  frame is a black loading screen). 50 pairs were read.
- Cab view: `ots parity` has one camera and draws no truck. The cab and chase pictures of
  ours come from `ots play --at POSE --preview-paint --trailer --script` near the three yards.
  They have no stock partner.
- Causes: `ots pick` on the faulty pixel (records in `pick/`), `ots probe near` for map
  items, then the code that handles that mesh or effect. **Not traced** means the surface is
  named and nothing more.
- Paint: `ots play --preview-paint` (new) paints the truck as the game's preview truck, the one
  the stock pictures show. Both job runs print `0.18 0.00 0.00`.

Positions are fractions of our frame (x from the left, y from the top). "Frame" is the share
of our frame a defect covers, by eye.

## Where the pictures are

All under `A:/dev/wts-parity/slice/`:

- `preview/<id>.side.jpg`: stock left, ours right, 1280 px wide
- `preview/yard-pickup.jpg`, `yard-aml.jpg`, `yard-cm.jpg`: ours, cab left, chase right
- `preview/job9-start.jpg`: ours at the job 9 start with the trailer
- `crops/a01-crossing.jpg`, `crops/a12-crossing.jpg`
- `pick/<id>-<name>.txt`: pick records; `pick/near-b27.txt`: map items round `b27`
- `spots.json`: the poses

## Ranked list

One row is one cause. "Poses" is how many of the 50 pairs show it, so it is the share of the
drive it is on screen. The order is poses times frame share.

| # | Defect | Poses | Frame | Cause | File to change |
|---|---|---|---|---|---|
| 1 | Hill texture fills the sky or the whole view; the scene under it is dark and gray-green | 10 (`b22` to `b31`, 1.5 km of job 11) and the Coastline Mining yard | 100%. At `b22` and `b27` the camera is inside the surface and the road is gone | A `FarModel` item (`/model/rock/hills/mountains1_semidry.tobj`, effect `eut2.dif.spec.tsnmapuv`) is drawn at every distance. The pick hits it 0.3 m from the camera at `b22`, 6.5 m at `b27`, and it is the only surface on the sky ray at `b23`. The dark ground under it is its sun shadow. The item has a box (`half_size`) and child items, which the build ignores. The nearest far model items are at -98338.0, 11605.8 (flags 0x0) and -98573.0, 11657.6 (flags 0x2). Which rule hides it near the road in stock is **not traced**. Census rows 1 and 5 are the same cause | `crates/wts-world/src/items.rs:513` (the `FarModel` arm); `crates/wts-world/src/visibility.rs` already has the box test for visibility areas |
| 2 | Road pieces at crossings and joints: yellow blocks, cracked white bands, tire-tread bands, "STOP" letters, a median with a manhole, a hard dark seam across the lane | 27 (11 of 13 in town, `b06`, `b11`, `b20`, `b21`, `b29`, `b30`, `b34` to `b43`) | 5 to 30%, on the lane the truck drives | Two surfaces, both parts of template prefabs. Road pieces with `/material/road/road_template/us/asphalt_granulated_drk.tobj` or `_lgt` (effect `eut2.dif.spec.weight.weight.dif.spec.weight.tsnmapcalc`) are drawn with their stored UVs, so one copy of the atlas covers the piece (trace row 15 of `docs/parity-defects.md`). Over them lies `/material/special/decal_ground_01.tobj` (effect `eut2.dif.spec.decal.over`), drawn at full strength | `crates/wts-world/src/build.rs` where template prefab pieces are cooked (near the stand-in swap at line 454) for the UVs; `crates/wts-render/src/scene.rs:53` (`effect_kind`) and `draw.frag` for the decal weight |
| 3 | Small plants: bare sand where stock has dense dry shrubs; far hills smooth; a few bushes and tree clumps larger than stock | 37 (4 in town, `b05` to `b21`, `b23` to `b31`, `b34` to `b40`) | 10 to 15%, low contrast | Census row 8. Tufts are the detail sprites, whose density is fitted. The oversized clumps at `a04` are not models: the pick hits only the ground material `sand_stones_shrubs_semidry_01`, so they are sprites too | `crates/wts-world/src/detail.rs`, `crates/wts-cook/src/billboard.rs` (plants worker) |
| 4 | Sky white with cloud where stock is clear blue | 20 (`b05` to `b21`, `a06`, `a12`, `b34`) | 8% | **Not traced.** Both sides ran fair weather at 1:00 pm. Ours draws a cloud layer stock does not show | `crates/wts-render/src/sky.rs`, `shaders/sky.frag` |
| 5 | Town asphalt darker and patchier than stock | 6 (`a00`, `a05`, `a06`, `a07`, `a09`, `a12`) | 15 to 25% | **Not traced.** Road surface `asphalt_granulated_drk`, the two-layer weight effect of row 2. The second layer and the vertex weight are the likely part | `crates/wts-render/shaders/draw.frag` (`surface()`) |
| 6 | Pale ice-blue boxes scattered on the verges | 7 (`b23` to `b31`) | 3 to 10% | Detail sprites with `/asset/vegetation/grass/shrubs_3.tobj`, effect `eut2.leaves`, tint 0.47, 0.60, 0.51 (picked at `b23` and `b29`). They draw as solid quads. Whether the texture or its alpha is lost is **not traced** | `crates/wts-world/src/detail.rs` |
| 7 | Bright green strips along the road edge, green polygons on the sand | 16 (`a03`, `b05`, `b06`, `b20`, `b21`, `b29`, `b30`, `b34` to `b39`, `b41` to `b43`) | 2 to 7% | Two surfaces. At `b20` and `a03`: detail sprites with `grass_dry_1.tobj` and a near-white tint (0.98, 1.0, 0.87) in a dense row at the road edge. At `b36` and `b42`: the ground itself (`wy_sagebrushes_dry_sparse.tobj`, `ca_sand.tobj`), drawn green; **not traced** | `crates/wts-world/src/detail.rs`; ground: `crates/wts-world/src/terrain.rs` |
| 8 | Pale ragged shoulder and gray worn patches at the lane edge | 15 (`b06` to `b19`, `b31`) | 3% | Census row 3, still there: road edge layer `asphalt_us.tobj` with effect `eut2.dif.spec.weight.a.decal.over`, which `effect_kind` has no case for (picked twice at `b12`) | `crates/wts-render/src/scene.rs:53` |
| 9 | Signs, poles and buildings in the wrong look: company sign a gray board, purple poles, green domes, shop fronts, fences and walls that differ | 11 (`a00`, `a01`, `a06`, `a08`, `a09`, `b05`, `b06`, `b35`, `b36`, `b38`, `b43`) | 2 to 8% | Sign at `b36`: `/model/sign/company_logos/coastline_mining/coastline_mining.tobj` with effect `eut2.building.lvcol.day`, drawn gray. Domes: `factory_props_ibe.tobj`, effect `eut2.dif.spec.tsnmap.a`. Poles: `eut2.dif.spec.mult.dif.iamod.dif.add.env.tsnmap` on a plant model 245 m away. The fault inside each effect is **not traced** | `crates/wts-render/src/scene.rs`, `shaders/draw.frag` |
| 10 | Sky-blue flat panels on lawns, lots and curbs | 7 (`a01`, `a05`, `a10`, `a11`, `a12`, `b05`, `b11`) and the American Lines yard | 2 to 12% | Two causes. `a10`: a generated mesh with `/umatlib/special/none_umat.mat` (effect `eut2.none`) is drawn; it should be skipped. `b05`: a hole, 0 surfaces (census row 4) | `crates/wts-world/src/build.rs` (drop `eut2.none` pieces); holes: `terrain.rs`, `sidewalk.rs` |
| 11 | Parked cars, trucks and railcars missing | 10 (`a05`, `a09`, `a10`, `a12`, `b34`, `b36`, `b37`, `b39`, `b40`, `b43`) | 2 to 5% | Trace row 11: mover and hookup items are not placed. Railcars behind the fence were not picked | `crates/wts-world/src/items.rs` (new work) |
| 12 | Rumble strips missing on the shoulders | 6 (`b21`, `b23` to `b26`, `b28`) | 2% | **Not traced** | `crates/wts-world/src/build.rs` (road edge) |
| 13 | Black rectangles in the sky, dark flat blocks behind walls | 5 (`a10`, `b05`, `b07`, `b08`, `b11`), pick-up and American Lines yards | 1 to 5% | `a10`: leaf cards of a cottonwood 240 m away (`cottonwood_difopa.tobj`, effect `eut2.leaves.tsnmapcalc.shadow`) drawn black. Same pattern as the black rocks of trace row 12: right near, black far | `crates/wts-render/src/lib.rs`, shaders (look worker) |
| 14 | Thin seam line across the road | 3 (`b23`, `b24`, `b28`) | 1% | **Not traced** | not known |

Cab and yard pictures of ours (no stock partner, so listed apart):

| Picture | Position | Defect | File to change |
|---|---|---|---|
| `yard-pickup.jpg`, `yard-aml.jpg`, cab | 0.03, 0.40 | Left mirror is a flat pale panel; the round mirror below it is black | `crates/wts-app/src/mirrors.rs`, **not traced** |
| `yard-pickup.jpg`, cab | 0.70 to 0.95, 0.15 | Tree leaves end in square steps | plants worker's files |
| `yard-aml.jpg`, chase | 0.80 to 0.87, 0.55 to 0.95 | Blue strip along the right curb for 40 m (row 10) | as row 10 |
| `yard-aml.jpg`, cab | 0.80, 0.50 | Shop windows flat black | **not traced** |
| `yard-cm.jpg`, cab and chase | top half | Hill texture across the sky, scene dark (row 1) | as row 1 |
| `job9-start.jpg` | 0.45, 0.60 | Flatbed deck flat white with no load; the chase camera sits about 25 m behind the cab, so the truck is small | freight worker's files |

## Per pose

Up to four defects each, largest first. The number in brackets is the row of the ranked list.

### Job 9, Bitumen to American Lines

| Pose | Defects by position |
|---|---|
| `a00` 0 m | 0.50, 0.45 road paler and smoother than stock, 25% [5]. 0.88, 0.30 fence lower, a trampoline and shed behind it [9]. 0.93, 0.62 extra boxes, crates and cones. 0.45, 0.10 hills and sky where stock has a tree wall [3] |
| `a01` 150 m | 0.50, 0.50 yellow blocks and tread bands across the crossing, 30% [2]. 0.90, 0.55 blue panel on the lawn [10]. 0.25, 0.70 double yellow line missing [2]. 0.20, 0.20 plain gray building where stock has a fence and low buildings [9] |
| `a02` 300 m | 0.88, 0.45 bush clumps taller and denser, 8% [3]. 0.60, 0.30 yellow and white patches at the far crossing [2]. 0.05, 0.30 poles and signs missing |
| `a03` 450 m | 0.20, 0.35 underpass slope darker. 0.10, 0.30 fewer bushes [3]. 0.75, 0.70 white turn arrow stock does not show [2]. 0.10, 0.75 green line along the curb [7] |
| `a04` 600 m | 0.85, 0.40 and 0.90, 0.90 large dark bush clumps, 16% [3]. 0.88, 0.25 fewer small bushes [3]. 0.35, 0.20 yellow patches at the crossing [2] |
| `a05` 750 m | 0.50, 0.60 road darker and coarser, 20% [5]. 0.88, 0.40 blue strip and blank lot, 10% [10]. 0.78, 0.27 parked car missing [11]. 0.55, 0.20 yellow lines at the crossing [2] |
| `a06` 900 m | 0.50, 0.55 road darker, 15% [5]. 0.65, 0.95 white cracked crosswalk across the bottom, 8% [2]. 0.90, 0.25 red and white building nearer than stock [9]. 0.50, 0.05 sky bleached [4] |
| `a07` 1050 m | 0.50, 0.55 road with dark blotches, 15% [5]. 0.50, 0.92 dark strip across the bottom, 8% [2]. 0.40, 0.23 blue band behind the barrier. 0.90, 0.30 green scrub where stock has small bushes [3] |
| `a08` 1200 m | 0.60, 0.30 white crosswalk and yellow patches, 12% [2]. 0.20, 0.20 shop nearer, tree row missing [9]. 0.55, 0.12 tall evergreens missing [3]. 0.55, 0.38 bush in the road |
| `a09` 1350 m | 0.50, 0.60 road darker, 15% [5]. 0.90, 0.35 black lot where stock has a lawn, 10% [9]. 0.08, 0.20 parked cars missing [11] |
| `a10` 1500 m | 0.90, 0.80 blue panel on the ground, 12% [10]. 0.65, 0.55 yellow patches and a white band, 12% [2]. 0.15, 0.12 black rectangles above the shops [13]. 0.65, 0.15 cars missing [11] |
| `a11` 1650 m | Stock frame is black, no reference. Ours: 0.60, 0.75 yellow patches and a white band, 25% [2]. 0.90, 0.60 blue edge line [10] |
| `a12` 1800 m | 0.55, 0.75 yellow stripes and a pale blotch, 20% [2]. 0.40, 0.60 white lines thinner and shorter [2]. 0.10, 0.15 cars and parked trucks missing [11]. 0.50, 0.05 sky washed out [4] |
| `a13` 1950 m, yard | 0.45, 0.45 "STOP" letters and yellow patches, 15% [2]. 0.60, 0.30 yellow stripes, 8% [2]. 0.10, 0.35 orange netting on the left, **not traced**. 0.90, 0.30 workers missing, hedge taller |

### Job 11, Bitumen to Coastline Mining

| Pose | Defects by position |
|---|---|
| `b05` 750 m | 0.62, 0.55 extra dark lane strip with a tan wedge, 8% [2]. 0.50, 0.05 sky white [4]. 0.72, 0.93 pale patches across the road [2]. 0.23, 0.60 blue patch on the lane, a hole [10] |
| `b06` 900 m | 0.50, 0.85 two yellow cracked blocks across the lane, 7% [2]. 0.90, 0.30 gray warehouses where stock has red roofs and trees [9]. 0.30, 0.35 bare sand [3]. 0.65, 0.75 green edge strips [7] |
| `b07` to `b10`, 1050 to 1500 m | 0.30, 0.30 sparse shrubs, no palms, 8% [3]. 0.50, 0.05 sky white [4]. 0.88, 0.30 dark flat block behind the wall [13]. 0.82, 0.60 gray patch at the lane edge [8] |
| `b11` 1650 m | 0.82, 0.57 yellow cracked strips and a blue triangle, 6% [2, 10]. 0.88, 0.52 ribbed dark strip [2]. 0.05, 0.80 pale ragged edge [8]. 0.50, 0.05 sky white [4] |
| `b12` to `b19`, 1800 to 2850 m | 0.50, 0.25 bare sand where stock has dense shrubs, 12 to 15% [3]. 0.50, 0.15 far hills smooth [3]. 0.90, 0.75 ragged gray fringe at the shoulder [8]. 0.92, 0.22 tree clump larger than stock [3]. Sky white [4] |
| `b20` 3000 m | 0.30, 0.80 two cracked yellow stripes across the lanes, 12% [2]. 0.85, 0.55 tufts only, no bushes [3]. 0.88, 0.40 green strips on both edges [7] |
| `b21` 3150 m | 0.65, 0.85 white and yellow stripe bands, 10% [2]. 0.20, 0.40 smooth sand [3]. 0.55, 0.17 dark flat wall across the horizon [1]. 0.92, 0.72 green strip [7] |
| `b22` 3300 m | 0.50, 0.40 flat olive slab over 70% of the frame; road, guardrail and sign gone [1] |
| `b23`, `b24` 3450, 3600 m | 0.50, 0.08 no sky, hill texture [1]. 0.20, 0.40 ground dark, 25% [1]. 0.88, 0.20 ice-blue boxes [6]. 0.65, 0.80 rumble strips missing [12]. 0.70, 0.65 seam line [14] |
| `b25`, `b26` 3750, 3900 m | 0.50, 0.10 smeared band over the top, 18 to 22% [1]. 0.20, 0.50 ground dark [1]. 0.70, 0.45 few bushes, tree missing [3]. 0.65, 0.75 rumble strips missing [12] |
| `b27` 4050 m | Blurred green and brown surface over 90% of the frame; a road corner at 0.96, 0.95 is all that is left [1] |
| `b28` 4200 m | 0.50, 0.08 no sky [1]. 0.88, 0.22 ice-blue slabs, 8% [6]. 0.20, 0.50 ground dark [1]. 0.65, 0.80 rumble strips missing [12] |
| `b29`, `b30` 4350, 4500 m | 0.50, 0.07 no sky, overpass and trees missing [1]. 0.88, 0.25 ice-blue slabs, 10% [6]. 0.72, 0.50 yellow patches; 0.70, 0.82 median patch with a manhole [2]. 0.90, 0.45 green strips [7] |
| `b31` 4650 m | 0.50, 0.12 dark smeared band, 25% [1]. 0.15, 0.45 bare gravel where stock has big bushes, 12% [3]. 0.35, 0.80 gray rough shoulder [8] |
| `b34`, `b35` 5100, 5250 m | 0.45, 0.75 road dark and blotchy, 15 to 25% [2]. 0.85, 0.65 green strip on the right edge [7]. 0.85, 0.45 bare sand [3]. 0.03, 0.15 purple pole; green domes at 0.90, 0.13 [9] |
| `b36`, `b37` 5400, 5550 m | 0.50, 0.65 hard dark seam across the road, lower half darker, 25% [2]. 0.85, 0.65 green strip [7]. 0.95, 0.20 large gray arrow-shaped board [9]. 0.60, 0.15 railcars missing [11] |
| `b38` 5700 m | 0.65, 0.70 road seam, 35% [2]. 0.90, 0.70 extra turn lane with a thick white line [2]. 0.15, 0.30 company sign a gray board [9]. 0.10, 0.55 sparse brush [3] |
| `b39`, `b40` 5850, 6000 m | 0.50, 0.80 road seam, 8 to 25% [2]. 0.90, 0.35 small uniform bushes [3]. 0.88, 0.60 green strip with a tire on it [7]. 0.10, 0.20 cars and railcars missing [11] |
| `b41`, `b42` 6150, 6300 m | 0.85, 0.40 bright green polygon, 5 to 7% [7]. 0.50, 0.80 road dark, crosswalk stripes missing [2]. 0.55, 0.60 red and green patch (road piece `asphalt_concrete.tobj`) [2]. 0.70, 0.40 tire-streak shadows on the road |
| `b43` 6450 m, yard | 0.50, 0.80 road dark with seams, 20% [2]. 0.15, 0.35 yard markings and fence missing, 8%, **not traced**. 0.25, 0.15 plant with fewer parts [9]. 0.15, 0.20 parked cars missing [11] |

## What a fix order looks like

1. Row 1 first. It takes the picture away for 1.5 km of job 11 and at its delivery yard, and
   the camera goes inside the hill twice.
2. Row 2. It is on the lane at every crossing of job 9 and on the last 1.4 km of job 11.
3. Rows 3, 6 and 7 are one file (`detail.rs`) and cover three quarters of the drive.

## Not done

- Cab pictures against stock. `ots parity` would need `wts-baseline shots --also` passed
  through and a truck drawn in our still.
- `b04`, `b32`, `b33` have no stock picture; `a11` needs a retake.
- Rows 4, 5, 12 and 14 and the parts marked **not traced** have a surface or nothing.
- The rule that hides a far model near the road was not looked up in a public source.

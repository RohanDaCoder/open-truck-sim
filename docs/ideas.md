# Performance ideas that come from this game's own limits

Written 2026-12-05. Scope: parity and performance only (`AGENTS.md`). Nothing here is scheduled;
it is input for the owner and for whoever plans M1 and later.

A general open-world engine must assume the camera can be anywhere. This one does not have to:

- the player is on a road, so camera positions form a thin network of lines;
- the truck's speed has a hard upper bound;
- the route is usually planned before the drive starts;
- the world is static and all of it is known when we cook;
- the same player drives the same world for hundreds of hours, on a PC with idle cores.

The ideas below ask what each of those facts lets us compute ahead, skip, or move to idle time.

## Short version

- 40 candidates were written down before any was judged. 14 web searches covered 15 of them.
- Five assumptions were measured on real data: the 46 sector packages the gate route loads.
- Two ideas came out well supported: visibility lists per stretch of road, and loading by road
  ribbon in place of square sectors.
- Three ideas were killed by their measurement: baking scenery from one side only, trimming
  assets that no road comes close to, and eviction that knows the route ahead.
- Nothing below is claimed to be new to the world. Where a search found nothing close, the text
  says "found nothing close" and names the search. That is weaker than "new".

## How the measurements were made

One tool, `crates/wts-lab-ideas/examples/corridor.rs`, reads the sector cache and the cook store
through the public APIs and prints all five results. One run takes 11 s.

```
cargo run --release -p wts-lab-ideas --example corridor -- --cache <scratch dir> --ro A:/dev/cache/wts-world-m1fly/usa
```

Inputs: `bench/route-ats-gate.json` (3,224 points, 49.3 km) and the 46 sectors that lie within
the streamer's 5,500 m load radius of it. All 46 were read from the cache.

```
packages 1690 MiB (largest 86 MiB), generated meshes decoded 7868 MiB; objects 2167525: 1907690 plants,
159473 model items, 19348 prefabs, 4220 curve items, 14601 road, 42238 terrain, 19955 sidewalk; 7165 models, 16341 materials
```

Limits that apply to every number below:

- The gate route is the densest part of the map (Los Angeles to Barstow). Open desert and forest
  will differ. Roads are closer together here than on most of the map.
- "Road" means generated road meshes plus the footprint of every prefab model (junctions,
  company yards). The prefab footprint is its bounding box, which overstates where a truck can
  go, so distances to a road are on the low side.
- 5,236 of the 16,341 material names were not found in the cook store, so texture sizes cover
  the other 11,105 materials only.
- 1,500 m is used as the reference view distance. The engine's five view-distance steps are not
  final, so each table gives several distances.

### A. Content near the route against content the load radius holds

The assumption here: a square-sector load radius holds much more than a drive can show.

```
     R m    objects       %  lod0 Mtri       %    pkg MiB       %   models  model MiB  textures    tex MiB
     250     150892     7.0       60.2     9.0       91.5     9.0     2535       96.5      3115     1870.5
     500     281011    13.0      104.2    15.6      141.2    13.9     3085      122.0      3501     2079.9
    1000     477142    22.0      162.8    24.4      219.7    21.6     3669      148.7      3932     2372.9
    1500     612061    28.2      204.9    30.7      287.1    28.2     4139      170.7      4269     2566.2
    2500     878471    40.5      292.2    43.8      443.9    43.6     5030      221.0      4934     3024.3
    4000    1251324    57.7      398.7    59.8      628.3    61.8     5774      269.2      5517     3419.4
     all    2167525   100.0      666.4   100.0     1017.4   100.0     7165      342.6      6418     4047.7
sectors loaded: 46; of those, wholly farther than 1500 m from the route: 26
```

R is the distance from the object to the route on the ground. "pkg MiB" counts each object's
instance record, draw records and generated mesh as stored; that covers 60 % of the packages'
1,690 MiB (the rest is shared model pieces and names).

Supported. Within 1,500 m of the route lie 28 % of the objects, 31 % of the triangles and
28 % of the package bytes the load radius brings in. 26 of the 46 loaded sectors have nothing
within 1,500 m of the route. Textures gain less: 63 % of the stored texture bytes are used
within 1,500 m, because the same textures repeat everywhere.

### B. How close a road ever comes to an object, a model, a texture

Tested here: much scenery is never seen up close, so its top detail level and largest
texture sizes could be left out of the cooked data.

```
 farther m    objects %   lod0 tri %     models  model MiB %   textures    tex MiB %
        25         75.7         47.3        135          3.5         92          2.2
        50         66.6         38.8         63          1.9         31          0.6
       100         50.9         27.1         23          0.3         19          0.5
       200         28.3         13.4         11          0.1         17          0.5
       400          8.2          3.2          4          0.0          4          0.1
       800          0.4          0.3          0          0.0          0          0.0
of 831949 objects, 3781 models (153 MiB stored) and 4934 textures (3024 MiB stored)
ground within 2500 m of the route that is within D of a road: 100 m 41.9 %, 200 m 56.1 %, 400 m 72.7 %, 800 m 88.3 %, 1600 m 98.0 %
```

Each row reads: this share is farther than the given distance from every road. Models and
textures are judged by their closest use inside the measured region only.

Killed as a disk and memory saver. Half of the placed objects are never within 100 m
of a road, but only 0.3 % of model bytes and 0.5 % of texture bytes belong to assets that are
never used within 100 m. The same tree and the same texture stand next to the road somewhere
else. What survives is small: each placed object could carry a "never needs more than this
detail level" mark, which saves a per-frame decision but no storage.

The last line also corrects the picture of a "thin" network for this region: 88 % of the ground
near the route is within 800 m of some road.

### C. What terrain hides from the road

What was tested: from a given stretch of road, a large share of the objects in range cannot
be seen, and that can be worked out when cooking.

How: a height grid (8 m cells) built from the terrain meshes only. Camera spots every 50 m
along the route, 3.5 m above it. For every fourth plant, model item and curve item within
1,500 m of the route, a sight line from each camera spot within 1,500 m to the top of the
object. Buildings, trees and bridges do not block anything in this test, so the hidden shares
are lower bounds, apart from the grid error discussed below.

```
terrain must be 1 m above the sight line
from route m    objects     never seen %  tris never seen %
       0-250      34787             15.8                4.0
     250-500      31033             29.2               10.6
    500-1000      47510             44.5               18.3
   1000-1500      31474             60.6               35.6
         all     144804             37.8               16.0
objects in range that terrain hides: from one camera spot 64.7 % (mean over all pairs); from a whole 200 m stretch of road: mean 51.1 %, median 57.2 %, 90th percentile 84.7 % (247 stretches)
```

The grid keeps the highest point per cell, which can overstate a ridge on a steep slope. A
second run required terrain to stand 4 m above the sight line:

```
         all     144804             29.2               12.1
objects in range that terrain hides: from one camera spot 53.7 % (mean over all pairs); from a whole 200 m stretch of road: mean 41.0 %, median 43.4 %, 90th percentile 76.7 % (247 stretches)
```

Supported. Terrain alone hides 41 to 51 % of the objects in range from a whole 200 m
stretch of road. 29 to 38 % of the objects within 1,500 m of the route (12 to 16 % of their
triangles) are never visible from anywhere on it. The hidden objects are mostly small ones
(plants), which is why the triangle share is lower. This was measured for the gate route's own
camera spots, not for every road.

### D. From how many compass directions an object can be seen

Under test: far scenery is only ever seen from one side, so its far stand-in could be
baked for a few directions and its back side dropped.

For every 64th object within 1,500 m of the route, the tool collects the compass directions (5 degree
bins) of all road cells 300 to 2,000 m away. No occlusion, so the arcs are upper bounds.

```
                     all:    9096 objects, seen-from arc mean 299 deg, median 310, 90th percentile 360; arc of 90 deg or less 0.0 %, 180 or less 3.4 %, 270 or less 29.7 %
              over 300 m:    1353 objects, seen-from arc mean 271 deg, median 265, 90th percentile 355; arc of 90 deg or less 0.0 %, 180 or less 6.2 %, 270 or less 52.7 %
```

Killed for this region. Only 3.4 % of the objects are seen from half a circle or less.
Roads here surround nearly everything. The test has no occlusion, so real arcs are smaller, and
open country was not measured; the idea could be retested there, but it is not worth building on.

### E. Eviction that knows the route ahead

Last assumption: with the route known, the engine could keep exactly the sectors it will need
again and reload less (the textbook best policy, Belady 1966).

The tool replays the route. A sector's size is its package plus its decoded generated meshes.
Three eviction rules at budgets from 1 to 2 times the worst-case need.

```
needed at once at the worst spot: 4017 MiB. Unload radius 7500 m, no budget: 48 loads, 10253 MiB read, peak held 4388 MiB (46 sectors, 9558 MiB if each loads once)
        budget     evict least recent         evict farthest    evict needed latest
    4017 MiB x1        48 loads, 9956 MiB     47 loads, 9757 MiB     47 loads, 9757 MiB
    4419 MiB x1.1      46 loads, 9558 MiB     46 loads, 9558 MiB     46 loads, 9558 MiB
```

Killed. A road trip almost never comes back to a sector it has left, so the simple
rules reload one or two sectors out of 46 at the tightest budget and none above it. Knowing the
future saves one load.

A side finding matters more than the test: the generated meshes are 1,690 MiB in the packages
and 7,868 MiB once decoded, and the worst spot needs 4,017 MiB at once. See "Found on the way".

## Ranked shortlist

### 1. Visibility lists per stretch of road

For each short stretch of road (about 200 m), the cooker works out which objects can be seen
from anywhere on that stretch, looking in any direction, and stores the list. While driving,
the engine takes the list for the stretch it is on. Objects not on the list are not tested, not
drawn and need not be loaded. The player can still look around freely, because the list covers
every direction.

- Novelty: known technique, and the road-bound use is not new either. Closest work:
  [a Tencent patent](https://patents.google.com/patent/US11798223B2) that builds a visible set
  per area of a race track, and
  [Republique's rail-camera culling](https://developers.meta.com/horizon/blog/occlusion-culling-for-mobile-vr-part-2-moving-cameras-and-other-insights/),
  which bakes visibility at points along a camera rail and uses the union of two neighbors.
  General background: [Durand et al. 2000](https://people.csail.mit.edu/fredo/PUBLI/Sig2000/occluext.pdf).
  What we would add: lists over a whole road graph with junctions, stored as changes from one
  stretch to the next, and used to decide loading as well as drawing. The patent claims were
  read on 2026-12-05 and the bake below was chosen with them in mind (owner's legal notes).
- Measurement: C. Terrain alone hides 41 to 51 % of in-range objects per stretch.
- Number that moves: frame time (fewer objects enter GPU culling) and memory when combined with
  idea 2. The GPU's own occlusion culling already removes most hidden objects from drawing, so
  the frame-time gain is the culling work itself, not the drawing. Rough size: half the
  instance tests at 1,500 m, more at longer view distances, where the hidden share rises
  (61 % of objects at 1,000 to 1,500 m are never seen at all).
- Cost: medium. A cook step that casts sight lines from spots along each road to each object's
  bounds through the packages' own triangles, on idle cores, plus a table lookup at run time.
  The bake does not render the scene with one color per object and read the colors back.
- Risk to the stock look: an object missing from a list is an object missing on screen. The
  bake must be conservative (several heights and lane positions per spot), and the free camera
  and photo mode must fall back to plain culling.
- Could fail if: the lists are large (cities, where little is hidden), or the bake is too slow
  for a cold cook measured in seconds. The lists can be baked after the first cook, in idle time.
- Smallest experiment: bake lists for the gate route only, from the existing packages. Fly the
  route twice, once with lists and once without, and compare every frame's set of drawn objects.
  Pass means no object drawn without lists is missing with them, and the count of culling
  tests drops by the measured share.
- Crate: bake in `wts-world` (or a new `wts-vis`), lookup in `wts-render`.

### 2. Load by road ribbon, not by square sector

Today the engine loads every 4 km square that touches a circle around the truck. Most of what
is in those squares lies beside other roads, or beside no road. A ribbon is the content that
can be seen from one piece of road, stored in the order a drive along that road meets it. The
engine would load the ribbons of the road ahead, chosen by distance along the road network and
not by distance on the map. Content shared by two nearby roads is stored once and named by both.

- Novelty: found nothing close for the road-edge unit. Laying data out in play order is old
  practice ([Microsoft's disc layout guidance](https://learn.microsoft.com/en-us/windows/desktop/DxTechArts/optimizing-dvd-performance-for-windows-games)),
  and Burnout Paradise streamed square zones. Searches tried: racing track streaming in driving
  order, asset layout by play order, Burnout Paradise streaming. Old console games may have done
  this without publishing it.
- Measurement: A. 28 % of the loaded objects and bytes lie within 1,500 m of the route. With
  the never-seen share from C removed as well, about 17 to 20 % of the objects remain.
- Number that moves: memory and bytes read per kilometer, about 3.5 times less at a 1,500 m view
  distance. Or view distance at the same memory: the content within 4,000 m of the route is
  still only 58 % of what the load radius holds today. Load time for "teleport to a city" drops
  the same way.
- Cost: high. It changes the package format, the streamer's notion of "near", and needs the
  road graph that `wts-nav` is building.
- Risk to the stock look: none when the ribbon holds everything visible. The free camera needs
  the square packages as a fallback.
- Could fail if: in cities the ribbons of many close roads overlap so much that the saving
  goes away (88 % of the ground here is within 800 m of a road), or the bookkeeping of shared
  content costs more than it saves. The measured route passes through Los Angeles and Barstow
  and still shows the gain.
- Smallest experiment: no format change. Filter each cached package to the objects within R of
  the gate route at load time, run `stream_fly`, and compare peak memory, bytes read and late
  sectors with the unfiltered run.
- Crate: `wts-world` (package cut), `wts-stream` (need set from the road graph).

### 3. Far scenery drawn once and reused for several frames, with a guaranteed error bound

A truck cannot exceed a known speed. So for anything far away there is a hard limit on how far
it can move on screen between two frames. At 25 m/s (56 mph), 60 frames a second and 1080p,
everything beyond about 760 m moves less than one pixel per frame from the truck's own motion.
The engine could draw the far part of the scene into its own layer, keep it, shift it for
head and camera turns (which is exact for a layer drawn all around), and redraw it only when
the truck has moved far enough to matter. Farther rings are redrawn less often.

- Novelty: known technique. Image caching is from 1996
  ([Shade et al.](https://graphics.pixar.com/people/derose/publications/Walkthrough/index.html),
  [Schaufler and Stürzlinger](https://diglib.eg.org/items/5bc40462-6ee5-4276-b6b6-1478afba7552/full),
  [Lengyel and Snyder](https://www.microsoft.com/en-us/research/publication/rendering-with-coherent-layers/)).
  Those decide when to redraw by measuring error at run time. Setting the redraw rate ahead of
  time from a speed limit was not found; only the abstracts were read.
- Measurement: none run. Derived from table A: of the triangles within 4,000 m of the route, 59 %
  are farther than 1,000 m from it.
- Number that moves: frame time at long view distances, and with it the reachable view distance.
  If the ring beyond 1 km is redrawn every fourth frame, the cost of that 59 % falls to a
  quarter, minus the cost of the layer itself.
- Cost: high. A second render path, depth-aware composition with the near scene, and separate
  handling of everything that moves in the far ring (traffic, clouds, lights at dusk).
- Risk to the stock look: the largest on this list. Thin things (wires, bare branches, distant
  alpha-tested trees) can shimmer when a layer is shifted. This needs a side-by-side check.
- Could fail if: the layer's own cost and memory eat the gain at 150 to 450 fps, where a frame
  is already 2 to 7 ms. It pays only if far scenery is a large part of the frame at "ultra".
- Smallest experiment: in the fly-through, render objects beyond 1 km to an off-screen cube map
  every fourth frame, composite, and report frame time and the pixel difference against the
  normal frame over the gate route.
- Crate: `wts-render`.

### 4. Swap detail levels and bring objects in while they are hidden

Pop-in is visible when an object changes while the player can see it. With the visibility lists
of idea 1 the engine knows, for each stretch of road, which objects are behind a hill. It can
plan each change of detail level, and each newly loaded object, for a stretch where that object
is hidden. Cross-fades are then needed only for objects that are never hidden on the approach.

- Novelty: found nothing close. Related work hides changes behind eye movements and passing
  objects ([Cater, Chalmers and Dalton](https://research-information.bris.ac.uk/en/publications/change-blindness-with-varying-rendering-fidelity-looking-but-not-/));
  engines hide them with cross-fades ([Cesium](https://cesium.com/blog/2022/10/20/smoother-lod-transitions-in-cesium-for-unreal/)).
  Searches tried: occluded LOD switch, precomputed LOD schedule, pop when not visible, on-rails LOD.
  The search was short, so this is unproven.
- Measurement: C gives the raw material. 54 to 65 % of all object and camera-spot pairs are
  hidden by terrain. How many objects have a hidden stretch at the right distance was not
  measured.
- Number that moves: the streaming rule "no visible pop-in", and frame time, since fewer
  cross-fades means fewer objects drawn twice.
- Cost: low once idea 1 exists: one more column in the per-stretch table.
- Risk to the stock look: low. A swap that is planned while hidden cannot be seen; the fallback
  is today's cross-fade.
- Could fail if: few objects are hidden at the distance where their swap is due (flat desert).
- Smallest experiment: from the idea 1 bake, count the objects on the gate route whose
  detail-level distance falls inside a hidden stretch.
- Crate: `wts-world` (table), `wts-render` (use).

### 5. A cost map learned on the player's own PC

The engine records how long frames take at each place on each road, on this PC, at these
settings. After a few drives it knows where the heavy places are before the truck reaches them.
It uses that to place its own background work: uploads to the graphics card and the unpacking
of meshes go into stretches known to be light, and are finished before a heavy city arrives.
Picture settings are not touched.

- Novelty: found nothing close for frame cost by position used ahead of time. Closest:
  [prefetching 3D world data along a predicted route](https://arxiv.org/pdf/2610.28827) and a
  [patent that schedules downloads against predicted network quality along a route](https://image-ppubs.uspto.gov/dirsearch-public/print/downloadPdf/10630803).
  The searches were thin on dynamic-resolution work, so this verdict is weak.
- Measurement: none run.
- Number that moves: the worst frame (the 33 ms rule), not the average.
- Cost: low. A small table per road stretch, written by the tracing we already have.
- Risk to the stock look: none; only the timing of background work changes.
- Could fail if: frame cost at a place varies too much between drives (weather, traffic) for the
  map to predict it.
- Smallest experiment: fly the gate route three times, record frame time per 50 m, and check how
  well run 1 predicts runs 2 and 3. If it does, move uploads by the map and compare the worst
  frames.
- Crate: `wts-trace` (record), `wts-stream` (use).

### 6. Idle-time work for the roads this player drives

Two related uses of idle cores and idle hours. First, the engine notes which roads the player
drives most and rewrites its cache files so that those roads' data sits together and in drive
order. Second, the cooker keeps a quick first version of everything (the 32 s cold cook) and,
while the game is paused or closed, redoes the player's most-driven roads with slower, better
settings: tighter visibility lists, better simplified far models, better texture encoding at
the same quality target.

- Novelty: known technique, this use looks new. Windows does the first for program files
  ([boot prefetch and Layout.ini](https://learn.microsoft.com/en-us/previous-versions/windows/desktop/xperf/the-boot-prefetch-action)),
  and Steam compiles shaders on the player's PC in idle time
  ([report](https://www.gamingonlinux.com/2020/05/steam-beta-adds-vulkan-shader-processing/page=1)).
  No game was found that re-packs or re-cooks its data from one player's habits.
- Measurement: none run. Table A says how much a habit-ordered layout could matter: a drive
  touches under a third of what sits in the sectors it crosses.
- Number that moves: load time and bytes read, mostly on hard disks and SATA drives. On a fast
  NVMe drive the layout gain is small; the re-cook gain is the same on any drive.
- Cost: medium. It needs a cook that can be redone piece by piece, which the cache keys
  already allow.
- Risk to the stock look: a re-cook must hold the same quality target, checked by the same
  side-by-side as the first cook.
- Could fail if: players' routes are too spread out for a "hot" set to exist, or the rewritten
  cache doubles disk use during the rewrite.
- Smallest experiment: log sector and model reads over a few real drives and measure how
  concentrated they are before building anything.
- Crate: `wts-cook`.

## Found on the way (not original, but the data points at it)

- **Bend curve models on the graphics card.** Packages hold 1,690 MiB of generated meshes that
  become 7,868 MiB when decoded, and the worst spot on the route needs 4,017 MiB at once. Per
  the world-shrink hand-over, nearly all the decode time goes to curve models. Bending them in
  the vertex shader from the stored recipe would keep them near their stored size. This is
  standard practice (spline meshes in Unreal). It likely beats every idea above for memory.
- **Material names missing from the store.** 5,236 of 16,341 material paths named by the
  packages were not found in `A:/dev/cache/wts-cook`. Not looked into; it may be look or variant
  names that never get drawn, or a gap in the cook.

## Full candidate list

Verdict words: "standard" means engines already do it; "known, new use" means the technique is
published and this use of it was not found; "nothing close" means a search found nothing, with
the caution given above. "Not searched" means no web search was run for that line, and the
label is from general knowledge only.

| # | Idea | Prior work | Outcome |
|---|---|---|---|
| 1 | Visibility lists per road stretch | Known; road-bound use exists (patent, Republique) | Shortlist 1, measured (C) |
| 2 | Ribbon packs per road edge in drive order | Nothing close for the unit; play-order layout is old | Shortlist 2, measured (A) |
| 3 | "Near" decided by distance along the road graph, not on the map | Not searched | Merged into 2 |
| 4 | Bake far scenery only for the sides it is seen from | Known ([Seurat](https://github.com/googlevr/seurat), [Simplygon](https://simplygon.com/features/geometryculling)); corridor use not found | Killed by D |
| 5 | Per-stretch baked far panorama, relit at run time | Known (Seurat, baked vistas) | Rejected: relighting changes the look |
| 6 | Hard deadlines for every load from the speed limit and road distance | Standard next to route-aware prefetch | Dropped as standard |
| 7 | Re-order cache files by the player's driving habits | Known, new use | Shortlist 6 |
| 8 | Idle-time re-cook of the most-driven roads | Known, new use | Shortlist 6 |
| 9 | Mirror view reuses what the main view computed seconds earlier | Nothing close | Rejected: stock mirror range is 80 m, little to save |
| 10 | One culling pass for main view and mirrors, a mask per view | Standard ([Blender multi-view](https://projects.blender.org/archive/blender-archive/commit/bfb6ea898bf10a445cd331024e8e3abcb8bba1c5)) | Dropped as standard; worth doing |
| 11 | Draw lists and detail levels looked up by position along the road | Known for visibility; detail tables not found | Folded into 1 and 4 |
| 12 | Store visibility as changes from one stretch to the next | Known ([delta-PVS patent](https://patents.google.com/patent/US9489762)) | Part of 1 |
| 13 | Far layers redrawn at a rate set by the speed limit | Known; fixed-ahead rate not found | Shortlist 3 |
| 14 | Distance rings, each with its own redraw rate | Same as 13 | Merged into 13 |
| 15 | Store plants as seeds and rules, place them on the GPU | Standard (not searched) | Dropped as standard |
| 16 | Bend curve models in the vertex shader | Standard (not searched) | "Found on the way" |
| 17 | Share identical bent pieces across sectors | Standard (not searched) | Dropped as standard |
| 18 | Leave out detail levels and texture sizes no road comes close to | Partly known ([Unreal streaming build](https://dev.epicgames.com/documentation/en-us/unreal-engine/building-texture-streaming-data-in-unreal-engine), [Unity mip stripping](https://docs.unity3d.com/ScriptReference/PlayerSettings-mipStripping.html)) | Killed by B |
| 19 | No sectors at all, only ribbons that name shared content | Not searched | Merged into 2 |
| 20 | Split prefetch at a junction by learned turn odds | Standard (not searched) | Dropped as standard |
| 21 | Frame-cost map by road position, learned per PC | Nothing close | Shortlist 5 |
| 22 | Put uploads into stretches known to be light | Same as 21 | Merged into 21 |
| 23 | Cache static sun shadows and scroll them | Standard (not searched) | Dropped as standard |
| 24 | Pick occluders at cook time by what they hide from roads | Known (not searched) | Part of 1 |
| 25 | Terrain horizon per road spot and compass direction | Known ([Stewart](https://www.dgp.toronto.edu/public_user/jstewart/papers/tvcg97.html), [Cesium](https://cesium.com/blog/2013/04/25/horizon-culling/)); road use not found | Cheap first form of 1 |
| 26 | Draw order fixed ahead for each of the two travel directions | Known for camera paths ([Weber and Stamminger 2016](https://diglib.eg.org:443/bitstream/handle/10.2312/vmv20161354/153-160.pdf), [Nehab 2006](https://pixl.cs.princeton.edu/gfx/pubs/Nehab_2006_TOO/index.php)) | Rejected: the planned visibility buffer removes most overdraw cost |
| 27 | Drop back-facing triangle groups per stretch and direction | Known (not searched) | Rejected: the player can look around |
| 28 | Eviction that knows the route ahead | Nothing close in games ([Belady on GPU caches](https://digitum.um.es/digitum/bitstream/10201/138323/1/TCOR-HPCA2022-preprint.pdf)) | Killed by E |
| 29 | Load only what is visible from the road ahead | Same as 1 plus 2 | Merged |
| 30 | Compile every shader the route needs before the drive | Standard (not searched) | Dropped as standard |
| 31 | Warm the file cache for the next job while in the menu | Standard (not searched) | Dropped as standard |
| 32 | Simulate traffic only where the lists say it can be seen | Not searched | Out of scope (not rendering); note for M3 |
| 33 | Texture sizes needed per road stretch worked out at cook time | Partly known (Unreal streaming build) | Follow-up to 1; B shows no disk saving |
| 34 | Compression dictionary per road type | Standard (not searched) | Dropped as standard |
| 35 | Keep the ribbon in memory for the return trip | Not searched | Trivial once 2 exists |
| 36 | Sun below the baked horizon means no shadow pass | Known (horizon mapping, not searched) | Rejected: changes shadow look |
| 37 | Per-object "never needs more than this detail level" mark | Not searched | Small; B supports it at object level only |
| 38 | Swap detail levels while the object is hidden | Nothing close | Shortlist 4 |
| 39 | Reuse last frame's depth for culling | Standard | Already planned |
| 40 | Visibility lists for the forward view only | Not searched | Rejected for drawing (look-around); usable to order loads |

## Notes on the searches

- 14 searches covered 15 ideas (1, 2, 4, 7, 8, 9, 10, 11, 13, 18, 21, 25, 26, 28, 38), three or more
  phrasings each, web search only. Papers were not read in full. Old console post-mortems and
  conference talks are poorly indexed, so ideas 2 and 28 in particular may have unpublished or
  unfound prior use.
- Six links were opened and checked against the claim made for them: the Tencent patent, the
  Republique article, Simplygon, Seurat, Stewart, and the Popescu paper (which did not load:
  [visible triangles along a camera segment](https://cs.purdue.edu/cgvlab/www/resources/papers/Popescu-TVCG-2025-1DVisibility.pdf),
  unverified). The other links are as the search returned them.

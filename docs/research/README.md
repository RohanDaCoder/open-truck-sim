# Research index and test ledger

Every research document for this project is listed here, with what has been tested on our own
data and what has not. Read this before proposing or starting performance or rendering work.

Rules:
- A gain from a paper, another engine or a report's arithmetic is a hypothesis until a row below
  says "measured" with our own number.
- When you test an item, update its row the same day: date, the number, where the measurement
  lives, and the engine state it was measured on.
- "Retest at" names the point where an old result stops being trustworthy. When the engine
  reaches that point, rerun the test and replace the row.
- Parity rule (see `AGENTS.md`): nothing here may change the stock picture at stock settings.
- Small gains count (owner 2026-12-05): they add up. A measured gain that is real but small is
  marked "Small, parked" with its size and its cost, never "Killed". "Killed" is only for an
  idea whose premise our data shows to be false. Parked items are picked up when the system
  they need exists and the added cost is low, and are summed with care: two ideas that save
  the same bytes or the same milliseconds do not add.
- Overlapping ideas compete (owner 2026-12-05): ideas that go after the same bytes or the same
  milliseconds are tested against each other on the same input, and the best one is used.
  Current groups: (a) what to skip drawing: per-stretch visibility lists, hiding proofs, change
  tapes, road ribbons, two-phase Hi-Z; (b) curve geometry: GPU bending, prebake, span caches,
  three lifetimes; (c) first frame: boot snapshot, dependency slice, pipeline binaries, root
  index; (d) instance data: column residuals, zstd, OpenZL.

## Documents

| File | What it is | Date |
|---|---|---|
| `dot-performance-research.md` | Outside report (Dot). 15 ranked ideas, 78 candidates, 21-source survey. Strict: only a proof may remove a draw. | 2026-12-05 |
| `muse-performance-research.html` | Outside report (Muse). 15 ranked ideas, 66 candidates, 36-source survey. | 2026-12-05 |
| `codex-road-engine-research.md` | Outside report (Codex, first round). 15 ranked ideas, 92 candidates, 17-source survey. Every gain is an assumed scenario, not a measurement. Its search log (`work/research/road-engine/prior-art-searches.md`) was not supplied. | 2026-12-05 |
| `gemini-1d-road-research.md` | Outside report (Gemini), pasted as text, tables flattened. 15 ranked ideas, 72 candidates, 19-source survey. Gains are modeled. Its "could not verify" section and the mip formula were recovered from the shared page and appended; the Disocclusion Buffer and four other papers were read from abstracts only. | 2026-12-05 |
| `codex-road-engine-research-round2.md` | Outside report (Codex, second round), pasted as text, tables flattened. 15 ranked designs, 92 candidates, 23-source survey. Every gain assumed. Its full report and search audit CSV were not supplied. | 2026-12-05 |
| `codex-round2-examination.md` | Our check of round 2 against our measurements: two designs already killed by our data, five repeat existing rows, one new cheap test. Its unplaced "0.5 ms medium-distance increment" is now replaced by the per-band GPU times in `../bench-gpu.md`. | 2026-12-05 |
| `foliage-occlusion-research.md` | Our own web research (38 sources opened): can vegetation hide things with a guarantee. Answer: no published method does for alpha-tested, wind-moved plants over a camera region. Holds a conservative design and a three-count experiment. Prompt: `prompt-foliage-occlusion.md`. | 2026-12-05 |
| `internal-surveys.md` | Our own three web surveys: libraries to borrow, rendering sources, newest techniques. | 2026-12-05 |
| `../ideas.md` | Our own ideas with nine measurements on the gate route's 46 sectors. Tool: `crates/wts-lab-ideas`. | 2026-12-05 |
| `../materials.md` | What each SCS material effect computes, from SCS Blender Tools, and where our shading differs. | 2026-12-05 |
| `../bench.md` | Real-game baseline: frame times at 11 spots, load times. | 2026-12-05 |
| `../bench-gpu.md` | Our GPU time per pass and per distance band at 5 spots and over the gate route; what Hi-Z culling would remove. Route times under load. | 2026-12-05 |
| `../bench-load.md` | Load trace from process start to the first drivable frame at Barstow, warm and cold. All timings under load. | 2026-12-05 |
| `../missing-materials.md` | Why 5,236 material names were not found (terrain paint-color suffix) and why two start spots dropped the truck. | 2026-12-05 |
| `../tech-plan.md` | The engine's technical plan. | 2026-12-05 |
| `../idea-board.md` | Owner's long-range ideas. Not scheduled. | 2026-12-05 |

Kept outside the repo (clean room, never pushed): `wts-re/specs/truck-drivetrain.md` and
`wts-re/specs/render-frame.md` (frame capture: day and night frames, 373 lines, 14 open questions; done 2026-12-05).

## Ledger: tested on our data

Engine state for all rows dated 2026-12-05: no windowed app, no mirrors, no traffic, flat
shading model, package format v2, gate route near Barstow only (49 km, 46 sectors), one PC.

The last eight rows come from the seven worker branches merged on 2026-12-05 (`wts-fly`,
`wts-play`, `wts-gputime`, `wts-loadtrace`, `wts-parity1`, `wts-matfix`, `wts-drive3`). Their
engine state: offscreen renderer for the measurements, a window only in `ots play`, no mirrors,
no traffic, view step 2, an RTX 4090 at 1920x1080. The GPU and load numbers were taken before
the shading parity pass was merged. "Under load" means other sessions' CPU and GPU jobs were
running; those timings need a quiet-PC rerun before anyone builds on them. The program is
named `ots` since 2026-12-05; the docs written that day still show the old `wts` commands.

| Item | Source | Result | Verdict | Retest at |
|---|---|---|---|---|
| Curve models (roads, fences, guardrails bent along curves) dominate decode | ideas.md F; Muse 7; Dot 2, 3, 11 | 97.8% of generated-mesh decode time, 426 ms per sector; 1,690 MiB stored, 7,868 MiB decoded; worst spot needs 4,017 MiB at once | Supported. Bend on the GPU or prebake. Top of the performance list. | After GPU bending lands; after cluster LOD |
| Terrain hides objects for a whole stretch of road | ideas.md C; Dot 4; Muse 1, 13 | 41 to 51% of in-range objects hidden from a 200 m stretch by terrain alone | Supported as an upper bound on candidates. Not a proof: sampled, terrain only. | When mirrors exist; when the real shading and alpha-tested plants are in; other regions (plains, mountains, cities) |
| Content near the route against what the load radius holds | ideas.md A; Muse 12 | 62 to 71% of objects within 1,500 m are seen from somewhere on the route; 17 to 20% of everything loaded is ever seen | Supports road ribbons. Pruning needs every road, not one route. | Whole-network audit; after view distance grows |
| Eviction that knows the route ahead (Belady). Gemini 2 assumes 40 to 50% of the budget is stranded; our trace does not show that. | ideas.md E; Muse 4; Dot 7; Gemini 2; Codex2 2 (fails its own 10% oracle gate) | A perfect oracle saves 1 load of 48 at the tightest budget | Killed at sector granularity on a one-way drive | If streaming units get smaller than a sector; on repeated or looping drives |
| Sharing byte-identical generated meshes | ideas.md F; Dot 12; Codex2 4 | 17 of 81,014 meshes repeat (0.6 of 7,868 MiB) | Killed for generated meshes. Models and textures already share by path; not hashed. | After GPU bending changes what is stored |
| Far scenery baked from one side only | ideas.md D | See ideas.md | Killed | No |
| Sector package size after recipe storage | wts-world | Largest 1,128 MiB to 86 MiB; route cache 12 GiB to 2 GiB; cold build p95 8.6 s to 0.84 s | Done, merged | After GPU bending; ETS2 |
| Gate route streaming | wts-world `stream_fly` | 0 late sectors, thrash 0, 2 GiB budget, smallest head start 5.7 s cold | Passes. More prefetch shows no gain on this route. | Every view-distance increase; with a truck at real speed; surprise turns; ETS2 |
| ETS2 on cache version 3 | `docs/ets2.md`; tools `plaintex`, `effects` (wts-cook examples) | Cold cook 140.1 s, 23.3 GiB, 243,959 entries, 0 failed, 106 files absent from the install; verify 0 bad. 6 RG16 truck normal maps stored exactly and sampled right; direction not judged because the renderer has no normal mapping. 909 plain textures are 406.9 MiB: best lossless route 308.2 MiB (-24.2%) at a third of the decode speed, left-pixel delta 360.2 MiB (-11.5%) at the same speed. Six city shots all show faults. | Cooks, loads, drives 20 s with 0 missing. Picture not at parity: green terrain-transition placeholder strips on most roads (486 materials, 3,762 models), base-only layered building effects, water, terrain holes. Lossless route not taken: 0.4% of the cache. | After the placeholder swap; after normal mapping (RG16 direction); cook time on a quiet PC |
| Cook codecs and layout (group d and first-frame reads). Round 2 merged 6b58ed5: zstd 3 default, lossless BCn shuffle (9.3% smaller on a 500-texture sample), small blobs grouped into one pack (materials 3,717 reads and 205 ms to 2 reads and 12 ms), ATS cache 10.39 GiB, first sector 602 to 400 ms, cold cook 34 to 47 s on a busy PC (quiet-PC run owed). The engine loader does not use the grouped read plan yet. Round 1: | wts-cook3, `docs/bench-cook.md` | ATS cache 11.24 to 10.26 GiB; cold cook 30.7 to 98.2 s; first gate sector read plus decode 602 to 703 ms (inside noise). LZ4 and GDeflate store more than zstd 9; GDeflate CPU decode 4 to 5 times slower. | Smaller, not faster. Read time follows request count, not bytes: 3,717 material blobs (1.3 MiB) take longer than 58 MiB of meshes. Batch small blobs next. BCn shuffle not run. | After small-blob batching; with GPU upload in the number |
| Drop top mip levels no road camera can sample | Gemini 3; ideas.md G; tool `wts-lab-ideas` example `mipceil` | 0.29% of texture bytes per sector (146 of 50,655 MiB), 0.07% with one shared copy; kill line was 10%. 94% of texture bytes belong to a texture placed within 25 m of a drivable cell. Lower bound; looser variants reach 0.83% and 5.7%. | Small, parked. 146 MiB on this route. Costs a free-camera sidecar and needs texture streaming first; nearly free to add once that exists. | Other regions. The 5,236 missing names are settled (`docs/missing-materials.md`): terrain paint-color names, textures of at most 10 material paths were left out; section G not rerun. |
| Hiding proofs made once per bridge or building model and reused at every copy | Codex2 1; ideas.md H; tool `wts-lab-ideas` example `occluder_census` | Of the objects terrain leaves visible from a 200 m stretch, solid models with 5 or more copies hide 0.77% (lower bound); 8.40% if every big box counted as a filled wall (upper bound for one model alone). Any solid model: 1.01%. Terrain hides 60.9% of in-range pairs. Rows of buildings, wall runs and trees were not combined. | Small, parked on this desert route. Repetition is fine (76% of solid hiding comes from repeated models); there is little single-model hiding to reuse. Needs a proof checker, which is months of work. | A dense city and an ETS2 route before deciding; when combined occluders are measured |
| Vegetation as an occluder (group a) | `foliage-occlusion-research.md`; ideas.md I; tool `wts-lab-ideas` example `foliage_census` | Of pairs terrain leaves visible: plants as filled boxes hide 73.31% (ceiling, biased up); provably solid plant parts hide 0.88% (6.28% without the 0.25 m shrink; trunks alone 0.01%). 92% of the hidden objects are plants. 50.1% of 1.86 million plants are taller than 3.5 m. | Offline proofs: small, parked (0.88% for a checker, wind bound and proof store). The large share is reachable only per frame from the depth buffer, so two-phase Hi-Z moves up group (a). Use the ceiling for draw order and load priority, where a wrong guess costs time and no pixel. | Per-pass GPU timing is done (`docs/bench-gpu.md`): a Hi-Z 2x2 test hides 14.1 to 60.8% of plant triangles at 750 to 1,500 m at the three sound spots, and nets about zero in frame time at view step 2. Still open: a forested or hedge-lined route; real wind travel from the render spec; rerun of ideas.md I with the material-name fix |
| Read backend | wts-jobs | About 281,000 unbuffered 4 KB reads/s in 3 runs; 7,000 to 13,000 in two later runs, unexplained. `docs/bench-load.md` (2026-12-05, under load, quiet-PC rerun owed): the load makes no small unbuffered reads (14 whole-file reads, 450.3 MiB, 3,619 MiB/s warm; the rest arrives through page faults on mapped packs). `read_bench` on the completion port at depth 32 gave 154,873 reads/s with three other heavy jobs running and 353,027 after; the 7,000 to 13,000 range matched the completion port at depth 1 and the thread backend at depth 32. | Still unresolved for the two slow runs. Lead: the rate followed the CPU share the I/O threads got, not the drive; check their queue depth and backend first. Not on the load's path today. | Quiet-PC `read_bench`; if the loader starts making small reads |
| Streamed route fly-through (`ots fly`): streaming and rendering together, frame log for the bench gate | owner; worker `wts-fly`, merge ef8e1b5 | No result doc in the repo: see merge ef8e1b5 and its lines in `docs/process.md`. From `docs/bench-gpu.md`: the 49.3 km gate route at 4x speed is 52,984 frames in 539.2 s, with 3,055 frames over 33 ms in a flight that shared the GPU with other jobs. Scene arrays: view step 0 peaks at 77% of view step 2, so reserves are 0.8 and 0.9 of it; one storage buffer stops at 4 GiB. | Merged. No gate verdict: every gate timing so far is under load, quiet-PC rerun owed. | Quiet-PC gate run; every view step; with a truck at real speed |
| Drivable truck in the fly window (`ots play`): box model, sim thread, scripted driver | owner; worker `wts-play`, merge 6315256 | No result doc in the repo: see merge 6315256 and its lines in `docs/process.md` for the scripted run. Found on the way: a driver that picked the nearest lane each frame went 5.2 m off the lane in bends (now follows one lane and slows before bends); collision loaded on arrival froze the truck about 1 s at sector borders (now prefetched 1,200 m around the truck). | Merged. No stock parity yet. Frame timings under load, quiet-PC rerun owed. | Against `docs/bench-drive.md` when the stock driving baseline lands; quiet-PC run |
| GPU time per pass and per distance band; what occlusion culling would remove (group a) | Muse survey 19, 31; ideas.md I; worker `wts-gputime`, merge 849d55e; `docs/bench-gpu.md` | Five parked spots, GPU to itself, p50: frame 1.2 to 2.1 ms; culling 0.14 to 0.21 ms; no depth pass. Largest cells: beyond 1,500 m, not plants, 0.40 to 0.92 ms at three spots; plants at 750 to 1,500 m, 0.19 to 0.27 ms. No Hi-Z culling of any kind exists. A Hi-Z 2x2 test would remove 35 to 46% of camera draws and 16 to 30% of camera triangles at the three spots with a sound picture, 0.22 to 0.28 ms of a 1.2 to 1.3 ms frame, for an added 0.2 to 0.3 ms (pyramid cost estimated, not measured). Repeat check: 58 of 60 rows within 10% on minimums, 45 of 60 on medians. Timing on against off: 0 pixels differ in fixed-order mode. Whole route: 5.8 M camera triangles per frame on average, 57% of them beyond 1,500 m and not plants; route times under load, quiet-PC rerun owed (counts and shares stand). | Measured. Two-phase Hi-Z nets about zero at this view step on this card; first look at the far non-plant band and at plants 750 to 1,500 m. These per-band times replace the unplaced 0.5 ms figure in `codex-round2-examination.md`. Two frames with the same settings differ by 25 to 50,878 pixels in normal order (coplanar surfaces swap winners): a picture defect to fix. | Quiet-PC route flight; the two broken spots (14,789 m and 44,366 m) after their models are fixed; higher view steps, another card and resolution; after shading parity and cluster LOD |
| Buffer-switch cost in our renderer | Muse survey 19; `docs/bench-gpu.md` "CPU side and state changes" | Per frame at every spot and over the route: 3 descriptor set binds, 6 pipeline binds, 0 vertex and 0 index buffer binds, 5 to 6 indirect draw calls. Recording the frame 0.05 to 0.07 ms of CPU, submit 0.03 to 0.04 ms (route: 0.087 and 0.038 ms under load, quiet-PC rerun owed). | Closed for the current renderer: nothing is rebound per sector or per draw. | When mirrors, more passes or a second vertex layout are added |
| First drivable frame trace (group c) | Codex 1; Dot 1; owner; worker `wts-loadtrace`, merge b3add4d; `docs/bench-load.md` | Process start to first frame with all 14 start sectors, Barstow, view step 2, 3 runs each: warm 4,258 ms (4,152 to 4,542), cold OS cache 4,749 ms (4,683 to 4,813). The 8 sectors within 4,000 m are drawable at 2,355 ms warm, 2,721 ms cold. Sector prepare is 74% of the wall time; curve-model bending is 7.1 s of CPU (half of the load's CPU) and one bend job for a sector 5,383 m away runs 2,911 ms and sets the path. Renderer create 483 ms sits on the path and need not. 33.7% of bytes read (591 MiB) serve sectors beyond 4,000 m. Textures: 1,890 MiB decoded to show 354 MiB. 5,674 `.mat` files are read from the game archives during the load. Ceilings: dependency slice 1,903 ms warm, 2,028 cold; boot snapshot 2,470 and 2,764; root index 229 and 282; pipeline binaries 2.4 ms. All timings under load, quiet-PC rerun owed. | Measured. The 0.5 s stop line for the dependency slice is passed (1.9 s can move). Largest items: the bend job, then moving renderer create off the path. Disk is not the limit: cold adds 491 ms (12%). | Quiet-PC rerun; after GPU bending; cold driver shader cache; windowed swapchain; another start spot |
| Stock shading parity, first pass | render-frame spec; `docs/materials.md`; worker `wts-parity1`, merge affcb00 | No error table in the repo: see commits a2d2004 to 6986c7f and the worker report. Landed: vertex color times 2 and the amod, mult, iamod, weight, over and oclu layers; day sun and flat ambient from the stock frame; distance fog (none for the first 121.6 m) and sky color; stock tone curve; fixed day exposure 0.165 fitted at the Barstow compare spot; cut-out alpha test at 0.05 with a dithered fade at the end of the plant distance. Tools: `ots compare`, `ots regions`. | First pass merged; parity not reached. Exposure is one fitted value because the stock adapted value is not known. Per commit a2d2004 the streamed (fly) path still draws the base layer alone. | Error table at more spots and at night; when the streamed path draws every layer; when adapted exposure is in the spec |
| 5,236 of 16,341 material names not found in the cook cache; Billings and Nampa start spots fall through | ideas.md; worker `wts-matfix`, merge 1c602dc; `docs/missing-materials.md` | All 5,236 were terrain names with a `#rrggbb` paint color looked up whole (511 `.mat` paths, 10 seen only tinted); 0 missing after `terrain::split_tint`. They carried 64,341 draws (2.14%) and 2,638,478 triangles (0.40%). The renderer never missed them. Start spots: both sat on the last node of the road graph and the truck dropped in the real game; starts moved 60 m and 63 m, height held after 40 s (50.06 m and 44.88 m). Beaumont's start moved 50 m by the same rule. | Done. No material is missing; the picture did not change. | ideas.md G to I rerun with the fix; full baseline rows for Billings and Nampa in `docs/bench.md` |
| Trailer and fifth wheel in `wts-drive` | wts-re spec (6.7, 8.3, 8.4); worker `wts-drive3`, merge 57aa0e3 | No result doc in the repo. Worker report: `drive_test` passes 27 checks loaded and empty, 0 allocations, 13 replay hashes identical. Trailer pitch and yaw inertia use the body's model length, not the spec's assumed 1.5 times axle span (commit cadbd94). | Merged, matches the spec as written. Braking at 1.28 g and the launch drop to neutral follow the spec and are not yet compared with stock. | Against stock telemetry in `docs/bench-drive.md` |
| Stock driving baseline against our truck (Kenworth W900, no trailer, default settings) | owner 2026-12-05; worker `wts-drivebase`, merge 0d88c61 | `docs/bench-drive.md`. Stock then ours: 0 to 60 mph 21.95 s and 18.44 s (ours 16% quicker); full-brake stop from 60 mph 107.9 ft and 92.5 ft (ours 14% shorter, mean 1.12 g against 1.30 g); gear changes to 60 mph 5 and 8; end-of-strip speed 99.1 and 100.2 mph. Stock repeat runs agree within 2.5%. | Our truck does not match stock yet: too quick, brakes too hard, shifts too often. Not recorded: neutral coast-down, other shifting modes, top speed, a known-radius curve. | After each `wts-drive` tuning change; with a trailer |
| GPU bending of curve models (group b) | ideas.md F; worker `wts-bend`, merge 5eaa699 | Behind `ots fly --gpu-bend`, off by default. Worker report: mesh decode per sector 676 to 32 ms, peak RAM 13.8 to 8.9 GB, about 1 ms more GPU frame time (under load, quiet-PC rerun owed). After merging main: gate pass on a short fly, `ots play` pass with the flag off. | Works; not the default. Not checked: detail-level pops in motion, the merged picture against the CPU path. Overlap group (b) still needs prebake and span caches run on the same input. | Before making it the default; after cluster LOD |
| Picture parity set: stock against ours at twelve spots (junction, desert highway, forest, grade, bridge, tunnel, interchange, rest area, yard, farmland, main street, long view) | owner 2026-12-05; `docs/parity-set.md`; `ots parity`, `wts-baseline shots` | First run 2026-12-05: mean dE 24.6 (best 15.7 `grade`, worst 47.3 `farmland`); mean edges missing 23%, extra 23%; exposure +0.0 to +0.7 stops at ten spots, -1.8 and -2.1 at `farmland` and `main_street`. Our side reruns in 37 s, the game side in about 6 minutes. | Yardstick in place. Top of the worklist: dark Sierra and valley lighting, wrong ground patches, green road-edge strips, missing small plants, broken barriers and fences. | After each render fix (`--ours-only`); game side again when a game build ships or the camera spec changes |

## Ledger: in progress

| Item | Source | Where | Reports |
|---|---|---|---|
| Route-aware prefetch and RAM-following budget: merged (cde3da7), off by default; route head start 39.1 s against 7.5 s, 0 late, 0 thrash; shrink path ran only in tests | wts-stream2 | main | retest on real low memory |

## Ledger: not tested

Each row names the cheapest test the source proposes. None of these gains is established.

| Item | Source | Cheapest test | Blocked on |
|---|---|---|---|
| First drivable frame: load only what the first frames need | Dot 1; Codex 1 | Trace done 2026-12-05 (`docs/bench-load.md`, under load, quiet-PC rerun owed): at most 1,903 ms warm and 2,028 ms cold can move, so the 0.5 s stop line is passed. Next test: build the slice (8 sectors within 4,000 m first, top mips later) and time it. | Nothing. Decide with GPU bending: most of the gain is one far sector's bend job. |
| Exact prebaked pages for the slowest recipes (Codex: keep only those whose measured saved time per stored byte pays) | Dot 2; Codex 12 | Force prebaked pages for the worst bend-heavy sector, compare ready latency and output hashes | Decide against GPU bending first |
| Bend curve models in a compute or vertex shader (Gemini: vertex pulling for fences and far strips, one compute bake for near road shared by all views) | Muse 7; ideas.md; Gemini 10 | One fence run built three ways (baked, CPU, GPU): bytes, ms, pixel diff | In progress, worker `wts-bend`. Baseline to beat from `docs/bench-load.md` (under load, quiet-PC rerun owed): 4,479 recipes take 7.1 s of CPU in the first load, 2.9 s of it on the critical path. |
| Recipes arriving in arc slices by first use (Codex: restart checkpoints every few spans) | Dot 3; Codex 5 | One curved fence across two sectors, identical bytes and collision at the join | After the two rows above |
| Road-interval visibility with a proof (Codex: separating-plane test against one real blocker; Disocclusion Buffer, MIT, to find candidates) | Dot 4, 8, 9; Muse 1, 3; ideas.md 1; Codex 2; Gemini 1 (keyframe lists every 200 m, deltas every 25 m) | One earth cut with three plant blocks, fuzz the camera envelope; one false negative kills it | Mirrors, alpha-tested plants, cluster LOD. Prior art: Voicu et al. 2025, Epok, two path-event patents. |
| Draw lists cooked per road segment (Codex: reversible enter and leave events with checkpoints) | Muse 3; Codex 13 | Hand-build the list for the densest spot, compare CPU submit and GPU time | Same as above; level of detail depends on exact camera position |
| Mirrors share one candidate fetch (Gemini: one scan emits a per-view bit mask; curb mirror tests one cell; main and wide mirror as a multiview pair) | Dot 5; Muse 2; Codex 11; Gemini 5 | GPU timestamps for gather and compaction per view at the 11 spots | Mirrors do not exist yet |
| Earliest-possible-need deadlines across every junction exit (Codex: exit-only work waits until the turn is committed) | Dot 6; Codex 3; Gemini 6 (turn signal, lane drift and braking as early cues) | Feed logged read, decode and upload times to an event simulator, force last-frame branch changes | Lane graph merged |
| Junction packing: shared base plus a rescue set per exit | Dot 10; Muse 14 | Page overlaps at ten forks | Lane graph merged |
| Shader programs compiled per route in idle time | Muse 6; Dot survey 12; Codex survey 12; Gemini 11 | Count distinct pipelines first seen on the gate route, time each compile. Partly answered by `docs/bench-load.md` (under load, quiet-PC rerun owed): the renderer has 8 pipelines in all and creates them in 2.4 ms with a warm driver cache. | A cold driver shader cache, which the trace could not make without admin rights. Likely small while the pipeline count stays at 8; recount after parity materials. |
| S3-FIFO or SIEVE in place of LRU off-route | Muse 4 | Replay recorded sector traces through LRU, S3-FIFO, SIEVE | Recorded drives; low value while Belady saves 1 of 48 |
| Learn the player's routes | Muse 5 | Replay recorded sessions: share of loads predicted 30 s early | Playable build and real sessions. Patent US 12,066,297 needs a claims read. |
| Idle-time pre-positioning; route tapes | Muse 10, 15; ideas.md 2, 6; Gemini 8 | Hand-build a tape for the gate route, compare sector-ready latency | Playable build |
| Far scenery as visual events; horizon gate (Codex: a proven hidden stretch sets the load deadline for a far landmark) | Muse 8, 13; Codex 4; Gemini 7 (horizon profile per 25 m of road; small far-only package per sector) | Histogram far-set size per 100 m on plains, mountain and city routes; gated byte share on the gate route | Longer view distance in the renderer |
| Never-visible pruning over the whole road network (Gemini: keep stripped data in a free-camera sidecar; strip only if it also casts no visible shadow) | Muse 12; Gemini 14 | Audit one sector from every road sample in it | Free camera and photo mode need the unpruned data |
| Meshlet codec decoded in the mesh shader; zstd dictionaries per data family | Muse 11; internal-surveys | Run both over the largest package: size and decode time | Cluster LOD decision |
| Idle scheduling and deadline promotion of in-flight jobs | Dot 14 | Background cook plus a dense drive on 8 threads and 8 GB, compare p99 | Playable build |
| Receiver-aware shadow caster proofs (Codex: table by road stretch and sun direction) | Dot 15; Codex 6; Gemini 15 (16-bit mask per sun bin) | Dawn, noon, dusk at an interchange with an offscreen caster | Shadow parity first |
| Two-phase Hi-Z occlusion culling | Muse survey 31 | First half answered 2026-12-05 (`docs/bench-gpu.md`): ours has no Hi-Z culling at all. Measured baseline at three sound spots, GPU to itself: gross saving 0.22 to 0.28 ms of a 1.2 to 1.3 ms frame against an added 0.2 to 0.3 ms (pyramid cost estimated), net about zero; 0.7 to 0.9 ms net where something large fills the view (two spots with broken models as a stand-in). Build estimate 600 to 900 lines. Still to test: over a real crest at speed, and at higher view steps. | Not built. Pays at higher view steps, slower cards or costlier pixels; a tighter far cut for the band beyond 1,500 m and plant LOD at 750 to 1,500 m come first. Fix the two broken models before trusting the crest numbers. |
| Cluster LOD, plants as instanced parts, impostors | internal-surveys | View-distance sweep at equal frame time, side by side with stock | Unblocked: `ots fly` is merged. Where to aim, from `docs/bench-gpu.md`: 57% of camera triangles over the route are beyond 1,500 m and not plants; plants at 750 to 1,500 m are the second cost. |
| Far layers redrawn at a speed-set rate; detail swaps while hidden; per-PC cost map (Gemini 13: re-cull far rings every few meters with a padded frustum, no picture change) | ideas.md 3, 4, 5; Gemini 13 | See ideas.md | Renderer work; picture risk on the first one |
| Bent or wind-deformed vertices computed once and shared by the main view and mirrors | Codex 7; Codex2 8 | Count instance and LOD pairs drawn by more than one view, mirrors on and off | Mirrors; decide with GPU bending, which already produces one shared buffer |
| Separate lifetimes for packed bytes, CPU copy and GPU copy of a span | Codex 8; Codex2 2 | Replay a city loop at 2 GiB with three keep policies: byte-seconds held, p99, misses | GPU bending decision. Our 1,690 MiB stored against 7,868 MiB decoded says the packed copy is cheap to keep. |
| Certificates that the stock LOD choice cannot change over a stretch | Codex 10 | One dense plant stretch: count choices fixed across the camera envelope | Stock LOD rule in the render spec |
| Plant transforms as shared fields plus lossless residuals in small blocks (Gemini: FastLanes and ALP columns, MIT, decoded in the cull shader) | Codex 15; Gemini 9; Codex2 9 | Most plant-heavy sector: stored size, block decode p95, hashes equal | Nothing; compare against the `wts-cook3` compression table first |
| Small root index with first-use and dependency data ahead of sector payloads | Codex survey 10 (PMTiles) | Bytes read before the first sector is usable, before and after. Ceiling from `docs/bench-load.md` (under load, quiet-PC rerun owed): 229 ms warm, 282 ms cold; today 1.0 MiB in 637 files plus the 16.6 MB index are read before the first sector request. | Nothing. Small next to the bend job and the renderer-create move. |
| Repair visibility proofs after a mod; spend bake time on the stretches that pay | Codex 9, 14; Codex2 12, 13 | One mod that removes a blocker and adds a far object, against a full recook | Visibility proofs exist |
| Trailer and cab inner hull stamped into mirror depth before culling | Gemini 4 | Box inside the trailer as a depth pre-pass for the side mirrors, GPU timestamps before and after. Kill under 0.08 ms. | Mirrors and a trailer |
| Whole cooked map held compressed in spare RAM; OpenZL for structured data | Gemini 12 | Largest package through OpenZL and through zstd: size and decode time. Check the OpenZL release and license first. | `wts-cook3` compression table |
| Boot snapshot per save point with pipeline binaries | Gemini 11; Codex2 3 | One spot dumped to a single file, cold launch to first frame. Ceiling from `docs/bench-load.md` (under load, quiet-PC rerun owed): 2,470 ms warm, 2,764 ms cold, against a floor of 1,788 ms warm. The 0.25 to 0.5 s claim cannot hold on this build: 491 ms pass before `main`, instance and device are done, with no data loaded. Pipeline binaries: 2.4 ms to gain with a warm driver cache. | Nothing. The trace does not split uploaded bytes by sector, so a near-sectors-only snapshot is not sized yet. |
| Visible-object list stored as changes along the road, with full lists at checkpoints and junctions | Codex2 6; Codex 13 | Event count, worst-frame decode and seek time against plain per-stretch lists. The report's 83 to 1 size example is about 8 to 1 at its own 10 m sampling. | Visibility proofs exist |
| Shader variants with decisions that cannot change on a road stretch removed | Codex2 7 | Ten costliest materials: find one constant, expensive branch; image must stay bit-equal | Parity materials. Recompiling can change rounding. |
| Precomputed draw order per stretch; data layout picked per PC in idle time; pipeline libraries and device-generated commands | Codex2 10, 11, survey 9, 10 | CPU submission time for one frozen opaque draw group; two layouts on three traces | Unblocked, and the buffer-switch profile is done (`docs/bench-gpu.md`): the whole frame is 5 to 6 indirect calls, recorded in 0.05 to 0.07 ms and submitted in 0.03 to 0.04 ms, so there is little CPU submission time left to save. Draw order still matters for the picture: unordered culling makes coplanar surfaces swap winners. |
| Rule: release a resource only after every pass and in-flight GPU use is done with it (windshield, mirrors, shadows) | Codex2 14 | Log each pass that uses a resource; change sun, mirrors and direction | Mirrors and shadows. A correctness rule, not a gain. |

## Everything retested at parity

When the side-by-side and telemetry checks pass, rerun before trusting any number above:
1. The 11-spot frame-time comparison against `bench.md`, with PresentMon per-frame times.
2. The gate route with a truck at real speed, mirrors on, and at every view-distance step.
3. All six measurements in `ideas.md` with the final shading, alpha-tested plants and mirrors.
4. The same on one ETS2 route, one mountain route, one plains route and one large city.
5. Load time from request to first correct frame, cold and warm OS cache.
6. An 8 GB VRAM run and an 8-thread run.

Added 2026-12-05 by the seven merged branches. Items 7 to 9 need only a quiet PC or a model
fix and should not wait for parity:
7. Quiet-PC reruns of everything marked "under load": the two route flights in
   `docs/bench-gpu.md`, the whole load trace in `docs/bench-load.md`, the `ots fly` gate
   timings, the `ots play` frame timings, and the cold cook in `docs/bench-cook.md`.
8. The hidden-draw numbers at 14,789 m and 44,366 m in `docs/bench-gpu.md`, after the terrain
   sheet over the sky and the plant card wall are fixed.
9. `docs/ideas.md` sections G to I with the material-name fix (`terrain::split_tint`).
10. GPU time per pass and band with the parity shading, at every view step, at a second
    resolution and on a second card; the two-phase Hi-Z balance with those numbers, and over a
    real crest at speed.
11. The load trace with a cold driver shader cache, a windowed swapchain and a second start
    spot, and again after GPU bending lands.
12. Full stock baseline rows for Billings and Nampa at their new starts in `docs/bench.md`.
13. Trailer braking (1.28 g) and the launch drop to neutral against stock telemetry
    (`docs/bench-drive.md`), loaded and empty.
14. The shading error table at more than the one Barstow compare spot, by day and by night,
    once the streamed path draws every texture layer.

## Legal flags from the reports (before going public)

- Path-based visibility preloading patents US 9,916,763 and US 10,109,103, route-deviation
  prefetch application US 2026/0104268, per-user route prediction US 12,066,297, and a
  visibility-event application 2019/0236964. No claims read has been done.
- Added by the Codex report: US 12,737,990 (3D streaming along navigable paths), US 9,472,019
  (delta-PVS streaming), EP 2217882 (corridor maps with alternatives), applications
  US 2025/0037377 (precomputed cells) and US 2026/0034441 (game asset streaming), and
  US 10,062,140 (shared vertex work for multiview). No claims read.
- Added by the Gemini report: US 11,123,634 (file read order for prefetch and storage layout).
  It cites TruckLib for curve data; TruckLib is GPL-2.0 only and stays local-only for us.
- Licenses the reports could not confirm: listed in each report's "could not verify" section.
  Treat those sources as ideas only.
- Added by Codex round 2: WO2026151632A1 (visible surfaces from camera-accessible space), a
  2000 patent on distance-indexed visibility events and a 2004 patent on guarded partial
  evaluation of shaders (numbers not in the pasted text). No claims read.

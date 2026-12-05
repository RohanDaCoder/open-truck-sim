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
| `codex-round2-examination.md` | Our check of round 2 against our measurements: two designs already killed by our data, five repeat existing rows, one new cheap test. | 2026-12-05 |
| `foliage-occlusion-research.md` | Our own web research (38 sources opened): can vegetation hide things with a guarantee. Answer: no published method does for alpha-tested, wind-moved plants over a camera region. Holds a conservative design and a three-count experiment. Prompt: `prompt-foliage-occlusion.md`. | 2026-12-05 |
| `internal-surveys.md` | Our own three web surveys: libraries to borrow, rendering sources, newest techniques. | 2026-12-05 |
| `../ideas.md` | Our own ideas with nine measurements on the gate route's 46 sectors. Tool: `crates/wts-lab-ideas`. | 2026-12-05 |
| `../materials.md` | What each SCS material effect computes, from SCS Blender Tools, and where our shading differs. | 2026-12-05 |
| `../bench.md` | Real-game baseline: frame times at 11 spots, load times. | 2026-12-05 |
| `../tech-plan.md` | The engine's technical plan. | 2026-12-05 |
| `../idea-board.md` | Owner's long-range ideas. Not scheduled. | 2026-12-05 |

Kept outside the repo (clean room, never pushed): `wts-re/specs/truck-drivetrain.md` and
`wts-re/specs/render-frame.md` (frame capture: day and night frames, 373 lines, 14 open questions; done 2026-12-05).

## Ledger: tested on our data

Engine state for all rows dated 2026-12-05: no windowed app, no mirrors, no traffic, flat
shading model, package format v2, gate route near Barstow only (49 km, 46 sectors), one PC.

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
| Cook codecs and layout (group d and first-frame reads). Round 2 merged 6b58ed5: zstd 3 default, lossless BCn shuffle (9.3% smaller on a 500-texture sample), small blobs grouped into one pack (materials 3,717 reads and 205 ms to 2 reads and 12 ms), ATS cache 10.39 GiB, first sector 602 to 400 ms, cold cook 34 to 47 s on a busy PC (quiet-PC run owed). The engine loader does not use the grouped read plan yet. Round 1: | wts-cook3, `docs/bench-cook.md` | ATS cache 11.24 to 10.26 GiB; cold cook 30.7 to 98.2 s; first gate sector read plus decode 602 to 703 ms (inside noise). LZ4 and GDeflate store more than zstd 9; GDeflate CPU decode 4 to 5 times slower. | Smaller, not faster. Read time follows request count, not bytes: 3,717 material blobs (1.3 MiB) take longer than 58 MiB of meshes. Batch small blobs next. BCn shuffle not run. | After small-blob batching; with GPU upload in the number |
| Drop top mip levels no road camera can sample | Gemini 3; ideas.md G; tool `wts-lab-ideas` example `mipceil` | 0.29% of texture bytes per sector (146 of 50,655 MiB), 0.07% with one shared copy; kill line was 10%. 94% of texture bytes belong to a texture placed within 25 m of a drivable cell. Lower bound; looser variants reach 0.83% and 5.7%. | Small, parked. 146 MiB on this route. Costs a free-camera sidecar and needs texture streaming first; nearly free to add once that exists. | If the 5,236 missing materials turn out to hold far-only textures; other regions |
| Hiding proofs made once per bridge or building model and reused at every copy | Codex2 1; ideas.md H; tool `wts-lab-ideas` example `occluder_census` | Of the objects terrain leaves visible from a 200 m stretch, solid models with 5 or more copies hide 0.77% (lower bound); 8.40% if every big box counted as a filled wall (upper bound for one model alone). Any solid model: 1.01%. Terrain hides 60.9% of in-range pairs. Rows of buildings, wall runs and trees were not combined. | Small, parked on this desert route. Repetition is fine (76% of solid hiding comes from repeated models); there is little single-model hiding to reuse. Needs a proof checker, which is months of work. | A dense city and an ETS2 route before deciding; when combined occluders are measured |
| Vegetation as an occluder (group a) | `foliage-occlusion-research.md`; ideas.md I; tool `wts-lab-ideas` example `foliage_census` | Of pairs terrain leaves visible: plants as filled boxes hide 73.31% (ceiling, biased up); provably solid plant parts hide 0.88% (6.28% without the 0.25 m shrink; trunks alone 0.01%). 92% of the hidden objects are plants. 50.1% of 1.86 million plants are taller than 3.5 m. | Offline proofs: small, parked (0.88% for a checker, wind bound and proof store). The large share is reachable only per frame from the depth buffer, so two-phase Hi-Z moves up group (a). Use the ceiling for draw order and load priority, where a wrong guess costs time and no pixel. | Per-pass GPU timing after `wts fly`; a forested or hedge-lined route; real wind travel from the render spec |
| Read backend | wts-jobs | About 281,000 unbuffered 4 KB reads/s in 3 runs; 7,000 to 13,000 in two later runs, unexplained | Unresolved variance | Before any load-time claim |

## Ledger: in progress

| Item | Source | Where | Reports |
|---|---|---|---|
| Stock driving baseline (telemetry at each gameplay setting) | owner 2026-12-05 | worker `wts-drivebase` | `docs/bench-drive.md` |
| Drivable truck in the window (`wts play`) | owner | worker `wts-play` | scripted 60 s run |
| GPU time per pass and distance band; two-phase Hi-Z check (group a) | Muse survey 19, 31; ideas.md I | worker `wts-gputime` | `docs/bench-gpu.md` |
| GPU bending of curve models (group b) | ideas.md F | worker `wts-bend` | before and after table |
| Stock shading parity, first pass | render-frame spec | worker `wts-parity1` | error table at Barstow |
| First drivable frame trace (group c) | Codex 1; owner | worker `wts-loadtrace` | `docs/bench-load.md` |
| 5,236 missing materials; Billings and Nampa fall-through | ideas.md | worker `wts-matfix` | `docs/missing-materials.md` |
| Trailer and spec mismatches in `wts-drive` | wts-re spec | worker `wts-drive3` | `drive_test` output |
| Route-aware prefetch and RAM-following budget: merged (cde3da7), off by default; route head start 39.1 s against 7.5 s, 0 late, 0 thrash; shrink path ran only in tests | wts-stream2 | main | retest on real low memory |

## Ledger: not tested

Each row names the cheapest test the source proposes. None of these gains is established.

| Item | Source | Cheapest test | Blocked on |
|---|---|---|---|
| First drivable frame: load only what the first frames need | Dot 1; Codex 1 | Trace a cold and a warm load at a dense spot, label the longest dependency chain. Stop if under 0.5 s can move. | `wts fly` merged |
| Exact prebaked pages for the slowest recipes (Codex: keep only those whose measured saved time per stored byte pays) | Dot 2; Codex 12 | Force prebaked pages for the worst bend-heavy sector, compare ready latency and output hashes | Decide against GPU bending first |
| Bend curve models in a compute or vertex shader (Gemini: vertex pulling for fences and far strips, one compute bake for near road shared by all views) | Muse 7; ideas.md; Gemini 10 | One fence run built three ways (baked, CPU, GPU): bytes, ms, pixel diff | `wts fly` merged |
| Recipes arriving in arc slices by first use (Codex: restart checkpoints every few spans) | Dot 3; Codex 5 | One curved fence across two sectors, identical bytes and collision at the join | After the two rows above |
| Road-interval visibility with a proof (Codex: separating-plane test against one real blocker; Disocclusion Buffer, MIT, to find candidates) | Dot 4, 8, 9; Muse 1, 3; ideas.md 1; Codex 2; Gemini 1 (keyframe lists every 200 m, deltas every 25 m) | One earth cut with three plant blocks, fuzz the camera envelope; one false negative kills it | Mirrors, alpha-tested plants, cluster LOD. Prior art: Voicu et al. 2025, Epok, two path-event patents. |
| Draw lists cooked per road segment (Codex: reversible enter and leave events with checkpoints) | Muse 3; Codex 13 | Hand-build the list for the densest spot, compare CPU submit and GPU time | Same as above; level of detail depends on exact camera position |
| Mirrors share one candidate fetch (Gemini: one scan emits a per-view bit mask; curb mirror tests one cell; main and wide mirror as a multiview pair) | Dot 5; Muse 2; Codex 11; Gemini 5 | GPU timestamps for gather and compaction per view at the 11 spots | Mirrors do not exist yet |
| Earliest-possible-need deadlines across every junction exit (Codex: exit-only work waits until the turn is committed) | Dot 6; Codex 3; Gemini 6 (turn signal, lane drift and braking as early cues) | Feed logged read, decode and upload times to an event simulator, force last-frame branch changes | Lane graph merged |
| Junction packing: shared base plus a rescue set per exit | Dot 10; Muse 14 | Page overlaps at ten forks | Lane graph merged |
| Shader programs compiled per route in idle time | Muse 6; Dot survey 12; Codex survey 12; Gemini 11 | Count distinct pipelines first seen on the gate route, time each compile | `wts fly` merged |
| S3-FIFO or SIEVE in place of LRU off-route | Muse 4 | Replay recorded sector traces through LRU, S3-FIFO, SIEVE | Recorded drives; low value while Belady saves 1 of 48 |
| Learn the player's routes | Muse 5 | Replay recorded sessions: share of loads predicted 30 s early | Playable build and real sessions. Patent US 12,066,297 needs a claims read. |
| Idle-time pre-positioning; route tapes | Muse 10, 15; ideas.md 2, 6; Gemini 8 | Hand-build a tape for the gate route, compare sector-ready latency | Playable build |
| Far scenery as visual events; horizon gate (Codex: a proven hidden stretch sets the load deadline for a far landmark) | Muse 8, 13; Codex 4; Gemini 7 (horizon profile per 25 m of road; small far-only package per sector) | Histogram far-set size per 100 m on plains, mountain and city routes; gated byte share on the gate route | Longer view distance in the renderer |
| Never-visible pruning over the whole road network (Gemini: keep stripped data in a free-camera sidecar; strip only if it also casts no visible shadow) | Muse 12; Gemini 14 | Audit one sector from every road sample in it | Free camera and photo mode need the unpruned data |
| Meshlet codec decoded in the mesh shader; zstd dictionaries per data family | Muse 11; internal-surveys | Run both over the largest package: size and decode time | Cluster LOD decision |
| Idle scheduling and deadline promotion of in-flight jobs | Dot 14 | Background cook plus a dense drive on 8 threads and 8 GB, compare p99 | Playable build |
| Receiver-aware shadow caster proofs (Codex: table by road stretch and sun direction) | Dot 15; Codex 6; Gemini 15 (16-bit mask per sun bin) | Dawn, noon, dusk at an interchange with an offscreen caster | Shadow parity first |
| Buffer-switch cost in our renderer | Muse survey 19 | Profile vertex buffer and descriptor rebinding per sector | `wts fly` merged |
| Two-phase Hi-Z occlusion culling | Muse survey 31 | Check whether ours is already two-phase; test over a crest at speed | `wts fly` merged |
| Cluster LOD, plants as instanced parts, impostors | internal-surveys | View-distance sweep at equal frame time, side by side with stock | `wts fly` merged |
| Far layers redrawn at a speed-set rate; detail swaps while hidden; per-PC cost map (Gemini 13: re-cull far rings every few meters with a padded frustum, no picture change) | ideas.md 3, 4, 5; Gemini 13 | See ideas.md | Renderer work; picture risk on the first one |
| Bent or wind-deformed vertices computed once and shared by the main view and mirrors | Codex 7; Codex2 8 | Count instance and LOD pairs drawn by more than one view, mirrors on and off | Mirrors; decide with GPU bending, which already produces one shared buffer |
| Separate lifetimes for packed bytes, CPU copy and GPU copy of a span | Codex 8; Codex2 2 | Replay a city loop at 2 GiB with three keep policies: byte-seconds held, p99, misses | GPU bending decision. Our 1,690 MiB stored against 7,868 MiB decoded says the packed copy is cheap to keep. |
| Certificates that the stock LOD choice cannot change over a stretch | Codex 10 | One dense plant stretch: count choices fixed across the camera envelope | Stock LOD rule in the render spec |
| Plant transforms as shared fields plus lossless residuals in small blocks (Gemini: FastLanes and ALP columns, MIT, decoded in the cull shader) | Codex 15; Gemini 9; Codex2 9 | Most plant-heavy sector: stored size, block decode p95, hashes equal | Nothing; compare against the `wts-cook3` compression table first |
| Small root index with first-use and dependency data ahead of sector payloads | Codex survey 10 (PMTiles) | Bytes read before the first sector is usable, before and after | First-drivable-frame trace |
| Repair visibility proofs after a mod; spend bake time on the stretches that pay | Codex 9, 14; Codex2 12, 13 | One mod that removes a blocker and adds a far object, against a full recook | Visibility proofs exist |
| Trailer and cab inner hull stamped into mirror depth before culling | Gemini 4 | Box inside the trailer as a depth pre-pass for the side mirrors, GPU timestamps before and after. Kill under 0.08 ms. | Mirrors and a trailer |
| Whole cooked map held compressed in spare RAM; OpenZL for structured data | Gemini 12 | Largest package through OpenZL and through zstd: size and decode time. Check the OpenZL release and license first. | `wts-cook3` compression table |
| Boot snapshot per save point with pipeline binaries | Gemini 11; Codex2 3 | One spot dumped to a single file, cold launch to first frame. The 0.25 to 0.5 s claim ignores everything the load trace has not measured. | First-drivable-frame trace |
| Visible-object list stored as changes along the road, with full lists at checkpoints and junctions | Codex2 6; Codex 13 | Event count, worst-frame decode and seek time against plain per-stretch lists. The report's 83 to 1 size example is about 8 to 1 at its own 10 m sampling. | Visibility proofs exist |
| Shader variants with decisions that cannot change on a road stretch removed | Codex2 7 | Ten costliest materials: find one constant, expensive branch; image must stay bit-equal | Parity materials. Recompiling can change rounding. |
| Precomputed draw order per stretch; data layout picked per PC in idle time; pipeline libraries and device-generated commands | Codex2 10, 11, survey 9, 10 | CPU submission time for one frozen opaque draw group; two layouts on three traces | `wts fly` merged; buffer-switch profile first |
| Rule: release a resource only after every pass and in-flight GPU use is done with it (windshield, mirrors, shadows) | Codex2 14 | Log each pass that uses a resource; change sun, mirrors and direction | Mirrors and shadows. A correctness rule, not a gain. |
| 5,236 of 16,341 material paths named by packages not found in the cook cache | ideas.md | Classify the missing paths | Done 2026-12-05, `docs/missing-materials.md`: all 5,236 were terrain names with a `#rrggbb` paint colour looked up whole; 0 missing after `terrain::split_tint`. ideas.md G to I not rerun (at most 10 material paths of textures were left out). |

## Everything retested at parity

When the side-by-side and telemetry checks pass, rerun before trusting any number above:
1. The 11-spot frame-time comparison against `bench.md`, with PresentMon per-frame times.
2. The gate route with a truck at real speed, mirrors on, and at every view-distance step.
3. All six measurements in `ideas.md` with the final shading, alpha-tested plants and mirrors.
4. The same on one ETS2 route, one mountain route, one plains route and one large city.
5. Load time from request to first correct frame, cold and warm OS cache.
6. An 8 GB VRAM run and an 8-thread run.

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

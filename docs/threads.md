# Threads: who uses the cores

Measured 2026-12-05 on the 32-logical-core development PC, release build, hidden window, sound
muted, GPU queue in exclusive mode unless a row says otherwise. Two scripted 60 s drives:
`ots play --spot barstow --script` and `ots play --city los_angeles --script`.

## What the measurement says

1. A steady frame is GPU-bound and needs 0.2 to 0.3 ms of main-thread CPU. The main thread is
   7 to 14% busy at normal settings. No thread is over 14% busy during either drive.
2. The steady frame starts no frame-critical jobs. Culling and draw lists are made on the GPU, the
   truck runs on its own `play sim` thread, sound on its own thread. There was no large main-thread
   item to move.
3. The cores matter while loading. Start-up used 3.6 cores of 32, and one worker spent 2.97 s
   decoding one sector's road meshes in a single job. Obstacle shapes for a dense city sector were
   built on one thread in 4.4 to 8.3 s.

So the work went to three places: the frame order (so the main thread's work overlaps the GPU),
the job system's own costs, and loading.

## How to measure

```
ots play --spot barstow --script --hidden --mute --thread-report
```

`--thread-report` prints two tables: one for start-up (program start to the first frame) and one
for the drive. Each has process CPU and cores busy, the main thread's share of the process's CPU
time, one row per thread (busy %, share, kernel share, CPU ms per frame, top zones by own CPU
time), and the main thread by zone (own CPU, wall, calls per frame, worst call). Thread times come
from the system's per-thread cycle counters, so threads the engine did not start (driver, audio)
are in the table too. The code is `crates/wts-trace/src/threads.rs`; every `zone!` and `span!`
feeds it, and each job is one scope.

Other flags added for this work:

| Flag | What it does |
|---|---|
| `--fixed-step` | Every frame is 1/60 s of game time and the frame waits for the truck thread, so two runs make the same steps. Prints a hash of the truck state at the end. |
| `--no-overlap` | The old frame order (wait for the GPU, then HUD and present). For A/B timing. |
| `--view 0 --size 320x180` | Lowest GPU cost: shortest view distance, small picture. The closest setting to CPU-bound. |
| `--workers N` | Size of the job pool (same as `--jobs N`). 0 or absent: logical cores minus one. For the scaling curve. |

## Before

Old code, exclusive GPU.

| Drive | Setting | Mean ms | p99 ms | Worst ms | Main CPU ms per frame | Main busy | Main share of process CPU | Cores busy | GPU ms |
|---|---|---|---|---|---|---|---|---|---|
| Barstow | default | 1.76 | 2.71 | 11.86 | 0.215 | 12.2% | 65.3% | 0.19 | 1.49 |
| Barstow | 320x180 | 1.88 | 2.75 | 19.53 | 0.222 | 11.8% | 61.4% | 0.19 | 1.51 |
| Los Angeles | default | 3.54 | 4.75 | 38.80 | 0.307 | 8.6% | 35.5% | 0.24 | 3.18 |
| Los Angeles | 320x180 | 3.47 | 4.58 | 36.05 | 0.237 | 6.8% | 51.3% | 0.13 | 3.19 |

A smaller picture did not lower GPU time: the cost is geometry. The lowest view distance does
(table below).

In Los Angeles the `obstacles` thread was as busy as the main thread (8.6%): it built one
sector's shapes on one thread for 4.4 s.

## Changes, each with its number

### 1. HUD and present overlap the GPU

The frame was: record, submit, wait for the GPU, build the HUD, present. Now: record, submit, HUD
and present, then wait. `Renderer::render` is split into `render_submit` and `render_finish`; the
hook in `play.rs` is three lines. The HUD shows the GPU time of the frame before.

Same binary, `--no-overlap` against the default, in one round each:

| Round | Drive | Old order mean / p99 ms | Overlap mean / p99 ms | Change in mean |
|---|---|---|---|---|
| 1 | Barstow, default | 1.79 / 2.86 and 1.75 / 2.76 | 1.62 / 2.59 | -8% |
| 1 | Los Angeles, default | 3.47 / 4.60 | 3.39 / 4.50 | -2% |
| 2 | Barstow, `--view 0 --size 320x180` | 0.83 / 1.49 | 0.71 / 1.36 | -14% |
| 2 | Los Angeles, `--view 0 --size 320x180` | 1.24 / 3.41 | 0.98 / 1.76 | -21% |
| 3 (PC busy with other jobs) | Barstow, default | 2.50 / 11.39 | 2.40 / 8.30 | -4% |
| 3 (PC busy with other jobs) | Los Angeles, default | 6.20 / 10.88 | 4.16 / 5.65 | -33% (noisy round) |

Kept. The gain is the main thread's own 0.1 to 0.2 ms, which is all there was to overlap.

Rounds differ from each other more than the two orders do. In rounds 2 and 3 `present` itself
blocked for most of the frame (1.98 ms wall in Barstow against 0.08 ms in round 1) while other
chats' jobs were running on the PC. Compare inside one round only.

### 2. The job system

Checked with `cargo run --release -p wts-jobs --example frame_bench` (a burst of work each frame,
then asleep until the next, which is what a frame thread does).

| Item | Finding | Fix | Number |
|---|---|---|---|
| Worker count | 31 workers on 32 logical cores, the main thread is the 32nd | None needed | |
| Idle cost | Every idle worker woke every 20 ms to look for work | Idle workers sleep until woken; a 500 ms check remains as a safety net | Idle pool 7.03% of a core to 0.00% |
| `par_for` from the frame thread | The caller waited for a worker to wake before any chunk ran | The caller takes chunks itself; helpers are capped at chunks minus one | Median loop at an 8 ms frame period: 0.368 / 0.470 / 0.680 ms to 0.273 / 0.344 / 0.532 ms (chunk 1 / 8 / 32) |
| Job class from a non-worker thread | `Jobs::spawn` from the frame thread or a loader thread ran as frame-critical. Ground collision builds (up to 1 s each) were queued that way. | `Jobs::spawn_in(class, ..)`; ground builds are now in the streaming class | |
| Stealing | Works: a hot loop reaches about 14x on 31 workers for 10 us items | None | |
| Lock contention | Queues are mutex rings. With no frame-critical jobs in a steady frame there is nothing to contend over yet. | Left alone; retest when per-frame jobs exist | |
| False sharing | Per-worker counters sit in separate allocations; nothing showed in the bench | None | |

### 3. Obstacle shapes on the workers

`wts_world::collide::build_on` makes each mesh's shapes in a streaming-class `par_for`, then
places them in the package's order, so the bytes are the same as on one thread.
`cargo run --release -p wts-world --example collide_par -- X,Z ...` builds both ways and compares
bytes, and compares against the cache file written by the old code.

| Sector | One thread ms | 31 workers ms | Same bytes | Same as old cache file |
|---|---|---|---|---|
| -26,4 (Los Angeles) | 8258 | 770 | yes | yes |
| -17,1 | 421 | 79 | yes | yes |
| -16,1 | 896 | 154 | yes | yes |
| -30,-3 | 959 | 140 | yes | yes |

### 4. Start-up: road meshes and ground collision on the workers

- `fly.rs` `prepare` decodes a sector's generated meshes (roads, fences, bent models) in a
  streaming-class `par_for` and consumes them in order. It was one job per sector.
- `SectorCollision::build_on` makes each mesh's triangles on the workers and joins them in order.
  `cargo run --release -p wts-drive --example ground_par -- X,Z ...` compares vertices and
  triangles of both builds.

| Sector | Ground, one thread ms | Ground, workers ms | Same mesh |
|---|---|---|---|
| -26,4 | 4396 | 2451 | yes |
| -17,1 | 440 | 356 | yes |
| -16,1 | 1018 | 762 | yes |
| -30,-3 | 1046 | 670 | yes |

The ground gain is small (1.2 to 1.8x) because the triangle tree is still built on one thread
after the parts are joined. That tree is now the largest single item at start-up.

Start-up, program start to everything around the start drawn and solid:

| Drive | Before | After change 3 | After change 4 |
|---|---|---|---|
| Barstow | 4.76 s | 3.91 s | 2.48 s |
| Los Angeles | 5.85 s | 5.30 s | 4.60 s |

Cores busy during Barstow start-up went from 3.6 to 8.4. The busiest worker went from 63.7% (one
2.97 s decode) to 45.4%.

## After

New code, default frame order. Round 1 is the quiet round; round 2 ran while other jobs used the PC.

| Drive | Setting | Round | Mean ms | p99 ms | Worst ms | Main CPU ms per frame | Main busy | Main share of process CPU | Cores busy | GPU ms |
|---|---|---|---|---|---|---|---|---|---|---|
| Barstow | default | 1 | 1.62 | 2.59 | 13.40 | 0.185 | 11.4% | 75.9% | 0.15 | 1.48 |
| Los Angeles | default | 1 | 3.39 | 4.50 | 37.55 | 0.291 | 8.6% | 56.2% | 0.15 | 3.19 |
| Barstow | default | 2 | 2.10 | 3.31 | 8.70 | 0.285 | 13.6% | 78.1% | 0.17 | 1.55 |
| Los Angeles | default | 2 | 3.88 | 5.33 | 25.46 | 0.313 | 8.0% | 58.6% | 0.14 | 3.32 |
| Barstow | `--view 0 --size 320x180` | 2 | 0.71 | 1.36 | 20.55 | 0.287 | 40.3% | 88.6% | 0.45 | 0.41 |
| Los Angeles | `--view 0 --size 320x180` | 2 | 0.98 | 1.76 | 15.50 | 0.270 | 27.6% | 86.6% | 0.32 | 0.65 |

The main thread's share of process CPU went up, not down: the process now uses less CPU in total
(idle workers no longer wake, the `obstacles` thread no longer grinds), and the main thread's
0.2 to 0.3 ms is what is left. Share is the wrong target while a frame costs 0.3 ms of CPU. The
number to watch is main CPU ms per frame.

Even at the lowest GPU cost the frame is not CPU-bound: 0.29 ms of main CPU in a 0.71 ms frame.
The engine has no CPU-bound setting on this PC.

## Still on the main thread, by cost

Los Angeles, default settings, own CPU per frame (Barstow in brackets):

| Rank | Item | CPU ms per frame | Worst call ms | Note |
|---|---|---|---|---|
| 1 | `present` | 0.123 (0.081) | 3.2 | Driver and window system. Two thirds of it is kernel time. Cannot move to a worker without a render thread. |
| 2 | Record commands | 0.051 (0.031) | 1.0 | One indirect-draw pass list. Too small to split. |
| 3 | Submit | 0.031 (0.020) | 1.2 | Driver. |
| 4 | Texture streaming | 0.019 (0.007) | 1.6 | Runs once in 16 frames. The worst call is the item to watch for hitches. |
| 5 | HUD build | 0.017 (0.012) | 0.5 | Overlaps the GPU now. |
| 6 | Sim exchange, events, input | 0.013 (0.009) | 1.1 | |
| 7 | Waiting for the GPU | 0.005 CPU, 3.1 wall | 33 | Blocked, not busy. The worst frames (25 to 38 ms in Los Angeles) are here: the GPU, not the CPU. |

Everything else is under 0.003 ms.

## What would use more cores next

1. Build the ground triangle tree in parallel, or cook it once and cache it like the obstacle
   shapes. It is 0.7 to 0.9 s per sector on one worker at start-up.
2. Generated meshes are decoded three times per sector (drawing, ground, obstacles). Decode once
   and share.
3. The `obstacles` thread polls with 2 ms sleeps and loads one sector at a time. Make it a job
   chain.
4. A render thread (frames in flight) would take `present`, record and submit off the main
   thread: about 0.2 ms per frame. Worth it only when the frame becomes CPU-bound, for example
   with traffic and AI.
5. The worst frames come from the GPU (33 ms waits in Los Angeles). That is upload and streaming
   work on the GPU side, not thread work.

## Target design and the road to it (owner 2026-12-05)

Target: frame time keeps falling as cores are added, from 4 to 32 threads, and the truck's
state after a drive is the same whatever the thread count.

### Where today's code stands on that target

`--workers N` (also `--jobs N`) sets the job pool's size; 0 or absent means logical cores minus
one. The curve below is the yardstick for every later step.

Frame time against workers, 60 s drive, exclusive GPU, default settings. One round per drive;
the Los Angeles rounds at 8 workers and up ran while another job used the GPU, so read that
column for its shape only.

| Workers | Barstow mean / p99 ms | Los Angeles mean / p99 ms | Main CPU ms per frame (Barstow) |
|---|---|---|---|
| 1 | 3.03 / 9.36 | 4.72 / 8.15 | 0.558 |
| 2 | 2.53 / 3.71 | 4.56 / 6.28 | 0.463 |
| 4 | 2.82 / 10.16 | 4.41 / 8.47 | 0.486 |
| 8 | 2.58 / 4.18 | 6.32 / 8.57 | 0.363 |
| 16 | 2.59 / 3.85 | 6.51 / 16.63 | 0.435 |
| 31 | 2.54 / 3.82 | 6.29 / 8.46 | 0.390 |

Lowest GPU cost (`--view 0 --size 320x180`), Barstow, with and without `--traffic`:

| Workers | No traffic, mean / p99 ms | Traffic, mean / p99 ms |
|---|---|---|
| 1 | 1.44 / 2.44 | 1.43 / 2.56 |
| 4 | 1.41 / 2.31 | 1.47 / 2.48 (repeat 1.69 / 3.78) |
| 31 | 1.46 / 2.54 | 2.38 / 4.53 (repeats 1.58 / 2.74 and 1.62 / 3.41) |

Flat again, and run-to-run spread (1.58 to 2.38 ms for one setting) is larger than any
difference between worker counts. At this setting `present` blocks for 1.3 ms of the frame
while the GPU needs 0.46 ms: the window system paces the frame, not the CPU.


The mean does not fall with cores, as the measurement predicted: the frame waits for the GPU
and starts no jobs. Only p99 and the worst frame gain from 1 to 2 workers, because streaming no
longer competes with itself for one worker. Main-thread CPU per frame is about 0.4 ms here
against 0.19 ms in the tables above: these runs include the merge of main (detail ring, map
lights, cab animation), which added main-thread work in between.

Start-up against workers is where the cores show. Barstow, own sector cache, quiet PC:

| Workers | Start-up s | World around the start s | Process CPU s | Cores busy |
|---|---|---|---|---|
| 1 | 12.61 | 11.23 | 13.2 | 1.04 |
| 2 | 6.65 | 5.53 | 12.9 | 1.91 |
| 4 | 4.20 | 3.12 | 12.8 | 2.99 |
| 8 | 3.03 | 1.95 | 14.6 | 4.71 |
| 16 | 2.82 | 1.78 | 17.5 | 6.03 |
| 31 | 2.89 | 1.71 | 25.0 | 8.44 |

Loading scales well to 4 workers (3.6x), reaches 5.8x at 8 and is flat after. Two things hold
it there. The ground triangle tree of one sector is one job of 1.2 s, and the start needs it.
And the streamer loads at most 8 sectors at a time (`max_in_flight`). From 8 to 31 workers the
process burns 10 s more CPU for 0.24 s less wall time: that is spinning and waiting, not work.

Two traps met while measuring this. The first curve showed 41 s of start-up at 1 worker with
the worker only 36% busy; a wake-up test (`cargo run --release -p wts-jobs --example
wake_bench`, worst latency 1.2 ms over 18,000 jobs at 1, 2, 4 and 31 workers) cleared the pool,
and the cause was the PC: other chats' CPU jobs, and other branches rewriting the shared sector
cache with their own format so each run rebuilt its sectors. Curves must use
`--sector-cache <own folder>` and a quiet PC. The thread report now also prints the workers'
zones with CPU and wall time, so a zone that waits shows as wall far above CPU.


### The design, part by part

Each part: what top engines do, what fits this code, what exists today.

**1. The frame as a job graph with declared data access.**
- Top engines: Bungie's Destiny engine and Unity's job system make every job declare what it reads
  and writes; the scheduler orders writers and runs readers side by side, and a checker rejects an
  undeclared access. Naughty Dog runs the whole frame as jobs on fibers. None of them takes a lock
  inside the frame.
- Fits here: a small `FrameGraph` in `wts-jobs`. A node is a name, a closure and two lists of
  resource ids (reads, writes). Built once at start-up, sorted into waves, each wave is one
  `par_run`. A debug build checks declared access with a per-resource borrow flag.
- Today: none. The frame is a straight line in `play.rs` with `threads::section` marks. Those
  marks are the node list to start from.

**2. Simulation, render preparation and GPU submission as stages on snapshots.**
- Top engines: Naughty Dog and Destiny run game logic for frame N while render preparation works
  on N-1 and the GPU on N-2. Each stage reads an immutable snapshot of the stage before.
- Fits here: three stages. Sim (truck, trailer, traffic, later AI) writes a `SimSnapshot`. Prepare
  reads it and writes a `RenderPacket` (camera, mover matrices, HUD quads, streaming requests).
  Submit owns Vulkan and reads the packet. The cost is one frame of latency per stage unless the
  camera is re-read late (late latching), which a driving game needs for steering feel.
- Today: half there. The truck is on its own `play-sim` thread and the frame reads its state
  under a mutex (`sim.state.lock()`), which is a lock in the frame. Render preparation and
  submission are one stage on the main thread.

**3. Parallel culling and draw-list building.**
- Top engines: Frostbite and Unreal cull on many threads into per-thread lists and merge them;
  newer renderers (Unreal's Nanite, the id Tech 7 and Assassin's Creed GPU pipelines) cull on the
  GPU.
- Fits here: static world culling is already on the GPU and should stay there. CPU work that will
  grow is per-object: mover matrices (traffic, trailers), animated parts, shadow and mirror views.
  Each view becomes one prepare job; movers are filled with `par_for` into a preallocated slice.
- Today: static culling on the GPU, 0.002 ms of CPU. Movers are filled on the main thread.

**4. Multithreaded Vulkan command recording.**
- Top engines: one command pool per thread per frame in flight, secondary command buffers or
  several primary buffers per pass, submitted in a fixed order.
- Fits here: one pool per worker per frame in flight in `wts-render`; one job per pass (shadow
  cascades, mirrors, main, HUD), each into its own buffer, submitted in pass order.
- Today: one pool, one thread, 0.03 to 0.05 ms per frame. Splitting it now gains nothing. It
  pays when shadow cascades and mirrors add passes.

**5. Per-thread frame arenas.**
- Top engines: a bump allocator per worker, reset at frame end, tagged by frame so a two-frame
  lifetime is possible (Naughty Dog's tagged heaps).
- Fits here: `wts_jobs::FrameArena`, one per worker plus one for the main thread, handed to a job
  through its context, reset at the frame mark. Two generations, so a prepare job's output lives
  until submit has read it.
- Today: none in `wts-jobs`. The renderer has its own GPU arenas (`chunks.rs`). Frame code avoids
  allocation with reused buffers.

**6. Streaming, cooking, physics, traffic, audio and animation as jobs with priorities and deadlines.**
- Top engines: priority classes plus a per-frame budget, so background work yields before the
  frame needs the cores; long jobs are cut into slices.
- Fits here: the three classes exist. Add a deadline to streaming jobs (the frame at which the
  sector is needed, from speed and distance), so the nearest sector is built first. Cut long jobs
  (ground tree, obstacle shapes) into slices under about 2 ms. Move the remaining private threads
  (`obstacles`, `sector dispatch`, `sound-load`, `collide lines`) onto the pool.
- Today: classes yes, deadlines no. Five private threads beside the pool. Traffic steps in a job.
  Audio mixing stays on the device's own thread, as every engine keeps it.

**7. Core layout: performance and efficiency cores, SMT, cache, pinning, count.**
- Top engines: read the topology at start; frame-critical workers go on performance cores, one
  per physical core; background work goes to efficiency cores and SMT siblings; Windows power
  throttling is switched off for frame workers. Hard pinning is used sparingly because it fights
  the OS scheduler on a busy PC.
- Fits here: `wts_jobs::topology` reads `GetLogicalProcessorInformationEx` (core efficiency
  class, SMT pairs, cache sharing). Frame-critical workers: one per performance physical core,
  minus one for the main thread. Streaming and background may also run on the rest. Use CPU sets
  (a soft preference) before hard affinity.
- Today: workers = logical cores minus one, all equal; `pin_workers` exists and is off.

**8. NUMA-safe and false-sharing-safe data.**
- Top engines: per-worker data padded to the cache line (128 bytes on current x86 because of the
  adjacent-line prefetcher); memory first touched by the thread that uses it; workers never write
  to neighboring elements of a shared array in the hot path.
- Fits here: keep `Padded` on every per-worker structure; `par_for` chunks sized so two workers
  do not share a line of output; per-worker arenas (part 5) are first-touched by their worker,
  which is the NUMA rule too. Desktop gaming PCs are one NUMA node, so no more than that.
- Today: queues and counters are padded. Not measured beyond `frame_bench`.

**9. The same result whatever the thread count.**
- Top engines: fixed simulation step, jobs write only their own output slot, results merged in
  index order, no shared random generator, no dependence on which worker ran what.
- Fits here: this is already the rule in the obstacle and ground builds (parts made in parallel,
  joined in package order). Make it the rule for every graph node, and check it: the
  `--fixed-step` state hash must be equal at `--workers 1` and at all workers.
- Today: holds for what exists. The Barstow `--fixed-step` hash is `46e4c9254d89a97d` at 1, 4 and 31 workers, with and without `--traffic` (six runs).

### The road, in order

Every step is measured the same way: the scaling curve (mean and p99 frame time, start-up time,
with `--workers 1, 2, 4, 8, 16` and all), one round, exclusive GPU, plus the `--fixed-step` hash
at 1 worker and at all.

| Step | What | Expected gain | What it breaks for other workers' code | State |
|---|---|---|---|---|
| 0 | `--workers N`, scaling curve, `--thread-report`, `--fixed-step` hash | The yardstick | Nothing | Done in this task |
| 1 | Present and HUD overlap the GPU; idle workers asleep; caller takes chunks; job classes from non-worker threads | Measured above | Nothing | Done in this task |
| 2 | Loading on the workers: obstacle shapes, generated meshes, ground parts | Measured above | Nothing | Done in this task |
| 3 | Ground triangle tree built in parallel or cached; generated meshes decoded once and shared by drawing, ground and obstacles | Start-up and sector arrival: about 1 s per sector at the start, less CPU per streamed sector | `SectorCollision` and `collide` take a shared decoded mesh; small signature change | Follow-up |
| 4 | Private threads onto the pool (`obstacles`, `sector dispatch`, `sound-load`); deadlines on streaming jobs | No polling; nearest sector first; the curve at 4 workers stops losing to oversubscription | `contact.rs` obstacle hand-off changes shape | Follow-up |
| 5 | Sim snapshot without a lock: the sim publishes an immutable snapshot (swap of an `Arc` or a triple buffer); the frame never waits for the sim | Removes the only lock in the frame; small today, needed before step 7 | Anything reading `sim.state` directly (HUD, sound state, traffic) reads the snapshot | Follow-up |
| 6 | `FrameArena` per worker and `FrameGraph` with declared access; the `play.rs` sections become nodes | None alone. It is what lets many chats add frame work without adding main-thread time | `play.rs` loop body moves into nodes: every hook in it (traffic, HUD, sound, day and night) is touched once. Land in one coordinated merge | Follow-up, one worker, coordinator-led |
| 7 | Render thread: prepare writes a `RenderPacket`, a submit thread owns Vulkan, records, submits and presents | About 0.2 ms per frame off the main thread today (up to 25% of a 0.7 ms frame at the lowest GPU cost); more as passes are added | `Renderer` is no longer called from game code; calls like `renderer.movers_set` become packet writes | Follow-up after step 6 |
| 8 | Per-pass command recording jobs with a pool per worker; one prepare job per view | Scales with pass count: nothing today, the main lever once shadow cascades and mirrors exist | Pass code must not touch shared renderer state while recording | When mirrors or shadows land |
| 9 | Topology-aware worker layout and CPU sets; frame workers on performance cores | Lower p99 on hybrid CPUs; little on this PC (all cores equal) | Nothing | Needs a hybrid-CPU test PC |
| 10 | Traffic, AI, animation and trailer physics as graph nodes with `par_for` over vehicles | This is where frame time starts to fall with cores: per-vehicle work is the first large per-frame CPU cost | Traffic step API takes a snapshot and a slice | With traffic growth |

The honest order of gains: steps 3 and 4 help now (loading). Steps 5 to 7 are structure and gain
little until the frame has CPU work to spread. Steps 8 and 10 are where the 4-to-32 curve bends,
and they depend on content (mirrors, shadows, traffic) that is arriving on other branches.

## Checks

- Same simulation run to run: three `--fixed-step` Barstow runs before change 4 (two with overlap,
  one `--no-overlap`) and three after it all print state hash `39f891fd4e2c795f` over 3601 steps. After the merge of main the hash is `46e4c9254d89a97d` (main changed the truck), equal at 1, 4 and 31 workers.
- Same obstacle bytes and same ground mesh: `collide_par` and `ground_par` above.
- Pictures: with `--fixed-step` the three scripted shots are taken at the same truck pose in every run. The late shot (`chase-brake.png`, world fully loaded) matches between the build before change 4 and the build after it: 9 of 2,073,600 pixels differ by more than 2 levels, 1 by more than 8 (`ots diff`); two runs of one build differ by the same 1 pixel. Overlap against `--no-overlap`: 9 pixels over 2, 1 over 8. The two early shots (`chase.png`, `interior.png`) differ on road and building textures by 3 to 57% of pixels, and two runs of the same build differ from each other just as much (57%): textures are still streaming in at that point and how far they have got depends on wall time. Truck, sky and geometry edges match in those shots. No baseline picture from before change 1 exists at a fixed pose (the flag came with this work); the free-running baseline shots were taken at different poses and cannot be compared pixel by pixel.
- `just drive-check`: PLAY PASS.

Not checked: other PCs and core counts (8 or fewer cores would show different job-system
numbers); ETS2 maps; Tracy captures (the zones exist, the tables here come from the recorder).

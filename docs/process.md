# Process lessons

One line per lesson: date, what was slow, wrong or wasted, and the fix. Newest at the bottom.
Lessons that change how everyone works also go into `AGENTS.md` as rules.

- 2026-12-04: The global git identity on this PC is the owner's real name. Fix: this repo has
  a repo-local `finalpantasy` noreply identity. Check `git log -1 --format='%an %ae'` before
  every push.
- 2026-12-04: New sessions in another folder can't be started over Remote Control. Fix: start
  them from the desktop app.
- 2026-12-04: Python Ghidra bridges (pyghidra, LaurieWired GhidraMCP) are slow and against the
  owner's rule. Fix: use Java GhidraScripts headless, a Java-native MCP and Rust bulk tools.
- 2026-12-05: A `python3 -` call in Bash hung on stdin (and Python is banned here anyway).
  Fix: edit files with the Edit tool, perl or sed; never call python.
- 2026-12-05: An outer `timeout` around `spira-tool heavy` also counts the queue wait, so a
  build can be killed before it starts. Fix: use only `spira-tool heavy -t`, run it in the
  background, and don't wrap it.
- 2026-12-05: With spira gaming mode on, builds get one slot at IDLE priority and wait behind
  every other session's jobs; GPU jobs are held. Fix: batch changes into few `cargo check`
  runs, compile shaders straight with `glslc` (seconds, no queue) while the Rust build waits,
  and use SwiftShader for render checks.
- 2026-12-05: `bytemuck::pod_collect_to_vec` needs the `extern_crate_alloc` feature. Fix: the
  workspace enables it.
2026-12-05: in-game shots (rw-run) need absolute --home/--mod/--repo; truck spawns ~11 m W, 9 m N of --start (settled at -95845,23.65,12551); console goto does not move the visible camera, so no free-cam pose; extra goto launch wasted.
- 2026-12-05: gpu-allocator 0.28 with `default-features = false` fails to build without `std`
  (or `hashbrown`). Fix: the workspace enables `["vulkan", "std"]`.
- 2026-12-05: The SwiftShader ICD on this PC (installed by LGHUB) is Vulkan 1.0, too old for the
  renderer (1.3). Fix: render checks run on the RTX 4090 through `spira-tool heavy --gpu`.
- 2026-12-05: glam 0.34 moved camera matrices to `glam::camera::rh::{view, proj}`; the old
  `Mat4::look_to_rh` / `perspective_infinite_reverse_rh` are gone. Fix: use the module
  functions (the Vulkan projection already flips Y).
- 2026-12-05: White areas in a render were missing geometry, not bad textures. Fix: check with
  `WTS_DEBUG=1` (UV view) first: sky-coloured areas there have no geometry at all.
- 2026-12-05: Typed `python -` by accident again inside a Bash edit and it hung 2 min on stdin.
  Fix: write sed/perl edits only; read a command before sending it.
2026-12-05: bridge has no HUD-hide (buttons: screenshot, parkingbrake, engine, pause, activate, menu, navmap, attach, cam1-3); pressing cam2 at +30 s avoids the spawn damage pop-up; on a straight road the truck spawns within 0.3 m of --start.
- 2026-12-05: A session reported DXGI numbers from memory as if measured, and they went into the specs before it corrected them. Fix: findings sent to the coordinator say "measured" or "from memory" for each number, and specs take only measured values.
- 2026-12-05: Git Bash rewrote game paths like `/prefab/x.ppd` into `C:/Program Files/Git/prefab/...` when passed to our tools, and a GPU shot queued under an older spira-tool binary waited 20+ min for "slot 1, alone". Fix: `export MSYS_NO_PATHCONV=1` before passing VFS paths; if `spira-tool queue` shows your ticket as "older program", kill that PID and resubmit.
- 2026-12-05: The gauge wall behind the Barstow T-junction was blamed on the tank-car curves; it was an "invisible wall" building scheme (`player_limiter`), and a curve-only skip plus Git Bash rewriting `WTS_ITEMS_SKIP=/model/...` hid that for 20 min. Fix: bisect a wrong object by skipping every model want by path prefix with `MSYS_NO_PATHCONV=1` set, before reading the suspected code.
- 2026-12-05: The near-black asphalt was not exposure. The shader flipped normals with `gl_FrontFacing`, and the generated road strips wind the opposite way to the terrain, so roads were lit from below. Fix: flip towards the camera instead. Before tuning light, look at `WTS_DEBUG=5` (normals) and `6` (facing).
- 2026-12-05: Measure a surface before tuning it: `wts px IMAGE x0,y0,x1,y1` prints the mean colour and linear luminance of a box, for the game shot and ours.
- 2026-12-05: Time shadow cascades one by one (`WTS_CASCADES=0..4` with `wts bench`). The 250-900 m cascade cost more than the first three together, so it is off by default.
- 2026-12-05: `git checkout <file>` writes CRLF here, and multi-line `perl -0pi` patterns with `\n` then miss without an error. Strip `\r` after a checkout, or use the Edit tool.
- 2026-12-05: In `perl -e 's|a|b|'` an escaped `\|` in the pattern still means "or" and wrecks the file. Use another delimiter when the text has pipes.
- 2026-12-05: Traffic lights were missing because signals are not in the prefab model: the descriptor only has slots, and a semaphore profile names the model per slot. Fix: when a whole class of object is missing, dump one item's descriptor and def units first (`wts probe ppd`, `wts probe near`) before reading model files.
- 2026-12-05: wts-bench: "500 mi" had two readings (map metres or game miles). Fix: the route file states its scale (`map_scale` 20, so 500 mi = 40.2 km of map) and `route --check` prints both; say which unit a distance target is in when writing a task.
- 2026-12-05: wts-bench: a route only needs node links, so the generator parses `.base`/`.aux` and skips `.data`, cook and world build: 182 sectors to a 535 mi route in 0.46 s (measured). Fix: for map-wide questions, read only the item fields needed instead of going through `wts_world::map::load`.
- 2026-12-05: A streamer unit test failed on its own arithmetic (a sector edge is not the sector middle). Fix: in grid tests write the sector's `[min, max)` range next to each expected distance before asserting.
- 2026-12-05: The fake-loader fly showed that at 600 mph a short load-ahead fails on thrash at 180 degree turns before it fails on readiness. Fix: when tuning stream radii, read the thrash counter too (`StreamStats::thrash`), never the "all Ready" check alone.
- 2026-12-05: Two worker branches both edited the workspace `members` list and conflicted on merge. Fix: the list is now `["crates/*"]`; a new crate needs no root `Cargo.toml` edit.
- 2026-12-05: Repeated the perl mistake already logged above (`\|` inside `s|...|` is alternation) and corrupted four files. Fix: multi-line or closure-bearing edits go through the Edit tool; perl and sed only for one-line literals with a delimiter that cannot occur in Rust (`#`).
- 2026-12-05: The gray verge was not a wrong material: terrain quad grids carry a colour list and each vertex names one. Fix: when a surface has the right texture but the wrong hue, print every field of the item (`wts probe near`, `wts probe roads`) before touching shaders.
- 2026-12-05: A stray interpreter call at the start of a shell line waited on stdin for two minutes. Fix: read the command line once before sending it.
- 2026-12-05: wts-bench: the first route was built in game miles; the owner meant map distance, so it was redone (804.7 km of map). Fix: lengths in this repo are map metres unless a field name says otherwise (`map_length_km`, `game_length_mi`).
- 2026-12-05: `spira-tool heavy ... | grep "^error"` hid a failed compile because cargo colors its output. Fix: pass `--color never` when filtering cargo output.
- 2026-12-05: wts-bench: a 956 km whole-map route took 10.7 h to fly at truck speed, so nobody would run it. Fix: the gate route is short and picked from data (densest sectors by item count near Barstow, 49 km, 539 s at 4x); size a benchmark by its run time before building it. `docs/tech-plan.md` still says "500 mi route" in five places.
- 2026-12-05: wts-bench: planning ten routes reset two 8.8M-entry arrays per path search. Fix: the search resets only the nodes it touched and stops at a distance limit; ten city routes plan in 0.96 s after a 2.9 s map load (measured). Load a map once and plan many times.
- 2026-12-05: The first whole-map cook hung for an hour on 19 s of CPU: `if let Some(x) = self.lock().map.get(..).copied() { self.lock()... }` keeps the first guard alive through the block, so the second lock never returns (hit at the first duplicate texture). Fix: bind the looked-up value with `let` before the `if`; never take a lock inside an `if let` whose scrutinee locked the same mutex.
- 2026-12-05: Piping a `spira-tool heavy` run through `tail` reported the pipe's exit code, so a hung run looked like a silent exit. Fix: redirect to a log file and append `echo "exit $?"`, then read the log.
- 2026-12-05: `spira-tool heavy -t 580` did not stop the hung cook, and the job was classed [gpu] and held a GPU lane. Fix: long tools carry their own hard deadline (wts-cook exits 3 at budget + 30 s and names the stuck items) and CPU-only jobs pass `--cpu`.
- 2026-12-05: Every worker branch appends to `docs/process.md`, so every merge conflicted there. Fix: `.gitattributes` gives that file `merge=union` (both sides kept). `Cargo.lock` conflicts: take ours, then `cargo metadata --offline` refills it.
- 2026-12-05: `crossbeam-deque` reallocates when a worker deque grows and again when it shrinks, so it broke the zero-allocation submit rule. Found by trapping allocations with a backtrace in a counting allocator, not by guessing. Fix: `wts-jobs` uses ring buffers that keep their capacity.
- 2026-12-05: A wake-up per submit made an empty job cost 0.5 us at 4 workers and 6 us at 31. Fix: a submit wakes a sleeper only when no awake worker is searching, the waker counts the sleeper as searching at once, and only one idle worker spins. Every idle spinner reads the queue counters, and each reader slows the submitter.
- 2026-12-05: A test that asserts order between two jobs with no dependency edge fails at random. Give each such job its own counter.
- 2026-12-05: Bench runs wait behind game runs in `spira-tool heavy`. Pass `--cpu` for CPU-only benches.
- 2026-12-05: wts-bus: a synchronous Windows named pipe handle serializes its I/O, so a thread blocked in `ReadFile` also blocks another thread's `WriteFile` on the same handle. Fix: one thread per pipe connection that checks `PeekNamedPipe` before it reads; no reader thread plus writer thread on one handle.
- 2026-12-05: wts-bus: the first 10 s stream test read its three clients one after another; the server would have blocked writing to the unread pipe (64 KiB buffer) and the 256-entry ring would have wrapped. Caught on review before the run. Fix: a test with several stream clients reads each on its own thread, and a stream reader must keep up or expect a `lost` line.
- 2026-12-05: `spira-tool heavy` needs `-n <label>`, and one `cargo check` failed because the sccache server dropped its connection ("forcibly closed", os error 10054). Fix: always pass `-n`; on that sccache error run the same command once more before looking at the code.
- 2026-12-05: `tracy_client::span!` (inside `wts_trace::zone!`) needs a started client on the calling thread's process. Fix: every thread a crate spawns calls `wts_trace::init(name)` first, and tests that reach a zone call it too.
- 2026-12-05: Each merge took the coordinator five or six commands (identity scan, merge, resolve, worktree and branch removal). Fix: `just land <branch> "<message>"` does all of it and stops at the first failure; `just check` runs the workspace compile check.
- 2026-12-05: The rw-bridge / SCS telemetry "frame" counter is not rendered frames: it steps once per 1/60 s of game time (measured 60.0 per game second at 60, 270 and 16 steps a second of wall time). Three launches went into treating it as a frame log. Fix: before trusting a counter as frames, compare its rate with the game-time field beside it; for frame rate use `t_locked_fps 1000` (1 ms of game time per rendered frame) and read rendered frames from game time (`wts-baseline`).
- 2026-12-05: `t_locked_fps N` also paces the game to N frames a second (59.8 at 60), and stock config has `t_limit_fps 300` and `t_limit_fps_inactive 30`. Fix: any real-game timing run sets all three far above the expected rate and quotes them.
- 2026-12-05: PresentMon (already on this PC with RTSS) cannot start a trace from a normal shell ("access denied"). A true per-frame log of the real game needs an elevated shell; ask the owner once instead of hunting for another route.
- 2026-12-05: rw-run lets go of the bridge pipe before the map has loaded when no `--press` is given, and a camera press sent while it loads is lost. Fix: the caller waits for a placed truck and 300 frames, then presses.
- 2026-12-05: A `--start` that is not on a drivable road drops the truck through the map (billings and nampa starts of bench/cities, also 2 m higher); the frame rate then looks great (780 fps of sky). Fix: check the truck's height after every capture and look at the picture before quoting a number.
- 2026-12-05: `perl -e 's|a|b|'` with `\|` in the pattern bit again (it is "or", it emptied the match and pasted code into line 1). Fix: use `s{...}{...}` whenever the text has pipes, as the earlier lesson says.
- 2026-12-05: The slow async read was blamed on the file handle; a stage-stamping probe (`read_probe`) showed three sleeping-thread wake-ups (38.6 + 9.3 + 9.7 us of a 67.5 us read), not the read. Fix: stamp each stage before choosing a design.
- 2026-12-05: A closed-loop bench with one submitter thread hid wake-up costs. Fix: `read_bench` runs N chains (each follow-up job submits the next read) and prints us/read from submit to follow-up start.
- 2026-12-05: Disk A: gave 280,000 to 400,000 unbuffered 4 KB reads/s at depth 32 in three runs and 7,000 to 13,000 in two later runs of the same code paths; the untouched thread backend fell 6x too. Fix: when a disk number moves by more than 2x, run the same binary on a second drive (F:) before touching code.
- 2026-12-05: Sending OS-cached reads to blocking threads to save 105 us at depth 1 cut depth-32 throughput from 118,000 to 20,000 reads/s. Reverted. Fix: check the deep-queue rows before keeping a depth-1 tweak.
- 2026-12-05: `spira-tool heavy -- bash -c "cargo ..."` cannot find cargo and `cmd /c x.cmd` opens an interactive shell. Fix: pass `cargo ...` or the exe path straight after `--`, with `CARGO_TARGET_DIR` exported.
- 2026-12-05: Regex edits silently missed in CRLF files. Fix: use the Edit tool, or normalize line ends before matching and fail loudly on no match.
- 2026-12-05: `cargo build -p wts-app -p wts-render --example chunks` builds only the example, so a bench ran the old `wts.exe` and looked like "no change". Fix: build the app in its own `cargo build -p wts-app`, and check that the bench prints a line only the new code has.
- 2026-12-05: Vegetation cannot be told from material paths: they are hashed (`/automat/..`). Fix: use the effect name (`.leaves`, `.billboard`) and the base texture's `/vegetation/` folder; print the classified draw count (`WTS_STATS=1`) before trusting any vegetation timing.
- 2026-12-05: An "image is the same at any origin" test fails on the sky, because clouds are fixed in the world. Fix: compare only pixels the scene covers (render the same view once with the chunk removed to find sky pixels).
- 2026-12-05: `WTS_VALIDATE=1` fails with "Layer specified does not exist" on this PC. Fix: set `VK_LAYER_PATH` to the Vulkan SDK `Bin` folder.
- 2026-12-05: GPU timings with other sessions' GPU jobs running swing the mean by 0.02 to 0.2 ms through spikes; p50 holds. Fix: report mean and p50, and run the bench twice.
- 2026-12-05: Sector packages are far larger than the streamer's 4 GiB default budget: 57 gate-route sectors are 12 GiB on disk, the largest 1,128 MiB, 5.4 GiB loaded at peak. With the default budget `stream_fly` thrashed (40) and 27 sectors were late. Fix so far: `stream_fly --budget-gib`; the real fix is smaller generated meshes (terrain density, 24-byte vertices, u32 meshlet indices).
- 2026-12-05: A cold sector build takes up to 12 s (p95 8.6 s), longer than the streamer's 8 s look-ahead. Fix so far: `stream_fly --lookahead 20`; the cache makes later visits 7x faster.
- 2026-12-05: The old whole-area build silently stops at 20,000 plants, so a parity test against it showed 132 "extra" objects. Fix: `build_with_plant_cap`; a test that compares two builds must first check that neither hit a cap.
- 2026-12-05: A greedy nearest-point match with a 2 mm tolerance reported 6 false vertex mismatches (close vertices took each other's partner). Fix: match exact partners first, then the tolerance pass.
- 2026-12-05: The task brief named `wts_jobs::reserve_jobs`; it is not in the tree. Check a named API exists before planning around it.
- 2026-12-05: Large Bash output is trimmed by a hook and `rg` with `^///` patterns fails through the wrapper. Fix: write tool output to a file and `grep`/`tail` it.
- 2026-12-05: wts-cook: 92 of the 94 "missing" ATS assets were never missing. The definition scan read quoted paths on commented-out lines (`#`, `//`, `/* */`), where the stock files park retired models. The task brief guessed "animated model variants" from the file names. Fix: the scan skips comments, and `report.txt` now gives each missing path a cause from the archive folder listing plus the definition file that names it. Before adding format support for a missing class, run `wts-cook refs --path NAME` and `wts-cook ls --path DIR` to see who names the file and what the folder holds.
- 2026-12-05: Steam finished installing seven ETS2 map DLC archives between a cold and a warm cook, so the "warm" run cooked 20,391 files and the totals moved. Fix: when two runs disagree on the number of definition files, compare the archive dates before looking at code, and re-take the cold timing on the settled install.
- 2026-12-05: A failed source was remembered by stamp, so a reader fix would not have been retried without a cache version bump (a full re-cook of both games). Fix: failures carry `READER_REVISION`; bump it when a reader learns a format and only the old failures run again.
- 2026-12-05: For a new game or game version, run `wts-cook check-map --game DIR --path europe` first (2 s): every sector round-trips, every definition and prefab descriptor parses, before any cook time is spent.
- 2026-12-05: Third time the same edit mistake: a scripted `s|a|b|` replacement whose text held a Rust closure (`|p|`) broke a line, and the cooks that followed ran the old binary because the build's exit code was printed but not acted on. Fix: closures are edited with the Edit tool only, and a run script stops when the build fails (`[ $rc = 0 ] || exit 1`) before any measurement.
- 2026-12-05: wts-cook: scanning `def/vehicle` as well as `def/world` doubles the ETS2 cache (12.1 to 25.0 GiB) and triples the cold cook (34.8 to 114.0 s), almost all of it paint job textures. Fix: `all` scans `def/world` by default and takes `--defs DIR` for more; the report has a row per archive, so a DLC that brings a new format shows as its own failed count.
- 2026-12-05: wts-nav: "99% of edges in one component" (weak connectivity) hid that Calais could not be driven out of: a prefab sat 17 m below its road. Fix: the build also reports the lanes that can all reach each other driving forward, and `wts-nav reach --from x,z` shows where a forward search stops; check that before trusting a graph.
- 2026-12-05: wts-nav: 11 ATS and 21 ETS2 prefab items fit no rigid placement (their map nodes were moved apart in the editor). Fix: when the worst node is over 1 m off, bend the curves onto the map nodes; the report counts them.
- 2026-12-05: wts-nav: a city-center position can sit on a road's middle line or on a dead-end lane, so "nearest lane" gave a start no route leaves. Fix: route ends snap to the nearest lane of the main drivable network (`eflag::MAIN`), then try the lanes beside it.
- 2026-12-05: `spira-tool heavy` is strict FIFO, so 6 s tool runs waited minutes behind other sessions' builds and timed out. Fix: only cargo builds go through the queue; short runs of an already-built tool start directly at BelowNormal priority.
- 2026-12-05: An awk insert keyed on a field line hit the wrong struct (two structs had the same line), and a stray interpreter name in a shell line blocked on stdin until the timeout. Fix: insert with the Edit tool or by line number; reread a long command before sending it.
- 2026-12-05: wts-nav timings moved 40% with other sessions' builds running (nearest lane 600 ns to 1000 ns, ATS route 75 ms to 104 ms). Fix: report the load state with each timing and take the measured number from a quiet run.
- 2026-12-05: wts-nav route search took 75 to 104 ms with the straight-line estimate (469k of 1.5M edges expanded). Fix: landmark distance tables built with the graph (8 landmarks, 0.25 s, 94 MiB): 6,599 edges expanded, 0.36 ms, same route length.
- 2026-12-05: wts-nav: the 30% of lanes outside the forward-drivable network looked like missing links; 93.3% (ATS) and 89.2% (ETS2) of the lane ends with no continuation sit at a map node with no item beyond it. Fix: the report prints that share, so read the cause table before hunting link bugs.
- 2026-12-05: Fourth scripted-edit loss: an awk script printed its inserts to stdout and `next` dropped the matched lines from the files. Fix: source edits go through the Edit tool; awk and sed only for one-line substitutions checked with `git diff`.

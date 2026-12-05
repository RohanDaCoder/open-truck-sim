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
- 2026-12-05: wts-cook: 92 of the 94 "missing" ATS assets were never missing. The definition scan read quoted paths on commented-out lines (`#`, `//`, `/* */`), where the stock files park retired models. The task brief guessed "animated model variants" from the file names. Fix: the scan skips comments, and `report.txt` now gives each missing path a cause from the archive folder listing plus the definition file that names it. Before adding format support for a missing class, run `wts-cook refs --path NAME` and `wts-cook ls --path DIR` to see who names the file and what the folder holds.
- 2026-12-05: Steam finished installing seven ETS2 map DLC archives between a cold and a warm cook, so the "warm" run cooked 20,391 files and the totals moved. Fix: when two runs disagree on the number of definition files, compare the archive dates before looking at code, and re-take the cold timing on the settled install.
- 2026-12-05: A failed source was remembered by stamp, so a reader fix would not have been retried without a cache version bump (a full re-cook of both games). Fix: failures carry `READER_REVISION`; bump it when a reader learns a format and only the old failures run again.
- 2026-12-05: For a new game or game version, run `wts-cook check-map --game DIR --path europe` first (2 s): every sector round-trips, every definition and prefab descriptor parses, before any cook time is spent.
- 2026-12-05: Third time the same edit mistake: a scripted `s|a|b|` replacement whose text held a Rust closure (`|p|`) broke a line, and the cooks that followed ran the old binary because the build's exit code was printed but not acted on. Fix: closures are edited with the Edit tool only, and a run script stops when the build fails (`[ $rc = 0 ] || exit 1`) before any measurement.
- 2026-12-05: wts-cook: scanning `def/vehicle` as well as `def/world` doubles the ETS2 cache (12.1 to 25.0 GiB) and triples the cold cook (34.8 to 114.0 s), almost all of it paint job textures. Fix: `all` scans `def/world` by default and takes `--defs DIR` for more; the report has a row per archive, so a DLC that brings a new format shows as its own failed count.

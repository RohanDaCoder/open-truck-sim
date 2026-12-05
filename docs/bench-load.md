# Load trace: process start to the first drivable frame

Measured 2026-12-05 on branch `claude/m1-load-trace-8484bb`, release build, `wts fly` at the
Barstow spot (`bench/route-load-barstow.json`, view step 2), cooked cache and sector cache
already built. Three runs per case. Every number below comes from these runs.

**Result (all timings under load: other workers' CPU and GPU jobs were running).** Warm: 4,258 ms (4,152 to 4,542). Cold: 4,749 ms (4,683 to 4,813). The disk is
not the problem: a cold OS cache adds 491 ms (12 %). 74 % of the wall time is one stage,
sector prepare, and inside it one job that bends curve models for a sector 5,383 m from the
camera. The 8 sectors within 4,000 m are drawable at 2,355 ms warm, 2,721 ms cold.

## How it was measured

- `WTS_LOAD_TRACE=<file>` turns on `wts_trace::load`: marks, scopes with thread CPU time,
  mapped-range touches, read queue events, and a sampler thread (ReadFile counts and bytes,
  hard page faults every 80 ms). The file is written at frame 30.
- `wts-loadtrace report` turns trace files into the tables here. `wts-loadtrace purge` and
  `probe` make and check the cold case.
- Wall time is from the process creation time. CPU time is thread cycle time over a
  calibrated TSC rate, so it counts all worker threads.
- Runs went through `spira-tool heavy --gpu` at BelowNormal priority on a machine that other
  workers were using (CPU and GPU). Expect lower numbers on an idle machine.
- The renderer draws offscreen. There is no swapchain and no present, so "first frame
  presented" is the first `render()` that returns. `wts fly` renders nothing until every
  sector within the load radius (5,500 m, 14 sectors here) is drawable. That frame is the
  "drivable" frame in the totals. The 4,000 m figure (object distance, 8 sectors) is given
  beside it.

Not covered: a cold driver shader cache (it cannot be cleared without admin rights), a
windowed swapchain, an idle machine, any other start spot.

## Timeline

Median of 3 runs under load, lowest to highest in brackets. CPU ms is summed over threads. MiB and count
are bytes and items the stage handled.

| stage | warm wall ms | warm CPU ms | cold wall ms | cold CPU ms | MiB | count |
|---|---:|---:|---:|---:|---:|---:|
| 1 process start to `main` | 236 (235 to 236) | 0 | 236 (228 to 237) | 0 | | |
| 2 game archives: open, map, entry tables | 122 (122 to 123) | 263 | 154 (152 to 156) | 308 | | 77 archives |
| 3 world defs parsed from the game archives | 98 (90 to 105) | 194 | 111 (110 to 126) | 214 | 1.0 | 637 files |
| 4 cooked index and sector builder open (catalog and index) | 9 (9 to 10) | 20 | 10 (10 to 16) | 22 | | |
| 5 jobs, I/O threads, streamer, loader | 2 | 6 | 2 | 5 | | |
| 6 renderer create | 483 (458 to 484) | 469 | 499 (454 to 517) | 434 | 1.2 | 17,482 ReadFile calls (driver) |
| &nbsp;&nbsp;Vulkan loader and instance | 172 (159 to 174) | 166 | 174 (156 to 189) | 168 | | |
| &nbsp;&nbsp;device (pick 3 ms, create 80 ms; no swapchain) | 83 | 65 | 90 | 67 | | |
| &nbsp;&nbsp;shader modules | 0.1 | 0.1 | 0.1 | 0.1 | 0.05 | 8 |
| &nbsp;&nbsp;pipelines, all 8 | 2.4 (2.0 to 2.5) | 2.2 | 2.4 (2.2 to 3.0) | 2.1 | | 8 |
| &nbsp;&nbsp;render targets, samplers, small buffers | 12 | 2 | 13 | 2 | | |
| &nbsp;&nbsp;reserve scene arrays (8,300 MiB of GPU memory) | 210 (209 to 211) | 32 | 215 (204 to 221) | 33 | | |
| 7 first sector set requested to every start sector drawable | 3,296 (3,224 to 3,571) | 13,307 | 3,760 (3,678 to 3,773) | 14,239 | 450 | 14 sectors |
| &nbsp;&nbsp;reads: sector cache files | 96 (87 to 105) | 0 | 129 (118 to 147) | 0 | 450 | 14 reads |
| &nbsp;&nbsp;sector decode | 271 | 558 | 243 | 545 | 450 | 14 |
| &nbsp;&nbsp;models: page-in of mapped pack ranges | 83 | 91 | 346 | 208 | 136 | 3,337 |
| &nbsp;&nbsp;models: decompress (zstd) | 346 | 604 | 344 | 608 | 136 in, 451 out | 3,337 |
| &nbsp;&nbsp;textures: page-in of mapped pack ranges | 457 | 546 | 1,277 | 979 | 1,271 | 1,869 |
| &nbsp;&nbsp;textures: decompress (zstd) | 1,222 | 2,217 | 1,361 | 2,368 | 1,271 in, 1,890 out | 1,869 |
| &nbsp;&nbsp;mesh decode, baked meshes (copy) | 236 | 189 | 214 | 185 | 239 | 15,093 |
| &nbsp;&nbsp;mesh decode, curve models (bend from recipes) | 2,913 (2,841 to 3,113) | 7,101 | 3,087 (3,067 to 3,147) | 7,214 | 12.3 | 4,479 |
| &nbsp;&nbsp;material info (`.mat` read from the game archives) | 319 | 265 | 346 | 290 | 1.5 | 5,674 reads |
| &nbsp;&nbsp;upload: copy to staging (main thread) | 333 (329 to 373) | 330 | 361 (359 to 365) | 358 | 3,908 | 495 |
| &nbsp;&nbsp;upload: GPU submit and wait (main thread) | 127 | 20 | 130 | 21 | | 495 |
| &nbsp;&nbsp;&nbsp;&nbsp;of which textures | | | | | 354 | |
| &nbsp;&nbsp;main thread waiting for jobs | 2,806 | | 3,235 | | | |
| 8 first frame | 12 (11 to 13) | 6 | 4 (4 to 4) | 8 | | |
| **Total, process start to first frame with all 14 sectors** | **4,258 (4,152 to 4,542)** | **14,274** | **4,749 (4,683 to 4,813)** | **15,227** | | |

Rows inside stage 7 run on several worker threads at once. Their wall figures are summed
scope times, so they add up to more than the stage. The pipeline times are 0.0 to 0.4 ms
each: one compute (cull, 0.2 ms) and seven graphics pipelines. The driver's own shader cache
was warm in every run.

Milestones from process start, under load:

| milestone | warm ms | cold ms |
|---|---:|---:|
| first sector set requested | 949 | 1,010 |
| first chunk prepared | 1,249 (1,232 to 1,267) | 1,427 (1,376 to 1,508) |
| camera's own sector drawable | 2,116 (2,085 to 2,140) | 2,462 (2,386 to 2,484) |
| all 8 sectors within 4,000 m drawable | 2,355 (2,303 to 2,388) | 2,721 (2,637 to 2,777) |
| last chunk prepared | 4,116 (4,013 to 4,367) | 4,599 (4,546 to 4,675) |
| all 14 start sectors drawable | 4,246 (4,141 to 4,529) | 4,745 (4,679 to 4,810) |

Spread: warm total 390 ms across three runs (9 % of the median; one run was slower in the
bend stage), cold 130 ms (3 %). Two more warm runs outside the set gave 4,669 ms (before the
set, machine busier) and 4,460 ms (after it).

What the table shows:

- **Process start to `main` costs 236 ms with zero CPU in our process and 12 hard faults.**
  It is the same warm and cold, although the cold case purges `wts.exe`. The time is spent
  by the OS before our code runs. The trace cannot see inside it.
- **Curve models take 7.1 s of CPU, half of all CPU in the load.** 4,479 recipes (12.3 MiB)
  become 63.9 million vertices. Baked meshes hold 6.4 million vertices and cost 0.19 s.
- **Texture work decodes 1,890 MiB to show 354 MiB.** Every texture is decompressed with all
  its mips. 354 MiB of mips are on the GPU at the first frame.
- **Reserving the scene arrays takes 210 ms** for 8,300 MiB, of which 3,553 MiB is in use at
  the first frame. It took 1,585 ms in one earlier run with less free VRAM.
- 78 textures and 5 models were decoded twice by jobs racing for the same asset.
- `material info` reads 5,674 `.mat` files from the game archives while loading. The goal
  says a load reads only the cooked cache.

## Dependency slice

Bytes read from disk or paged in for the start set, against the bytes the sectors within
4,000 m used. An asset shared by a near and a far sector counts as needed.

| source | read MiB | ranges | needed within 4,000 m, MiB | ranges |
|---|---:|---:|---:|---:|
| sector cache files (whole-file reads) | 450.3 | 14 | 243.4 | 8 |
| texture ranges in the cooked packs (mapped) | 1,166.5 | 1,791 | 845.0 | 1,247 |
| model ranges in the cooked packs (mapped) | 135.8 | 3,332 | 73.8 | 2,088 |
| `.mat` files in the game archives (mapped) | 1.2 | 4,735 | 0.7 | 2,781 |
| **total** | **1,753.8** | | **1,162.9** | |

**Wasted share: 33.7 % of bytes (33.4 to 33.7 warm, 33.6 cold).** That is 591 MiB read for
the 6 sectors between 4,000 m and the 5,500 m load radius.

Read before the first sector was requested, on top of the table: 1.0 MiB of defs in 637
files from the game archives, and 1.2 MiB in 17,482 ReadFile calls made by the Vulkan loader
and driver.

A second waste the byte count hides: of the 1,832 MiB that the textures on the GPU decode to, 354 MiB
of mips are on the GPU at the first frame. 81 % of the decoded texture bytes are not shown
yet. The packs store each texture as one compressed blob, so the load pages in and
decompresses all of it.

## Critical path

Today's order, warm medians: before `main` 237 ms, then world setup 229 ms, then renderer
create 483 ms, then sector jobs 3,166 ms (request to last chunk prepared), then 130 ms until
the last chunk is uploaded, then the first frame 12 ms. Sum 4,257 ms, measured 4,258 ms.

What runs in sequence and does not have to:

1. **Renderer create (483 ms) waits for world setup and blocks the sector request.** It
   needs nothing from the archives or the index. Run beside world setup and the sector jobs,
   it leaves the path completely: uploads cannot start before the first chunk is prepared
   (310 ms after the request), and by then world setup plus 310 ms (539 ms) is longer than
   the renderer's 483 ms.
2. **Uploads (527 ms of main-thread work) already overlap the jobs.** The main thread waits
   2,806 ms with nothing to do.
3. **The sector jobs are bound by one job.** Sector (-26,4), 5,383 m away, has an 84.6 MiB
   cache file and its prepare job runs 2,911 ms (2,813 to 3,134), 2,855 ms of it CPU on one
   thread, about 2,490 ms of that bending curve models. The other 13 sectors are all
   drawable by 2,773 ms in the first cold run. That one job then runs alone for 1.9 s.

**If only the critical path remained: 3,774 ms warm (3,694 to 4,058), 4,294 ms cold (4,184
to 4,296).** The chain is: before `main` 237, world setup 229, sector jobs 3,166, last
upload 130, first frame 12. The saving against today is the renderer's 483 ms.

The path stays that long because of the one bend job. Without the sectors beyond 4,000 m the
same measurements give 2,355 ms warm (all 8 near sectors drawable while the other 6 still
share the workers), and 1,872 ms with the renderer moved off the path.

## How the cold case was made

No reboot and no admin rights. Before each cold run, `wts-loadtrace purge` opens every file
the load can touch with `FILE_FLAG_NO_BUFFERING` and closes it: the cooked cache (index and
3 packs), this trace's own sector cache, the game folder (77 archives) and `wts.exe`. That
is 125 files, 38.7 GiB. Windows drops a file's standby pages when it is opened unbuffered
and no other handle or mapping holds it.

Checked each time with `wts-loadtrace probe`: 64 buffered 4 KB reads at random offsets in six
of the files, straight after the purge. Medians were 65 to 153 µs per read, which is a device
read. The same probe on a cached file gives 3.1 µs. The cold runs then took 18,901 hard page
faults (17,883 to 19,385) against 360 warm.

What this could not guarantee:

- A file another process has open or mapped keeps its pages. Other workers ran `wts` on the
  same cooked cache during the day. The probes say the six sampled files were cold, and the
  hard-fault count says most of the rest was, but not that every page was.
- System DLLs, the Vulkan loader and the GPU driver stayed cached. Stage 6 is warm in both
  cases.
- The driver's shader cache stayed warm. Pipeline creation on a cold driver cache was not
  measured.
- The purge empties the standby list for these files only. It does not flush the drive's
  own cache or the file system metadata.

Cold costs 491 ms more than warm: 32 ms in archive open, 13 ms in defs, 33 ms in the sector
reads, and the rest in page-ins of pack ranges (summed over threads: textures 457 to
1,277 ms, models 83 to 346 ms).

## Read rate and queue depth

The load makes no small unbuffered reads, so the two rates in question (281,000 and 7,000 to
13,000 unbuffered 4 KB reads per second) do not occur in it. What it does:

| | warm | cold |
|---|---:|---:|
| backend reads (buffered, one whole file per sector) | 14 | 14 |
| bytes | 450.3 MiB | 450.3 MiB |
| first submit to last completion | 124 ms (114 to 131) | 144 ms (140 to 178) |
| reads per second | 113 | 97 |
| MiB per second | 3,619 (3,434 to 3,960) | 3,122 (2,530 to 3,227) |
| highest queue depth | 8 | 8 |
| read latency, median and max | 22 ms, 43 ms | 30 ms, 57 ms |
| mapped pack ranges touched | 5,206 (1,407 MiB) | 5,221 (1,404 MiB) |
| page-in time, summed over threads | 649 ms | 3,018 ms |
| 4 KB pages per second of page-in time | 566,000 | 120,000 |
| wall time with a page-in running | 515 ms | 1,452 ms |
| hard faults in the streaming stage | 289 | 18,664 |

Cold page-ins bring 1,404 MiB in through 18,664 hard faults, about 77 KiB per fault, at
967 MiB per second of wall time. Most of the cooked data reaches the load through page
faults on mapped packs, with no queue the backend controls.

To see which regime the drive was in, `read_bench` ran on A: before and after the load runs
(2 GiB file, 1 s per row, unbuffered 4 KB reads):

| path | queue depth | before, reads/s | after, reads/s |
|---|---:|---:|---:|
| blocking `std::fs` | 1 | 1,433 | 1,255 |
| threads + ReadFile | 32 | 2,587 | 14,083 |
| completion port | 1 | 4,725 | 12,382 |
| completion port | 8 | 25,468 | 89,175 |
| completion port | 32 | 154,873 | 353,027 |
| I/O ring | 32 | 78,639 | 74,669 |

**The fast regime was seen both times** on the completion port at depth 32. It was never
near 7,000 to 13,000 there. That range matched other rows: the completion port at depth 1,
and the thread backend at depth 32.

What differed between my two runs: other load on the machine. Before, the queue showed three other heavy
jobs running and the row used 185 % CPU at 206 µs per read. After, it used 390 % CPU at
91 µs per read and went 2.3 times faster. The rate followed the CPU the I/O threads got, not
the drive. This trace cannot say what the two slow earlier runs were. Check their queue
depth and backend first, then the CPU share they had.

## What each "first frame" idea could save at most

Ceilings from the timeline above, all from timings under load. None of these was built.

| idea (ledger) | most it could save, warm | cold | where the number comes from |
|---|---:|---:|---|
| Dependency slice: load only what the first frames need | 1,903 ms | 2,028 ms | total minus the time the 8 sectors within 4,000 m were drawable (4,258 - 2,355; 4,749 - 2,721) |
| Boot snapshot per save point | 2,470 ms | 2,764 ms | total minus a floor of: before `main` 236, one read of the 3,908 MiB the load uploads at the measured read rate (1,080 ms warm, 1,254 cold), upload 460 (491 cold), first frame |
| Root index with first-use and dependency data | 229 ms | 282 ms | everything between `main` and the first sector request except the renderer (archives, defs, index, loader) |
| Pipeline binaries | 2.4 ms | 2.4 ms | all 8 pipelines, driver cache warm |

Notes on each:

- **Dependency slice.** The ledger says stop if under 0.5 s can move. 1.9 s can. Most of it
  is the one far sector's bend job. The texture side adds a CPU ceiling that the wall figure
  does not show: 3.25 s of CPU goes to paging in, decompressing and copying 1,890 MiB of
  texture data, and 81 % of those bytes are mips not on the GPU at the first frame.
- **Boot snapshot.** The floor assumes the snapshot holds GPU-ready bytes and that Vulkan
  instance, device and array reserve (465 ms) overlap the read. The floor is 1,788 ms warm.
  The ledger's 0.25 to 0.5 s claim cannot hold on this build: before `main` plus instance
  and device is 491 ms with no data loaded. A snapshot of only the near sectors would be
  smaller, but the trace does not split uploaded bytes by sector.
- **Root index.** Before the first sector request the load reads 1.0 MiB in 637 files from
  the game archives and opens the 16.6 MB index. That costs 229 ms on the path (282 cold).
  The 5,674 `.mat` reads during prepare cost another 265 ms of CPU across workers, off the
  critical path except inside the longest job.
- **Pipeline binaries.** Nothing to gain while the driver cache is warm. Cold driver cache
  not measured. The other 481 ms of renderer create (loader and instance 172, device 83,
  array reserve 210) is not something a pipeline binary touches.

Larger than any of the four: moving renderer create beside world setup (483 ms, no new data
format), and the curve-model bend (7.1 s CPU, 2.9 s on the critical path in one job).

## Run it again

```
set WTS_LOAD_TRACE=out/loadtrace/w1.tsv
wts fly --route bench/route-load-barstow.json --no-shots --max-seconds 1.2 --sector-cache <dir>
wts-loadtrace purge <cook cache> <sector cache> <game folder> <wts.exe>
wts-loadtrace probe <file> 64
wts-loadtrace report warm w1.tsv w2.tsv w3.tsv -- cold c1.tsv c2.tsv c3.tsv
```

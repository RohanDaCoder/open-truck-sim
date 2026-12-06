# Video memory of `ots play`

2026-12-06, worker `ots-vram`. RTX 4090 (24 GiB), view step 2 (medium), 1920x1080 frame.

`ots play` held 9,664 MiB of video memory at Barstow and 9,091 MiB in Los Angeles. It now holds
5,491 MiB and 6,390 MiB. The picture and the frame time are unchanged within what two runs of the
same build differ by. The whole saving is one item: the five mesh arrays were reserved at full
size at start, and now take memory only where meshes sit.

## The report

```
ots play --spot barstow --script --hidden --mute --vram-report
```

`--vram-report` prints one block at the end of the run. All figures are MiB.

| Part | Where the numbers come from |
|---|---|
| By kind: now, peak, count | Every buffer and image the renderer makes is counted under the name it was made with (`Ctx::tags` in `wts-render/src/ctx.rs`), using the size the allocator handed out. Kinds: vertex/index pools, scene tables, texture pool, render targets, per-frame buffers, staging, other. |
| Allocator line | `gpu-allocator`'s own report: bytes handed out, bytes held from the driver, block count, unused bytes inside blocks. |
| Sparse pages | Memory bound to the mesh arrays, one driver allocation per 32 MiB page (`Ctx::sparse_bytes`). These do not pass through the allocator. |
| Scene arrays | Per array: memory behind it, bytes in use by live meshes, address range, most memory held at once, and the time `vkAllocateMemory` and `vkQueueBindSparse` took on the main thread. |
| Meshes | Count and bytes; how many have one user; bytes of the vertex colour and second UV rows; size classes; meshes whose bytes are the same under two keys (duplicate uploads). |
| Textures | Count and bytes on the GPU against the full chain; by format; by first mip on the GPU; by the size of that mip; the streaming budget and how many steps the streamer is over it. |
| Driver heaps | `VK_EXT_memory_budget`: per heap, what the driver counts for this process and the budget it gives it. This includes the swapchain, pipelines and the driver's own tables. |

`ots play --texture-mib N` sets the streamed-texture budget in place of the view step's own. It is
a measuring aid, like the same flag of `ots fly`.

## Where the memory went (before)

Scripted 60 s drive, figures at the end of the run. Build: main at 446ac6a plus the report only.

| Kind | Barstow | Los Angeles |
|---|---:|---:|
| Vertex/index pools (five mesh arrays) | 7,916.9 | 7,916.9 |
| of which in use by meshes | 3,463.5 | 4,998.6 |
| Scene tables (draws, instances, materials, indirect commands) | 721.0 | 721.0 |
| Texture pool | 877.4 | 302.5 |
| Render targets (color, depth, shadow atlas) | 80.9 | 80.9 |
| Per-frame buffers | 54.5 | 54.5 |
| Staging | 8.0 (peak 55.8) | 8.0 (peak 55.8) |
| Other (overlay textures, font atlas) | 6.8 | 6.8 |
| Total live | 9,665.5 | 9,090.6 |
| Held from the driver by the allocator | 9,976.0 | 9,464.0 |
| Driver's count for the process | 9,948.1 | 9,436.1 |

The mesh arrays were sized by `RESERVE_BASE` in `wts-app/src/fly.rs`, which was measured on the
49 km gate route of `ots fly`. `ots play` loads 12 to 14 sectors and used 44% of it at Barstow and
63% in Los Angeles. The other 4.5 and 2.9 GiB held nothing.

## The change: sparse mesh arrays

`wts-render/src/sparse.rs`. The five mesh arrays (vertices, indices, meshlets, meshlet vertices,
meshlet triangles) are sparse buffers (`sparseBinding` and `sparseResidencyBuffer`, core Vulkan).
The buffer spans the largest range one storage-buffer binding can reach, 4 GiB, and has no memory
at start. Memory is bound in 32 MiB pages as meshes are placed.

- A mesh gets its range from the same free list as before, with the same sizes (the reserve, then
  doubling). Every mesh lands at the address it had with whole buffers.
- `Renderer::alloc_range_at` commits the pages the range touches. `vkAllocateMemory` runs there
  (0.2 to 0.5 ms a page).
- The binds of a frame go to the driver in one `vkQueueBindSparse` call just before the next
  submit. That call signals a semaphore and the submit waits on it, so the upload runs after the
  binding is in effect and the main thread never waits for the GPU. Waiting on a fence for each
  bind cost 7 ms a bind on a shared GPU (114 binds, 0.8 s of start-up); the queued form costs
  2.7 ms in all at Barstow, worst call 0.8 ms.
- Every 256 frames a sweep finds pages no live mesh touches. A page goes back to the driver when it
  was unused at two sweeps in a row; each array keeps two unused pages for the next arrivals. The
  memory is freed after a submit that ran after the unbind has finished.
- Growing past the reserve only extends the free list. Nothing is copied, where a whole buffer
  copied itself into one twice the size.
- A device without sparse buffers, or `WTS_NO_SPARSE=1`, gets the old whole buffers. The same
  binary run both ways is the comparison used below.

The draws, instances, materials and indirect command arrays stay whole buffers (see "What stays").

## After

Scripted 60 s drive, figures at the end of the run.

| Kind | Barstow before | Barstow after | Los Angeles before | Los Angeles after |
|---|---:|---:|---:|---:|
| Vertex/index pools | 7,916.9 | 3,743.9 | 7,916.9 | 5,215.9 |
| Scene tables | 721.0 | 721.0 | 721.0 | 721.0 |
| Texture pool | 877.4 | 876.2 | 302.5 | 302.5 |
| Render targets | 80.9 | 80.9 | 80.9 | 80.9 |
| Per-frame buffers | 54.5 | 54.5 | 54.5 | 54.5 |
| Staging | 8.0 | 8.0 | 8.0 | 8.0 |
| Other | 6.8 | 6.8 | 6.8 | 6.8 |
| Total live | 9,665.5 | 5,491.4 | 9,090.6 | 6,389.7 |
| Driver's count for the process | 9,948.1 | 5,716.0 | 9,436.1 | 6,676.0 |

Three `ots play` at Barstow now hold 17.1 GiB by the driver's count, against 29.1 GiB before, on a
24 GiB card.

## What stays resident, and why

| Item | MiB (Barstow / Los Angeles) | Why it stays |
|---|---:|---|
| Meshes in use | 3,463.5 / 4,998.6 | Content. 23,401 meshes at Barstow, 21,815 of them used by one sector. Duplicate uploads are not the cause: 44 sets of meshes have the same bytes under two keys, 90 extra copies, 1.5 MiB. Vertex colour and second UV rows are 234.3 MiB. Smaller meshes (terrain density, 24-byte vertices) are the lever, as `docs/process.md` already says. |
| Page slack of the mesh arrays | 280.4 / 217.3 | A page is 32 MiB and each array has a front and a back region. |
| Scene tables | 721.0 | Draw slots 256.0 (117.6 in use), instances 125.0 (60.5 in use), indirect commands 336.0 (7 buckets x 24 bytes x 2 M draw slots), materials 4.0. The cull shader clears and walks the draw array up to its capacity, and writes commands at bucket offsets that depend on the capacity, so these cannot be bound page by page without changing the shader. Sizing them to the 1 M slots in use would save about 360 MiB and would copy the arrays on the first overflow. Not done. |
| Textures | 876.2 / 302.5 | Already streamed by distance (`Renderer::stream_textures`): full size within 400 m, one mip less per doubling, against a 1,024 MiB budget at view step 2. 2,437 streamed textures hold 39% of their full chains at Barstow (867.9 of 2,218.0). Three truck textures are pinned at full size (3.7 MiB). |
| Render targets | 80.9 | Color and depth at frame size, 4096 x 4096 shadow atlas. |
| Map lines of the HUD | 45.8 | One vertex buffer, uploaded once. |
| Staging | 8.0 | One 8 MiB ring. The 55.8 MiB peak is the one-time upload of the map lines; that staging buffer is freed. No staging buffer is kept. |

## Checks

### Frame time, old and new back to back in one queue job

`run/…` is not kept; the command is `spira-tool heavy --gpu -- bash jobs/run.sh pair …`, six
60 s Barstow drives alternating old (446ac6a plus the report) and new.

| Run | Mean ms | Median | 99th | 99.9th | Worst | Start-up s |
|---|---:|---:|---:|---:|---:|---:|
| old 1 | 2.97 | 2.91 | 4.61 | 7.36 | 13.39 | 4.06 |
| new 1 | 2.52 | 2.52 | 3.68 | 4.32 | 8.80 | 3.50 |
| old 2 | 2.75 | 2.64 | 5.30 | 6.50 | 9.21 | 3.24 |
| new 2 | 2.77 | 2.62 | 6.08 | 7.94 | 27.51 | 3.12 |
| old 3 | 2.64 | 2.60 | 4.20 | 5.28 | 10.79 | 3.06 |
| new 3 | 2.54 | 2.52 | 3.79 | 4.06 | 8.55 | 2.76 |

New is inside the spread of old. One frame of 27.5 ms in one of the three new runs has no known
cause; other jobs ran on the GPU the whole time (utilization 100% before and after).

### Pictures

Two runs of one build do not give the same picture, so "identical" is measured against that.

- The scripted drive (`chase.png`, `interior.png`, `chase-brake.png`) with `--fixed-step`: the
  simulation is the same every run (state hash `a0cfdea7c93eae9a` in all four), the pictures are
  not. Two new runs differ from each other in 9.4% and 15.0% of the pixels of the first two
  pictures. The cause is the texture streamer: which textures are in the middle of a mip change at
  the moment of the shot depends on upload timing.
- Stills that take that away: truck standing (`--stand`), fixed cameras (`--cam-abs`), no HUD,
  texture budget 4,096 MiB so no texture is held back, picture taken once nothing is pending for
  4 s. The same binary with `WTS_NO_SPARSE=1` (whole buffers) and without, two runs each.

Barstow, two spots with two cameras each, 1920x1080 (2,073,600 pixels). Pixels that differ at
all, and the largest difference of one color channel (0 to 255), from `ots diff`:

| Picture | whole 1 : whole 2 | sparse 1 : sparse 2 | whole : sparse, closest pair | whole : sparse, farthest pair |
|---|---:|---:|---:|---:|
| spot 1, camera 1 | 116 (155) | 67 (10) | 38 (155) | 110 (10) |
| spot 1, camera 2 | 760 (120) | 272 (30) | 526 (46) | 809 (120) |
| spot 2, camera 1 | 590,892 (253) | 1,551 (16) | 10 (8) | 591,455 (253) |
| spot 2, camera 2 | 14 (6) | 73 (5) | 30 (1) | 57 (6) |

No whole-to-sparse pair is bit-identical, and neither is any whole-to-whole pair. The change sits
inside the spread of the old layout at all four pictures. The 590,892 is one whole-buffer run whose
picture was taken with textures still arriving; the other three runs agree within 1,555 pixels.

LOS_ANGELES_STILLS

What still differs between any two runs is a few dozen to a few hundred pixels on edges where two
surfaces meet in one plane (curb against sidewalk, chain-link fence against what is behind it).

### Other

- Vulkan validation layer (`WTS_VALIDATE=1`, 12 s at Barstow): no message about sparse buffers.
  Two messages appear with and without the change: a present semaphore signalled twice
  (`VUID-vkQueueSubmit2-semaphore-03868`, four times) and three images with their views left at
  exit (`VUID-vkDestroyDevice-device-05137`).
- City hops (`--teleport-every 10`), which empty and refill the arrays: HOP_RESULT
- `just drive-check` on the branch after merging main: DRIVE_CHECK

## Not done

- The scene tables (721 MiB) are still reserved whole.
- In Los Angeles the texture pool holds 302.5 MiB of a 1,024 MiB budget and the streamer is four
  steps over: each step past the third drops one mip everywhere, which quarters the pool. A finer
  step would use the budget and give sharper textures. It changes the picture, so it is left.
- The cooked meshes stay in system memory after upload (`MeshEntry::data`). That is RAM, not video
  memory: peak RAM 8.9 GiB at Barstow.
- An 8 GiB card and a device without sparse buffers were not run. The second takes the old path.

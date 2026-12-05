# Cooked cache: size, codecs and load numbers (ATS)

Measured 2026-12-05 with `crates/wts-cook/examples/loadbench.rs` and `wts-cook all`, release
builds, BelowNormal priority, on the owner's PC while other sessions were building. Sizes are
exact. Timings moved by up to 3x between single runs, so each timing below is the median of 7
passes inside one run, and differences under about 20% are noise.

- Baseline: the cooker at commit 5e3ffa4 (every blob zstd level 3), cooked into a scratch cache.
- After: cooker version 2 (textures and materials zstd 9, meshes index filter + zstd 19).
- Both cooks cover the same scope: every model, material and texture the ATS sector files name.
- Read backend: `wts-jobs` unbuffered reads, "overlapped + completion port", 31 job threads.
- "Ready" means decoded cooked bytes: the form the renderer copies to the GPU without more work.

## Cook

| | Baseline | After |
|---|---|---|
| Cold cook (empty cache) | 30.7 s | 98.2 s |
| of which models / textures | 13.0 s / 14.2 s | 55.0 s / 40.7 s |
| Warm cook (nothing changed), three runs | 2.3, 2.5, 5.2 s | 2.6, 5.0, 6.2 s |
| Cache size | 11.238 GiB | 10.257 GiB (8.7% smaller) |
| Entries / failed / missing | 146,874 / 0 / 2 | 146,874 / 0 / 2 |
| `wts-cook verify` (decode every blob) | not run | 0 bad, 21.84 GiB in 2.71 s |

The 2 missing sources are the same in both: `/model/rock/hills/ut_hill_eroded1_gs.tobj` and
`/prefab/corners/kerb_change_us_divide_0_3_freeway_0_4_freeway_0_2_freeway_in_right_120m.pmd`.

## Cache bytes by class

| Class | Blobs | Ready GiB | Baseline GiB | After GiB | After ratio |
|---|---|---|---|---|---|
| meshes | 44,607 | 6.172 | 1.990 | 1.355 | 4.55 |
| materials | 59,122 | 0.035 | 0.019 | 0.019 | 1.87 |
| textures BC1 linear (passed through) | 2,278 | 0.138 | 0.060 | 0.056 | 2.47 |
| textures BC1 sRGB (passed through) | 12,532 | 1.666 | 1.157 | 1.092 | 1.53 |
| textures BC2 sRGB (passed through) | 13 | 0.003 | 0.001 | 0.001 | 3.20 |
| textures BC3 linear (passed through) | 6,645 | 0.844 | 0.163 | 0.152 | 5.55 |
| textures BC3 sRGB (passed through) | 11,314 | 7.836 | 4.673 | 4.445 | 1.76 |
| textures BC4 (passed through) | 3,888 | 0.755 | 0.542 | 0.538 | 1.40 |
| textures BC5 (passed through) | 5,334 | 3.626 | 2.607 | 2.575 | 1.41 |
| textures BGRA8 -> BC7 (encoded) | 36 | 0.009 | 0.002 | 0.002 | 5.0 |
| other (index, report, pack padding) | | | 0.023 | 0.021 | |
| total | 145,769 | 21.084 | 11.238 | 10.257 | 2.06 |

Textures are 86% of the cache and 42,004 of 42,040 are already block-compressed by SCS. Those
pass through byte for byte; only the zstd wrapper around them changed.

## Read sample: 500 textures and 500 meshes

The same 500 + 500 paths in both caches (every 84th texture and every 89th mesh by path hash).

| Set | Cache | On disk MiB | Ready MiB | Read ms | Decode ms (job threads) | Decode MiB/s ready (job threads) | Decode MiB/s ready (1 thread) | Read+decode ms | Ready for upload MiB/s |
|---|---|---|---|---|---|---|---|---|---|
| textures | baseline | 121.6 | 190.8 | 54.3 | 13.0 | 14,661 | 1,256 | 59.1 | 3,230 |
| textures | after | 117.2 | 190.8 | 52.9 | 15.2 | 12,522 | 1,229 | 58.4 | 3,264 |
| meshes | baseline | 24.7 | 78.3 | 44.2 | 5.6 | 14,033 | 1,025 | 46.1 | 1,698 |
| meshes | after | 16.6 | 78.3 | 44.5 | 7.6 | 10,270 | 852 | 46.0 | 1,702 |

Read and decode overlap in the last two columns: each blob is decoded on a job thread as its
read completes. The read time does not follow the byte count (meshes: a third fewer bytes, same
44 ms), so at this sample size the cost is per request, not per byte.

## First sector of the Barstow gate route (the "load" number)

Sector (-26, 4), the one holding the first point of `bench/route-ats-gate.json`. The set is
every cooked mesh the sector package names (1,468), the materials of every look of those
meshes (3,717) and the textures those materials name (2,151): 7,336 blobs, 1,872 MiB ready.

| Set | Cache | On disk MiB | Read ms | Decode ms (job threads) | Read+decode ms | Ready for upload MiB/s |
|---|---|---|---|---|---|---|
| meshes | baseline | 58.0 | 123.4 | 12.9 | 133.0 | 1,504 |
| meshes | after | 38.8 | 114.5 | 16.6 | 127.4 | 1,570 |
| materials | baseline | 1.3 | 156.4 | 1.6 | 153.5 | 15 |
| materials | after | 1.2 | 186.9 | 1.7 | 203.8 | 11 |
| textures | baseline | 1,107.3 | 315.9 | 108.0 | 328.3 | 5,086 |
| textures | after | 1,064.9 | 316.0 | 89.5 | 332.7 | 5,018 |
| all, one batch | baseline | 1,166.5 | 565.9 | 92.3 | **602.1** | 3,109 |
| all, one batch | after | 1,104.9 | 659.5 | 132.0 | **703.1** | 2,663 |

The load number is 0.60 s on the baseline cache and 0.70 s on the new one. The new cache is
not faster here. The gap sits in the read phase (566 against 660 ms for 5% fewer bytes), which
the codec cannot cause, so it is run-to-run noise from the shared PC; the per-class rows go both
ways. The decode side costs at most 0.13 s of job-thread wall time either way.

What the number includes: unbuffered reads of every blob (they bypass the OS file cache, so a warm cache does not help) and decoding them to ready bytes on job threads, as one batch.
What it leaves out: opening the game archives and definitions, building the sector package
(0.73 to 0.77 s cold in the same run, cached afterwards), GPU upload, shader and pipeline
creation, neighbor sectors, the truck, UI and all game logic. The game's 25 to 36 s
(`docs/bench.md`) covers all of those, so the two are not the same measurement.

One finding for the streaming side: 3,717 material blobs totaling 1.3 MiB take 150 to 200 ms to
read, longer than 58 MiB of meshes. Small blobs pay a fixed cost per request.

## Codec comparison (sample of 500 + 500 from the first cache)

Ratio is ready bytes over stored bytes. Encode speed is per core. Decode speeds are in ready
bytes; the 1-thread column moved between 0.6 and 1.4 GiB/s for zstd from run to run.

Textures, 227.1 MiB ready:

| Codec | Ratio | Encode MiB/s | Decode 1 thread | Decode job threads |
|---|---|---|---|---|
| zstd 1 | 1.480 | about 200 | 0.6 to 1.4 GiB/s | 9 to 19 GiB/s |
| zstd 3 (baseline) | 1.532 | 70 to 108 | same | same |
| zstd 9 (chosen) | 1.608 | 16 | same | same |
| zstd 12 | 1.614 | 6 | same | same |
| zstd 15 | 1.622 | 4 | same | same |
| zstd 19 | 1.698 | 2 to 3 | same, lower end | same, lower end |
| LZ4 | 1.315 | about 340 | 4.5 to 6.5 GiB/s | not measured apart |

Meshes, 70.3 MiB ready (vertices 35.3, indices 18.0, meshlet vertices 8.2, meshlet triangles
6.0, meshlets 1.7):

| Codec | Ratio |
|---|---|
| zstd 1 / 3 (baseline) / 9 / 12 / 15 / 19 | 2.764 / 3.040 / 3.239 / 3.249 / 3.373 / 3.730 |
| LZ4 | 1.827 |
| meshopt vertex + index + sequence codecs, then zstd 3 / 9 / 19 | 3.204 / 3.318 / 3.505 |
| meshopt vertex codec only, then zstd 19 | 3.041 |
| meshopt index codec only, then zstd 19 | 4.194 |
| meshopt index + sequence codecs, then zstd 9 | 3.993 (encode 30 MiB/s; decode 1.26 GiB/s on 1 thread, 17 GiB/s on job threads) |
| meshopt index + sequence codecs, then zstd 19 (chosen) | 4.464 (encode 6 MiB/s; decode 0.9 GiB/s on 1 thread, 17 GiB/s on job threads) |

The meshopt vertex codec makes the result larger than plain zstd 19 on these vertices, so the
mesh filter leaves vertices alone.

GDeflate, CPU decode (`gdeflate` crate 0.4.1), on a smaller sample of 150 + 150 because the
crate's compressor crashes on one 1.4 MiB texture blob of the larger sample:

| Data | Codec | Ratio | Decode 1 thread | Decode job threads |
|---|---|---|---|---|
| textures, 50.4 MiB | GDeflate 6 / 12 | 1.560 / 1.591 | 197 to 258 MiB/s | 2.8 to 3.8 GiB/s |
| textures, 50.4 MiB | zstd 3 / 9 | 1.506 / 1.602 | about 1 GiB/s | about 10 GiB/s |
| meshes, 18.2 MiB | GDeflate 6 / 12 | 2.840 / 2.942 | about 318 MiB/s | |
| meshes, 18.2 MiB | zstd 3 | 3.058 | about 1 GiB/s | |

Choice: zstd 9 for textures and materials, index filter + zstd 19 for meshes. LZ4 and GDeflate
both store more bytes than zstd 9, and decode is not what limits the load (0.13 s of 0.7 s).

## Texture encoding and error

ATS: 42,040 cooked textures; 42,004 block-compressed sources pass through, 36 uncompressed
BGRA8 sources (37 .tobj entries) are encoded to BC7. Error is measured on the top level against
the source pixels, decoded with `bcdec_rs`.

| Set | Textures | Source pixels | Cooked | PSNR | Largest channel error |
|---|---|---|---|---|---|
| ATS BGRA8 -> BC7 | 37 | 37.61 MiB | 9.40 MiB | lowest 37.41 dB (`/material/sign/atlas/police_star.tobj`) | 51 of 255 (`/material/sign/logo/is_90.tobj`, 40.67 dB) |
| ETS2 BGRA8 -> BC7, first 871 by path (run stopped at its time limit) | 871 | 3,132.8 MiB | 783.2 MiB | median 52.86 dB, lowest 31.71 dB (`/material/environment/blobs_snow_distort.tobj`) | 106 of 255 (same texture) |

Neither cook generates mip levels. A cooked texture keeps the source's levels down to the last
size that is a whole number of 4x4 blocks; 11 of the 37 ATS textures ship a single level (lookup
tables, sign logos, a tire track) and stay that way, because a lookup table must not get mips.

ETS2's two-channel 16-bit normals (R16G16), against the 16-bit source:

| Texture | Size | BC5 PSNR dB | BC5 largest error (of 255) | BC7 PSNR dB |
|---|---|---|---|---|
| `/vehicle/truck/daf_xf_euro6/carpaint_n.tobj` | 2048 x 1024 | 49.04 | 16.46 | 50.79 |
| `/vehicle/truck/iveco_hiway/carpaint_normal_16.tobj` | 1024 x 1024 | 45.68 | 18.49 | 47.06 |
| `/vehicle/truck/iveco_hiway/chrom_normal_16.tobj` | 1024 x 512 | 48.73 | 16.84 | 48.06 |
| `/vehicle/truck/mercedes_actros_2014/carpaint_normal.tobj` | 2048 x 1024 | 44.33 | 18.50 | 46.54 |
| `/vehicle/truck/mercedes_actros_2014/lights_normal.tobj` | 512 x 512 | 46.55 | 17.12 | 49.37 |
| `/vehicle/truck/upgrade/doorhandle/mercedes_actros_2014/doorhandle_normal.tobj` | 256 x 256 | 46.51 | 17.45 | 48.91 |

BC5 and BC7 store the same bytes (a quarter of the 16-bit source) and BC7 has the smaller error
on 5 of the 6, so the cooker keeps BC7 for these and BC5 stays a measured function
(`texture::cook_rg16_bc5`). Neither holds the 16-bit source exactly. The case stays open until
the renderer takes an uncompressed two-channel 16-bit format; the reader now keeps those levels
(`Texture::rg16`) for that.

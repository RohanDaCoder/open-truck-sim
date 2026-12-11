# BSN: Bus Sim Network, the ETS2 1.48 pack

What it takes to read the BSN (Bus Sim Network) map mod with the stock readers, and what a human
still has to check in the game. Status: **readers ready, game-side validation still to do**.

## What BSN is

BSN (Bus Sim Network) is a community mod pack built for ETS2 1.48. It is not a new file format: it
ships the same SCS formats the stock game of that era used — a map at sector version 898, HashFS v1
archives (the `.scs` format before game 1.50), prefab descriptors at version 0x16, and the model,
collision, material and texture files every game version since has used. What we know about the
pack's files comes from the branch author's sampling (R, 2026-12-08: six sectors across the
772-sector map byte-verified, `core.scs` and the three salted asset packs examined); nothing of the
pack is committed here.

Three of those era formats were younger than our readers, which were written against 1.5x-1.6x
stock files. All three are now read; versions 900-907 (stock 1.51-1.62) are untouched.

## The three blockers and their fixes

### 1. Map sector version 898 (the floor and the Company item)

Our reader rejected anything below 900. The BSN map is version 898, so the floor moved to
`MIN_VERSION = 898` (`crates/rw-scsmap/src/common.rs`). Between 898 and 900 exactly one item changes
layout: **Company (item 0x06)** — the game also stored the company token before the city. Every
other item uses the 900 layout at 898 (verified byte for byte on the BSN map, R).

The 898 Company layout (`crates/rw-scsmap/src/items/triggers.rs`, `docs/formats/map-sectors.md`):

```text
token company;          // unit in /def/company/<name>.sui
token city;
u64 prefab_uid;
u64 node_uid;            // the prefab's company-point spawn
Vec<u64> unload_easy;    // easy (15 XP) parking spots
Vec<u64> unload_medium;  // medium (40 XP)
Vec<u64> unload_hard;    // hard (90 XP)
Vec<u64> trailer;        // trailer spawn points
Vec<u64> unknown;        // meaning unknown (TruckLib 898-last also calls it Unknown1)
Vec<u64> long_trailer;   // long-trailer spawn points
```

Version 900 replaced the six lists with `token city; u64 prefab_uid; token company; u64 node_uid;
Vec<u64> spawn_node_uids` plus one `u32` flag word per spawn node (no count of its own).

`Company::spawn_points()` presents both layouts the same way: `(node uid, flag word)`. For 898 it
synthesizes the flag word from which list a node is in — unload difficulty in bits 0-1 (easy 1,
medium 2, hard 3), bit 2 for the trailer, unknown and long-trailer lists, and "any length" (bits
4-7 = 15) for the long-trailer list. That mapping is our interpretation of what the lists stand
for, not format data; nothing in a file contradicts it, but the game has not confirmed it either.
The fifth list's meaning stays unknown (it is not even a load point in the public readers).
Code that wants company spawn points must use `spawn_points()`, never `spawn_node_uids` (which is
empty in 898 files).

### 2. HashFS v1: an empty zlib-flagged directory entry

The BSN `core.scs` ends its entry table with a directory entry whose flags say directory **and**
zlib (flags 7) while both size and stored size are 0 — zero payload bytes. Inflating nothing is not
an error stream, it is no stream: the reader first failed the whole archive. The rule now
(`crates/wts-formats/src/hashfs1.rs`): a zlib entry with an empty payload is an empty payload —
accept it when the uncompressed size is also 0, and still reject it when a size is promised.

### 3. Prefab descriptors at 0x17

1.48-era `.ppd` files are version **0x17** (verified on the pack's `prefab/bd/bus_stand/bd_bus_station_01.ppd`
and on stock `prefab/administration/white_red.ppd`; the earlier "1.48 writes 0x16" reading of the
pack was wrong). The version dispatch is in `crates/rw-catalog/src/ppd.rs` (`layout()`), which now
lays out 0x16 through 0x19: the 0x16 records (spawn point 32 bytes, semaphore 68) plus the 0x17
`newdata1` table of 188-byte nav-node records, validated but not exposed; 0x18 adds the spawn flag
word; 0x19 grows the semaphore record by four words. A 0x16 or 0x17 spawn point reports flag word 0.
The pack also ships orphaned 0x13 `_cross` descriptors that no definition references;
`wts-cook check-map` names them (`ppd_orphans`) instead of failing the map.

## The formats that did not change — and the ones that did

`.pmd` stays version 4, `.pmc`, `.pma`, `.mat` and `.desc` (version 2) are unchanged. But the
pack's `.pmg` files are NOT all 0x15: sampling the packs found 0x14 beside 0x15 (five
`vehicle/ai/wheel/*` models at 0x14), and the cook at `ff70b22` counted 2,609 model failures at
pmg 0x12/0x13/0x14. `wts-formats/src/model.rs` now lays out 0x14 (header 104 bytes: the 0x15
pieces, parts, bones and pools with the header words moved after the skeleton hash was inserted;
ConverterPIX `pmg_0x14.h`). 0x13 (header 116 bytes, separate static/dynamic vertex pools, piece
104 bytes) and 0x12 are still rejected with a clear version error until real samples are read.

The pack's loose `.dds` files are not all block-compressed 32-bit either: sampling found 24-bit
RGB (7) and single-channel 8-bit alpha (1) beside DXT1/3/5, ATI1/2 and plain BGRA8; the reader
(`wts-formats/src/texture.rs::dds`) now widens 24-bit and 8-bit pixels to RGBA8. One `.tobj` is
cut short inside its path: the reader takes the bytes that are there instead of failing the
texture.

## What the tests prove

All of it runs in CI on every push and pull request (`cargo test --workspace`):

- `rw-scsmap` synthetic (`tests/synthetic.rs`): an 898 sector round-trips byte for byte
  (`version_898_round_trips`); an 898 Company with all six lists populated round-trips and
  `spawn_points()` maps each list to the expected flag word
  (`company_898_uses_six_spawn_lists`).
- 900-907 do not regress: the 906 and 907 synthetic tests and the stock round-trip tests
  (`tests/roundtrip_stock.rs`, needs a game install) are unchanged and green.
- `wts-formats` HashFS v1 unit tests build a synthetic v1 archive containing an empty
  zlib-flagged directory entry and read it (`reads_files_and_merged_listings`), plus the
  salted-path case with a real BSN salt (`salted_paths_are_found`).
- `rw-catalog` synthetic (`tests/synthetic_ppd.rs`): a 0x16 descriptor with 0x16-sized spawn and
  semaphore records parses with the same field values as the 0x19 build of the same file
  (`parses_version_0x16_without_spawn_flags`, `..._0x19_with_spawn_flags`); other versions
  (0x15, 0x17, 0x18, 0x42) are rejected with the typed version error
  (`version_dispatch_rejects_other_versions`); `curve_extras` reads both versions
  (`curve_extras_reads_both_versions`).
- `wts-world`'s company describe line and `wts-freight`'s site builder both use `spawn_points()`.
- The start's road fallback (`wts-nav` query tests): when no lane of the drivable network is near
  a start, the nearest road lane is taken (a rail lane or a prefab curve nearer still is not).
  Proven on synthetic graphs in `wts-nav` (`query::tests`) and `wts-app` (`play::tests`); on a
  real BSN start it waits for the game-side checklist below.
- The start's fuel station fallback (the same tests): a city whose position has no road item
  lane near it either starts on the lane a road vehicle can drive nearest the nearest FuelPump
  item — the station's prefab curve, as a rule (`Graph::nearest_road_or_curve` in `wts-nav`,
  `station_pose` in `wts-app`, the station list kept beside the city list).

## What still needs real BSN data

- Only six of the 772 sectors were byte-verified against the 898 reader (R); the rest are covered
  by the layout's self-consistency, not by comparison.
- Every BSN `.ppd` being 0x16 is inferred from the game version, not sampled; a 0x17/0x18 file
  would be rejected until `layout()` grows a row.
- The `spawn_points()` flag words for 898 lists are our interpretation (above); the game's own
  parking-difficulty weighting of them is unverified.
- The fifth spawn list's meaning is unknown.
- No BSN asset has been cooked, built, driven or rendered: the checks below are still open.

## Game-side validation checklist (a human with BSN installed)

With a real ETS2 1.48 install (`ETS2`) and the BSN packs (a folder of `.scs` files, `BSN`):

1. Mount check — the archives open and the map folder lists:
   `OTS_MOD_SCS=<BSN> ots probe ls /map --game <ETS2>` (every pack mounted, nothing skipped).
2. Whole map through the readers:
   `OTS_MOD_SCS=<BSN> wts-cook check-map --game <ETS2> --path <BSN map name>` — exit 0, every
   sector round-trips, "by map version" shows 898, no ppd failures.
3. Prefab descriptors: `OTS_MOD_SCS=<BSN> ots probe ppd <a BSN prefab token> --game <ETS2>`
   prints nodes, outlines and semaphores (spawn points report no flag word).
4. Company spawn points: `OTS_MOD_SCS=<BSN> ots probe near X Z 200 --game <ETS2>` at a company
   position — the company line counts spawn nodes from the six 898 lists (not 0).
5. Cook and build: `OTS_MOD_SCS=<BSN> wts-cook all --game <ETS2>` then
   `OTS_MOD_SCS=<BSN> ots build X Z 1000 --game <ETS2> --map <BSN map name>` around a company
   city — no missing models, missing materials or reader errors in the log.
6. Drive it: `OTS_MOD_SCS=<BSN> ots play --map <BSN map name> --game <ETS2>` — the BSN world
   streams, company yards show their parked trailers, `ots jobs --city <name>` offers cargo. A
   city with no drivable-network lane near it no longer stops the start: the player's bus is put
   on the nearest road instead (a terminal line says so) — check that it stands on the road
   geometry, not floating or buried, and note how far that road was from the city. When the city
   has no road lane near it either, the bus is put at the nearest fuel station (another terminal
   line) — check that it stands on the station's lane, and note how far the station was.
7. Report each failing step with the file or position it names; add the finding to this page.

## Sources

| Tag | Source | License |
|---|---|---|
| R | The branch author's own sampling of the BSN pack (commit messages of this branch) | ours |
| T | [TruckLib](https://github.com/sk-zk/TruckLib) at tag `898-last` (`Header.cs` supported 898, `Sector.cs` desc version 2, `PrefabDescriptor.cs` 0x16, `CompanySerializer.cs` six lists, `Token.cs` base-38) | GPL-2.0; read for understanding, nothing copied |
| C | [ConverterPIX](https://github.com/mwl4/ConverterPIX) `src/structs/ppd_0x15.h` … `ppd_0x19.h` (record sizes per version) | LGPL-3.0; described in our own words |
| W | [SCS modding wiki](https://modding.scssoft.com) — HashFS v2 arrived with game 1.50; the 1.9 prefab guide (older PPD versions) | none stated |

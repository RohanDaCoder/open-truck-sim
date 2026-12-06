# Job 3 Report: Sky and clouds

- **Branch**: `gemini/sky-clouds` (worktree `A:/dev/worktree/world-truck-sim/gemini-sky-clouds`)

## What works
- Decodes the game's panoramic skyboxes and star maps stored in `DXGI_FORMAT_R9G9B9E5_SHAREDEXP` (DXGI 67) via `Format::Rgb9e5` -> `vk::Format::E5B9G9R9_UFLOAT_PACK32` (`wts-formats`, `wts-cook`, `wts-render`).
- Maps `sky_radiance` onto the `asset/skybox/skybox.pmd` (`part=sky` and `part=stars`) panoramic UVs using `def/climate/default/nice.sii` textures (`skybox_texture`, `stars_texture`), `sky_color`, `sun_halo_color`, `moon_color`/`moon_halo_color`, and sky-aware daytime exposure adaptation (`crates/wts-render/src/sky.rs`, `daylight.rs`, `common.glsl`), eliminating procedural `sky_fbm` cloud blobs whenever game sky textures are loaded.
- `ots parity --time HH:MM` renders and scores arbitrary hours cleanly alongside `ots play` and `ots fly` (`daynight.rs`, `parity.rs`).
- Verification after final edits:
  - `cargo test --release -p wts-render`: 14 passed, 0 failed (`sizes_match_std430`, `daylight`, `sky`, etc.).
  - `cargo check --workspace --all-targets`: clean (0 errors; 1 pre-existing warning in untouched `wts-lab-ideas`).
  - `just drive-check`: `PLAY PASS` (`60.0 s, 28932 frames`, mean `2.07 ms`, median `1.99 ms`, 99th `3.51 ms`, 0 missing sectors/models/textures/materials).
  - Barstow `ots parity --only barstow --time <HH:MM>` BEFORE -> AFTER vs fresh stock ATS captures (`--weather "0 f"`):
    - `08:00`: `dE 25.8 -> 25.5`, `road 10.3 -> 6.3`, `buildings 18.7 -> 14.5`, `dL +3.7 -> -0.7`, `stops +0.19 -> -0.17`
    - `13:00`: `dE 19.8 -> 18.1`, `sky 26.3 -> 22.5`, `terrain 15.7 -> 13.3`, `buildings 20.5 -> 16.2`, `dL -6.7 -> -1.7`, `stops -0.32 -> -0.02`
    - `18:00`: `dE 20.7 -> 19.2`, `sky 15.5 -> 15.2`, `road 10.2 -> 6.1`, `dL +7.7 -> +6.4`, `stops +0.54 -> +0.49`
    - `22:00`: pure sky (`720..1200`) moved from `srgb 0,0,1` (`0.000` luma) to `srgb 8,17,37` (`0.006` luma vs Stock `srgb 13,15,20`, `0.005` luma).

## What does not work & defects (by position)
- **Top sky (`y 0..0.06`, `after/0800`, `after/1300`, `after/1800`)**: `VARIANT = 5` (`s_nice_05`) puts cloud banks at different compass azimuths than the random clear variant Stock (`g_set_weather 0 f`) rolled (e.g., open sky at `x 0.3..0.7` in Stock 13:00 vs a cloud bank in Ours `luma 0.882` vs `0.633`, giving `sky dE 22.5`; and darker sky gap in Ours 08:00 `luma 0.508` vs `0.781`).
- **18:00 global brightness & sky (`after/1800`, full frame)**: `stops +0.49` (`dL +6.4`, `sky luma 0.453` vs Stock `0.278`, `buildings dE 15.4`) remains bright because `Daylight::at` lacks per-frame histogram adaptation when the camera faces away from low sun.
- **22:00 junction ground & sign glow (`after/2200`, `y 0.1..1.0` & top-left sky box)**: `ots parity --time 22:00` runs without `MapLights`/`Flares` (`road dE 30.3`, `terrain 39.9`, `stops -5.46`), and Stock's `sky` region `[0.30..0.70, 0..0.04]` overlaps the glowing pylon sign at `x ~ 0.32` (`sky dE 24.8`).
- **Top-left HUD overlay (`after/live-chase-1280.jpg`, `x 0..0.42, y 0..0.14`)**: white/grey help lines 2–4 have lower contrast over the brighter horizon clouds.
- **Pre-existing curb seam (`after/0800`, `x 0.56, y 0.35`)**: small blue triangle under the curb edge in the world mesh.
- **Not wired**: `skycloud_mask_texture` (`_c.tobj`) ground cloud shadows, weather-variant cycling/blending, and real moon orbit phase.

## What was not checked
- Dynamic live clock sweep through dusk (`19:00..21:00`) and dawn (`05:00..07:00`) in `ots play`.
- ETS2 skyboxes (`def/climate/default/nice.sii` in ETS2 archives).
- Isolated `--exclusive-gpu` frame-time comparison (note: `just drive-check` on shared GPU held `2.07 ms` mean, unchanged from baseline `2.07 ms`).

## Picture paths (previews <= 1280 px wide)
- Stock captures: `A:/dev/wts-parity/gemini-sky-clouds/stock/{0800,1300,1800,2200}/barstow-game-1280.jpg`
- Before comparisons: `A:/dev/wts-parity/gemini-sky-clouds/before/{0800,1300,1800,2200}/barstow-side-1280.jpg`
- After comparisons: `A:/dev/wts-parity/gemini-sky-clouds/after/{0800,1300,1800,2200}/barstow-side-1280.jpg`
- Live play (`just drive-check`): `A:/dev/wts-parity/gemini-sky-clouds/after/live-chase-1280.jpg`

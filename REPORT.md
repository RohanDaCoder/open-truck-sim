# Report: `gemini/wipers`

- Branch: `gemini/wipers` (branched from `gemini/weather` `7dedcaa`, merged main at `699d05a` -> `67870de`)
- Worktree: `A:/dev/worktree/world-truck-sim/gemini-wipers`
- Doc: `docs/wipers.md`

## Defects observed by position (in `after-interior-1280.jpg` and `after-front-1280.jpg`)

1. Upper windshield over bright sky (`after-interior-1280.jpg`, `x ~ 350..1150`, `y ~ 150..240`): raindrops read faintly as pale translucent rings against white clouds, while larger droplets over dark right-side foliage/fence (`x ~ 950..1240`, `y ~ 300..550`) read slightly gray-opaque rather than pure scene refraction.
2. Front windshield exterior (`after-front-1280.jpg`, `x ~ 590..690`, `y ~ 315..345`): both exterior wiper blades are visible at rest (`t = 0.1 s`), symmetrical inverted-V parked pose; mid-sweep exterior motion was not captured separately because `chase-brake.png` at `t = 5.0 s` had switched to interior view under `--script`.
3. Far-right interior viewport border (`after-interior-1280.jpg`, `x ~ 1150..1280`, `y ~ 290..460`): the right interior wiper blade tip reaches near the right border of the frame.
4. Pre-existing scene/UI defects inherited from `main`/`weather` (unrelated to wipers): faint HUD help-strip lines 2-4 over bright clouds (`after-front-1280.jpg`), overall washed-out sand/sky and bright green right hedge, and uncalibrated route advisor dial scale/clock.

## What works

- Animated W900 exterior wipers (`vehicle/truck/kenworth_w900/cabin/wipers.pmd` + `wipers_anim.pma`) and interior wipers (`Source::Wiper` + `Source::WiperStick`) driven from `wiper_duration_and_delay[]` in `def/vehicle/truck/kenworth.w900/interior/s72_splendor_gray.sii` / `animations.sui`.
- Windshield droplet simulation on `front_glass` (`glass_pane_data` / `wiper_data` + `def/vehicle/interior_glass_config_rain.sii`) using `material/environment/blobs_rain.mat` / `blobs_rain.tobj` (`4x4` `Bgra8` tangent/alpha atlas) with `MAX_GLASS_DROPS = 1024` and zero per-frame heap allocation.
- Both interior blades sweep cleanly across the windshield and clear raindrops inside their swept arcs while droplets accumulate outside the arcs (`after-interior-1280.jpg`).
- `--weather rain` auto-starts wipers in mode 2; pressing `V` cycles `off -> intermittent -> slow -> fast -> off`.
- Clear-weather runs (`--weather clear`) remain completely unaffected.

## What was not checked

- Non-W900 trucks (only Kenworth W900 tested).
- Side-window `glass_pane_data` panes (`front_glass` only).
- Stock ATS rain interior screenshot side-by-side comparison and quiet-PC GPU frame-time diff.
- Separate exterior mid-sweep chase screenshot (animated with the same `WiperState` phase as interior).

## Verification

- `cargo test --release -p wts-render`: `17 passed; 0 failed` (`glass_drops::tests::glass_drop_matches_std430` plus all existing tests).
- `cargo test --release -p wts-app wipers`: `3 passed; 0 failed` (`parses_sii_timings_and_glass_panes`, `swept_blade_clears_only_drops_under_arc`, `wiper_mode_cycle_and_park_round_trip`).
- `cargo check --workspace --all-targets`: clean (0 warnings in touched crates).
- `just drive-check "--vsync"` (post-merge at `67870de`): `PLAY PASS` (`60.0 s, 8624 frames`, `0` missing sectors, `0` missing models, `0` missing textures, `0` missing materials).
- Rain capture (`ots.exe play --spot barstow --weather rain --orbit 180 --script --seconds 11 --shots run/wipers-orbit --hidden --mute --vsync`): captured front exterior + interior views with `0` missing models/textures/materials (`11.0 s` exit only because scripted 60 s drive had not moved far enough from start).

## Pictures (outside repo)

- `A:/dev/wts-parity/gemini-wipers/blobs_rain_rgba.png`
- `A:/dev/wts-parity/gemini-wipers/blobs_rain_rgb.png`
- `A:/dev/wts-parity/gemini-wipers/blobs_rain_alpha.png`
- `A:/dev/wts-parity/gemini-wipers/after-front-1280.jpg`
- `A:/dev/wts-parity/gemini-wipers/after-interior-1280.jpg`
- `A:/dev/wts-parity/gemini-wipers/after-front-brake-1280.jpg`
